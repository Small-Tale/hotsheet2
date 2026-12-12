import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test, { after } from "node:test";
import { fileURLToPath } from "node:url";

import { TIERS, MAX_LINE_CHARS, failureExcerpts, parseArgs, runTier, stripAnsi, summaryLines } from "./test-quiet.mjs";
import { ROOT_TEST_OPTIONS } from "./root-test-options.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
// Real runner output captured from deliberately failing nextest, Vitest, and Playwright runs.
const fixture = (name) => fs.readFileSync(path.join(here, "fixtures/test-quiet", name), "utf8");

test("nextest failure keeps one fuller block per test, ending at the panic", ROOT_TEST_OPTIONS, () => {
  const { excerpts, omitted } = failureExcerpts("rust", fixture("nextest-fail.txt"));
  assert.equal(omitted, 0);
  assert.equal(excerpts.length, 1, "the as-it-happens FAIL line and the final block are one failure");
  assert.match(excerpts[0], /^\s+FAIL \[.*t::fails_here/);
  assert.match(excerpts[0], /numbers differ/);
  assert.doesNotMatch(excerpts[0], /error: test run failed/);
  assert.deepEqual(summaryLines("rust", fixture("nextest-fail.txt")), [
    "Summary [   0.010s] 2 tests run: 1 passed, 1 failed, 0 skipped",
  ]);
});

test("nextest excerpts over the cap keep the head and the panic at the tail", ROOT_TEST_OPTIONS, () => {
  const { excerpts } = failureExcerpts("rust", fixture("nextest-fail.txt"), { maxLines: 6 });
  const lines = excerpts[0].split("\n");
  assert.equal(lines.length, 7, "six kept lines plus the elision marker");
  assert.match(lines[0], /FAIL/);
  assert.match(lines[2], /more lines in the log/);
  assert.match(excerpts[0], /RUST_BACKTRACE/);
});

test("vitest dot output yields the FAIL block up to the separator", ROOT_TEST_OPTIONS, () => {
  const { excerpts } = failureExcerpts("web-unit", fixture("vitest-fail.txt"));
  assert.equal(excerpts.length, 1);
  assert.match(excerpts[0], /^ FAIL {2}a\.test\.mjs > fails here/);
  assert.match(excerpts[0], /expected 1 to be 2/);
  assert.doesNotMatch(excerpts[0], /⎯|Test Files/);
  assert.deepEqual(summaryLines("web-unit", fixture("vitest-fail.txt")), [
    "Test Files  1 failed (1)",
    "Tests  1 failed | 1 passed (2)",
  ]);
});

test("playwright line output yields numbered failures, with or without a project", ROOT_TEST_OPTIONS, () => {
  const text = fixture("playwright-fail.txt");
  const { excerpts } = failureExcerpts("web-e2e", text);
  assert.equal(excerpts.length, 1);
  assert.match(excerpts[0], /1\) a\.spec\.mjs:3:1 › fails here/);
  assert.match(excerpts[0], /Received: 1/);
  assert.doesNotMatch(excerpts[0], /1 passed/);
  assert.deepEqual(summaryLines("web-e2e", text), ["1 failed", "1 passed (328ms)"]);
  const withProject = "  2) [chromium] › tests/x.spec.ts:9:3 › breaks ───\n\n    Error: boom\n\n  1 failed\n";
  assert.match(failureExcerpts("web-e2e", withProject).excerpts[0], /\[chromium\].*\n\n {4}Error: boom$/);
});

test("HS2-JJ0V2F quiet browser runs add opt-in progress alongside line output", ROOT_TEST_OPTIONS, () => {
  const local = { HOTSHEET_PLAYWRIGHT_PROGRESS_DIR: "/private/synthetic/run" };
  const args = (passed, env) => TIERS["web-e2e"].steps(passed, env).at(-1).args.slice(2);
  assert.deepEqual(args([], local), ["--reporter=line,../../scripts/playwright-shard-progress.mjs"]);
  assert.deepEqual(args([], {}), ["--reporter=line"]);
  assert.deepEqual(args([], { ...local, CI: "1" }), ["--reporter=line"]);
  assert.deepEqual(args(["--reporter=dot"], local), ["--reporter=line", "--reporter=dot"]);
  assert.deepEqual(args(["--reporter", "dot"], local), ["--reporter=line", "--reporter", "dot"]);
  assert.deepEqual(args(["--list"], local), ["--reporter=line", "--list"]);
});

