// Nightly browser coverage threshold (HS2-FPXSD0).
//
//   node scripts/browser-coverage-gate.mjs --summary <coverage-summary.json>
//       [--baseline <baseline.json>] [--propose <out.json>] [--record]
//       [--sha <commit>] [--run <url>] [--step-summary <file>]
//
// Compares the merged browser report's totals (`coverage-summary.json` from
// browser-coverage-report.mjs) with the checked-in baseline and fails when any gated metric falls
// more than the baseline's `slack` points below it (the maintainer's choice: baseline minus 2).
// `--propose` always writes this run's totals as a candidate baseline; `--record` skips the
// comparison, which is how a dispatched refresh run measures a new baseline. docs/12 §12.7.5
// describes the refresh.
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export const BASELINE_VERSION = 1;
export const GATED_METRICS = /** @type {const} */ (['lines', 'branches', 'functions']);
export const DEFAULT_SLACK = 2;
export const DEFAULT_BASELINE = fileURLToPath(new URL('./browser-coverage-baseline.json', import.meta.url));

/** @typedef {{ covered: number, total: number }} Counts */
/** @typedef {{ lines: Counts, branches: Counts, functions: Counts, statements?: Counts }} Totals */
/**
 * @typedef {{
 *   version: number,
 *   slack: number,
 *   metrics: Record<string, { pct: number, covered: number, total: number }>,
 *   source?: { sha?: string, run?: string, measured_at?: string },
 * }} Baseline
 */

/**
 * Percentage with an empty denominator counting as fully covered, as Istanbul reports it.
 *
 * @param {Counts} counts
 */
export function percent({ covered, total }) {
  return total === 0 ? 100 : (100 * covered) / total;
}

/** Round down to two decimals so a freshly recorded baseline never exceeds its own run. */
export function floorPct(/** @type {number} */ value) {
  return Math.floor(value * 100 + 1e-9) / 100;
}

const isCounts = (/** @type {any} */ value) =>
  value !== null &&
  typeof value === 'object' &&
  Number.isInteger(value.covered) &&
  Number.isInteger(value.total) &&
  value.covered >= 0 &&
  value.total >= value.covered;

/**
 * The `total` entry of an Istanbul json-summary, validated.
 *
 * @param {unknown} summary
 * @returns {Totals}
 */
export function summaryTotals(summary) {
  const total = /** @type {any} */ (summary)?.total;
  if (!total || typeof total !== 'object') throw new Error('coverage summary has no `total` entry');
  for (const metric of GATED_METRICS)
    if (!isCounts(total[metric])) throw new Error(`coverage summary total has no valid \`${metric}\` counts`);
  return total;
}

/**
 * Problems with a parsed baseline file; empty when it is usable.
 *
 * @param {unknown} baseline
 */
export function baselineProblems(baseline) {
  const value = /** @type {any} */ (baseline);
  if (!value || typeof value !== 'object') return ['baseline is not a JSON object'];
  /** @type {string[]} */
  const problems = [];
  if (value.version !== BASELINE_VERSION) problems.push(`baseline version must be ${BASELINE_VERSION}`);
  if (typeof value.slack !== 'number' || !Number.isFinite(value.slack) || value.slack < 0)
    problems.push('baseline slack must be a non-negative number');
  for (const metric of GATED_METRICS) {
    const pct = value.metrics?.[metric]?.pct;
    if (typeof pct !== 'number' || !Number.isFinite(pct) || pct < 0 || pct > 100)
      problems.push(`baseline ${metric}.pct must be a number from 0 to 100`);
  }
  return problems;
}

/**
 * Compare a run's totals with the baseline. A metric passes when its percentage is at least the
 * baseline percentage minus `slack`; a rise always passes.
 *
 * @param {Totals} totals
 * @param {Baseline} baseline
 */
export function evaluateCoverageGate(totals, baseline) {
  const problems = baselineProblems(baseline);
  if (problems.length > 0) return { ok: false, problems, rows: [] };
  const rows = GATED_METRICS.map((metric) => {
    const expected = baseline.metrics[metric]?.pct ?? 0;
    const floor = Math.max(0, expected - baseline.slack);
    const actual = percent(totals[metric]);
    // Compare at the report's two-decimal precision so float noise never flips a boundary.
    const ok = Math.round(actual * 100) >= Math.round(floor * 100);
    return { metric, baseline: expected, floor, actual, delta: actual - expected, ok };
  });
  return { ok: rows.every((row) => row.ok), problems: [], rows };
}

/**
 * A baseline recording this run's totals.
 *
 * @param {Totals} totals
 * @param {{ slack?: number, sha?: string, run?: string, measuredAt?: string }} [source]
 * @returns {Baseline}
 */
