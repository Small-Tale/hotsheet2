// HS2-TZ98BM: regenerate `.github/playwright-shard-timings.json` from recent green main CI runs in
// one command. The merged-report job's drift step (`playwright-shard-plan.mjs drift`) says when to
// run it. The result is an ordinary reviewed commit; nothing here pushes or commits.
//
// Determinism: the same run ids always produce byte-identical output. The manifest is built by
// `timingManifest` (sorted keys, medians are order-independent) and its source line names the run
// ids in ascending order.
import { execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { GATE_EVENTS } from './ci-gate.mjs';
import { checkManifest, formatManifest, progressFilesUnder, timingManifest } from './playwright-shard-plan.mjs';

export const REPOSITORY = 'Small-Tale/hotsheet2';
export const DEFAULT_RUNS = 5;
export const MINIMUM_RUNS = 3;

/** The newest `count` green full runs of `CI` on main (HS2-WKEN4X), from `gh run list --json` output. */
export function selectRuns(runs, count) {
  const ids = new Set();
  for (const run of runs)
    if (run.conclusion === 'success' && GATE_EVENTS.has(run.event) && run.headBranch === 'main')
      ids.add(Number(run.databaseId));
  return [...ids]
    .filter((id) => Number.isSafeInteger(id) && id > 0)
    .sort((a, b) => b - a)
    .slice(0, count);
}

export const timingSource = (runIds) =>
  `median first-attempt duration from main CI runs ${[...runIds].sort((a, b) => a - b).join(' ')}`;

/** Per-file test counts added, removed and changed by more than `ratio` between two manifests. */
export function manifestChanges(before, after, ratio = 0.25) {
  const flat = (manifest) =>
    new Map(
      Object.entries(manifest?.files ?? {}).flatMap(([file, tests]) =>
        Object.entries(tests).map(([id, ms]) => [`${file}\u0000${id}`, ms]),
      ),
    );
  const old = flat(before);
  const next = flat(after);
  let added = 0;
  let removed = 0;
  let changed = 0;
  for (const [key, ms] of next) {
    if (!old.has(key)) added += 1;
    else if (Math.abs(ms - old.get(key)) > old.get(key) * ratio) changed += 1;
  }
  for (const key of old.keys()) if (!next.has(key)) removed += 1;
  return { added, removed, changed, total: next.size };
}

/**
 * Download `playwright-progress-*` from each candidate run (newest first) until `count` runs have
 * progress files; runs whose artifacts expired (7-day retention) are skipped. Pinned runs must all
 * have progress. `gh(args)` returns stdout and throws on a non-zero exit.
 */
export function refreshTimings({ gh, runIds = [], count = DEFAULT_RUNS, minimum = MINIMUM_RUNS, repo = REPOSITORY }) {
  const pinned = runIds.length > 0;
  const candidates = pinned
    ? [...new Set(runIds.map(Number))]
    : selectRuns(
        JSON.parse(
          gh([
            'run',
            'list',
            '-R',
            repo,
            '--workflow',
            'ci.yml',
            '--branch',
            'main',
            '--status',
            'success',
            '--limit',
            String(Math.max(count * 4, 20)),
            '--json',
            'databaseId,conclusion,event,headBranch',
          ]),
        ),
        Math.max(count * 4, 20),
      );
  const root = mkdtempSync(join(tmpdir(), 'hs2-shard-timings-'));
  try {
    const used = [];
    const skipped = [];
    const progress = [];
    for (const id of candidates) {
      if (!pinned && used.length === count) break;
      const dir = join(root, String(id));
      let files = [];
      try {
        gh(['run', 'download', String(id), '-R', repo, '-p', 'playwright-progress-*', '-D', dir]);
        files = existsSync(dir) ? progressFilesUnder([dir]) : [];
      } catch {
        files = [];
      }
      if (!files.length) {
        if (pinned) throw new Error(`Run ${id} has no playwright-progress artifacts (expired or not a full run).`);
        skipped.push(id);
        continue;
      }
      used.push(id);
      progress.push(...files);
    }
    if (!pinned && used.length < minimum)
      throw new Error(
        `Only ${used.length} green main runs still have shard progress (need ${minimum}); skipped ${skipped.join(' ') || 'none'}.`,
      );
    return { manifest: timingManifest(progress, timingSource(used)), used, skipped };
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

function main(argv) {
  const options = { out: '.github/playwright-shard-timings.json', runs: [], count: DEFAULT_RUNS, repo: REPOSITORY };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === '--out') options.out = argv[++index];
    else if (arg === '--run') options.runs.push(Number(argv[++index]));
    else if (arg === '--runs') options.count = Number(argv[++index]);
    else if (arg === '--repo') options.repo = argv[++index];
    else
      throw new Error(
        'Usage: playwright-shard-timings-refresh.mjs [--runs N] [--run <id>]... [--out <path>] (docs/29-affected-local-verification.md).',
      );
  }
  if (!Number.isSafeInteger(options.count) || options.count < 1) throw new Error('--runs needs a positive count.');
  const gh = (args) => execFileSync('gh', args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
  const out = resolve(options.out);
  const before = existsSync(out) ? checkManifest(readFileSync(out, 'utf8')) : undefined;
  const { manifest, used, skipped } = refreshTimings({
    gh,
    runIds: options.runs,
    count: options.count,
    repo: options.repo,
  });
  writeFileSync(out, formatManifest(manifest));
  const changes = manifestChanges(before, manifest);
  console.log(
    `Wrote ${changes.total} browser test durations from runs ${used.join(' ')} to ${options.out}` +
      `${skipped.length ? ` (skipped runs without progress: ${skipped.join(' ')})` : ''}.`,
  );
  console.log(`${changes.added} added, ${changes.removed} removed, ${changes.changed} changed by over 25%.`);
}

if (process.argv[1] && fileURLToPath(import.meta.url) === resolve(process.argv[1])) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