test("excerpt count is capped and the remainder is counted", ROOT_TEST_OPTIONS, () => {
  const text = Array.from({ length: 5 }, (_, i) => ` FAIL  f${i}.test.ts > t\nError ${i}\n⎯⎯⎯`).join("\n");
  const { excerpts, omitted } = failureExcerpts("migrator", text, { maxFailures: 2 });
  assert.deepEqual(excerpts, [" FAIL  f0.test.ts > t\nError 0", " FAIL  f1.test.ts > t\nError 1"]);
  assert.equal(omitted, 3);
});

test("ANSI colour codes are stripped before matching", ROOT_TEST_OPTIONS, () => {
  assert.equal(stripAnsi("\u001b[31mFAIL\u001b[39m"), "FAIL");
  const colored = "\u001b[1m\u001b[31m FAIL \u001b[39m\u001b[22m a.test.ts > t\nboom\n";
  assert.match(failureExcerpts("web-unit", colored).excerpts[0], /^ FAIL {2}a\.test\.ts > t\nboom$/);
});

test("argument parsing", ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(parseArgs(["rust", "--", "-p", "hotsheet-cli"]), {
    tiers: ["rust"],
    maxFailures: 8,
    maxLines: 30,
    args: ["-p", "hotsheet-cli"],
  });
  assert.deepEqual(parseArgs(["rust,web-unit", "--max-lines", "5"]).tiers, ["rust", "web-unit"]);
  assert.equal(parseArgs(["web-e2e", "--max-failures", "3"]).maxFailures, 3);
  assert.throws(() => parseArgs([]), /name a tier/);
  assert.throws(() => parseArgs(["nope"]), /unknown tier/);
  assert.throws(() => parseArgs(["rust", "--max-lines", "0"]), /positive integer/);
  assert.throws(() => parseArgs(["rust", "--verbose"]), /unknown option/);
  assert.throws(() => parseArgs(["rust", "web-unit", "--", "-x"]), /exactly one tier/);
});

// HS2-K7W2N0: every temp dir this file creates is removed when the file's tests finish.
const tempDirs = [];
after(() => {
  for (const dir of tempDirs) fs.rmSync(dir, { recursive: true, force: true });
});

function tempDir() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "hs2-test-quiet-"));
  tempDirs.push(dir);
  return dir;
}

function node(script, cwd) {
  return { cwd, command: process.execPath, args: ["-e", script] };
}

test("a passing tier prints one line and writes the full output to the log", ROOT_TEST_OPTIONS, async () => {
  const logDir = tempDir();
  const step = node("console.log('noise'.repeat(3)); console.log('     Summary [   1.0s] 3 tests run: 3 passed')", logDir);
  const { code, log, report } = await runTier("rust", { logDir, steps: [step] });
  assert.equal(code, 0);
  assert.equal(report, `rust: PASS in ${report.match(/in ([\d.]+)s/)[1]}s | Summary [   1.0s] 3 tests run: 3 passed | log: ${log}`);
  assert.match(fs.readFileSync(log, "utf8"), /noisenoisenoise/);
});

test("a failing tier reports excerpts from real runner output and keeps the exit code", ROOT_TEST_OPTIONS, async () => {
  const logDir = tempDir();
  const fixturePath = path.join(here, "fixtures/test-quiet/vitest-fail.txt");
  const step = node(`process.stdout.write(require('fs').readFileSync(${JSON.stringify(fixturePath)}, 'utf8')); process.exit(1)`, logDir);
  const { code, report } = await runTier("web-unit", { logDir, steps: [step] });
  assert.equal(code, 1);
  assert.match(report, /^web-unit: FAIL in [\d.]+s \| Test Files {2}1 failed \(1\) \| Tests {2}1 failed \| 1 passed \(2\) \| log: /);
  assert.match(report, /FAIL {2}a\.test\.mjs > fails here\nAssertionError/);
  assert.doesNotMatch(report, /stdout \| a\.test\.mjs/, "test console output stays in the log");
});

