// HS2-ZZ17V8: duration-balanced browser shards. Playwright's `--shard` cuts the suite into
// contiguous runs of equal test COUNT in file order, so a shard that draws the slow orchestration
// and project specs ran 30-40% longer than one that drew the quick ux-demo cases. This planner
// assigns every currently listed test to a shard by its measured duration instead.
//
// Completeness is structural. Shards 1..N-1 each run an explicit `--test-list`; shard N runs
// `--test-list-invert` of all of those entries, so a test the plan cannot describe (a title that
// contains Playwright's `›` delimiter) or never listed still runs exactly once, in shard N.
// `plan` re-checks that with Playwright's own matching rule before it writes a list, and the
// merged-report job's `verify` requires every listed test exactly once.
import { appendFileSync, readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const DELIMITER = '›';

/** Flatten a Playwright JSON report (or `--list --reporter=json` output) into test records. */
export function listedTests(report) {
  const tests = [];
  const walk = (suite, titles) => {
    for (const spec of suite.specs ?? [])
      for (const test of spec.tests ?? [])
        tests.push({
          id: spec.id,
          file: spec.file,
          titlePath: [...titles, spec.title],
          project: test.projectName ?? '',
          results: test.results ?? [],
        });
    for (const child of suite.suites ?? []) walk(child, [...titles, child.title]);
  };
  // Top-level suites are files; their titles are the file path, not part of the test title path.
  for (const file of report.suites ?? []) {
    for (const spec of file.specs ?? []) walk({ specs: [spec] }, []);
    for (const child of file.suites ?? []) walk(child, [child.title]);
  }
  return tests;
}

/** Whether Playwright's test-list parser reads this title path back unchanged. */
export function describable(file, titlePath) {
  if (!file || file.includes(DELIMITER) || /[\r\n]/.test(file) || file !== file.trim()) return false;
  if (file.startsWith('#') || file.startsWith('[') || /:\d+$/.test(file)) return false;
  return titlePath.every(
    (title) => title && !title.includes(DELIMITER) && !/[\r\n]/.test(title) && title === title.trim(),
  );
}

export const describe = (test) => [test.file, ...test.titlePath].join(` ${DELIMITER} `);
const testKey = (test) => `${test.project}\u0000${describe(test)}`;

/** Playwright's own test-list rule (runner `loadTestList`): same file and a title-path prefix. */
export function parseDescription(line) {
  const tokens = line.split(line.includes(DELIMITER) ? DELIMITER : '>').map((token) => token.trim());
  return { file: tokens[0], titlePath: tokens.slice(1) };
}
export function matches(description, test) {
  return (
    description.file === test.file &&
    description.titlePath.length <= test.titlePath.length &&
    description.titlePath.every((title, index) => test.titlePath[index] === title)
  );
}

const isPrefix = (a, b) => a.length <= b.length && a.every((title, index) => b[index] === title);

/**
 * Group tests that must share a shard: a description of one is a title-path prefix of the other,
 * so Playwright would select both from either entry. Projects share one description line.
 */
export function planUnits(tests, timings) {
  const byFile = new Map();
  for (const test of tests) {
    if (!byFile.has(test.file)) byFile.set(test.file, []);
    byFile.get(test.file).push(test);
  }
  const units = [];
  for (const [file, members] of [...byFile].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))) {
    const parent = members.map((_, index) => index);
    const root = (index) => (parent[index] === index ? index : (parent[index] = root(parent[index])));
    for (let a = 0; a < members.length; a += 1)
      for (let b = a + 1; b < members.length; b += 1)
        if (
          isPrefix(members[a].titlePath, members[b].titlePath) ||
          isPrefix(members[b].titlePath, members[a].titlePath)
        )
          parent[root(a)] = root(b);
    const groups = new Map();
    members.forEach((test, index) => {
      const key = root(index);
      if (!groups.has(key)) groups.set(key, []);
      groups.get(key).push(test);
    });
    for (const group of groups.values()) {
      const lines = [...new Set(group.map(describe))].sort();
      units.push({
        file,
        key: lines[0],
        lines,
        tests: group,
        describable: group.every((test) => describable(test.file, test.titlePath)),
        weightMs: group.reduce((sum, test) => sum + timings.weightMs(test), 0),
      });
    }
  }
  return units;
}

