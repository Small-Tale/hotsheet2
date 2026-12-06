#!/usr/bin/env node
// HS2-91NE78, HS2-MRBG0T: inspect or produce a portable code-side anchor.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { isAbsolute, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { readCompleteManagedHistory, requireCompleteManagedHistory, verifyReviewedStagedAttempt } from './ci-gate.mjs';
import { verifyStagedCommitRange } from './integration-record.mjs';
import { validStagingBranch } from './main-integration-options.mjs';

const sha = /^[0-9a-f]{40}$/i;
const ulid = /^[0-7][0-9A-HJKMNP-TV-Z]{25}$/;
const token = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/;
const repositoryId = /^github\.com:[1-9][0-9]{0,19}$/;
const githubOrigin = /^(?:https:\/\/github\.com\/|ssh:\/\/git@github\.com\/|git@github\.com:)([A-Za-z0-9-]+\/[A-Za-z0-9_.-]+?)(?:\.git)?$/i;
const maxAnchorBytes = 256 * 1024;
const maxStages = 64;
const maxMembers = 256;
const maxShipping = 1024;

function originalGit(repository, args, input) {
  const [operation] = args;
  let bytes;
  try {
    bytes = execFileSync('git', ['--no-replace-objects', ...args], {
      cwd: repository,
      env: {
        ...withoutGitRepositoryEnv(process.env),
        GIT_NO_LAZY_FETCH: '1',
        GIT_ALLOW_PROTOCOL: '',
      },
      input,
      stdio: [input === undefined ? 'ignore' : 'pipe', 'pipe', 'pipe'],
      maxBuffer: maxAnchorBytes,
      timeout: 10_000,
    });
  } catch (error) {
    if (operation === 'config' && error.status === 1) return '';
    if (error.code === 'ENOBUFS') throw new Error('Staged anchor exceeds the Git evidence size limit');
    throw new Error(`Staged anchor Git evidence unavailable: ${operation}`);
  }
  try {
    return new TextDecoder('utf-8', { fatal: true }).decode(bytes);
  } catch {
    throw new Error('Staged anchor Git evidence must be UTF-8');
  }
}

function hasFields(value, fields) {
  return (
    value !== null &&
    typeof value === 'object' &&
    !Array.isArray(value) &&
    Object.keys(value).length === fields.length &&
    fields.every((field) => Object.hasOwn(value, field))
  );
}

function oid(value) {
  if (typeof value !== 'string' || !sha.test(value))
    throw new Error('Staged anchor evidence requires full Git object IDs');
  return value.toLowerCase();
}

function readAnchorCommit(repository, anchor, git) {
  if (git('cat-file', '-t', anchor) !== 'commit') throw new Error('Staged anchor must name an original commit object');
  const raw = originalGit(repository, ['cat-file', 'commit', anchor]);
  const identity = createHash('sha1')
    .update(`commit ${Buffer.byteLength(raw)}\0`)
    .update(raw)
    .digest('hex');
  if (identity !== anchor) throw new Error('Staged anchor bytes do not match the selected commit ID');
  const separator = raw.indexOf('\n\n');
  if (separator <= 0) throw new Error('Staged anchor commit is missing its evidence message');
  const headers = raw.slice(0, separator).split('\n');
  if (!/^tree [0-9a-f]{40}$/.test(headers[0]))
    throw new Error('Staged anchor must contain original Git commit headers');
  const parents = headers.filter((line) => line.startsWith('parent ')).map((line) => oid(line.slice(7)));
  const message = raw.slice(separator + 2).trim();
  let value;
  try {
    value = JSON.parse(message);
    if (message !== JSON.stringify(value) && message !== JSON.stringify(value, null, 2)) throw new Error();
  } catch {
    throw new Error('Staged anchor message must contain unambiguous JSON');
  }
  return { parents, value };
}

function reportedCi(value, branch, promoted) {
  if (
    !hasFields(value, ['workflow', 'branch', 'head', 'runId', 'attempt']) ||
    value.workflow !== 'CI' ||
    value.branch !== branch ||
    oid(value.head) !== promoted ||
    !Number.isSafeInteger(value.runId) ||
    value.runId <= 0 ||
    !Number.isInteger(value.attempt) ||
    value.attempt <= 0 ||
    value.attempt > 0xffffffff
  )
    throw new Error('Staged anchor needs the reported exact tip CI branch, head, run and attempt');
  return { ...value, head: promoted };
}

