#!/usr/bin/env node

import { spawn, spawnSync } from 'node:child_process';
import { lstatSync, statSync } from 'node:fs';
import { isAbsolute, join, resolve } from 'node:path';
import { StringDecoder } from 'node:string_decoder';
import { fileURLToPath } from 'node:url';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';

const SHA = /^[0-9a-f]{40}$/i;
const TICKET_ROW = /^\s*[*●]*\s*(HS2-[A-Z0-9]+)\s/;
const COMMIT_MARKER = /^CI gate commit:[ \t]*([0-9a-f]{40})[ \t]*$/i;
const MAX_SCAN_LINE = 256;
const COVERAGE_RUN_FIELDS = 'conclusion,status,headBranch,event,workflowName,headSha,databaseId,createdAt,url';

// HS2-GT57BQ: a ci-staged project's integration branch runs the same CI workflow.
const BRANCH = /^[A-Za-z0-9][A-Za-z0-9._/-]*$/;

export function latestGreenRun(value, branch = 'main') {
  if (!Array.isArray(value)) throw new Error('gh returned a non-array CI run list');
  const runs = value.filter(
    (run) =>
      run &&
      run.conclusion === 'success' &&
      run.status === 'completed' &&
      run.headBranch === branch &&
      run.event === 'push' &&
      run.workflowName === 'CI' &&
      typeof run.headSha === 'string' &&
      SHA.test(run.headSha) &&
      Number.isInteger(run.databaseId) &&
      typeof run.createdAt === 'string' &&
      Number.isFinite(Date.parse(run.createdAt)),
  );
  runs.sort((left, right) => Date.parse(right.createdAt) - Date.parse(left.createdAt));
  return runs[0] ?? null;
}

export function startedSlugs(listOutput) {
  return [
    ...new Set(
      listOutput
        .split('\n')
        .map((line) => line.match(TICKET_ROW)?.[1])
        .filter(Boolean),
    ),
  ];
}

function ticketScanner() {
  let line = '';
  let discardLine = false;
  let inHeader = true;
  let inNotes = false;
  let frontmatterDelimiters = 0;
  let started = false;
  let finalTesting = false;
  let commit = null;

  function readLine() {
    if (discardLine) return;
    const value = line.endsWith('\r') ? line.slice(0, -1) : line;
    if (inHeader && value === '---' && ++frontmatterDelimiters === 2) inHeader = false;
    if (value === '<!-- hotsheet:body:begin -->') inHeader = false;
    if (value === '<!-- hotsheet:notes:begin -->') inNotes = true;
    if (value === '<!-- hotsheet:notes:end -->') inNotes = false;
    if (inHeader) {
      if (value === 'status: started') started = true;
      if (value === 'started_phase: final_testing') finalTesting = true;
    }
    if (inNotes) {
      const marker = value.match(COMMIT_MARKER);
      if (marker) commit = marker[1].toLowerCase();
    }
  }

  function append(part) {
    if (discardLine) return;
    if (line.length + part.length > MAX_SCAN_LINE) {
      line = '';
      discardLine = true;
    } else {
      line += part;
    }
  }

  return {
    push(chunk) {
      let start = 0;
      let end = chunk.indexOf('\n', start);
      while (end !== -1) {
        append(chunk.slice(start, end));
        readLine();
        line = '';
        discardLine = false;
        start = end + 1;
        end = chunk.indexOf('\n', start);
      }
      append(chunk.slice(start));
    },
    finish() {
      if (line || discardLine) readLine();
      return started && finalTesting ? commit : null;
    },
  };
}

export function waitingCommit(ticketOutput) {
  const scanner = ticketScanner();
  scanner.push(ticketOutput);
  return scanner.finish();
}

// `show` can contain years of notes. Scan its stdout instead of retaining it in
// spawnSync's fixed buffer; only short metadata/marker lines matter (HS2-HBGGRQ).
export function streamWaitingCommit(binary, args) {
  return new Promise((resolve, reject) => {
    const child = spawn(binary, args, { env: withoutGitRepositoryEnv(process.env), stdio: ['ignore', 'pipe', 'pipe'] });
    const scanner = ticketScanner();
    const decoder = new StringDecoder('utf8');
    let stderr = '';
    child.stdout.on('data', (chunk) => scanner.push(decoder.write(chunk)));
    child.stderr.on('data', (chunk) => {
      stderr += chunk.toString('utf8').slice(0, Math.max(0, 4096 - stderr.length));
    });
    child.on('error', reject);
    child.on('close', (status, signal) => {
      scanner.push(decoder.end());
      if (status !== 0) {
        reject(new Error(stderr.trim() || `${binary} exited with ${signal ?? status}`));
      } else {
        resolve(scanner.finish());
      }
    });
  });
}

