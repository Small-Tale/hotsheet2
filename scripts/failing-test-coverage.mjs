#!/usr/bin/env node
// HS2-WJFE7P: per-test coverage of a red run's failing Rust tests, for CI failure attribution.
//
// CI failure attribution (docs/33) ranks a suspect higher when the failing test executed a file the
// suspect changed (`covers_changed`), which needs lcov grouped by test name (`TN:`). Coverage of every
// test on every run would cost thousands of profile exports; attribution only asks about the tests
// that failed. So, after the coverage job's instrumented run fails, this reruns each failed test
// (bounded) against the instrumented build already in the target directory, which rebuilds nothing,
// and labels its report with the test's name. A green run never calls it.
//
//   node scripts/failing-test-coverage.mjs --junit <junit.xml> --out <lcov> [--limit 5] [-- <wrapper...>]
//
// The words after `--` prefix the test rerun, for example the CI job's secret-service wrapper.
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export const DEFAULT_LIMIT = 5;

// A nextest binary id (`crate`, `crate::bin`, `crate::bin/name`) and a Rust test path. Anything else is
// skipped rather than spliced into a filter expression.
const BINARY_ID = /^[A-Za-z0-9_-]+(?:::[A-Za-z0-9_/-]+)?$/;
const TEST_NAME = /^[A-Za-z_][A-Za-z0-9_]*(?:::[A-Za-z_][A-Za-z0-9_]*)*$/;

function attribute(tag, name) {
  const match = new RegExp(`\\s${name}="([^"]*)"`).exec(tag);
  return match
    ? match[1]
        .replaceAll('&lt;', '<')
        .replaceAll('&gt;', '>')
        .replaceAll('&quot;', '"')
        .replaceAll('&apos;', "'")
        .replaceAll('&amp;', '&')
    : null;
}

/**
 * The failed tests of a nextest JUnit report, in report order and without repeats: `{ binaryId, name }`
 * from each `<testcase>` holding a `<failure>` or `<error>`. At most `limit`; `skipped` counts the rest
 * and any whose ids cannot be used in a filter.
 */
export function junitFailures(xml, limit = DEFAULT_LIMIT) {
  const failures = [];
  const seen = new Set();
  let skipped = 0;
  for (const match of xml.matchAll(/<testcase\b([^>]*?)(\/>|>([\s\S]*?)<\/testcase>)/g)) {
    const body = match[3] ?? '';
    if (!/<(failure|error)\b/.test(body)) continue;
    const name = attribute(match[1], 'name');
    const binaryId = attribute(match[1], 'classname');
    const key = `${binaryId} ${name}`;
    if (seen.has(key)) continue;
    seen.add(key);
    if (!name || !binaryId || !TEST_NAME.test(name) || !BINARY_ID.test(binaryId) || failures.length >= limit) {
      skipped += 1;
      continue;
    }
    failures.push({ binaryId, name });
  }
  return { failures, skipped };
}

/** Label every record of an lcov report with `name`, replacing any test name it had. */
export function relabel(lcov, name) {
  const out = [];
  let named = false;
  for (const line of lcov.split(/\r?\n/)) {
    if (line.startsWith('TN:')) continue;
    if (line.startsWith('SF:') && !named) {
      out.push(`TN:${name}`);
      named = true;
    }
    if (line.trim() === '') continue;
    out.push(line);
    if (line.trim() === 'end_of_record') named = false;
  }
  return out.length ? `${out.join('\n')}\n` : '';
}

/** The cargo commands for one failed test: drop earlier profiles, rerun it alone (behind the
 * wrapper the tests need), report it. */
export function commands(failure, report, prefix = []) {
  const filter = `binary_id(${failure.binaryId}) & test(=${failure.name})`;
  return [
    { step: 'clean', argv: ['cargo', 'llvm-cov', 'clean', '--profraw-only'], required: true },
    {
      step: 'test',
      // The rerun may fail again, or pass as a flake: its coverage is the signal either way.
      argv: [
        ...prefix,
        'cargo',
        'llvm-cov',
        'nextest',
        '--all-features',
        '--no-report',
        '--no-fail-fast',
        '-E',
        filter,
      ],
      required: false,
    },
    {
      step: 'report',
      argv: ['cargo', 'llvm-cov', 'report', '--lcov', '--output-path', report],
      required: true,
    },
  ];
}

export function parseArgs(argv) {
  const options = { junit: null, out: null, limit: DEFAULT_LIMIT, prefix: [] };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === '--') {
      options.prefix = argv.slice(index + 1);
      break;
    }
    const value = argv[index + 1];
    if (arg === '--junit') options.junit = value;
    else if (arg === '--out') options.out = value;
    else if (arg === '--limit') {
      options.limit = Number(value);
      if (!Number.isInteger(options.limit) || options.limit < 1) throw new Error('--limit must be a positive integer');
    } else throw new Error(`unknown argument ${arg}`);
    index += 1;
  }
  if (!options.junit || !options.out) throw new Error('--junit and --out are required');
  return options;
}

function command(argv) {
  const [program, ...args] = argv;
  return spawnSync(program, args, { stdio: ['ignore', 'inherit', 'inherit'] });
}

export function main(
  argv,
  { run = command, readFile = (path) => readFileSync(path, 'utf8'), writeFile = writeFileSync, log = console.log } = {},
) {
  const options = parseArgs(argv);
  const junit = resolve(options.junit);
  const summary = { tests: [], skipped: 0, out: options.out };
  if (!existsSync(junit)) {
    summary.reason = 'junit_missing';
    log(JSON.stringify(summary));
    return summary;
  }
  const { failures, skipped } = junitFailures(readFile(junit), options.limit);
  summary.skipped = skipped;
  const scratch = mkdtempSync(join(tmpdir(), 'hs2-failing-coverage-'));
  const parts = [];
  try {
    for (const failure of failures) {
      const report = join(scratch, 'test.lcov');
      const entry = { binary_id: failure.binaryId, name: failure.name, records: 0, outcome: 'covered' };
      for (const { step, argv: words, required } of commands(failure, report, options.prefix)) {
        const result = run(words);
        if (step === 'test') entry.rerun = result.status === 0 ? 'passed' : 'failed';
        if (required && result.status !== 0) {
          entry.outcome = `${step}_failed`;
          break;
        }
      }
      if (entry.outcome === 'covered') {
        const labeled = relabel(readFile(report), failure.name);
        entry.records = (labeled.match(/^end_of_record$/gm) ?? []).length;
        if (labeled) parts.push(labeled);
      }
      summary.tests.push(entry);
    }
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
  if (parts.length) writeFile(options.out, parts.join(''));
  log(JSON.stringify(summary));
  return summary;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === resolve(process.argv[1])) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  }
}
