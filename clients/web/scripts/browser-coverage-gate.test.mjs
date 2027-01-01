import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { afterEach, describe, expect, it } from 'vitest';
import { parse } from 'yaml';

import {
  baselineProblems,
  DEFAULT_BASELINE,
  DEFAULT_SLACK,
  evaluateCoverageGate,
  floorPct,
  formatGateMarkdown,
  GATED_METRICS,
  parseGateArgs,
  percent,
  proposeBaseline,
  runCoverageGate,
  summaryTotals,
} from './browser-coverage-gate.mjs';

const repoRoot = fileURLToPath(new URL('../../../', import.meta.url));
const workflow = (name) => readFileSync(join(repoRoot, '.github', 'workflows', name), 'utf8');

const temporary = [];
afterEach(() => {
  for (const directory of temporary.splice(0)) rmSync(directory, { recursive: true, force: true });
});
const tempDirectory = () => {
  const directory = mkdtempSync(join(tmpdir(), 'hotsheet-browser-coverage-gate-test-'));
  temporary.push(directory);
  return directory;
};

const counts = (covered, total = 10_000) => ({ covered, total });
const totals = (lines, branches = lines, functions = lines) => ({
  lines: counts(lines),
  branches: counts(branches),
  functions: counts(functions),
  statements: counts(lines),
});
const baseline = (pct = 50, slack = DEFAULT_SLACK) => ({
  version: 1,
  slack,
  metrics: Object.fromEntries(GATED_METRICS.map((metric) => [metric, { pct, covered: 0, total: 0 }])),
});