export function command(binary, args, options = {}) {
  const result = spawnSync(binary, args, { encoding: 'utf8', env: withoutGitRepositoryEnv(process.env), ...options });
  if (result.error) throw result.error;
  return result;
}

const historyRefusal = 'Managed Git authority requires accessible history without local grafts or shallow boundaries';

function checkHistoryDirectory(directory) {
  try {
    if (
      statSync(directory, { throwIfNoEntry: false })?.isDirectory() &&
      ['info/grafts', 'shallow'].every((entry) => !lstatSync(join(directory, entry), { throwIfNoEntry: false }))
    )
      return;
  } catch {
    // Unknown graph metadata cannot prove authority.
  }
  throw new Error(historyRefusal);
}

/** HS2-556ABR: Git shares the graph overrides across linked worktrees. */
export function requireCompleteManagedHistory(repository) {
  const result = command('git', ['rev-parse', '--path-format=absolute', '--git-common-dir'], {
    cwd: repository,
    timeout: 10_000,
  });
  const directory = result.stdout?.replace(process.platform === 'win32' ? /\r?\n$/u : /\n$/u, '');
  if (result.status !== 0 || !result.stdout?.endsWith('\n') || !isAbsolute(directory)) throw new Error(historyRefusal);
  checkHistoryDirectory(directory);
  return directory;
}

export function readCompleteManagedHistory(repository, read) {
  const directory = requireCompleteManagedHistory(repository);
  const result = read();
  checkHistoryDirectory(directory);
  return result;
}

export function isCovered(commit, greenSha, run = command) {
  if (!SHA.test(commit) || !SHA.test(greenSha)) throw new Error('coverage requires full commit SHAs');
  for (const sha of [commit, greenSha]) {
    const known = run('git', ['cat-file', '-e', `${sha}^{commit}`]);
    if (known.status !== 0) return 'unknown';
  }
  const ancestry = run('git', ['merge-base', '--is-ancestor', commit, greenSha]);
  if (ancestry.status === 0) return 'covered';
  if (ancestry.status === 1) return 'uncovered';
  throw new Error(ancestry.stderr?.trim() || 'git ancestry check failed');
}

function reviewedGitHubRun(runId, branch, repository, run, env) {
  const identity = typeof repository?.identity === 'string'
    ? /^([a-z0-9][a-z0-9.-]{0,62}):([1-9][0-9]{0,19})$/.exec(repository.identity)
    : null;
  if (
    !identity ||
    typeof repository.slug !== 'string' ||
    !/^[A-Za-z0-9][A-Za-z0-9-]*\/[A-Za-z0-9_.-]+$/.test(repository.slug) ||
    typeof repository.checkout !== 'string' ||
    !isAbsolute(repository.checkout) ||
    branch !== 'main'
  )
    throw new Error('Use a reviewed GitHub host, numeric repository identity, owner/repository route, and main checkout');
  const [, hostname, repositoryId] = identity;
  const result = run('gh', ['api', '--method', 'GET', '--hostname', hostname, `repos/${repository.slug}/actions/runs/${runId}`], {
    cwd: repository.checkout,
    env,
  });
  if (result.status !== 0) throw new Error('Could not read the designated run from the reviewed GitHub repository');
  const candidate = JSON.parse(result.stdout);
  const ownerId = candidate?.repository?.id;
  if (!Number.isSafeInteger(ownerId) || String(ownerId) !== repositoryId)
    throw new Error('The designated GitHub run has a different owning repository identity');
  const workflow = '.github/workflows/ci.yml';
  if (![workflow, `${workflow}@refs/heads/${branch}`].includes(candidate.path) ||
      !Number.isSafeInteger(candidate.run_attempt) || candidate.run_attempt <= 0)
    return null;
  return {
    databaseId: candidate.id,
    workflowName: candidate.name,
    event: candidate.event,
    status: candidate.status,
    conclusion: candidate.conclusion,
    headBranch: candidate.head_branch,
    headSha: candidate.head_sha,
    createdAt: candidate.created_at,
    url: candidate.html_url,
    attempt: candidate.run_attempt,
    repositoryIdentity: repository.identity,
  };
}

