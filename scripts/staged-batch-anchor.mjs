#!/usr/bin/env node
// HS2-91NE78: inspect a portable code-side anchor with no publication authority.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { readCompleteManagedHistory } from './ci-gate.mjs';
import { verifyStagedCommitRange } from './integration-record.mjs';
import { validStagingBranch } from './main-integration-options.mjs';

const sha = /^[0-9a-f]{40}$/i;
const ulid = /^[0-7][0-9A-HJKMNP-TV-Z]{25}$/;
const token = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/;
const repositoryId = /^github\.com:[1-9][0-9]{0,19}$/;
const maxAnchorBytes = 256 * 1024;
const maxStages = 64;
const maxMembers = 256;
const maxShipping = 1024;

function originalGit(repository, operation, ...args) {
  let bytes;
  try {
    bytes = execFileSync('git', ['--no-replace-objects', operation, ...args], {
      cwd: repository,
      env: {
        ...withoutGitRepositoryEnv(process.env),
        GIT_NO_LAZY_FETCH: '1',
        GIT_ALLOW_PROTOCOL: '',
      },
      stdio: ['ignore', 'pipe', 'pipe'],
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
  const raw = originalGit(repository, 'cat-file', 'commit', anchor);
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

/** Return reported immutable facts from one locally available anchor. Authentication of
 * the repository, CI run, owner, ticket intent, claim and terminal CAS takes place elsewhere. */
export function inspectStagedBatchAnchor(repository, selected) {
  const anchor = oid(selected);
  return readCompleteManagedHistory(repository, () => {
    const git = (...args) => originalGit(repository, ...args).trim();
    // Older Git may ignore GIT_NO_LAZY_FETCH. Refuse configured promisor
    // repositories before any object lookup, with transport disabled as well.
    const promisor = git(
      'config',
      '--includes',
      '--name-only',
      '--get-regexp',
      '^(extensions[.]partialclone|remote[.].*[.](promisor|partialclonefilter))$',
    );
    if (promisor) throw new Error('Staged anchor inspection requires a full non-promisor Git repository');
    const { parents, value } = readAnchorCommit(repository, anchor, git);
    if (
      !hasFields(value, ['version', 'codeRepository', 'promoted', 'stages', 'reportedCi']) ||
      value.version !== 1 ||
      typeof value.codeRepository !== 'string' ||
      !repositoryId.test(value.codeRepository)
    )
      throw new Error('Staged anchor requires version 1 and a recorded GitHub repository identity');
    const promoted = oid(value.promoted);
    const checked = inspectStages(value.stages, promoted, git);
    if (parents.length !== checked.parents.length || parents.some((parent, index) => parent !== checked.parents[index]))
      throw new Error('Staged anchor parents must exactly retain the promoted head and ordered original sources');
    const ci = reportedCi(value.reportedCi, checked.branch, promoted);
    for (const { base, staged, members } of checked.stages)
      verifyStagedCommitRange(git, { base, staged, promoted, members }, (member) => ({
        source_commits: [member.source],
        shipping_commits: member.shipping,
      }));
    return {
      version: 1,
      anchor,
      codeRepository: value.codeRepository,
      promoted,
      stages: checked.stages,
      reportedCi: ci,
    };
  });
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    if (process.argv.length !== 3) throw new Error('Usage: node scripts/staged-batch-anchor.mjs <full-anchor-sha>');
    const evidence = inspectStagedBatchAnchor(process.cwd(), process.argv[2]);
    process.stdout.write(`${JSON.stringify(evidence, null, 2)}\n`);
  } catch (error) {
    process.stderr.write(`${error.message}\n`);
    process.exitCode = 1;
  }
}