function inspectStages(stages, promoted, git) {
  if (!Array.isArray(stages) || !stages.length || stages.length > maxStages)
    throw new Error('Staged anchor needs a bounded nonempty stage sequence');
  const branch = stages[0]?.branch;
  if (!validStagingBranch(branch) || branch.startsWith('refs/') || branch.length > 255)
    throw new Error('Staged anchor needs one canonical staging branch name');
  git('check-ref-format', `refs/heads/${branch}`);
  const stageIds = new Set();
  const operations = new Set();
  const checkedBranches = new Set();
  const sources = new Set([promoted]);
  let previous = null;
  let memberCount = 0;
  let shippingCount = 0;

  const normalized = stages.map((stage) => {
    if (
      !hasFields(stage, ['id', 'parent', 'branch', 'base', 'staged', 'members']) ||
      typeof stage.id !== 'string' ||
      !token.test(stage.id) ||
      stageIds.has(stage.id) ||
      stage.parent !== (previous?.id ?? null) ||
      stage.branch !== branch
    )
      throw new Error('Staged anchor stages must be distinct and in chronological parent order');
    const base = oid(stage.base);
    const staged = oid(stage.staged);
    if (previous && base !== previous.staged)
      throw new Error('Staged anchor stage must begin at its recorded predecessor');
    if (!Array.isArray(stage.members) || !stage.members.length || (memberCount += stage.members.length) > maxMembers)
      throw new Error('Staged anchor needs a bounded nonempty member sequence');

    const members = stage.members.map((member) => {
      if (
        !hasFields(member, ['storeInstance', 'ticketBranch', 'nativeId', 'operation', 'source', 'shipping']) ||
        typeof member.storeInstance !== 'string' ||
        !ulid.test(member.storeInstance) ||
        typeof member.nativeId !== 'string' ||
        !ulid.test(member.nativeId) ||
        typeof member.operation !== 'string' ||
        !token.test(member.operation) ||
        typeof member.ticketBranch !== 'string' ||
        !member.ticketBranch.startsWith('refs/heads/') ||
        member.ticketBranch.length > 255
      )
        throw new Error('Staged anchor member needs a durable store, branch, native ticket and operation');
      if (!checkedBranches.has(member.ticketBranch)) {
        git('check-ref-format', member.ticketBranch);
        checkedBranches.add(member.ticketBranch);
      }
      const operation = JSON.stringify([member.storeInstance, member.ticketBranch, member.operation]);
      if (operations.has(operation)) throw new Error('Staged anchor repeats a qualified member operation');
      operations.add(operation);
      if (
        !Array.isArray(member.shipping) ||
        !member.shipping.length ||
        (shippingCount += member.shipping.length) > maxShipping
      )
        throw new Error('Staged anchor needs a bounded nonempty shipping sequence');
      const source = oid(member.source);
      const shipping = member.shipping.map(oid);
      if (new Set(shipping).size !== shipping.length) throw new Error('Staged anchor member repeats a shipping commit');
      sources.add(source);
      return { ...member, source, shipping };
    });
    stageIds.add(stage.id);
    previous = { ...stage, base, staged, members };
    return previous;
  });
  if (previous.staged !== promoted) throw new Error('Staged anchor final stage must equal the recorded promoted head');
  return { stages: normalized, parents: [...sources], branch };
}

function readOriginalGit(repository) {
  const git = (...args) => originalGit(repository, args).trim();
  // Older Git may ignore GIT_NO_LAZY_FETCH. Refuse configured promisor
  // repositories before any object lookup, with transport disabled as well.
  const promisor = git(
    'config',
    '--includes',
    '--name-only',
    '--get-regexp',
    '^(extensions[.]partialclone|remote[.].*[.](promisor|partialclonefilter))$',
  );
  if (promisor) throw new Error('Staged anchor evidence requires a full non-promisor Git repository');
  return git;
}