function exactGreenRun(runId, branch, run, repository) {
  const env = withoutGitRepositoryEnv(process.env);
  Reflect.deleteProperty(env, 'GH_REPO');
  let candidate;
  if (repository === undefined) {
    const result = run('gh', ['run', 'view', String(runId), '--json', COVERAGE_RUN_FIELDS], { env });
    if (result.status !== 0) throw new Error(result.stderr?.trim() || 'gh run view failed');
    candidate = JSON.parse(result.stdout);
  } else {
    candidate = reviewedGitHubRun(runId, branch, repository, run, env);
  }
  return candidate?.databaseId === runId ? latestGreenRun([candidate], branch) : null;
}

/** Read the designated run and exact ancestry without opening the ticket store. */
export function exactCoveringRun({ covers, branch = 'main', runId, repository, run = command }) {
  if (!BRANCH.test(branch) || branch.includes('..')) throw new Error('Use a plain branch name');
  if (!Number.isSafeInteger(runId) || runId <= 0 || typeof covers !== 'string' || !SHA.test(covers))
    throw new Error('An exact CI run requires a positive run id and a full commit SHA');
  const green = exactGreenRun(runId, branch, run, repository);
  const ancestry =
    repository === undefined
      ? run
      : (binary, args) => run(binary, ['--no-replace-objects', ...args], { cwd: repository.checkout });
  if (!green) return { green, covers: null };
  const check = () => isCovered(covers, green.headSha, ancestry);
  return { green, covers: repository === undefined ? check() : readCompleteManagedHistory(repository.checkout, check) };
}

export async function gateStatus({
  covers,
  branch = 'main',
  runId,
  run = command,
  readTicket = (slug) => streamWaitingCommit('hotsheet-cli', ['show', slug]),
} = {}) {
  if (!BRANCH.test(branch) || branch.includes('..')) throw new Error('Use a plain branch name');
  const listGreenRun = (selection = []) => {
    const list = run('gh', [
      'run',
      'list',
      '--branch',
      branch,
      '--workflow',
      'CI',
      '--event',
      'push',
      ...selection,
      '--limit',
      '20',
      '--json',
      COVERAGE_RUN_FIELDS,
    ]);
    if (list.status !== 0) throw new Error(list.stderr?.trim() || 'gh run list failed');
    return latestGreenRun(JSON.parse(list.stdout), branch);
  };
  // The success-filtered listing can omit runs already completed in the recent page (HS2-C7WNH7).
  const exact = runId === undefined ? null : exactCoveringRun({ covers, branch, runId, run });
  const green =
    exact === null ? (listGreenRun() ?? listGreenRun(['--status', 'success'])) : exact.green;
  if (!green) return { green: null, covers: null, waiting: [] };

  const coverage = exact?.covers ?? (covers ? isCovered(covers, green.headSha, run) : null);
  const tickets = run('hotsheet-cli', ['ls', '--status', 'started']);
  if (tickets.status !== 0) throw new Error(tickets.stderr?.trim() || 'hotsheet-cli ls failed');
  const waiting = [];
  for (const slug of startedSlugs(tickets.stdout)) {
    const commit = await readTicket(slug);
    if (commit) waiting.push({ slug, commit, coverage: isCovered(commit, green.headSha, run) });
  }
  return { green, covers: coverage, waiting };
}

/** GitHub conclusions that mean the run failed; anything else completed is `cancelled` or `success`. */
const FAILED_CONCLUSIONS = new Set(['failure', 'timed_out', 'startup_failure', 'action_required']);

/**
 * The `hotsheet-cli ci report` arguments for one `gh run list` entry (HS2-W4BC5Q), or `null` when
 * the entry is not a usable run. The server keeps the newest run per checkout and refuses stale
 * reports itself, so this only translates fields.
 *
 * @param {Record<string, unknown> | null | undefined} entry
 * @returns {string[] | null}
 */