const median = (values) => {
  if (!values.length) return undefined;
  const sorted = [...values].sort((a, b) => a - b);
  const middle = Math.floor(sorted.length / 2);
  return sorted.length % 2 ? sorted[middle] : (sorted[middle - 1] + sorted[middle]) / 2;
};

/** Look up measured durations: a test's own, else its file's median, else the suite median. */
export function timingModel(manifest) {
  const files = manifest?.files ?? {};
  const all = [];
  const fileMedians = new Map();
  for (const [file, tests] of Object.entries(files)) {
    const values = Object.values(tests);
    all.push(...values);
    fileMedians.set(file, median(values));
  }
  const suiteMedian = median(all) ?? 10_000;
  let measured = 0;
  let estimated = 0;
  return {
    weightMs(test) {
      const own = files[test.file]?.[test.id];
      if (own !== undefined) {
        measured += 1;
        return own;
      }
      estimated += 1;
      return fileMedians.get(test.file) ?? suiteMedian;
    },
    coverage: () => ({ measured, estimated }),
  };
}

/**
 * Longest-processing-time-first assignment of units to `total` shards. Undescribable units are
 * pinned to the last shard, which runs by inverting every other shard's list. Ties break on the
 * unit key and the lowest shard index, so every runner computes the same plan from the same list.
 */
