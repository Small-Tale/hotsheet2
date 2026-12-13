import { readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { parseJUnit } from './ci-failure-parse.mjs';
import {
  platformFailureKey,
  platformTestIdentity,
  publishPlatformTickets,
  requirePlatformTicketKey,
} from './platform-failure-tickets.mjs';
import { browserShards, selectTargets } from './platform-matrix.mjs';

const failed = new Set(['failure', 'timed_out', 'startup_failure']);
const maxTestNames = 30;

function platformJobs(selection) {
  const { core, tauri, intelGpu } = selectTargets(selection);
  return [
    ...core.map(({ target }) => ({ name: target, target, kind: 'core' })),
    ...browserShards(core).map(({ target, shard, total }) => ({
      name: `${target} browsers (shard ${shard}/${total})`,
      target,
      kind: 'browser',
    })),
    ...core.map(({ target }) => ({ name: `${target} browsers (merged report)`, target, kind: 'browser-report' })),
    ...tauri.map(({ target }) => ({ name: target, target, kind: 'desktop' })),
    ...intelGpu.map(({ target }) => ({ name: target, target, kind: 'intel-gpu' })),
  ];
}

function failedSteps(job, kind) {
  const steps = (job.steps ?? [])
    .filter(({ status, conclusion }) => status === 'completed' && failed.has(conclusion))
    .map(({ name }) => {
      if (kind === 'browser' && /^Run shard \d+ of the full suite$/u.test(name)) return 'Browser tests';
      return platformTestIdentity(name) ? name : 'Job failed';
    });
  return steps.length ? steps : ['Job failed'];
}

/** Only rows for the selected, exact tested revision may produce ticket updates. */
export function summarizePlatformRun({ runId, createdAt, headSha, selection, jobs, testNames = () => [] }) {
  const runAt = typeof createdAt === 'string' ? Date.parse(createdAt) : Number.NaN;
  if (
    !/^[1-9]\d{0,19}$/u.test(runId) ||
    !Number.isSafeInteger(runAt) ||
    runAt <= 0 ||
    !/^[0-9a-f]{40}$/u.test(headSha) ||
    !Array.isArray(jobs)
  )
    throw new Error('Expected the Platforms run id, creation time, full commit, and job list');
  const expected = platformJobs(selection);
  const known = new Set(expected.map(({ name }) => name));
  const observed = new Map();
  for (const job of jobs) {
    if (job.head_sha !== headSha || typeof job.name !== 'string') continue;
    // Reusable workflows prefix their job names with the names of the calling jobs.
    const name = job.name.split(' / ').at(-1);
    if (!known.has(name)) continue;
    if (observed.has(name)) throw new Error('The Platforms attempt contains a duplicate matrix job');
    observed.set(name, job);
  }

  const passing = new Set(expected.map(({ target }) => target));
  const failures = new Map();
  for (const { name, target, kind } of expected) {
    const job = observed.get(name);
    if (job?.status !== 'completed' || job.conclusion !== 'success') passing.delete(target);
    if (job?.status !== 'completed' || !failed.has(job.conclusion)) continue;
    for (const step of failedSteps(job, kind)) {
      const key = platformFailureKey(target, kind, step);
      if (failures.has(key)) continue;
      const tests = [...new Set(testNames(target, kind, step))].filter(platformTestIdentity).slice(0, maxTestNames);
      failures.set(key, { key, target, kind, step, tests });
    }
  }
  return { runId: String(runId), runAt, headSha, failures: [...failures.values()], passing: [...passing] };
}

function junitReport(directory, filename, depth = 0) {
  if (depth > 5) return;
  let entries;
  try {
    entries = readdirSync(directory, { withFileTypes: true });
  } catch (error) {
    if (error.code === 'ENOENT') return;
    throw error;
  }
  for (const entry of entries) {
    const path = join(directory, entry.name);
    if (entry.isFile() && entry.name === filename && statSync(path).size <= 32 * 1024 * 1024)
      return readFileSync(path, 'utf8');
    if (!entry.isDirectory()) continue;
    const report = junitReport(path, filename, depth + 1);
    if (report !== undefined) return report;
  }
}

function junitTestNames(directory, target, kind, step) {
  const browser = kind === 'browser' && step === 'Browser tests';
  const rust = (kind === 'core' || kind === 'desktop') && /^(Desktop shell )?Rust tests$/iu.test(step);
  if (!browser && !rust) return [];
  const artifact = browser ? `platform-browser-report-${target}` : `platform-reports-${target}`;
  const filename = browser ? 'playwright-junit.xml' : 'junit.xml';
  const report = junitReport(join(directory, artifact), filename);
  return report ? parseJUnit(report).failures.map(({ test }) => test) : [];
}

function main([mode, ...args]) {
  if (mode === 'check' && args.length === 0) {
    requirePlatformTicketKey(process.env);
    console.log('Platforms ticket-store credential is configured.');
    return;
  }
  if (mode === 'prepare' && args.length === 7) {
    const [runId, createdAt, headSha, selection, jobsFile, reports, output] = args;
    const pages = JSON.parse(readFileSync(jobsFile, 'utf8'));
    if (!Array.isArray(pages) || pages.some((page) => !Array.isArray(page.jobs)))
      throw new Error('Expected paginated Actions job results');
    const jobs = pages.flatMap(({ jobs }) => jobs);
    const testNames = (target, kind, step) => junitTestNames(reports, target, kind, step);
    const report = summarizePlatformRun({ runId, createdAt, headSha, selection, jobs, testNames });
    writeFileSync(output, `${JSON.stringify(report, null, 2)}\n`);
    return;
  }
  if (mode === 'publish' && args.length === 3) {
    const [reportFile, checkout, cli] = args;
    const report = JSON.parse(readFileSync(reportFile, 'utf8'));
    const { created, updated, recovered } = publishPlatformTickets({ report, checkout, cli });
    console.log(
      `Platforms ticket reporting created ${created}, updated ${updated}, and recorded ${recovered} recoveries.`,
    );
    return;
  }
  throw new Error('Use check, prepare RUN CREATED_AT SHA TARGETS JOBS REPORTS OUTPUT, or publish REPORT CHECKOUT CLI.');
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