function validateAnchorMessage(value, git, retained) {
  if (
    !hasFields(value, ['version', 'codeRepository', 'promoted', 'stages', 'reportedCi']) ||
    value.version !== 1 ||
    typeof value.codeRepository !== 'string' ||
    !repositoryId.test(value.codeRepository)
  )
    throw new Error('Staged anchor requires version 1 and a recorded GitHub repository identity');
  const promoted = oid(value.promoted);
  const { stages, parents, branch } = inspectStages(value.stages, promoted, git);
  if (retained && (retained.length !== parents.length || retained.some((parent, index) => parent !== parents[index])))
    throw new Error('Staged anchor parents must exactly retain the promoted head and ordered original sources');
  const ci = reportedCi(value.reportedCi, branch, promoted);
  for (const { base, staged, members } of stages)
    verifyStagedCommitRange(git, { base, staged, promoted, members }, (member) => ({
      source_commits: [member.source],
      shipping_commits: member.shipping,
    }));
  return { message: { version: 1, codeRepository: value.codeRepository, promoted, stages, reportedCi: ci }, parents };
}

/** Return reported immutable facts from one locally available anchor. Authentication of
 * the repository, CI run, owner, ticket intent, claim and terminal CAS takes place elsewhere. */
export function inspectStagedBatchAnchor(repository, selected) {
  const anchor = oid(selected);
  return readCompleteManagedHistory(repository, () => {
    const git = readOriginalGit(repository);
    const { parents, value } = readAnchorCommit(repository, anchor, git);
    const checked = validateAnchorMessage(value, git, parents);
    return { ...checked.message, anchor };
  });
}

function reviewedStageSegment(git, common, review, promoted) {
  const origin = githubOrigin.exec(git('config', '--get-all', 'remote.origin.url'));
  if (!origin || origin[1].toLowerCase() !== review.repository.slug.toLowerCase())
    throw new Error('The local GitHub origin does not match the reviewed code repository');
  if (git('rev-parse', '--verify', 'refs/remotes/origin/' + review.branch) !== promoted)
    throw new Error('The observed canonical staging ref no longer matches the reviewed tip');

  // Opening a coordinator may migrate the pool. Read the existing ledger without opening it.
  const ledger = JSON.parse(readFileSync(join(common, 'hotsheet-coordination', 'batches.json'), 'utf8'));
  if (ledger?.version !== 2 || !ledger.batches || typeof ledger.batches !== 'object' || Array.isArray(ledger.batches))
    throw new Error('Expected an existing v2 staged coordination ledger');
  const batch = (id) => (Object.hasOwn(ledger.batches, id) ? ledger.batches[id] : undefined);
  const tip = batch(review.batch);
  if (
    tip?.run !== String(review.runId) ||
    tip.staging?.implied_by ||
    tip.staging?.staged_commit !== promoted ||
    (tip.state === 'promoted' && tip.main_commit !== promoted)
  )
    throw new Error('The reviewed tip requires its directly recorded exact staged run');

  const segment = [];
  const seen = new Set();
  let memberCount = 0;
  let child;
  for (let id = review.batch; id !== null; ) {
    const entry = batch(id);
    if (
      typeof id !== 'string' ||
      !token.test(id) ||
      seen.has(id) ||
      entry?.id !== id ||
      entry.staging?.branch !== review.branch ||
      !['green', 'promoted'].includes(entry.state) ||
      (child && child.base !== entry.staging.staged_commit)
    )
      throw new Error('The reviewed staged segment is incomplete or inconsistent');
    // A previous promotion already landed a different tip and ends this segment.
    if (child && entry.state === 'promoted' && entry.main_commit !== promoted) break;
    if (
      segment.length === maxStages ||
      !Array.isArray(entry.tickets) ||
      !entry.tickets.length ||
      (memberCount += entry.tickets.length) > maxMembers
    )
      throw new Error('The reviewed staged segment exceeds its bounds or has no members');
    const stage = {
      id,
      branch: review.branch,
      base: oid(entry.staging.base_commit),
      staged: oid(entry.staging.staged_commit),
      members: entry.tickets.map(({ ticket, assignment, source_commit, shipping_commits }) => ({
        connection: ticket?.connection_id,
        native: ticket?.native_id,
        operation: assignment,
        source: source_commit,
        shipping: shipping_commits,
      })),
    };
    segment.push(stage);
    seen.add(id);
    child = stage;
    id = entry.staging.parent ?? null;
  }
  return segment.reverse();
}