export function assignShards(units, total) {
  if (!Number.isSafeInteger(total) || total < 2) throw new Error('A duration plan needs at least two shards.');
  const shards = Array.from({ length: total }, (_, index) => ({ index: index + 1, weightMs: 0, units: [] }));
  const place = (shard, unit) => {
    shard.units.push(unit);
    shard.weightMs += unit.weightMs;
  };
  for (const unit of units.filter((candidate) => !candidate.describable)) place(shards[total - 1], unit);
  const ordered = units
    .filter((candidate) => candidate.describable)
    .sort((a, b) => b.weightMs - a.weightMs || (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
  for (const unit of ordered) {
    let lightest = shards[0];
    for (const shard of shards) if (shard.weightMs < lightest.weightMs) lightest = shard;
    place(lightest, unit);
  }
  return shards;
}

/** The lines and Playwright option that select exactly one shard's tests. */
export function shardSelection(shards, current) {
  const total = shards.length;
  if (!Number.isSafeInteger(current) || current < 1 || current > total)
    throw new Error(`Shard ${current} is outside 1..${total}.`);
  const linesOf = (shard) => shard.units.flatMap((unit) => unit.lines);
  if (current < total) return { option: '--test-list', lines: linesOf(shards[current - 1]).sort() };
  return { option: '--test-list-invert', lines: shards.slice(0, -1).flatMap(linesOf).sort() };
}

/**
 * Prove, with Playwright's matching rule, that the selections run every listed test exactly once.
 * Returns the shard each test runs in; throws naming the first test that would run 0 or 2+ times.
 */
export function proveSelections(tests, shards) {
  const total = shards.length;
  const selections = shards.map((_, index) => shardSelection(shards, index + 1));
  const runsIn = new Map();
  for (const [index, selection] of selections.entries()) {
    const descriptions = new Map();
    for (const description of selection.lines.map(parseDescription)) {
      if (!descriptions.has(description.file)) descriptions.set(description.file, []);
      descriptions.get(description.file).push(description);
    }
    for (const test of tests) {
      const selected = (descriptions.get(test.file) ?? []).some((description) => matches(description, test));
      const runs = selection.option === '--test-list' ? selected : !selected;
      if (!runs) continue;
      const key = testKey(test);
      if (runsIn.has(key))
        throw new Error(`Browser shard plan runs "${describe(test)}" in shards ${runsIn.get(key)} and ${index + 1}.`);
      runsIn.set(key, index + 1);
    }
  }
  for (const test of tests)
    if (!runsIn.has(testKey(test))) throw new Error(`Browser shard plan never runs "${describe(test)}" (of ${total}).`);
  return runsIn;
}

/** Plan every shard of a listed suite. */
export function planShards(listReport, manifest, total) {
  const tests = listedTests(listReport);
  if (!tests.length) throw new Error('The Playwright list has no tests to shard.');
  const timings = timingModel(manifest);
  const units = planUnits(tests, timings);
  const shards = assignShards(units, total);
  proveSelections(tests, shards);
  return { tests, shards, coverage: timings.coverage() };
}

/**
 * Build the checked-in timing manifest from `playwright-progress-*.jsonl` records: per test ID,
 * the median first-attempt duration that passed (or, failing that, of every first attempt).
 * The manual CLI supplies a handler for a final, undelimited fragment from an interrupted write.
 */
export function timingManifest(progressFiles, source, { onIncompleteTail } = {}) {
  const samples = new Map();
  for (const content of progressFiles) {
    const lines = content.split('\n');
    for (const [index, line] of lines.entries()) {
      if (!line.trim()) continue;
      let record;
      try {
        record = JSON.parse(line);
      } catch (error) {
        if (!onIncompleteTail || index !== lines.length - 1) throw error;
        onIncompleteTail();
        break;
      }
      if (record.event !== 'attempt-end' || record.retry !== 0 || !Number.isFinite(record.durationMs)) continue;
      const key = `${record.file}\u0000${record.id}`;
      if (!samples.has(key)) samples.set(key, { passed: [], other: [] });
      samples.get(key)[record.status === 'passed' ? 'passed' : 'other'].push(record.durationMs);
    }
  }
  const files = {};
  for (const key of [...samples.keys()].sort()) {
    const [file, id] = key.split('\u0000');
    const { passed, other } = samples.get(key);
    files[file] ??= {};
    files[file][id] = Math.max(100, Math.round(median(passed.length ? passed : other) / 100) * 100);
  }
  return { version: 1, source, files };
}

export const formatManifest = (manifest) => `${JSON.stringify(manifest, null, 2)}\n`;

/** Reject a manifest that is not in canonical generated form or has an unusable duration. */
export function checkManifest(text) {
  const manifest = JSON.parse(text);
  if (manifest.version !== 1) throw new Error('Browser shard timings must be version 1.');
  for (const [file, tests] of Object.entries(manifest.files ?? {}))
    for (const [id, value] of Object.entries(tests))
      if (!Number.isSafeInteger(value) || value <= 0) throw new Error(`Invalid duration for ${file} ${id}: ${value}`);
  const canonical = {
    version: 1,
    source: manifest.source,
    files: Object.fromEntries(
      Object.keys(manifest.files)
        .sort()
        .map((file) => [
          file,
          Object.fromEntries(
            Object.keys(manifest.files[file])
              .sort()
              .map((id) => [id, manifest.files[file][id]]),
          ),
        ]),
    ),
  };
  if (formatManifest(canonical) !== text)
    throw new Error('Browser shard timings are not in generated form; rerun `playwright-shard-plan.mjs timings`.');
  return manifest;
}

/** Require every listed test exactly once in the merged shard report. */
export function verifyMergedReport(listReport, mergedReport) {
  const counts = new Map();
  for (const test of listedTests(mergedReport)) counts.set(testKey(test), (counts.get(testKey(test)) ?? 0) + 1);
  const listed = listedTests(listReport);
  const missing = listed.filter((test) => !counts.has(testKey(test)));
  const repeated = listed.filter((test) => (counts.get(testKey(test)) ?? 0) > 1);
  const known = new Set(listed.map(testKey));
  const extra = [...counts.keys()].filter((key) => !known.has(key));
  const sample = (items) => items.slice(0, 5).map(describe).join('; ');
  if (missing.length)
    throw new Error(`${missing.length} listed browser tests are missing from the merged report: ${sample(missing)}`);
  if (repeated.length)
    throw new Error(`${repeated.length} browser tests ran in more than one shard: ${sample(repeated)}`);
  if (extra.length) throw new Error(`${extra.length} merged-report tests were not in the list.`);
  return listed.length;
}

// HS2-TZ98BM: when stale timings start to unbalance the shards. Coverage never depends on them.
// Each shard runs on its own runner, and runner speed alone varies about 20% (HS2-ZZ17V8), so a
// single warning can be noise; a warning repeated across green runs means drift.
export const DRIFT_SPREAD_LIMIT = 0.2;
export const UNMEASURED_LIMIT = 0.1;

/**
 * Replan this run's listed tests from the checked-in timings and compare each planned shard with
 * the first-attempt durations the merged report measured. `spread` is (heaviest - lightest) /
 * heaviest of the measured shard totals; `refresh` lists why the timings should be regenerated.
 */
export function shardDrift(listReport, mergedReport, manifest, total) {
  const { tests, shards, coverage } = planShards(listReport, manifest, total);
  const measured = new Map();
  for (const test of listedTests(mergedReport)) {
    const first = test.results.find((result) => (result.retry ?? 0) === 0);
    if (first && Number.isFinite(first.duration)) measured.set(testKey(test), first.duration);
  }
  const rows = shards.map((shard) => {
    const members = shard.units.flatMap((unit) => unit.tests);
    const durations = members.map((test) => measured.get(testKey(test))).filter((ms) => ms !== undefined);
    return {
      index: shard.index,
      tests: members.length,
      plannedMs: shard.weightMs,
      actualMs: durations.reduce((sum, ms) => sum + ms, 0),
      unreported: members.length - durations.length,
    };
  });
  const actual = rows.map((row) => row.actualMs);
  const heaviest = Math.max(...actual);
  const spread = heaviest > 0 ? (heaviest - Math.min(...actual)) / heaviest : 0;
  const unmeasured = coverage.estimated / tests.length;
  const refresh = [];
  if (spread > DRIFT_SPREAD_LIMIT)
    refresh.push(`measured shard totals differ by ${(spread * 100).toFixed(0)}% (limit ${DRIFT_SPREAD_LIMIT * 100}%)`);
  if (unmeasured > UNMEASURED_LIMIT)
    refresh.push(`${(unmeasured * 100).toFixed(0)}% of listed tests lack timings (limit ${UNMEASURED_LIMIT * 100}%)`);
  return { rows, coverage, spread, unmeasured, refresh };
}

const minutes = (ms, workers) => (ms / workers / 60_000).toFixed(1);

/** Read every `.jsonl` progress file under the given paths, in sorted path order. */
export function progressFilesUnder(paths) {
  const files = [];
  const visit = (path) => {
    if (statSync(path).isDirectory()) for (const entry of readdirSync(path).sort()) visit(join(path, entry));
    else if (path.endsWith('.jsonl')) files.push(readFileSync(path, 'utf8'));
  };
  for (const path of paths) visit(resolve(path));
  return files;
}

function options(argv) {
  const parsed = { _: [] };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (!arg.startsWith('--')) parsed._.push(arg);
    else if (arg === '--check') parsed.check = true;
    else (parsed[arg.slice(2)] ??= []).push(argv[++index]);
  }
  const one = (name) => parsed[name]?.at(-1);
  return { parsed, one };
}

function main(argv) {
  const [command, ...rest] = argv;
  const { parsed, one } = options(rest);
  const readJson = (path) => JSON.parse(readFileSync(resolve(path), 'utf8'));
  if (command === 'plan') {
    const total = Number(one('total'));
    const current = Number(one('shard'));
    const workers = Number(one('workers') ?? 2);
    const manifest = checkManifest(readFileSync(resolve(one('timings')), 'utf8'));
    const { tests, shards, coverage } = planShards(readJson(one('list')), manifest, total);
    const selection = shardSelection(shards, current);
    writeFileSync(resolve(one('out')), `${selection.lines.join('\n')}\n`);
    const shard = shards[current - 1];
    const summary = [
      `### Browser shard ${current}/${total} (HS2-ZZ17V8)`,
      '',
      `${tests.length} listed tests; ${coverage.measured} measured, ${coverage.estimated} estimated from medians.`,
      '',
      '| Shard | Tests | Planned minutes |',
      '| ---: | ---: | ---: |',
      ...shards.map(
        (candidate) =>
          `| ${candidate.index} | ${candidate.units.reduce((sum, unit) => sum + unit.tests.length, 0)} | ${minutes(candidate.weightMs, workers)} |`,
      ),
      '',
    ].join('\n');
    console.log(summary);
    if (one('summary')) appendFileSync(resolve(one('summary')), `${summary}\n`);
    if (coverage.estimated > tests.length * UNMEASURED_LIMIT)
      console.log('::warning::Over 10% of browser tests lack measured durations; refresh the shard timings (docs/29).');
    if (one('github-output'))
      appendFileSync(resolve(one('github-output')), `selection=${selection.option}=${resolve(one('out'))}\n`);
    console.log(
      `Shard ${current} runs ${shard.units.reduce((sum, unit) => sum + unit.tests.length, 0)} tests via ${selection.option}.`,
    );
    return;
  }
  if (command === 'timings') {
    const out = resolve(one('out'));
    if (parsed.check) {
      checkManifest(readFileSync(out, 'utf8'));
      console.log('Browser shard timings are in generated form.');
      return;
    }
    let incomplete = 0;
    const manifest = timingManifest(progressFilesUnder(parsed._), one('source') ?? 'unspecified', {
      onIncompleteTail: () => {
        incomplete++;
      },
    });
    writeFileSync(out, formatManifest(manifest));
    if (incomplete)
      console.warn(`Skipped ${incomplete} incomplete final progress ${incomplete === 1 ? 'record' : 'records'}.`);
    const count = Object.values(manifest.files).reduce((sum, tests) => sum + Object.keys(tests).length, 0);
    console.log(`Wrote ${count} browser test durations to ${one('out')}.`);
    return;
  }
  if (command === 'drift') {
    const total = Number(one('total'));
    const workers = Number(one('workers') ?? 2);
    const manifest = checkManifest(readFileSync(resolve(one('timings')), 'utf8'));
    const drift = shardDrift(readJson(one('list')), readJson(one('report')), manifest, total);
    const summary = [
      '### Browser shard timing drift (HS2-TZ98BM)',
      '',
      `${drift.coverage.measured} listed tests measured, ${drift.coverage.estimated} estimated; measured shard spread ${(drift.spread * 100).toFixed(0)}%.`,
      '',
      '| Shard | Tests | Planned minutes | First-attempt minutes |',
      '| ---: | ---: | ---: | ---: |',
      ...drift.rows.map(
        (row) =>
          `| ${row.index} | ${row.tests} | ${minutes(row.plannedMs, workers)} | ${minutes(row.actualMs, workers)}${row.unreported ? ` (${row.unreported} unreported)` : ''} |`,
      ),
      '',
    ].join('\n');
    console.log(summary);
    if (one('summary')) appendFileSync(resolve(one('summary')), `${summary}\n`);
    // A warning, never a failure: stale timings only unbalance the shards.
    if (drift.refresh.length)
      console.log(
        `::warning::Refresh the browser shard timings with scripts/playwright-shard-timings-refresh.mjs (docs/29): ${drift.refresh.join('; ')}.`,
      );
    return;
  }
  if (command === 'verify') {
    const count = verifyMergedReport(readJson(one('list')), readJson(one('report')));
    console.log(`Every one of ${count} listed browser tests ran in exactly one shard.`);
    return;
  }
  throw new Error(
    'Usage: playwright-shard-plan.mjs plan|timings|drift|verify (see docs/29-affected-local-verification.md).',
  );
}

if (process.argv[1] && fileURLToPath(import.meta.url) === resolve(process.argv[1])) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    console.error(`::error::${error.message}`);
    process.exitCode = 1;
  }
}