describe('browser coverage threshold (HS2-FPXSD0)', () => {
  it('gates lines, branches and functions with the maintainer-chosen two-point slack', () => {
    expect(GATED_METRICS).toEqual(['lines', 'branches', 'functions']);
    expect(DEFAULT_SLACK).toBe(2);
  });

  it('computes percentages with an empty denominator as fully covered', () => {
    expect(percent(counts(1, 4))).toBe(25);
    expect(percent(counts(0, 0))).toBe(100);
  });

  it('rounds a recorded percentage down so it never exceeds its own run', () => {
    expect(floorPct(35.4567)).toBe(35.45);
    expect(floorPct(35.45)).toBe(35.45);
    expect(floorPct(100)).toBe(100);
    expect(floorPct((100 * 1) / 3)).toBe(33.33);
  });

  it('passes at, above and within two points of the baseline and fails just past it', () => {
    // 10,000 units, so 1 unit is 0.01 points.
    expect(evaluateCoverageGate(totals(5000), baseline(50)).ok).toBe(true);
    expect(evaluateCoverageGate(totals(6000), baseline(50)).ok).toBe(true);
    expect(evaluateCoverageGate(totals(4850), baseline(50)).ok).toBe(true);
    expect(evaluateCoverageGate(totals(4800), baseline(50)).ok).toBe(true);
    const failing = evaluateCoverageGate(totals(4799), baseline(50));
    expect(failing.ok).toBe(false);
    expect(failing.rows.map((row) => row.ok)).toEqual([false, false, false]);
    expect(failing.rows[0]).toMatchObject({ metric: 'lines', baseline: 50, floor: 48 });
    expect(failing.rows[0].delta).toBeCloseTo(-2.01, 10);
  });

  it('fails when any single metric drops past its floor', () => {
    const result = evaluateCoverageGate(totals(5000, 5000, 4700), baseline(50));
    expect(result.ok).toBe(false);
    expect(result.rows.map((row) => [row.metric, row.ok])).toEqual([
      ['lines', true],
      ['branches', true],
      ['functions', false],
    ]);
  });

  it('is not fooled by float noise at the exact floor', () => {
    const recorded = baseline(35.47);
    // 35.45 - 2 = 33.449999... in binary; 3345/10000 must still pass.
    recorded.metrics.lines.pct = 35.45;
    expect(evaluateCoverageGate(totals(3345, 3547, 3547), recorded).rows[0].ok).toBe(true);
    expect(evaluateCoverageGate(totals(3344, 3547, 3547), recorded).rows[0].ok).toBe(false);
  });

  it('honours a baseline slack other than two and floors a small baseline at zero', () => {
    expect(evaluateCoverageGate(totals(4950), baseline(50, 0.5)).ok).toBe(true);
    expect(evaluateCoverageGate(totals(4949), baseline(50, 0.5)).ok).toBe(false);
    expect(evaluateCoverageGate(totals(4999), baseline(50, 0)).ok).toBe(false);
    const tiny = evaluateCoverageGate(totals(0), baseline(1));
    expect(tiny.ok).toBe(true);
    expect(tiny.rows[0].floor).toBe(0);
  });

  it('fails closed on a missing or malformed baseline', () => {
    expect(baselineProblems(undefined)).toEqual(['baseline is not a JSON object']);
    expect(baselineProblems({ ...baseline(), version: 2 })).toEqual(['baseline version must be 1']);
    expect(baselineProblems({ ...baseline(), slack: -1 })).toEqual(['baseline slack must be a non-negative number']);
    expect(baselineProblems({ ...baseline(), slack: '2' })).toEqual(['baseline slack must be a non-negative number']);
    const missing = baseline();
    delete missing.metrics.branches;
    missing.metrics.functions.pct = 101;
    expect(baselineProblems(missing)).toEqual([
      'baseline branches.pct must be a number from 0 to 100',
      'baseline functions.pct must be a number from 0 to 100',
    ]);
    const result = evaluateCoverageGate(totals(10_000), missing);
    expect(result).toMatchObject({ ok: false, rows: [] });
    expect(formatGateMarkdown(result)).toContain('The baseline is unusable');
  });

  it('reads validated totals from an Istanbul json-summary', () => {
    const summary = { total: totals(10), 'src/a.ts': totals(1) };
    expect(summaryTotals(summary).lines).toEqual(counts(10));
    expect(() => summaryTotals({})).toThrow(/no `total`/);
    expect(() => summaryTotals({ total: { ...totals(1), branches: { covered: 5, total: 2 } } })).toThrow(/branches/);
    expect(() => summaryTotals({ total: { lines: counts(1), branches: counts(1) } })).toThrow(/functions/);
  });

  it('proposes a baseline that its own run passes, with provenance', () => {
    const run = { lines: counts(3547, 10_001), branches: counts(2401, 9_999), functions: counts(3001, 10_000) };
    const proposed = proposeBaseline(run, { sha: 'abc', run: 'https://example.invalid/run/1', measuredAt: 'when' });
    expect(proposed).toEqual({
      version: 1,
      slack: 2,
      metrics: {
        lines: { pct: 35.46, covered: 3547, total: 10_001 },
        branches: { pct: 24.01, covered: 2401, total: 9_999 },
        functions: { pct: 30.01, covered: 3001, total: 10_000 },
      },
      source: { sha: 'abc', run: 'https://example.invalid/run/1', measured_at: 'when' },
    });
    expect(baselineProblems(proposed)).toEqual([]);
    expect(evaluateCoverageGate(run, proposed).ok).toBe(true);
    expect(proposeBaseline(run, { slack: 1 }).source).toEqual({});
  });

  it('renders a job summary row per metric', () => {
    const markdown = formatGateMarkdown(evaluateCoverageGate(totals(5100, 5000, 4700), baseline(50)), {
      recording: true,
    });
    expect(markdown).toContain('Recording a baseline');
    expect(markdown).toContain('| lines | 50.00% | 48.00% | 51.00% | +1.00 | pass |');
    expect(markdown).toContain('| functions | 50.00% | 48.00% | 47.00% | -3.00 | FAIL |');
  });

  it('parses its arguments', () => {
    const options = parseGateArgs(['--summary', 's.json', '--propose', 'p.json', '--record', '--sha', 'abc']);
    expect(options.summary.endsWith('s.json')).toBe(true);
    expect(options.propose.endsWith('p.json')).toBe(true);
    expect(options).toMatchObject({ record: true, sha: 'abc', baseline: DEFAULT_BASELINE });
    expect(() => parseGateArgs([])).toThrow(/--summary is required/);
    expect(() => parseGateArgs(['--summary'])).toThrow(/needs a value/);
    expect(() => parseGateArgs(['--summary', '--record'])).toThrow(/needs a value/);
    expect(() => parseGateArgs(['--threshold', '50'])).toThrow(/Unknown argument/);
  });

  it('runs end to end: pass, fail, missing baseline, and a recording run', () => {
    const directory = tempDirectory();
    const summary = join(directory, 'coverage-summary.json');
    const baselineFile = join(directory, 'baseline.json');
    const proposed = join(directory, 'proposed.json');
    const stepSummary = join(directory, 'step-summary.md');
    const log = () => {};
    const now = () => new Date('2027-01-01T00:00:00Z');
    writeFileSync(summary, JSON.stringify({ total: totals(4800) }));
    writeFileSync(baselineFile, JSON.stringify(baseline(50)));
    const base = { summary, baseline: baselineFile, record: false, stepSummary };
    expect(runCoverageGate(base, { log, now })).toBe(0);

    writeFileSync(summary, JSON.stringify({ total: totals(4700) }));
    expect(runCoverageGate({ ...base, propose: proposed, sha: 'abc' }, { log, now })).toBe(1);
    expect(JSON.parse(readFileSync(proposed, 'utf8'))).toMatchObject({
      slack: 2,
      metrics: { lines: { pct: 47 } },
      source: { sha: 'abc', measured_at: '2027-01-01T00:00:00.000Z' },
    });
    expect(runCoverageGate({ ...base, record: true }, { log, now })).toBe(0);
    expect(readFileSync(stepSummary, 'utf8').match(/### Browser coverage threshold/g)).toHaveLength(3);

    const absent = { ...base, baseline: join(directory, 'absent.json') };
    expect(runCoverageGate(absent, { log, now })).toBe(1);
    writeFileSync(baselineFile, '{');
    expect(runCoverageGate(base, { log, now })).toBe(1);
    expect(runCoverageGate({ ...absent, record: true, propose: proposed }, { log, now })).toBe(0);
    expect(JSON.parse(readFileSync(proposed, 'utf8')).slack).toBe(2);
  });

  it('checks in a usable baseline beside the gate', () => {
    const checkedIn = JSON.parse(readFileSync(DEFAULT_BASELINE, 'utf8'));
    expect(baselineProblems(checkedIn)).toEqual([]);
    expect(checkedIn.slack).toBe(2);
    expect(checkedIn.source.sha).toMatch(/^[0-9a-f]{40}$/u);
    expect(checkedIn.source.run).toMatch(/^https:\/\/github\.com\/Small-Tale\/hotsheet2\/actions\/runs\/\d+$/u);
  });
});

describe('browser coverage workflow (HS2-FPXSD0)', () => {
  it('runs only nightly or by dispatch, never per commit, and leaves ci.yml without coverage', () => {
    const coverage = parse(workflow('browser-coverage.yml'));
    expect(Object.keys(coverage.on).sort()).toEqual(['schedule', 'workflow_dispatch']);
    expect(coverage.on.workflow_dispatch.inputs.record_baseline).toMatchObject({ type: 'boolean', default: false });
    expect(coverage.name).not.toBe('CI');
    for (const name of ['ci.yml', 'ci-quick.yml', 'platforms.yml'])
      expect(workflow(name)).not.toMatch(/HOTSHEET_BROWSER_COVERAGE|browser-coverage-gate/);
  });

  it('mirrors the six browser-full shards at bounded parallelism and gates the merged report', () => {
    const coverage = parse(workflow('browser-coverage.yml'));
    const shards = coverage.jobs['browser-coverage'];
    expect(shards.strategy.matrix.shard).toEqual(parse(workflow('ci.yml')).jobs['browser-full'].strategy.matrix.shard);
    expect(shards.strategy['max-parallel']).toBe(3);
    // Collection outlasts ci.yml's 35-minute shard limit; a timed-out shard writes no coverage.
    expect(shards['timeout-minutes']).toBe(75);
    const run = shards.steps.find((step) => step.env?.HOTSHEET_BROWSER_COVERAGE === '1');
    expect(run.env.HOTSHEET_PLAYWRIGHT_RETRIES).toBe('2');
    expect(run['timeout-minutes']).toBe(55);
    expect(run.run).toContain('--fully-parallel --workers=2');
    const gate = coverage.jobs['browser-coverage-report'].steps.find((step) =>
      String(step.run).includes('browser-coverage-gate.mjs'),
    );
    expect(gate.run).toContain("${{ inputs.record_baseline && '--record' || '' }}");
    expect(gate.run).toContain('--propose');
  });
});