export function ciReportArgs(entry) {
  if (!entry || typeof entry !== 'object') return null;
  const started = Date.parse(String(entry.createdAt ?? ''));
  if (!Number.isFinite(started) || !SHA.test(String(entry.headSha ?? ''))) return null;
  let status;
  if (
    entry.status === 'queued' ||
    entry.status === 'waiting' ||
    entry.status === 'pending' ||
    entry.status === 'requested'
  )
    status = 'queued';
  else if (entry.status === 'in_progress') status = 'in_progress';
  else if (entry.status === 'completed') {
    if (entry.conclusion === 'success') status = 'success';
    else if (FAILED_CONCLUSIONS.has(String(entry.conclusion))) status = 'failure';
    else if (
      entry.conclusion === 'cancelled' ||
      entry.conclusion === 'skipped' ||
      entry.conclusion === 'neutral' ||
      entry.conclusion === 'stale'
    )
      status = 'cancelled';
    else return null;
  } else return null;
  const args = ['ci', 'report', '--status', status, '--sha', String(entry.headSha), '--started-at-ms', String(started)];
  if (typeof entry.headBranch === 'string' && BRANCH.test(entry.headBranch)) args.push('--branch', entry.headBranch);
  if (typeof entry.workflowName === 'string' && entry.workflowName) args.push('--workflow', entry.workflowName);
  if (typeof entry.url === 'string' && /^https?:\/\//.test(entry.url)) args.push('--run-url', entry.url);
  if (status !== 'queued' && status !== 'in_progress') {
    const finished = Date.parse(String(entry.updatedAt ?? ''));
    if (Number.isFinite(finished) && finished >= started) args.push('--finished-at-ms', String(finished));
  }
  return args;
}

/**
 * Report the branch's newest CI push run to the local Hot Sheet server (HS2-W4BC5Q), so the Stats
 * tile and the project sidebar show it. Best effort: no server, no `hotsheet-cli`, or a `gh` error
 * only returns `false`; it never fails the gate and never polls.
 *
 * @param {{ branch?: string; run?: typeof command }} [options]
 * @returns {boolean} whether a report was accepted by the CLI
 */
export function reportLatestRun({ branch = 'main', run = command } = {}) {
  try {
    const list = run('gh', [
      'run',
      'list',
      '--branch',
      branch,
      '--workflow',
      'CI',
      '--event',
      'push',
      '--limit',
      '1',
      '--json',
      'status,conclusion,headBranch,workflowName,headSha,createdAt,updatedAt,url',
    ]);
    if (list.status !== 0) return false;
    const [latest] = JSON.parse(list.stdout);
    const args = ciReportArgs(latest);
    if (!args) return false;
    return run('hotsheet-cli', args).status === 0;
  } catch {
    return false;
  }
}

export function parseStatusArgs(args) {
  const usage = 'usage: node scripts/ci-gate.mjs status [--branch <name>] [--covers <full-sha> [--run <id>]]';
  if (args[0] !== 'status') throw new Error(usage);
  const options = { branch: 'main', covers: undefined };
  const seen = new Set();
  for (let index = 1; index < args.length; index += 2) {
    const [flag, value] = [args[index], args[index + 1]];
    if (seen.has(flag) || !value) throw new Error(usage);
    seen.add(flag);
    if (flag === '--covers' && SHA.test(value)) options.covers = value;
    else if (flag === '--branch' && BRANCH.test(value) && !value.includes('..')) options.branch = value;
    else if (flag === '--run') {
      const runId = Number(value);
      if (!Number.isSafeInteger(runId) || runId <= 0 || String(runId) !== value) throw new Error(usage);
      options.runId = runId;
    } else throw new Error(usage);
  }
  if (options.runId !== undefined && !options.covers) throw new Error(usage);
  return options;
}

async function main(args) {
  const options = parseStatusArgs(args);
  // HS2-W4BC5Q: tell a running local Hot Sheet server about the branch's newest CI run, whatever its
  // outcome, before anything below can return early. Best effort; it never changes this command's result.
  if (options.runId === undefined && reportLatestRun({ branch: options.branch }))
    console.log(`Reported the latest ${options.branch} CI run to Hot Sheet.`);
  const result = await gateStatus(options);
  if (!result.green) {
    if (options.runId !== undefined) {
      console.error(`CI run ${options.runId} is ineligible as a successful ${options.branch} push gate.`);
      process.exitCode = 1;
      return;
    }
    console.log(`No completed successful ${options.branch} push CI run found in the recent or success-filtered list.`);
    return;
  }
  const label = options.runId === undefined ? 'Last green' : 'Verified';
  console.log(`${label} ${options.branch} CI: ${result.green.headSha} (run ${result.green.databaseId})`);
  console.log(result.green.url);
  if (options.covers) console.log(`Covers ${options.covers}: ${result.covers}`);
  console.log('Waiting final_testing tickets with an explicit CI gate commit:');
  for (const ticket of result.waiting) console.log(`  ${ticket.slug} ${ticket.commit} ${ticket.coverage}`);
  if (result.waiting.length === 0) console.log('  none');
}

if (process.argv[1] && fileURLToPath(import.meta.url) === resolve(process.argv[1])) {
  main(process.argv.slice(2)).catch((error) => {
    console.error(error.message);
    process.exitCode = 1;
  });
}
