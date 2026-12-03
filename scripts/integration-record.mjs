#!/usr/bin/env node
// HS2-39D5YS: explicit source-to-shipping evidence for checkout Code Review.
import { execFileSync } from 'node:child_process';
import { createHash, randomUUID } from 'node:crypto';
import { existsSync, linkSync, mkdirSync, readFileSync, unlinkSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { isDeepStrictEqual } from 'node:util';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';

const sha = /^[0-9a-f]{40}$/i;
const refPart = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;
const operationPart = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;
const ulid = /^[0-7][0-9A-HJKMNP-TV-Z]{25}$/;

function git(project, args) {
  return execFileSync('git', args, { cwd: project, env: withoutGitRepositoryEnv(process.env), encoding: 'utf8', timeout: 120_000 }).trim();
}

function qualifiedTicket(value) {
  const match = /^@([^/]+)\/([^:]+):(.+)$/.exec(value ?? '');
  if (!match || !refPart.test(match[1]) || !refPart.test(match[2]) || /[\x00-\x1f\x7f]/.test(match[3]))
    throw new Error('Ticket must be a qualified @project/connection:native-id');
  return { project_id: match[1], connection_id: match[2], native_id: match[3] };
}

export function integrationRecordPath(project, ticket, operation) {
  qualifiedTicket(ticket);
  if (!operationPart.test(operation ?? '')) throw new Error('Operation needs a stable id');
  const common = git(project, ['rev-parse', '--path-format=absolute', '--git-common-dir']);
  const ticketHash = createHash('sha256').update(ticket).digest('hex');
  return join(common, 'hotsheet-integrations', ticketHash, `${operation}.json`);
}

function uniqueCommits(values, label) {
  if (!Array.isArray(values) || !values.length || !values.every((value) => typeof value === 'string' && sha.test(value)))
    throw new Error(`${label} needs one or more full commit SHAs`);
  const commits = [...new Set(values.map((value) => value.toLowerCase()))];
  if (commits.length !== values.length) throw new Error(`${label} contains a duplicate SHA`);
  return commits;
}

export function normalizedMapping({ ticket, operation, remote, branch, source, shipping }) {
  const identity = qualifiedTicket(ticket);
  if (!operationPart.test(operation ?? '')) throw new Error('Operation needs a stable id');
  if (!refPart.test(remote) || !refPart.test(branch)) throw new Error('Use a named remote and branch');
  return {
    version: 1,
    ticket: identity,
    operation,
    remote,
    branch,
    source_commits: uniqueCommits(source, 'Source'),
    shipping_commits: uniqueCommits(shipping, 'Shipping'),
  };
}

/** Verify one staged range using a caller-supplied original-object Git reader. */
export function verifyStagedCommitRange(git, { base, staged, promoted, members }, readMapping) {
  const requireCommit = (commit) => {
    if (!sha.test(commit ?? '') || git('cat-file', '-t', commit) !== 'commit')
      throw new Error('The saved staged proof requires exact Git commits');
  };
  const requireAncestor = (older, newer) => git('merge-base', '--is-ancestor', older, newer);
  requireCommit(base);
  requireCommit(staged);
  if (base.toLowerCase() === staged.toLowerCase() || !Array.isArray(members) || !members.length)
    throw new Error('The saved staged batch must have a nonempty base-to-stage range and members');
  requireAncestor(base, staged);
  requireAncestor(staged, promoted);
  for (const member of members) {
    const mapping = readMapping(member);
    requireCommit(mapping.source_commits[0]);
    for (const shipping of mapping.shipping_commits) {
      requireCommit(shipping);
      if (shipping === base.toLowerCase())
        throw new Error('A staged shipping commit must follow its own batch base');
      requireAncestor(base, shipping);
      requireAncestor(shipping, staged);
    }
  }
}

function completionMapping({ ticket, operation, source }, head) {
  if (typeof operation !== 'string' || !ulid.test(operation))
    throw new Error('Invalid managed completion publication intent');
  const mapping = normalizedMapping({ ticket, operation, remote: 'origin', branch: 'main', source, shipping: [head] });
  if (!ulid.test(mapping.ticket.native_id)) throw new Error('Managed completion requires a canonical Git ticket id');
  return mapping;
}

export function completionIntentRecord({ operation, ticket, storeInstance, ticketBranch, codeRepository, source }, head) {
  const mapping = completionMapping({ operation, ticket, source }, head);
  if (
    typeof storeInstance !== 'string' ||
    !ulid.test(storeInstance) ||
    typeof ticketBranch !== 'string' ||
    !ticketBranch.startsWith('refs/heads/') ||
    typeof codeRepository !== 'string' ||
    !/^[a-z0-9][a-z0-9.-]{0,62}:[1-9][0-9]{0,19}$/.test(codeRepository)
  )
    throw new Error('Invalid managed completion Git binding');
  return {
    version: 1,
    operation,
    ticket,
    storeInstance,
    ticketBranch,
    codeRepository,
    codeHead: mapping.shipping_commits[0],
    source: mapping.source_commits,
  };
}

/** Recover the expected mapping from an opt-in main marker. The caller still verifies the
 * prepared intent on the canonical ticket remote and the marker on the reviewed code remote. */
export function completionPublicationMapping(publication, integrationRecord, crossHost) {
  const binding = publication?.completionIntent;
  if (
    publication?.target !== 'refs/heads/main' ||
    !binding ||
    Object.keys(binding).length !== 4 ||
    typeof binding.intent !== 'string' ||
    !sha.test(binding.intent)
  )
    throw new Error('Invalid managed completion publication intent');
  const mapping = completionMapping(binding, publication.head);
  if (integrationRecord !== undefined) {
    if (!integrationRecord || typeof integrationRecord !== 'object')
      throw new Error('Invalid managed completion integration record');
    const { remote_tip: _tip, recorded_at: _at, ...recordedMapping } = integrationRecord;
    if (!isDeepStrictEqual(recordedMapping, mapping))
      throw new Error('Managed completion publication does not match the recorded integration mapping');
  }
  if (crossHost) {
    const { selected, reviewed, record, metadata } = crossHost;
    const local = qualifiedTicket(selected);
    if (
      selected !== reviewed.localTicket ||
      local.native_id !== mapping.ticket.native_id ||
      metadata?.instanceId !== reviewed.storeInstance ||
      metadata?.managedCompletion !== 'cooperativeGit'
    )
      throw new Error('Managed completion does not match the reviewed local Git binding');
    const { storeInstance, ticketBranch, codeRepository } = reviewed;
    const expected = completionIntentRecord({ ...binding, storeInstance, ticketBranch, codeRepository }, publication.head);
    if (!isDeepStrictEqual(record, expected)) throw new Error('Managed completion intent does not match its paired publication');
  }
  return { intent: binding.intent.toLowerCase(), mapping };
}

export function recordIntegration({
  project,
  ticket,
  operation,
  source,
  shipping,
  remote = 'origin',
  branch = 'main',
  expectedRemoteTip,
}) {
  project = resolve(project);
  const stable = normalizedMapping({ ticket, operation, remote, branch, source, shipping });
  const { source_commits: sourceCommits, shipping_commits: shippingCommits } = stable;
  for (const commit of [...sourceCommits, ...shippingCommits]) git(project, ['cat-file', '-e', `${commit}^{commit}`]);
  const remoteLine = git(project, ['ls-remote', '--exit-code', remote, `refs/heads/${branch}`]);
  const [remoteSha, remoteRef, extra] = remoteLine.split(/\s+/);
  if (!sha.test(remoteSha ?? '') || remoteRef !== `refs/heads/${branch}` || extra)
    throw new Error('Remote shipping branch returned no single commit');
  const remoteTip = remoteSha.toLowerCase();
  if (expectedRemoteTip !== undefined && remoteTip !== expectedRemoteTip)
    throw new Error('Current remote shipping tip differs from the exact integration recovery commit');
  try {
    git(project, ['cat-file', '-e', `${remoteTip}^{commit}`]);
  } catch {
    git(project, ['fetch', '--no-tags', '--no-write-fetch-head', remote, branch]);
  }
  for (const commit of shippingCommits) {
    try {
      git(project, ['merge-base', '--is-ancestor', commit, remoteTip]);
    } catch {
      throw new Error(`Remote ${remote}/${branch} does not contain shipping commit ${commit}`);
    }
  }
  const path = integrationRecordPath(project, ticket, operation);
  const retainSources = () => {
    // Keep source objects outside refs/heads before cleanup can see the ledger.
    for (const commit of sourceCommits)
      git(project, ['update-ref', `refs/hotsheet/integration-source/${commit}`, commit]);
  };
  if (existsSync(path)) {
    const old = JSON.parse(readFileSync(path, 'utf8'));
    const { remote_tip: _oldTip, recorded_at: _oldAt, ...oldStable } = old;
    if (JSON.stringify(oldStable) !== JSON.stringify(stable))
      throw new Error(
        'Integration operation already records a different mapping; review a correction under a new operation',
      );
    retainSources();
    return { path, record: old, replayed: true };
  }
  retainSources();
  const record = { ...stable, remote_tip: remoteTip, recorded_at: new Date().toISOString() };
  mkdirSync(dirname(path), { recursive: true });
  const temporary = `${path}.${randomUUID()}.tmp`;
  writeFileSync(temporary, `${JSON.stringify(record, null, 2)}\n`, { flag: 'wx', mode: 0o600 });
  try {
    linkSync(temporary, path);
  } catch (error) {
    if (error.code !== 'EEXIST') throw error;
    const old = JSON.parse(readFileSync(path, 'utf8'));
    const { remote_tip: _oldTip, recorded_at: _oldAt, ...oldStable } = old;
    if (JSON.stringify(oldStable) !== JSON.stringify(stable))
      throw new Error('A competing integration operation recorded a different mapping');
    return { path, record: old, replayed: true };
  } finally {
    unlinkSync(temporary);
  }
  return { path, record, replayed: false };
}

function parseArgs(args) {
  const options = { source: [], shipping: [] };
  for (let index = 0; index < args.length; index++) {
    const key = args[index];
    const value = args[++index];
    if (!value || value.startsWith('--')) throw new Error(`${key} needs a value`);
    if (key === '--source') options.source.push(value);
    else if (key === '--shipping') options.shipping.push(value);
    else if (['--project', '--ticket', '--operation', '--remote', '--branch'].includes(key)) {
      const name = key.slice(2);
      if (options[name]) throw new Error(`Duplicate ${key}`);
      options[name] = value;
    } else throw new Error(`Unsupported option ${key}`);
  }
  if (!options.project || !options.ticket || !options.operation)
    throw new Error(
      'Usage: integration-record.mjs --project <checkout> --ticket @project/connection:native --operation <id> --source <sha> --shipping <sha>',
    );
  return options;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const result = recordIntegration(parseArgs(process.argv.slice(2)));
    console.log(JSON.stringify(result));
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