test("a failed build step stops the tier and falls back to the output tail", ROOT_TEST_OPTIONS, async () => {
  const logDir = tempDir();
  const build = node("console.error('error[E0425]: cannot find value'); process.exit(101)", logDir);
  const tests = node("require('fs').writeFileSync('ran', '')", logDir);
  const { code, report } = await runTier("web-e2e", { logDir, steps: [build, tests] });
  assert.equal(code, 101);
  assert.match(report, /no test failure found; exit 101/);
  assert.match(report, /error\[E0425\]/);
  assert.equal(fs.existsSync(path.join(logDir, "ran")), false, "tests do not run after a failed build");
});

test("HS2-5PTT2Y sandboxed Rust and browser failures name the sandbox without changing the exit code", ROOT_TEST_OPTIONS, async () => {
  const logDir = tempDir();
  const failing = node("console.log('     Summary [   1.0s] 2 tests run: 1 passed, 1 failed'); process.exit(100)", logDir);
  const passing = node("console.log('     Summary [   1.0s] 2 tests run: 2 passed')", logDir);
  const sandbox = { ...process.env, SANDBOX_RUNTIME: "1" };
  const outside = { ...process.env, SANDBOX_RUNTIME: "" };
  const notice = /HS2-5PTT2Y.*Rerun outside the sandbox/;
  for (const tier of ["rust", "web-e2e"]) {
    const sandboxed = await runTier(tier, { logDir, steps: [failing], env: sandbox });
    assert.equal(sandboxed.code, 100);
    assert.match(sandboxed.report, notice);
    assert.doesNotMatch((await runTier(tier, { logDir, steps: [failing], env: outside })).report, notice);
    const passed = await runTier(tier, { logDir, steps: [passing], env: sandbox });
    assert.equal(passed.code, 0);
    assert.doesNotMatch(passed.report, notice);
  }
  for (const tier of ["web-unit", "migrator"]) {
    assert.doesNotMatch((await runTier(tier, { logDir, steps: [failing], env: sandbox })).report, notice);
  }
});

test("excerpt and fallback lines are clipped to a readable width", ROOT_TEST_OPTIONS, async () => {
  const long = "x".repeat(MAX_LINE_CHARS + 50);
  assert.equal(failureExcerpts("web-unit", ` FAIL  a.test.ts > t\n${long}\n`).excerpts[0].split("\n")[1], `${"x".repeat(MAX_LINE_CHARS)} …`);
  const logDir = tempDir();
  const step = node(`console.log(${JSON.stringify(long)}); process.exit(3)`, logDir);
  const { report, log } = await runTier("rust", { logDir, steps: [step] });
  assert.match(report, new RegExp(`^x{${MAX_LINE_CHARS}} …$`, "m"));
  assert.match(fs.readFileSync(log, "utf8"), new RegExp(`x{${MAX_LINE_CHARS + 50}}`), "the log keeps the full line");
});

test("a missing runner is reported, not thrown", ROOT_TEST_OPTIONS, async () => {
  const logDir = tempDir();
  const { code, report } = await runTier("migrator", {
    logDir,
    steps: [{ cwd: logDir, command: "hs2-no-such-runner", args: [] }],
  });
  assert.equal(code, 127);
  assert.match(report, /hs2-no-such-runner: spawn hs2-no-such-runner ENOENT/);
});

test("the command line rejects bad usage with exit 2", ROOT_TEST_OPTIONS, () => {
  const result = spawnSync(process.execPath, [path.join(here, "test-quiet.mjs"), "bogus"], { encoding: "utf8" });
  assert.equal(result.status, 2);
  assert.match(result.stderr, /unknown tier: bogus\nusage:/);
});