export function proposeBaseline(totals, { slack = DEFAULT_SLACK, sha, run, measuredAt } = {}) {
  /** @type {Baseline['metrics']} */
  const metrics = {};
  for (const metric of GATED_METRICS) {
    const { covered, total } = totals[metric];
    metrics[metric] = { pct: floorPct(percent({ covered, total })), covered, total };
  }
  /** @type {NonNullable<Baseline['source']>} */
  const recorded = {};
  if (sha) recorded.sha = sha;
  if (run) recorded.run = run;
  if (measuredAt) recorded.measured_at = measuredAt;
  return { version: BASELINE_VERSION, slack, metrics, source: recorded };
}

/**
 * A Markdown table for the job summary.
 *
 * @param {ReturnType<typeof evaluateCoverageGate>} result
 * @param {{ recording?: boolean }} [options]
 */
export function formatGateMarkdown(result, { recording = false } = {}) {
  const lines = ['### Browser coverage threshold (HS2-FPXSD0)', ''];
  if (recording) lines.push('Recording a baseline: the threshold was not enforced for this run.', '');
  if (result.problems.length > 0) {
    lines.push('The baseline is unusable:', '', ...result.problems.map((problem) => `- ${problem}`));
    return `${lines.join('\n')}\n`;
  }
  lines.push('| Metric | Baseline | Floor | This run | Change | Result |', '| --- | --- | --- | --- | --- | --- |');
  for (const row of result.rows) {
    const sign = row.delta >= 0 ? '+' : '';
    lines.push(
      `| ${row.metric} | ${row.baseline.toFixed(2)}% | ${row.floor.toFixed(2)}% | ${row.actual.toFixed(2)}% | ${sign}${row.delta.toFixed(2)} | ${row.ok ? 'pass' : 'FAIL'} |`,
    );
  }
  return `${lines.join('\n')}\n`;
}

/** @param {string[]} argv */
export function parseGateArgs(argv) {
  /** @type {{ summary?: string, baseline: string, propose?: string, record: boolean, sha?: string, run?: string, stepSummary?: string }} */
  const options = { baseline: DEFAULT_BASELINE, record: false };
  const valued = new Map([
    ['--summary', 'summary'],
    ['--baseline', 'baseline'],
    ['--propose', 'propose'],
    ['--sha', 'sha'],
    ['--run', 'run'],
    ['--step-summary', 'stepSummary'],
  ]);
  for (let index = 0; index < argv.length; index += 1) {
    const flag = /** @type {string} */ (argv[index]);
    if (flag === '--record') {
      options.record = true;
      continue;
    }
    const key = valued.get(flag);
    if (!key) throw new Error(`Unknown argument ${flag}`);
    const value = argv[index + 1];
    if (value === undefined || value.startsWith('--')) throw new Error(`${flag} needs a value`);
    /** @type {any} */ (options)[key] = ['summary', 'baseline', 'propose', 'stepSummary'].includes(key)
      ? resolve(value)
      : value;
    index += 1;
  }
  if (!options.summary) throw new Error('--summary is required');
  return options;
}

/**
 * Run the gate; returns the process exit code.
 *
 * @param {ReturnType<typeof parseGateArgs>} options
 * @param {{ log?: (line: string) => void, now?: () => Date }} [io]
 */
export function runCoverageGate(options, { log = console.log, now = () => new Date() } = {}) {
  const totals = summaryTotals(JSON.parse(readFileSync(/** @type {string} */ (options.summary), 'utf8')));
  let baseline;
  if (existsSync(options.baseline)) {
    try {
      baseline = JSON.parse(readFileSync(options.baseline, 'utf8'));
    } catch {
      baseline = undefined;
    }
  }
  if (options.propose) {
    const slack = typeof baseline?.slack === 'number' ? baseline.slack : DEFAULT_SLACK;
    const proposed = proposeBaseline(totals, {
      slack,
      sha: options.sha,
      run: options.run,
      measuredAt: now().toISOString(),
    });
    writeFileSync(options.propose, `${JSON.stringify(proposed, null, 2)}\n`);
    log(`Proposed baseline written to ${options.propose}`);
  }
  const result =
    baseline === undefined
      ? { ok: false, problems: [`no readable baseline at ${options.baseline}`], rows: [] }
      : evaluateCoverageGate(totals, baseline);
  const markdown = formatGateMarkdown(result, { recording: options.record });
  log(markdown);
  if (options.stepSummary) writeFileSync(options.stepSummary, markdown, { flag: 'a' });
  if (options.record) return 0;
  return result.ok ? 0 : 1;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  process.exit(runCoverageGate(parseGateArgs(process.argv.slice(2))));
}
