#!/usr/bin/env node
// HS2-9G0M3V: ticket-side steps of batch integration. The coordination CLI owns the batch state
// (`coordination batch-*`); this script writes each ticket's manifest note and integration record
// after the one push, reads the covering CI run once, files red-run follow-ups through the
// HS2-HAHX20 attribution tool, and clears the circuit breaker after a green main run. It never
// polls: run `ci` when the CI gate status flow reports that the batch commit's run finished.
//
//   node scripts/integration-batch.mjs record  --project <main> --store <store> --batch <id> --integrator-id <id> --integrator-session <s>
//   node scripts/integration-batch.mjs ci      --project <main> --store <store> --batch <id> --integrator-id <id> --integrator-session <s>
//   node scripts/integration-batch.mjs recover --project <main> --store <store> --integrator-id <id> --integrator-session <s>
//   node scripts/integration-batch.mjs promote --project <main> --store <store> --batch <id> --integrator-id <id> --integrator-session <s>
//   node scripts/integration-batch.mjs reconcile-promoted --project <main> --store <store> --batch <id> --main-commit <exact-sha> --integrator-id <id> --integrator-session <s>
//   node scripts/integration-batch.mjs reconcile-published --project <main> --store <store> --batch <id> --main-commit <exact-sha> --integrator-id <id> --integrator-session <s>
//
// HS2-GT57BQ (ci-staged): `record` notes the staged SHA as each ticket's CI gate commit and defers
// the integration record; `ci` reads the run on the staging branch; `promote` fast-forwards main
// to a green batch's exact staged SHA through scripts/push.sh --promote, records the promotion
// and then each ticket's integration against main.
import { spawnSync } from 'node:child_process';
import { lstatSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { readBatchJournal, requireJournalMain, verifyJournalMembers, verifyJournalProof } from './batch-publication-journal.mjs';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { latestGreenRun } from './ci-gate.mjs';
import { normalizedMapping, recordIntegration } from './integration-record.mjs';

const root = resolve(fileURLToPath(new URL('..', import.meta.url)));
const SHA = /^[0-9a-f]{40}$/i;
const GITHUB_ORIGIN =
  /^(?:https:\/\/github\.com\/|ssh:\/\/git@github\.com\/|git@github\.com:)([a-z0-9_.-]+)\/([a-z0-9_.-]+?)(?:\.git)?$/i;
export const MARKER = 'batch-manifest:';
const RED = new Set(['failure', 'timed_out', 'startup_failure']);

export function command(binary, args, { input, cwd, timeout } = {}) {
  // HS2-KKDZF4: `git` and the CLI it may start never inherit a hook's repository environment.
  const env = withoutGitRepositoryEnv(process.env);
  const result = spawnSync(binary, args, { encoding: 'utf8', input, cwd, env, timeout, maxBuffer: 64 * 1024 * 1024 });
  if (result.error) throw result.error;
  return result;
}

function ok(result, what) {
  if (result.status !== 0) throw new Error(`${what} failed: ${(result.stderr || result.stdout || '').trim()}`);
  return result.stdout;
}

/** Run one `coordination` subcommand and parse its JSON. */
function coordination(options, args, run) {
  const out = run(options.cli, ['-C', options.store, 'coordination', '--project', options.project, ...args]);
  return JSON.parse(ok(out, `coordination ${args[0]}`));
}

function identity(options) {
  return ['--id', options.integratorId, '--session', options.integratorSession];
}

function actor(options) {
  return ['--actor-role', 'ai', '--actor-id', options.integratorId];
}

function batchOf(options, run) {
  const ledger = coordination(options, ['batch-status'], run);
  const batch = ledger.batches?.[options.batch];
  if (!batch) throw new Error(`Unknown batch ${options.batch}`);
  return { ledger, batch };
}

function projectId(options, run) {
  return coordination(options, ['status'], run).state.project_id;
}

export function qualified(project, ticket) {
  return `@${project}/${ticket.connection_id}:${ticket.native_id}`;
}

/** The commit CI tests for a batch: the staged SHA of a ci-staged batch, else its main push. */
export function gateCommit(batch) {
  return batch.staging ? batch.staging.staged_commit : batch.main_commit;
}

/** The regular note each batch ticket carries: the manifest and its CI gate commit. */
export function manifestNote(batch, ticket, project) {
  if (batch.staging) return stagedManifestNote(batch, ticket, project);
  const manifest = {
    batch_id: batch.id,
    ticket: qualified(project, ticket.ticket),
    slug: ticket.slug,
    operation: ticket.assignment,
    source_commits: [ticket.source_commit],
    shipping_commits: ticket.shipping_commits,
    main_commit: batch.main_commit,
    members: batch.tickets.map((member) => member.slug),
    smoke_checks: batch.smoke_checks,
  };
  return [
    '## Batch manifest',
    '',
    `Integrated with ${batch.tickets.length - 1} other ticket(s) in batch ${batch.id}, gated by the smoke checks below and pushed once. The batch CI run tests them together (HS2-9G0M3V).`,
    '',
    `CI gate commit: ${batch.main_commit}`,
    '',
    '```json',
    JSON.stringify(manifest, null, 2),
    '```',
    '',
    `${MARKER} ${batch.id}`,
  ].join('\n');
}

/** HS2-GT57BQ: a staged batch's note names the staged SHA; main is not touched yet. */
export function stagedManifestNote(batch, ticket, project) {
  const manifest = {
    batch_id: batch.id,
    ticket: qualified(project, ticket.ticket),
    slug: ticket.slug,
    operation: ticket.assignment,
    source_commits: [ticket.source_commit],
    shipping_commits: ticket.shipping_commits,
    staging_branch: batch.staging.branch,
    staged_commit: batch.staging.staged_commit,
    base_commit: batch.staging.base_commit,
    parent_batch: batch.staging.parent ?? null,
    members: batch.tickets.map((member) => member.slug),
    smoke_checks: batch.smoke_checks,
  };
  return [
    '## Batch manifest',
    '',
    `Staged with ${batch.tickets.length - 1} other ticket(s) in batch ${batch.id} on \`${batch.staging.branch}\`, gated by the smoke checks below. Main fast-forwards to this exact SHA only after its CI run is green (HS2-GT57BQ).`,
    '',
    `CI gate commit: ${batch.staging.staged_commit}`,
    '',
    '```json',
    JSON.stringify(manifest, null, 2),
    '```',
    '',
    `${MARKER} ${batch.id}`,
  ].join('\n');
}

/** After the one push: a manifest note and an integration record for every batch ticket. */
export function record(options, { run = command, recordIntegrationFn = recordIntegration } = {}) {
  const { batch } = batchOf(options, run);
  if (batch.state === 'integrating' || batch.state === 'aborted')
    throw new Error(`Batch ${batch.id} is ${batch.state}; record it after coordination batch-pushed`);
  if (!SHA.test(gateCommit(batch) ?? '')) throw new Error(`Batch ${batch.id} has no pushed commit`);
  const project = projectId(options, run);
  const results = [];
  for (const ticket of batch.tickets) {
    const shown = ok(run(options.cli, ['-C', options.store, 'show', ticket.slug]), `show ${ticket.slug}`);
    const noted = shown.split('\n').some((line) => line.trim() === `${MARKER} ${batch.id}`);
    if (!noted)
      ok(
        run(options.cli, ['-C', options.store, 'edit', ticket.slug, '--note-file', '-', ...actor(options)], {
          input: manifestNote(batch, ticket, project),
        }),
        `note ${ticket.slug}`,
      );
    // HS2-GT57BQ: a staged ticket's integration is recorded against main after promotion.
    const deferred = Boolean(batch.staging) && batch.state !== 'promoted';
    if (!deferred)
      recordIntegrationFn({
        project: options.project,
        ticket: qualified(project, ticket.ticket),
        operation: ticket.assignment,
        source: [ticket.source_commit],
        shipping: ticket.shipping_commits,
      });
    results.push({
      slug: ticket.slug,
      note: noted ? 'existing' : 'added',
      integration: deferred ? 'after promotion' : 'recorded',
    });
  }
  return { batch: batch.id, main_commit: batch.main_commit, gate_commit: gateCommit(batch), tickets: results };
}

/** The newest CI push run on main for exactly this commit, or null. */
export function batchRun(runs, mainCommit) {
  if (!Array.isArray(runs)) throw new Error('gh returned a non-array CI run list');
  const matching = runs.filter(
    (item) =>
      item &&
      item.headSha === mainCommit &&
      item.workflowName === 'CI' &&
      item.event === 'push' &&
      Number.isInteger(item.databaseId),
  );
  matching.sort((left, right) => Date.parse(right.createdAt) - Date.parse(left.createdAt));
  return matching[0] ?? null;
}

/** The HS2-HAHX20 manifest (version 1) for a red batch run. */
export function attributionManifest(batch, project) {
  return {
    version: 1,
    batch_id: batch.id,
    project_id: project,
    shipping_sha: gateCommit(batch),
    tickets: batch.tickets.map((ticket) => ({
      slug: ticket.slug,
      ticket: { project_id: project, ...ticket.ticket },
      source_commits: [ticket.source_commit],
      shipping_commits: ticket.shipping_commits,
      changed_files: ticket.paths.filter((path) => !path.includes('#')),
    })),
  };
}

/**
 * Read the batch commit's CI run once. Green records the result; red records it, files one
 * follow-up per failure through the attribution tool and records them, so the batch tickets may
 * complete. A missing, running or cancelled run records nothing.
 */
export function ci(options, { run = command, scratch } = {}) {
  const { batch } = batchOf(options, run);
  const staged = Boolean(batch.staging);
  if (!['ci', 'red'].includes(batch.state))
    return {
      batch: batch.id,
      status: batch.state,
      completable: staged ? batch.state === 'promoted' : batch.state === 'green',
      ...(staged && batch.state === 'green' ? { next: 'promote' } : {}),
    };
  const commit = gateCommit(batch);
  const listed = run('gh', [
    'run',
    'list',
    '--branch',
    staged ? batch.staging.branch : 'main',
    '--workflow',
    'CI',
    '--event',
    'push',
    '--commit',
    commit,
    '--limit',
    '10',
    '--json',
    'databaseId,status,conclusion,headSha,event,workflowName,createdAt,url',
  ]);
  // A CI outage is an unmet cadence goal, never a promotion override.
  if (listed.status !== 0)
    return { batch: batch.id, status: 'ci_unavailable', completable: false, reason: 'CI run lookup unavailable; retry without moving main' };
  const found = batchRun(JSON.parse(ok(listed, 'gh run list')), commit);
  if (!found) return { batch: batch.id, status: 'pending', reason: `no CI push run for ${commit} yet` };
  if (found.status !== 'completed') return { batch: batch.id, status: 'pending', run: found.databaseId };
  const runId = String(found.databaseId);
  const resultArgs = [...identity(options), '--batch', batch.id, '--run', runId];
  if (found.conclusion === 'success') {
    const result = coordination(options, ['batch-result', ...resultArgs, '--conclusion', 'success'], run);
    // HS2-GT57BQ: a green staged batch completes only after promotion.
    if (staged)
      return { batch: batch.id, status: 'green', run: found.databaseId, completable: false, next: 'promote', breaker: result.breaker };
    return { batch: batch.id, status: 'green', run: found.databaseId, completable: true, breaker: result.breaker };
  }
  if (!RED.has(found.conclusion))
    return { batch: batch.id, status: 'inconclusive', run: found.databaseId, conclusion: found.conclusion };
  const result = coordination(options, ['batch-result', ...resultArgs, '--conclusion', 'failure'], run);
  // HS2-GT57BQ: a red staged batch never reached main; after its follow-ups it re-stages.
  const after = staged ? { completable: false, next: 'restage' } : { completable: true };
  if (result.batch.attributed)
    return { batch: batch.id, status: 'red', run: found.databaseId, ...after, notify: result.notify };
  const project = projectId(options, run);
  const directory = scratch ?? mkdtempSync(join(tmpdir(), 'hs2-batch-'));
  const manifestPath = join(directory, `${batch.id}-manifest.json`);
  writeFileSync(manifestPath, `${JSON.stringify(attributionManifest(batch, project), null, 2)}\n`);
  const attributed = run(process.execPath, [
    options.attribution,
    '--manifest',
    manifestPath,
    '--store',
    options.store,
    '--run',
    runId,
    '--project',
    options.project,
    '--cli',
    options.cli,
    ...actor(options),
  ]);
  const output = JSON.parse(ok(attributed, 'CI failure attribution (HS2-HAHX20)'));
  const failures = (output.filed ?? []).filter((filed) => filed.kind !== 'flaky');
  if (!failures.length)
    return {
      batch: batch.id,
      status: 'red',
      run: found.databaseId,
      completable: false,
      notify: result.notify,
      reason: 'attribution filed no failure follow-up; file one by hand and record it with coordination batch-follow-ups',
    };
  const outputPath = join(directory, `${batch.id}-attribution.json`);
  writeFileSync(outputPath, `${JSON.stringify(output)}\n`);
  const recorded = coordination(
    options,
    ['batch-follow-ups', ...identity(options), '--batch', batch.id, '--attribution-file', outputPath],
    run,
  );
  return {
    batch: batch.id,
    status: 'red',
    run: found.databaseId,
    ...after,
    notify: result.notify,
    follow_ups: recorded.failures.map((failure) => failure.follow_up),
  };
}

/**
 * HS2-GT57BQ: fast-forward main to a green staged batch's exact SHA, record the promotion and then
 * every promoted ticket's integration against main. Main is never merged or rewritten: when it
 * moved, scripts/push.sh --promote refuses and the batch is re-staged on the new main.
 */
export function promote(options, { run = command, recordIntegrationFn = recordIntegration } = {}) {
  const { batch } = batchOf(options, run);
  if (!batch.staging) throw new Error(`Batch ${batch.id} is not staged; batch mode pushes main directly`);
  if (!['green', 'promoted'].includes(batch.state))
    throw new Error(`Batch ${batch.id} is ${batch.state}; only a green staged batch is promoted`);
  const sha = batch.state === 'promoted' ? batch.main_commit : batch.staging.staged_commit;
  if (batch.state === 'green') {
    ok(
      run(
        'bash',
        [
          join(options.project, 'scripts/push.sh'),
          '--promote',
          sha,
          '--integrator-id',
          options.integratorId,
          '--integrator-session',
          options.integratorSession,
          '--source-store',
          options.store,
        ],
        { cwd: options.project },
      ),
      'scripts/push.sh --promote',
    );
    ok(run('git', ['-C', options.project, 'fetch', '--no-tags', 'origin', 'main']), 'git fetch origin main');
    coordination(options, ['batch-promote', ...identity(options), '--batch', batch.id, '--main-commit', sha], run);
  }
  const project = projectId(options, run);
  const ledger = coordination(options, ['batch-status'], run);
  const promoted = Object.values(ledger.batches ?? {}).filter(
    (item) => item.staging && item.state === 'promoted' && item.main_commit === sha,
  );
  const tickets = recordBatchMappings(options, project, promoted, recordIntegrationFn);
  return { batch: batch.id, status: 'promoted', main_commit: sha, completable: true, tickets };
}

function recordBatchMappings(options, project, batches, recordIntegrationFn, expectedRemoteTip) {
  const tickets = [];
  for (const item of batches)
    for (const ticket of item.tickets) {
      recordIntegrationFn({
        project: options.project,
        ticket: qualified(project, ticket.ticket),
        operation: ticket.assignment,
        source: [ticket.source_commit],
        shipping: ticket.shipping_commits,
        ...(expectedRemoteTip ? { expectedRemoteTip } : {}),
      });
      tickets.push({ batch: item.id, slug: ticket.slug, integration: 'recorded' });
    }
  return tickets;
}

function promotionStack(ledger, tip, sha) {
  const stack = [];
  const seen = new Set();
  let child;
  for (let id = tip.id; id; ) {
    const batch = ledger.batches?.[id];
    if (
      seen.has(id) ||
      batch?.id !== id ||
      batch.staging?.branch !== tip.staging.branch ||
      !['green', 'promoted'].includes(batch.state) ||
      (child && child.staging.base_commit !== batch.staging.staged_commit)
    )
      throw new Error('The saved staged promotion stack is incomplete or inconsistent');
    seen.add(id);
    if (batch.state === 'green' || batch.main_commit === sha) stack.push(batch);
    child = batch;
    id = batch.staging.parent;
  }
  return stack.reverse();
}

function stagedProofIdentity(batch) {
  const { branch, parent, base_commit, staged_commit } = batch.staging ?? {};
  return JSON.stringify([
    branch, parent, base_commit, staged_commit,
    batch.tickets?.map(({ assignment, ticket, source_commit, shipping_commits }) =>
      [assignment, ticket?.connection_id, ticket?.native_id, source_commit, shipping_commits],
    ),
  ]);
}

function checkStagedMembers(git, stack, project, promoted) {
  const requireCommit = (sha) => {
    if (!SHA.test(sha ?? '') || git('cat-file', '-t', sha) !== 'commit')
      throw new Error('The saved staged proof requires exact Git commits');
  };
  const requireAncestor = (older, newer) => git('merge-base', '--is-ancestor', older, newer);
  const operations = new Set();
  const tickets = new Set();
  for (const batch of stack) {
    const { base_commit: base, staged_commit: staged } = batch.staging;
    requireCommit(base);
    requireCommit(staged);
    if (base.toLowerCase() === staged.toLowerCase() || !Array.isArray(batch.tickets) || !batch.tickets.length)
      throw new Error('The saved staged batch must have a nonempty base-to-stage range and members');
    requireAncestor(base, staged);
    requireAncestor(staged, promoted);
    for (const member of batch.tickets) {
      if (
        typeof member.assignment !== 'string' ||
        typeof member.ticket?.connection_id !== 'string' ||
        typeof member.ticket?.native_id !== 'string'
      )
        throw new Error('The saved staged member requires an operation and qualified ticket');
      const ticket = qualified(project, member.ticket);
      const mapping = normalizedMapping({
        ticket,
        operation: member.assignment,
        remote: 'origin',
        branch: 'main',
        source: [member.source_commit],
        shipping: member.shipping_commits,
      });
      if (operations.has(mapping.operation) || tickets.has(ticket))
        throw new Error('The saved staged members require unique operations and qualified tickets');
      operations.add(mapping.operation);
      tickets.add(ticket);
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
}

/** HS2-MYCHV4: recover local projections of an already published exact staged tip. */
export function reconcilePromoted(options, { run = command, recordIntegrationFn = recordIntegration } = {}) {
  const { ledger, batch } = batchOf(options, run);
  const sha = options.mainCommit;
  if (
    !SHA.test(sha ?? '') ||
    batch.id !== options.batch ||
    batch.staging?.staged_commit !== sha ||
    typeof batch.staging.branch !== 'string' ||
    !['green', 'promoted'].includes(batch.state) ||
    (batch.state === 'promoted' && batch.main_commit !== sha)
  )
    throw new Error('Recovery requires the exact staged SHA of the reviewed green or promoted tip batch');
  const runId = Number(batch.run);
  if (batch.staging.implied_by || !/^[1-9][0-9]*$/.test(batch.run ?? '') || !Number.isSafeInteger(runId))
    throw new Error('Recovery requires a directly recorded CI run for the exact staged tip');
  const stack = promotionStack(ledger, batch, sha);
  const project = projectId(options, run);
  const execOptions = { cwd: options.project, timeout: 120_000 };
  const git = (...args) => ok(run('git', args, execOptions), `git ${args[0]}`).trim();
  const github = GITHUB_ORIGIN.exec(git('config', '--get-all', 'remote.origin.url'));
  const fetchUrl = git('remote', 'get-url', '--all', 'origin');
  if (
    !github ||
    !fetchUrl ||
    fetchUrl.includes('\n') ||
    fetchUrl !== git('remote', 'get-url', '--push', '--all', 'origin')
  )
    throw new Error('Recovery requires one GitHub origin with matching fetch and push URLs');
  const requireExactMain = () => {
    if (git('ls-remote', '--exit-code', '--refs', 'origin', 'refs/heads/main') !== `${sha}\trefs/heads/main`)
      throw new Error('Actual origin/main does not equal the reviewed staged SHA');
  };
  requireExactMain();
  const evidence = JSON.parse(ok(run('gh', [
    'run', 'view', String(runId), '--repo', `github.com/${github[1]}/${github[2]}`, '--json',
    'databaseId,status,conclusion,headSha,headBranch,event,workflowName,createdAt',
  ], execOptions), 'read the recorded staging CI run'));
  if (evidence?.databaseId !== runId || evidence.headSha !== sha || !latestGreenRun([evidence], batch.staging.branch))
    throw new Error('The recorded run does not verify a successful exact staging CI push');
  git('fetch', '--no-tags', 'origin', 'refs/heads/main');
  if (git('rev-parse', '--verify', 'refs/remotes/origin/main') !== sha)
    throw new Error('Fetched origin/main differs from the reviewed staged SHA');
  // Review original Git objects and each member's own stage before projecting the ledger.
  const immutableGit = (subcommand, ...args) =>
    ok(run('git', ['--no-replace-objects', subcommand, ...args], execOptions), `git ${subcommand}`).trim();
  const graftPath = immutableGit('rev-parse', '--path-format=absolute', '--git-path', 'info/grafts');
  const requireUngraftedHistory = () => {
    if (lstatSync(graftPath, { throwIfNoEntry: false }))
      throw new Error('A local Git graft file prevents verifying original staged ancestry');
  };
  requireUngraftedHistory();
  checkStagedMembers(immutableGit, stack, project, sha);
  requireUngraftedHistory();
  requireExactMain();
  coordination(options, ['batch-promote', ...identity(options), '--batch', batch.id, '--main-commit', sha], run);
  const projected = coordination(options, ['batch-status'], run);
  const promoted = stack.map((expected) => {
    const current = projected.batches?.[expected.id];
    if (
      current?.id !== expected.id ||
      current.state !== 'promoted' ||
      current.main_commit !== sha ||
      stagedProofIdentity(current) !== stagedProofIdentity(expected)
    )
      throw new Error('The saved promotion operations changed during recovery');
    return current;
  });
  const tickets = recordBatchMappings(options, project, promoted, recordIntegrationFn);
  return { batch: batch.id, status: 'reconciled', main_commit: sha, tickets };
}

/** HS2-FGNNZP: recover a guarded ordinary batch push from the producing clone's journal. */
export function reconcilePublished(options, { run = command, recordIntegrationFn = recordIntegration } = {}) {
  const journal = readBatchJournal(options.project, options.batch);
  if (journal.head !== options.mainCommit)
    throw new Error('Recovery requires the exact main commit named in the batch publication journal');
  const integrator = { id: options.integratorId, session: options.integratorSession };
  const validate = () => {
    const { state } = coordination(options, ['status'], run);
    if (
      state?.integrator?.id !== integrator.id ||
      state.integrator.generation !== integrator.session ||
      state.integrator.strategy !== 'batch' ||
      !(state.integrator.expires_at > Math.floor(Date.now() / 1000))
    )
      throw new Error('Batch publication recovery requires the original live ordinary-batch generation');
    const { batch } = batchOf(options, run);
    verifyJournalMembers(journal, batch, integrator, { project: state.project_id, source: state.source_id });
    return batch;
  };
  validate();
  requireJournalMain(options.project, journal);
  const execOptions = { cwd: options.project, timeout: 120_000 };
  const gate = ['scripts/check.sh', '--smoke', '--base', journal.base];
  const plan = JSON.parse(ok(run('bash', ['scripts/check.sh', '--plan', ...gate.slice(1)], execOptions), 'read batch smoke plan'));
  verifyJournalProof(options.project, journal, plan);
  ok(run('bash', [gate[0], '--verify-receipt', ...gate.slice(1)], execOptions), 'verify exact batch smoke receipt');
  ok(run('git', ['--no-replace-objects', 'fetch', '--no-tags', 'origin', 'refs/heads/main'], execOptions), 'fetch journaled main');
  const current = ok(run('git', ['--no-replace-objects', 'rev-parse', '--verify', 'refs/remotes/origin/main'], execOptions), 'read fetched main').trim();
  if (current !== journal.head) throw new Error('Fetched origin/main differs from the journaled batch commit');
  requireJournalMain(options.project, journal);
  if (['integrating', 'ci'].includes(validate().state)) {
    coordination(options, [
      'batch-pushed', ...identity(options), '--batch', journal.batch, '--main-commit', journal.head,
      ...journal.members.flatMap(({ assignment, shipping }) => shipping.flatMap((commit) => ['--shipping', `${assignment}=${commit}`])),
      ...journal.smoke.checks.flatMap((check) => ['--smoke-check', check]),
    ], run);
  }
  const projected = validate();
  if (projected.state === 'integrating') throw new Error('The ordinary batch push was not projected');
  requireJournalMain(options.project, journal);
  const tickets = recordBatchMappings(options, journal.coordinator.project, [projected], recordIntegrationFn, journal.head);
  return { batch: journal.batch, status: 'reconciled', main_commit: journal.head, tickets };
}

/** Clear a tripped breaker once the newest green main run covers the last red batch push. */
export function recover(options, { run = command } = {}) {
  const listed = run('gh', [
    'run',
    'list',
    '--branch',
    'main',
    '--workflow',
    'CI',
    '--event',
    'push',
    '--status',
    'success',
    '--limit',
    '20',
    '--json',
    'conclusion,status,headBranch,event,workflowName,headSha,databaseId,createdAt,url',
  ]);
  const green = latestGreenRun(JSON.parse(ok(listed, 'gh run list')));
  if (!green) return { status: 'red', reason: 'no successful main push run yet' };
  const breaker = coordination(
    options,
    ['batch-recover', ...identity(options), '--run', String(green.databaseId), '--main-commit', green.headSha],
    run,
  );
  return { status: 'recovered', run: green.databaseId, breaker };
}

export function parseArgs(argv) {
  const [action, ...rest] = argv;
  const options = {
    action,
    cli: process.env.HOTSHEET_CLI ?? 'hotsheet-cli',
    attribution: join(root, 'scripts/ci-failure-attribution.mjs'),
  };
  const names = {
    '--project': 'project',
    '--store': 'store',
    '--batch': 'batch',
    '--integrator-id': 'integratorId',
    '--integrator-session': 'integratorSession',
    '--main-commit': 'mainCommit',
    '--cli': 'cli',
    '--attribution': 'attribution',
  };
  for (let index = 0; index < rest.length; index += 2) {
    const name = names[rest[index]];
    if (!name || !rest[index + 1]) throw new Error(`Unknown or valueless option ${rest[index]}`);
    options[name] = rest[index + 1];
  }
  const replays = ['reconcile-promoted', 'reconcile-published'];
  if (!['record', 'ci', 'recover', 'promote', ...replays].includes(action))
    throw new Error('Expected record, ci, recover, promote, reconcile-promoted or reconcile-published');
  for (const required of ['project', 'store', 'integratorId', 'integratorSession'])
    if (!options[required]) throw new Error(`--${required.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`)} is required`);
  if (action !== 'recover' && !options.batch) throw new Error('--batch is required');
  if (replays.includes(action) ? !SHA.test(options.mainCommit ?? '') : options.mainCommit !== undefined)
    throw new Error('--main-commit <exact SHA> is required only for reconciliation');
  options.project = resolve(options.project);
  options.store = resolve(options.store);
  return options;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const options = parseArgs(process.argv.slice(2));
    const commands = { record, ci, recover, promote, 'reconcile-promoted': reconcilePromoted, 'reconcile-published': reconcilePublished };
    const result = commands[options.action](options);
    console.log(JSON.stringify(result, null, 2));
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