function bindReviewedMembers(segment, checkout, reviewed) {
  const key = (connection, native, operation) => JSON.stringify([connection, native, operation]);
  const bindings = new Map();
  for (const binding of reviewed) {
    if (
      !hasFields(binding, ['connectionId', 'nativeId', 'operation', 'storeInstance', 'ticketBranch']) ||
      typeof binding.connectionId !== 'string' ||
      !token.test(binding.connectionId) ||
      typeof binding.nativeId !== 'string' ||
      !ulid.test(binding.nativeId) ||
      typeof binding.operation !== 'string' ||
      !token.test(binding.operation) ||
      typeof binding.storeInstance !== 'string' ||
      !ulid.test(binding.storeInstance) ||
      typeof binding.ticketBranch !== 'string' ||
      !binding.ticketBranch.startsWith('refs/heads/') ||
      binding.ticketBranch.length > 255
    )
      throw new Error('Each reviewed member needs an exact Git ticket, durable store, branch and operation');
    const qualified = key(binding.connectionId, binding.nativeId, binding.operation);
    if (bindings.has(qualified)) throw new Error('The reviewed member bindings include a duplicate');
    bindings.set(qualified, binding);
  }

  const stores = new Map();
  const tickets = new Set();
  const operations = new Set();
  const stages = segment.map(({ members, ...stage }, index) => ({
    ...stage,
    parent: segment[index - 1]?.id ?? null,
    members: members.map((member) => {
      const qualified = key(member.connection, member.native, member.operation);
      const binding = bindings.get(qualified);
      if (!binding) throw new Error('A staged member is missing its exact reviewed binding');
      bindings.delete(qualified);
      const sources = checkout.sources.filter((source) => source?.connection_id === member.connection);
      const [source] = sources;
      if (
        sources.length !== 1 ||
        source.provider !== 'git' ||
        typeof source.locator !== 'string' ||
        !isAbsolute(source.locator) ||
        checkout.store_instance_ids?.[member.connection] !== binding.storeInstance ||
        Object.hasOwn(checkout.unverified_store_sources ?? {}, member.connection)
      )
        throw new Error('A reviewed binding is not a verified linked Git store for that connection');
      const { storeInstance, ticketBranch, nativeId, operation } = binding;
      const previousStore = stores.get(member.connection);
      if (previousStore && previousStore.ticketBranch !== ticketBranch)
        throw new Error('A reviewed Git source has conflicting canonical ticket branches');
      const durableTicket = JSON.stringify([storeInstance, ticketBranch, nativeId]);
      if (tickets.has(durableTicket) || operations.has(operation))
        throw new Error('The staged segment repeats a durable ticket or assignment');
      tickets.add(durableTicket);
      operations.add(operation);
      stores.set(member.connection, {
        locator: source.locator,
        storeInstance,
        ticketBranch,
      });
      return { storeInstance, ticketBranch, nativeId, operation, source: member.source, shipping: member.shipping };
    }),
  }));
  if (bindings.size) throw new Error('The review contains bindings outside the selected staged segment');
  return { stages, stores: [...stores.values()] };
}

function verifyStoreBranches(stores) {
  for (const { locator, ticketBranch, storeInstance } of stores) {
    const git = readOriginalGit(locator);
    git('check-ref-format', ticketBranch);
    const head = oid(git('rev-parse', '--verify', ticketBranch + '^{commit}'));
    // The provider may designate a store directory inside a larger Git repository.
    const prefix = originalGit(locator, ['rev-parse', '--show-prefix']).replace(/\r?\n$/, '');
    const metadata = JSON.parse(git('show', head + ':' + prefix + 'hotsheet-store.json'));
    if (metadata?.instanceId !== storeInstance)
      throw new Error('The reviewed canonical ticket branch no longer proves the durable store identity');
  }
}

