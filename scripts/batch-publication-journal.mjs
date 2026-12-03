// HS2-FGNNZP: local code-side evidence for a guarded ordinary batch push.
import { execFileSync } from 'node:child_process';
import { createHash, randomUUID } from 'node:crypto';
import { linkSync, mkdirSync, readFileSync, unlinkSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { readCompleteManagedHistory } from './ci-gate.mjs';

const sha = /^[0-9a-f]{40}$/;
const key = /^[0-9a-f]{64}$/;
const main = 'refs/heads/main';
const digest = (value) => createHash('sha256').update(value).digest('hex');
const same = (left, right) => JSON.stringify(left) === JSON.stringify(right);

function git(repo, ...args) {
  try {
    return execFileSync('git', ['--no-replace-objects', ...args], {
      cwd: repo,
      encoding: 'utf8',
      env: withoutGitRepositoryEnv(process.env),
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 120_000,
    }).trim();
  } catch {
    throw new Error(`Batch publication Git evidence unavailable: ${args[0]}`);
  }
}

function journalPath(repo, batch) {
  const common = git(repo, 'rev-parse', '--path-format=absolute', '--git-common-dir');
  return join(common, 'hotsheet-batch-journals', `${digest(batch)}.json`);
}

function origin(repo) {
  const fetchUrl = git(repo, 'remote', 'get-url', '--all', 'origin');
  const pushUrl = git(repo, 'remote', 'get-url', '--push', '--all', 'origin');
  if (!fetchUrl || fetchUrl.includes('\n') || fetchUrl !== pushUrl)
    throw new Error('Batch publication requires one origin with matching fetch and push URLs');
  return digest(fetchUrl);
}

export function journalMembers(batch, identity, shipping) {
  if (
    !batch ||
    batch.staging ||
    batch.integrator !== identity.id ||
    batch.generation !== identity.session ||
    !Array.isArray(batch.tickets) ||
    !batch.tickets.length ||
    !shipping ||
    typeof shipping !== 'object' ||
    Array.isArray(shipping) ||
    Object.keys(shipping).length !== batch.tickets.length
  )
    throw new Error('Batch publication needs the exact ordinary batch, integrator generation and member mapping');
  const operations = new Set();
  return batch.tickets.map(({ assignment, ticket, source_commit }) => {
    const mapped = Object.hasOwn(shipping, assignment) && shipping[assignment];
    if (
      !assignment ||
      operations.has(assignment) ||
      !ticket?.connection_id ||
      !ticket.native_id ||
      !sha.test(source_commit) ||
      !Array.isArray(mapped) ||
      !mapped.length ||
      !mapped.every((commit) => sha.test(commit)) ||
      new Set(mapped).size !== mapped.length
    )
      throw new Error('Each batch member needs a unique qualified operation and full source and shipping SHAs');
    operations.add(assignment);
    return {
      assignment,
      connection: ticket.connection_id,
      native: ticket.native_id,
      source: source_commit,
      shipping: mapped,
    };
  });
}

function checkCommits(repo, record) {
  readCompleteManagedHistory(repo, () => {
    const checkout = git(repo, 'rev-parse', 'HEAD', 'HEAD^{tree}').split('\n');
    if (
      !sha.test(record.base) ||
      !sha.test(record.head) ||
      record.base === record.head ||
      !same(checkout, [record.head, record.tree]) ||
      git(repo, 'status', '--porcelain')
    )
      throw new Error('Batch publication needs the exact clean checked-out tree and its reviewed previous main');
    git(repo, 'merge-base', '--is-ancestor', record.base, record.head);
    for (const member of record.members) {
      git(repo, 'cat-file', '-e', `${member.source}^{commit}`);
      for (const commit of member.shipping) {
        if (commit === record.base) throw new Error('A batch shipping commit must follow its previous main');
        git(repo, 'merge-base', '--is-ancestor', record.base, commit);
        git(repo, 'merge-base', '--is-ancestor', commit, record.head);
      }
    }
  });
}

function smokeEvidence(plan, record) {
  if (
    plan?.mode !== 'smoke' ||
    !key.test(plan.key) ||
    plan.dirty ||
    plan.base !== record.base ||
    plan.head !== record.head ||
    plan.tree !== record.tree ||
    !plan.checks?.length ||
    !plan.checks.every(({ cwd, command }) => typeof cwd === 'string' && typeof command === 'string')
  )
    throw new Error('Batch publication needs an exact smoke receipt and plan for its previous main and tree');
  return { key: plan.key, checks: plan.checks.map(({ cwd, command }) => `${cwd}::${command}`) };
}

export function sealBatchJournal(repo, { batch, coordinator, identity, assignments, request, base, head, plan }) {
  if (batch?.id !== request.batch || batch.state !== 'integrating')
    throw new Error('Batch publication needs the reviewed integrating batch');
  const members = journalMembers(batch, identity, request.shipping);
  if (!same(members.map(({ assignment }) => assignment).sort(), [...assignments].sort()))
    throw new Error('Batch journal members must match the guarded push assignments');
  const record = {
    version: 1,
    batch: batch.id,
    coordinator,
    identity,
    origin: origin(repo),
    base,
    head,
    tree: plan.tree,
    members,
  };
  checkCommits(repo, record);
  record.smoke = smokeEvidence(plan, record);
  const path = journalPath(repo, batch.id);
  const encoded = `${JSON.stringify(record, null, 2)}\n`;
  mkdirSync(dirname(path), { recursive: true });
  const temporary = `${path}.${randomUUID()}.tmp`;
  writeFileSync(temporary, encoded, { flag: 'wx', mode: 0o600 });
  try {
    linkSync(temporary, path);
  } catch (error) {
    if (error.code !== 'EEXIST') throw error;
    if (readFileSync(path, 'utf8') !== encoded)
      throw new Error('This batch already has a different immutable publication journal');
  } finally {
    unlinkSync(temporary);
  }
  return record;
}

export function readBatchJournal(repo, id) {
  try {
    const record = JSON.parse(readFileSync(journalPath(repo, id), 'utf8'));
    if (
      record.version === 1 &&
      record.batch === id &&
      record.coordinator?.project &&
      key.test(record.coordinator.source) &&
      record.identity?.id &&
      record.identity.session &&
      key.test(record.origin) &&
      key.test(record.smoke?.key) &&
      Array.isArray(record.smoke.checks) &&
      Array.isArray(record.members) &&
      record.members.length
    )
      return record;
  } catch {
    // Missing or malformed local evidence cannot be recreated from current main.
  }
  throw new Error('Exact local batch publication journal is missing or invalid');
}

export function requireJournalMain(repo, record) {
  requireJournalOrigin(repo, record);
  if (git(repo, 'ls-remote', '--exit-code', '--refs', 'origin', main) !== `${record.head}\t${main}`)
    throw new Error('Actual origin/main does not equal the journaled batch commit');
}

export function requireJournalOrigin(repo, record) {
  if (origin(repo) !== record.origin)
    throw new Error('Current origin differs from the reviewed batch publication origin');
}

export function verifyJournalProof(repo, record, plan) {
  checkCommits(repo, record);
  if (!same(smokeEvidence(plan, record), record.smoke))
    throw new Error('The exact reviewed smoke plan differs from the batch publication journal');
}

export function verifyJournalMembers(record, batch, identity, coordinator) {
  if (batch?.id !== record.batch || !same(identity, record.identity) || !same(coordinator, record.coordinator))
    throw new Error('The current batch and integrator generation must match the journal');
  const shipping = Object.fromEntries(record.members.map((member) => [member.assignment, member.shipping]));
  if (!same(journalMembers(batch, identity, shipping), record.members))
    throw new Error('The saved batch member operations changed during recovery');
  if (
    batch.state !== 'integrating' &&
    (!['ci', 'green', 'red'].includes(batch.state) ||
      batch.main_commit !== record.head ||
      !same(batch.smoke_checks, record.smoke.checks) ||
      !same(
        batch.tickets.map(({ shipping_commits }) => shipping_commits),
        record.members.map(({ shipping: commits }) => commits),
      ))
  )
    throw new Error('The projected batch conflicts with the journaled push');
}
