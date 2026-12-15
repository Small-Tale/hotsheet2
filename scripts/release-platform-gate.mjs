#!/usr/bin/env node
// HS2-5PEWKJ: release admission is exact-SHA, all-target proof, never ordinary main CI.
import { execFileSync } from 'node:child_process';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { CORE_TARGETS, TAURI_TARGETS, BROWSER_SHARDS } from './platform-matrix.mjs';

export const RELEASE_REPOSITORY = 'Small-Tale/hotsheet2';
export const RELEASE_PLATFORM_JOBS = Object.freeze([
  'plan targets',
  ...CORE_TARGETS.map(({ target }) => target),
  ...TAURI_TARGETS.map(({ target }) => target),
  ...CORE_TARGETS.flatMap(({ target }) => [
    ...Array.from({ length: BROWSER_SHARDS }, (_, index) => `${target} browsers (shard ${index + 1}/${BROWSER_SHARDS})`),
    `${target} browsers (merged report)`,
  ]),
]);

/** Validate the latest attempt, including jobs omitted by a subset dispatch. */
export function platformAdmission(run, jobs, sha) {
  const reasons = [];
  if (!/^[a-f0-9]{40}$/.test(sha ?? '')) reasons.push('candidate must be a full commit SHA');
  if (run?.repository?.full_name !== RELEASE_REPOSITORY) reasons.push('wrong repository');
  if (run?.path !== '.github/workflows/platforms.yml' || run?.name !== 'Platforms') reasons.push('wrong workflow');
  if (!['workflow_dispatch', 'schedule'].includes(run?.event)) reasons.push('unsupported platform run event');
  if (run?.head_sha !== sha) reasons.push('platform run does not test the exact candidate SHA');
  if (run?.status !== 'completed' || run?.conclusion !== 'success') reasons.push('platform run is not completed successfully');
  if (!Number.isSafeInteger(run?.id) || run.id < 1 || !Number.isSafeInteger(run?.run_attempt) || run.run_attempt < 1) reasons.push('missing run or attempt identity');
  if (!Array.isArray(jobs)) reasons.push('missing platform job evidence');
  for (const name of RELEASE_PLATFORM_JOBS) {
    const matches = Array.isArray(jobs) ? jobs.filter((job) => job.name === name) : [];
    if (matches.length !== 1) {
      reasons.push(`${name}: expected one job, found ${matches.length}`);
      continue;
    }
    const [job] = matches;
    if (job.run_id !== run?.id || job.run_attempt !== run?.run_attempt || job.head_sha !== sha) reasons.push(`${name}: wrong run, attempt or SHA`);
    if (job.status !== 'completed' || job.conclusion !== 'success') reasons.push(`${name}: not successful`);
  }
  return { allowed: reasons.length === 0, sha, run_id: run?.id ?? null, run_attempt: run?.run_attempt ?? null, reasons };
}

function ghJson(args, command) {
  return JSON.parse(command('gh', ['api', ...args], { encoding: 'utf8', maxBuffer: 16 * 1024 * 1024 }));
}

/** Read-only GitHub API evidence. Re-read the run after jobs to reject a racing rerun. */
export function checkReleasePlatforms(sha, { runId, command = execFileSync } = {}) {
  if (!/^[a-f0-9]{40}$/.test(sha ?? '')) throw new Error('Pass --sha with the full 40-character candidate commit.');
  const base = `repos/${RELEASE_REPOSITORY}/actions`;
  if (runId !== undefined && !/^[1-9][0-9]*$/.test(String(runId))) throw new Error('Pass --run with a positive workflow run id.');
  if (runId === undefined) {
    const pages = ghJson([`${base}/workflows/platforms.yml/runs?head_sha=${sha}&per_page=100`, '--paginate', '--slurp'], command);
    if (!Array.isArray(pages)) throw new Error('Invalid paginated platform run response.');
    const runs = pages.flatMap((page) => {
      if (!Array.isArray(page.workflow_runs)) throw new Error('Invalid platform run page.');
      return page.workflow_runs;
    }).filter((run) => run.head_sha === sha).sort((a, b) => b.run_number - a.run_number || b.id - a.id);
    runId = runs[0]?.id;
    if (!runId) return { allowed: false, sha, run_id: null, run_attempt: null, reasons: ['no platform run exists for the exact candidate SHA'] };
  }
  const run = ghJson([`${base}/runs/${runId}`], command);
  if (!Number.isSafeInteger(run.run_attempt) || run.run_attempt < 1) return platformAdmission(run, [], sha);
  const pages = ghJson([`${base}/runs/${runId}/attempts/${run.run_attempt}/jobs?per_page=100`, '--paginate', '--slurp'], command);
  if (!Array.isArray(pages)) throw new Error('Invalid paginated platform jobs response.');
  const jobs = pages.flatMap((page) => {
    if (!Array.isArray(page.jobs)) throw new Error('Invalid platform jobs page.');
    return page.jobs;
  });
  const after = ghJson([`${base}/runs/${runId}`], command);
  const result = platformAdmission(after, jobs, sha);
  if (after.run_attempt !== run.run_attempt || after.id !== run.id || String(run.id) !== String(runId)) {
    result.allowed = false;
    result.reasons.push('platform run changed while evidence was read; retry after it finishes');
  }
  return result;
}

export function releasePlatformMain(argv, { command = execFileSync, log = console.log } = {}) {
  const options = {};
  for (let index = 0; index < argv.length; index += 1) {
    const key = argv[index];
    if (!['--sha', '--run'].includes(key) || !argv[index + 1] || options[key] !== undefined) throw new Error('Usage: node scripts/release-platform-gate.mjs --sha <full-sha> [--run <id>]');
    options[key] = argv[++index];
  }
  const result = checkReleasePlatforms(options['--sha'], { runId: options['--run'], command });
  log(JSON.stringify(result, null, 2));
  if (!result.allowed) {
    log(`Release refused. Run gh workflow run platforms.yml --ref main -f targets=all, then verify that its head SHA is ${result.sha}. Resume with --run <id> only after every target passes.`);
    return 1;
  }
  return 0;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try { process.exitCode = releasePlatformMain(process.argv.slice(2)); }
  catch (error) { console.error(error.message); process.exitCode = 1; }
}