test("HS2-SFVWN5 Rust and browser tiers build an isolated fixture before execution", ROOT_TEST_OPTIONS, () => {
  for (const tier of ["rust", "web-e2e"]) {
    const steps = TIERS[tier].steps([]);
    assert.equal(steps[0].command, "cargo");
    assert.equal(steps[0].args[0], "build");
    assert.ok(steps[0].args.includes("hotsheet-aitools/test-permission-vault"));
    assert.ok(steps.length > 1);
  }
});

test("HS2-ET5FF1 quiet Rust entry points retain leak names with supported nextest status levels", ROOT_TEST_OPTIONS, () => {
  const args = TIERS.rust.steps([]).find((step) => step.args[0] === "nextest").args;
  assert.equal(args[args.indexOf("--status-level") + 1], "leak");
  assert.equal(args[args.indexOf("--final-status-level") + 1], "fail", "nextest has no final leak level");
  assert.equal(args[args.indexOf("--success-output") + 1], "never");
  const rootGate = fs.readFileSync(path.join(here, "check-full.sh"), "utf8"); // HS2-RS0FFT stage catalog
  assert.match(rootGate, /^cargo nextest run --all-features --status-level leak$/m);
});

// Synthetic runner statuses exercise reporting without deliberately leaking a child process.
for (const outcome of [
  { name: "ordinary pass", code: 0, statuses: "", counts: "1 passed" },
  { name: "nonfailing leak", code: 0, statuses: "        LEAK [   0.100s] fixture named_leak\n", counts: "1 passed (1 leaky)" },
  { name: "ordinary failure", code: 100, statuses: "        FAIL [   0.010s] fixture named_failure\n  synthetic panic\n", counts: "1 failed" },
  {
    name: "failure beside a nonfailing leak",
    code: 100,
    statuses: "        FAIL [   0.010s] fixture named_failure\n  synthetic panic\n        LEAK [   0.100s] fixture named_leak\n",
    counts: "1 passed (1 leaky), 1 failed",
  },
  { name: "failing leak", code: 100, statuses: "   LEAK-FAIL [   0.100s] fixture named_failure\n", counts: "1 failed" },
]) {
  test(`HS2-ET5FF1 ${outcome.name} keeps named diagnostics and the runner exit code`, ROOT_TEST_OPTIONS, async () => {
    const logDir = tempDir();
    const output = `        PASS [   0.001s] fixture ordinary_success\n${outcome.statuses}     Summary [   0.110s] ${outcome.counts}\n`;
    const step = node(`process.stdout.write(${JSON.stringify(output)}); process.exit(${outcome.code})`, logDir);
    const { code, log, report } = await runTier("rust", { logDir, steps: [step] });
    assert.equal(code, outcome.code);
    assert.deepEqual(fs.readFileSync(log, "utf8").split("\n").slice(1).join("\n"), output);
    assert.match(report, new RegExp(`^rust: ${code === 0 ? "PASS" : "FAIL"} in `));
    assert.doesNotMatch(report, /ordinary_success/);
    assert.equal(report.includes("named_leak"), outcome.statuses.includes("named_leak"));
    assert.equal(report.includes("named_failure"), outcome.code !== 0);
    if (outcome.code === 0) assert.doesNotMatch(report, /FAIL|synthetic panic|no test failure/);
    if (outcome.statuses.includes("named_leak")) {
      assert.deepEqual(failureExcerpts("rust", output).excerpts, outcome.code === 0 ? [] : [
        "        FAIL [   0.010s] fixture named_failure\n  synthetic panic",
      ]);
      assert.match(report.split("\n")[0], /LEAK \[.*fixture named_leak/);
    }
  });
}

test('HS2-AVAHQ2 remote scratch uses one fixed Rust suite and keeps its sibling prebuild', ROOT_TEST_OPTIONS, () => {
  const tier = 'rust-remote-scratch';
  const [build, run] = TIERS[tier].steps([]);
  assert.deepEqual(build, TIERS.rust.steps([])[0]);
  assert.ok(build.args.includes('hotsheet-terminals'));
  assert.deepEqual(run.args.slice(-13), [
    '--locked',
    '--offline',
    '--all-features',
    '-p',
    'hotsheet-server',
    '--test',
    'remote_servers',
    '--profile',
    'default',
    '--ignore-default-filter',
    '--no-tests=fail',
    '--retries',
    '0',
  ]);
  assert.equal(parseArgs([tier, '--require-zero']).requireZero, true);
  assert.throws(() => parseArgs([tier, '--', '-E', 'test(example)']), /fixed target/);
  assert.throws(() => parseArgs([`${tier},rust`]), /runs alone/);
  assert.throws(() => parseArgs(['rust', '--require-zero']), /applies only/);
});

test("HS2-AVAHQ2 remote scratch isolates only the test and preserves residue and the runner's status", ROOT_TEST_OPTIONS, async () => {
  const tier = 'rust-remote-scratch';
  const logDir = tempDir();
  const ambient = tempDir();
  const sentry = path.join(ambient, '.tmp-unowned');
  fs.mkdirSync(sentry);
  const env = { ...process.env, TMPDIR: ambient, TMP: ambient, TEMP: ambient };
  const build = node(
    `const fs = require("node:fs");
    if (process.env.TMPDIR !== ${JSON.stringify(ambient)}) process.exit(38);
    fs.writeFileSync(require("node:path").join(process.env.TMPDIR, "build-output"), "synthetic");
  `,
    logDir,
  );
  for (const [requireZero, runnerCode, expectedCode] of [
    [false, 0, 0],
    [true, 0, 1],
    [true, 37, 37],
  ]) {
    const run = node(
      `const fs = require("node:fs"); const path = require("node:path"); const root = process.env.TMPDIR;
      if (root === ${JSON.stringify(ambient)} || root !== process.env.TMP || root !== process.env.TEMP) process.exit(39);
      fs.mkdirSync(path.join(root, ".tmp-owned"));
      fs.writeFileSync(path.join(root, ".tmp-regular-file"), "synthetic");
      process.exit(${runnerCode});
    `,
      logDir,
    );
    const result = await runTier(tier, { logDir, env, steps: [build, run], requireZero });
    tempDirs.push(result.scratch.root);
    assert.equal(result.code, expectedCode);
    assert.deepEqual(result.scratch.before, { roots: 0, otherEntries: 0 });
    assert.deepEqual(result.scratch.after, { roots: 1, otherEntries: 1 });
    assert.equal(result.scratch.retained, true);
    assert.match(result.report, new RegExp(`after 1 roots, 1 other entries \\| test exit ${runnerCode}`));
    assert.ok(fs.statSync(path.join(result.scratch.root, '.tmp-owned')).isDirectory());
    assert.ok(fs.statSync(sentry).isDirectory());
    assert.ok(fs.existsSync(path.join(ambient, 'build-output')));
  }
});

test('HS2-AVAHQ2 clean remote scratch removes the owned empty directory', ROOT_TEST_OPTIONS, async () => {
  const logDir = tempDir();
  const result = await runTier('rust-remote-scratch', {
    logDir,
    steps: [node('process.exit(0)', logDir)],
    requireZero: true,
  });
  assert.equal(result.code, 0);
  assert.deepEqual(result.scratch.after, { roots: 0, otherEntries: 0 });
  assert.equal(result.scratch.retained, false);
  assert.equal(fs.existsSync(result.scratch.root), false);
});

test('HS2-AVAHQ2 failed sibling prebuild never creates a measured test scope', ROOT_TEST_OPTIONS, async () => {
  const logDir = tempDir();
  const build = node('process.exit(101)', logDir);
  const run = node("require('node:fs').writeFileSync('ran', '')", logDir);
  const result = await runTier('rust-remote-scratch', { logDir, steps: [build, run], requireZero: true });
  assert.equal(result.code, 101);
  assert.equal(result.scratch, undefined);
  assert.match(result.report, /scratch: test step did not run/);
  assert.equal(fs.existsSync(path.join(logDir, 'ran')), false);
});