/** Create one detached Git object from a reviewed, locally observed staged tip. */
export function produceStagedBatchAnchor(repository, review, { verifyAttempt = verifyReviewedStagedAttempt } = {}) {
  repository = resolve(repository);
  if (
    !hasFields(review, ['batch', 'branch', 'staged', 'repository', 'runId', 'attempt', 'checkout', 'bindings']) ||
    typeof review.batch !== 'string' ||
    !token.test(review.batch) ||
    !validStagingBranch(review.branch) ||
    !hasFields(review.repository, ['identity', 'slug']) ||
    typeof review.repository.identity !== 'string' ||
    !repositoryId.test(review.repository.identity) ||
    typeof review.repository.slug !== 'string' ||
    !Number.isSafeInteger(review.runId) ||
    review.runId <= 0 ||
    !Number.isInteger(review.attempt) ||
    review.attempt <= 0 ||
    review.attempt > 0xffffffff ||
    typeof review.checkout?.root !== 'string' ||
    !isAbsolute(review.checkout.root) ||
    !Array.isArray(review.checkout.sources) ||
    !Array.isArray(review.bindings) ||
    !review.bindings.length ||
    review.bindings.length > maxMembers
  )
    throw new Error('Provide one reviewed staged tip, GitHub attempt, checkout and bounded set of member bindings');

  const promoted = oid(review.staged);
  const common = requireCompleteManagedHistory(repository);
  if (requireCompleteManagedHistory(review.checkout.root) !== common)
    throw new Error('The reviewed checkout does not belong to this coordinator repository');
  const git = readOriginalGit(repository);
  const segment = reviewedStageSegment(git, common, review, promoted);
  const { stages, stores } = bindReviewedMembers(segment, review.checkout, review.bindings);
  verifyStoreBranches(stores);
  const { branch, runId, attempt } = review;
  const codeRepository = review.repository.identity;
  const reportedCi = { workflow: 'CI', branch, head: promoted, runId, attempt };
  const { message, parents } = validateAnchorMessage(
    { version: 1, codeRepository, promoted, stages, reportedCi },
    git,
  );
  const tree = oid(git('rev-parse', '--verify', promoted + '^{tree}'));
  const signature = 'Hot Sheet Evidence <evidence@hotsheet.invalid> 0 +0000';
  const raw = [
    'tree ' + tree,
    ...parents.map((parent) => 'parent ' + parent),
    'author ' + signature,
    'committer ' + signature,
    '',
    JSON.stringify(message),
    '',
  ].join('\n');
  if (Buffer.byteLength(raw) > maxAnchorBytes) throw new Error('Staged anchor exceeds the Git evidence size limit');

  const evidence = verifyAttempt({
    repository: { ...review.repository, checkout: repository },
    branch,
    head: promoted,
    runId,
    attempt,
  });
  if (
    evidence?.codeRepository !== codeRepository ||
    Object.entries(reportedCi).some(([field, value]) => evidence[field] !== value)
  )
    throw new Error('The verifier did not confirm the exact reviewed staged attempt');
  verifyStoreBranches(stores);
  if (requireCompleteManagedHistory(repository) !== common)
    throw new Error('The reviewed code repository changed while verifying CI');
  const current = reviewedStageSegment(readOriginalGit(repository), common, review, promoted);
  if (JSON.stringify(current) !== JSON.stringify(segment))
    throw new Error('The reviewed staged segment changed while verifying CI');
  const anchor = originalGit(repository, ['hash-object', '-t', 'commit', '-w', '--stdin'], raw).trim();
  return inspectStagedBatchAnchor(repository, anchor);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const [, , action, input] = process.argv;
    let evidence;
    if (action === 'produce' && process.argv.length === 4) {
      evidence = produceStagedBatchAnchor(process.cwd(), JSON.parse(readFileSync(input, 'utf8')));
    } else if (action !== 'produce' && process.argv.length === 3) {
      evidence = inspectStagedBatchAnchor(process.cwd(), action);
    } else {
      throw new Error('Usage: node scripts/staged-batch-anchor.mjs <full-anchor-sha> | produce <review.json>');
    }
    process.stdout.write(`${JSON.stringify(evidence, null, 2)}\n`);
  } catch (error) {
    process.stderr.write(`${error.message}\n`);
    process.exitCode = 1;
  }
}
