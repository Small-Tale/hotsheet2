import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { selectTargets } from './platform-matrix.mjs';

const ticketStore = 'Small-Tale/hotsheet2.hs2';
const sourceRepo = 'Small-Tale/hotsheet2';
const main = 'refs/heads/main';
const remoteMain = 'refs/remotes/origin/main';
const actor = ['--actor-role', 'system', '--actor-id', 'platform-ci'];
const historyLimit = 200;
const maxPublishAttempts = 3;
const { core, tauri } = selectTargets();
const knownTargets = new Set([
  ...core.map(({ target }) => target),
  ...tauri.map(({ target }) => target),
  ...selectTargets('macos-intel-gpu').intelGpu.map(({ target }) => target),
]);
const allowedRemotes = new Set([`git@github.com:${ticketStore}`, `https://github.com/${ticketStore}`]);

export function platformFailureKey(target, kind, step) {
  const stepKey = step
    .toLowerCase()
    .replaceAll(/[^a-z0-9]+/g, '-')
    .replace(/^-|-$/g, '');
  return `platform-failure:${target}:${kind}:${stepKey}`;
}

export function platformTestIdentity(value) {
  return (
    typeof value === 'string' &&
    /^[A-Za-z0-9_][A-Za-z0-9 ._:/()#,\[\]+-]{0,179}$/u.test(value) &&
    !/(^| )\//u.test(value)
  );
}

export function requirePlatformTicketKey(env) {
  if (!env.HOTSHEET_PLATFORM_TICKET_STORE_SSH_KEY?.trim())
    throw new Error(
      'Set the HOTSHEET_PLATFORM_TICKET_STORE_SSH_KEY Actions secret in Small-Tale/hotsheet2. Use a write deploy key scoped to Small-Tale/hotsheet2.hs2 (docs/29-affected-local-verification.md).',
    );
}

function validateReport({ runId, runAt, headSha, failures, passing }) {
  if (
    typeof runId !== 'string' ||
    !/^[1-9]\d{0,19}$/u.test(runId) ||
    !Number.isSafeInteger(runAt) ||
    runAt <= 0 ||
    !/^[0-9a-f]{40}$/u.test(headSha) ||
    !Array.isArray(failures) ||
    !Array.isArray(passing) ||
    passing.some((target) => !knownTargets.has(target)) ||
    failures.some(
      ({ key, target, kind, step, tests }) =>
        !knownTargets.has(target) ||
        passing.includes(target) ||
        !/^(core|browser|browser-report|desktop|intel-gpu)$/u.test(kind) ||
        !platformTestIdentity(step) ||
        key !== platformFailureKey(target, kind, step) ||
        !Array.isArray(tests) ||
        tests.length > 30 ||
        tests.some((test) => !platformTestIdentity(test)),
    )
  )
    throw new Error('Invalid Platforms ticket report');
}

function run(file, args, options = {}) {
  const { operation, allowFailure, env = withoutGitRepositoryEnv(process.env), ...commandOptions } = options;
  const output = spawnSync(file, args, {
    encoding: 'utf8',
    timeout: 60_000,
    ...commandOptions,
    env,
  });
  if (output.error || output.status !== 0) {
    if (allowFailure && output.status !== null) return null;
    throw new Error(`Platforms reporter could not execute ${operation} (status ${output.status ?? 'unavailable'})`);
  }
  return output.stdout.trimEnd();
}

function git(directory, args, options = {}) {
  return run('git', ['-C', directory, ...args], {
    operation: `git ${args[0]}`,
    ...options,
  });
}

function storeCli(cli, directory, home) {
  const env = withoutGitRepositoryEnv(
    Object.fromEntries(
      Object.entries(process.env).filter(
        ([name]) =>
          !name.startsWith('HOTSHEET_') &&
          !['GH_TOKEN', 'GITHUB_TOKEN', 'GIT_SSH_COMMAND', 'SSH_AUTH_SOCK'].includes(name),
      ),
    ),
  );
  env.HOTSHEET_HOME = home;
  env.HOTSHEET_NATIVE_SECRETS = 'deny';
  return (operation, args, input) =>
    run(cli, ['-C', directory, operation, ...args], {
      cwd: directory,
      env,
      input,
      operation: `hotsheet-cli ${operation}`,
    });
}

function listTickets(cli, tags, { open = false } = {}) {
  const args = tags.flatMap((tag) => ['--tag', tag]);
  if (open) args.push('--open');
  const result = cli('ls', [...args, '--limit', String(historyLimit)]);
  if (result === '(no tickets)') return [];
  const tickets = result.split('\n').map((line) => line.slice(2).trimStart().split(/\s/u)[0]);
  if (tickets.length >= historyLimit || tickets.some((slug) => !/^[A-Z0-9]+-[A-Z0-9]+$/u.test(slug)))
    throw new Error('Could not read the Platforms ticket history safely');
  return tickets;
}

const marker = ({ runId, runAt }, state) => `<!-- platform-ci-event:${runId}:${state}:${runAt} -->`;
const runLink = (runId) => `[run #${runId}](https://github.com/${sourceRepo}/actions/runs/${runId})`;

function laterRun(left, right) {
  return left.runAt > right.runAt || (left.runAt === right.runAt && BigInt(left.runId) > BigInt(right.runId));
}

function newestEvent(ticket) {
  let newest;
  for (const [, runId, state, at] of ticket.matchAll(
    /^<!-- platform-ci-event:([1-9]\d{0,19}):(failure|recovery):([1-9]\d{0,15}) -->$/gmu,
  )) {
    const event = { runId, runAt: Number(at), state };
    if (!newest || laterRun(event, newest)) newest = event;
  }
  return newest;
}

function failureDetails(report, { target, kind, step, tests }) {
  return [
    `Platforms ${runLink(report.runId)} failed on ${target} at commit \`${report.headSha}\`.`,
    '',
    `- Job \`${kind}\``,
    `- Step ${step}`,
    ...tests.map((test) => `- Failing test \`${test}\``),
    '',
    marker(report, 'failure'),
  ].join('\n');
}

function applyReport(cli, report) {
  const outcomes = { created: 0, updated: 0, recovered: 0 };
  for (const failure of report.failures) {
    const tags = ['platform-ci', failure.target, failure.key];
    const existing = listTickets(cli, [failure.key]);
    if (existing.some((slug) => cli('show', [slug]).includes(marker(report, 'failure')))) continue;
    const open = listTickets(cli, [failure.key], { open: true });
    const details = failureDetails(report, failure);
    if (open.length > 1) throw new Error('More than one open ticket already has the same Platforms failure key');
    if (open.length) {
      cli('edit', [open[0], '--note-kind', 'regular', '--note-file', '-', ...actor], details);
      outcomes.updated++;
    } else {
      cli('new', [
        `Platforms on ${failure.target} failed during ${failure.step}`,
        '--category',
        'bug',
        '--priority',
        'high',
        '--details',
        details,
        ...tags.flatMap((tag) => ['--tag', tag]),
        ...actor,
      ]);
      outcomes.created++;
    }
  }

  for (const target of report.passing) {
    for (const slug of listTickets(cli, ['platform-ci', target], { open: true })) {
      const ticket = cli('show', [slug]);
      const newest = newestEvent(ticket);
      if (!newest || newest.state !== 'failure' || !laterRun(report, newest)) continue;
      const frontmatter = ticket.split(/^---$/mu)[1] ?? '';
      if (!frontmatter.split('\n').some((line) => line.startsWith(`- platform-failure:${target}:`))) continue;
      cli(
        'edit',
        [slug, '--note-kind', 'regular', '--note-file', '-', ...actor],
        `Passing again in Platforms ${runLink(report.runId)} at commit \`${report.headSha}\`.\n\n${marker(report, 'recovery')}`,
      );
      outcomes.recovered++;
    }
  }
  return outcomes;
}

/** The transport checkout keeps the repository credential. Each writable copy has no remote. */
export function publishPlatformTickets({ report, checkout, cli, acceptFixtureRemote = false }) {
  validateReport(report);
  const transport = resolve(checkout);
  const binary = resolve(cli);
  if (!acceptFixtureRemote) {
    const urls = [
      git(transport, ['remote', 'get-url', 'origin']),
      git(transport, ['remote', 'get-url', '--push', 'origin']),
    ];
    if (urls.some((url) => !allowedRemotes.has(url.replace(/\.git$/u, ''))))
      throw new Error('The Platforms publisher must use the authorized Small-Tale/hotsheet2.hs2 checkout');
  }

  for (let attempt = 1; attempt <= maxPublishAttempts; attempt++) {
    git(transport, ['fetch', '--no-tags', 'origin', `${main}:${remoteMain}`]);
    const start = git(transport, ['rev-parse', remoteMain]);
    const scratch = mkdtempSync(join(tmpdir(), 'hs2-platform-tickets-'));
    try {
      git(scratch, ['init', '-q', '-b', 'main']);
      git(scratch, ['fetch', '--no-tags', transport, remoteMain]);
      git(scratch, ['checkout', '-q', '-B', 'main', start]);
      git(scratch, ['config', 'user.name', 'Hot Sheet CI']);
      git(scratch, ['config', 'user.email', 'ci@smalltale.invalid']);
      git(scratch, ['config', 'commit.gpgsign', 'false']);
      const outcomes = applyReport(storeCli(binary, scratch, join(scratch, '.git', 'hotsheet-home')), report);
      const end = git(scratch, ['rev-parse', 'HEAD']);
      if (git(scratch, ['status', '--porcelain']))
        throw new Error('The Platforms ticket snapshot has uncommitted changes');
      if (end === start) {
        if (Object.values(outcomes).some(Boolean)) throw new Error('The Platforms ticket changes did not commit');
        return outcomes;
      }
      git(transport, ['fetch', '--no-tags', scratch, end]);
      const pushed = git(transport, ['push', 'origin', `${end}:${main}`], { allowFailure: true });
      if (pushed !== null) return outcomes;
    } finally {
      rmSync(scratch, { recursive: true, force: true });
    }
  }
  throw new Error('Could not fast-forward the Platforms ticket store after three fresh attempts');
}
