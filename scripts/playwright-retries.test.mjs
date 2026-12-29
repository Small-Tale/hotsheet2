import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import { formatAnnotations, formatSummary, knownRetryCause, parseArgs, retriedTests, run } from "./playwright-retries.mjs";
import { ROOT_TEST_OPTIONS } from "./root-test-options.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
// A real Playwright 1.63 JSON report (retries: 2): one test passes on its retry, one fails every
// attempt, one passes first time, and one is skipped.
const fixture = path.join(here, "fixtures/playwright-retries/playwright.json");
const report = () => JSON.parse(fs.readFileSync(fixture, "utf8"));

test("lists only the tests that passed after a retry", ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(retriedTests(report()), [
    { project: "", location: "a.spec.mjs:4", title: "tabs › passes after one retry", attempts: 2, failures: 1 },
  ]);
});

test("a run with no retries and an empty report list nothing", ROOT_TEST_OPTIONS, () => {
  const clean = report();
  clean.suites[0].suites = [];
  assert.deepEqual(retriedTests(clean), []);
  assert.deepEqual(retriedTests({}), []);
});

test("names the project and escapes table cells", ROOT_TEST_OPTIONS, () => {
  const retried = retriedTests({
    suites: [
      {
        title: "x.spec.ts",
        file: "x.spec.ts",
        specs: [
          {
            title: "a | b",
            file: "x.spec.ts",
            line: 7,
            tests: [{ projectName: "webkit", status: "flaky", results: [{ status: "timedOut" }, { status: "failed" }, { status: "passed" }] }],
          },
        ],
      },
    ],
  });
  assert.deepEqual(retried, [{ project: "webkit", location: "x.spec.ts:7", title: "a | b", attempts: 3, failures: 2 }]);
  assert.match(formatSummary(retried), /\| `x\.spec\.ts:7` \| a \\\| b \| webkit \| 2 of 3 \|/);
  assert.match(formatSummary([...retried, ...retried]), /2 tests failed and then passed on a retry/);
});

test("HS2-BHXWGP names the known cause only when every failed attempt shares it", ROOT_TEST_OPTIONS, () => {
  const noBuffer = { status: "failed", errors: [{ message: "Error: page.goto: net::ERR_NO_BUFFER_SPACE at http://127.0.0.1:5000/" }] };
  const bootDiagnostics = {
    status: "timedOut",
    error: { message: "Boot diagnostics (HS2-C10P75):\n  - error: Failed to load resource: net::ERR_NO_BUFFER_SPACE @ /src/main.tsx" },
  };
  const other = { status: "failed", errors: [{ message: "expect(locator).toBeVisible() failed" }] };
  const cause = "HS2-BHXWGP Windows Chromium ERR_NO_BUFFER_SPACE";
  assert.equal(knownRetryCause([noBuffer]), cause);
  assert.equal(knownRetryCause([noBuffer, bootDiagnostics]), cause);
  assert.equal(knownRetryCause([noBuffer, other]), undefined);
  assert.equal(knownRetryCause([other]), undefined);
  assert.equal(knownRetryCause([{ status: "failed" }]), undefined);
  assert.equal(knownRetryCause([]), undefined);

  const spec = (results) => ({
    suites: [{ title: "w.spec.ts", file: "w.spec.ts", specs: [{ title: "boots", file: "w.spec.ts", line: 3, tests: [{ status: "flaky", results }] }] }],
  });
  const [known] = retriedTests(spec([noBuffer, { status: "passed" }]));
  assert.deepEqual(known, { project: "", location: "w.spec.ts:3", title: "boots", attempts: 2, failures: 1, knownCause: cause });
  assert.match(formatSummary([known]), /\| 1 of 2 \| HS2-BHXWGP Windows Chromium ERR_NO_BUFFER_SPACE \|/);
  assert.match(formatSummary([known]), /a row with a known cause reuses that cause's ticket/);
  assert.match(formatAnnotations([known])[0], /before passing \(known cause: HS2-BHXWGP Windows Chromium ERR_NO_BUFFER_SPACE\)$/);
  const [unknown] = retriedTests(spec([other, { status: "passed" }]));
  assert.equal("knownCause" in unknown, false);
  assert.match(formatSummary([unknown]), /\| 1 of 2 \|  \|/);
  assert.match(formatAnnotations([unknown])[0], /before passing$/);
});

test("the summary says so when nothing needed a retry", ROOT_TEST_OPTIONS, () => {
  assert.match(formatSummary([]), /None: every test passed on its first attempt/);
});

test("the summary and annotations list every retried test", ROOT_TEST_OPTIONS, () => {
  const retried = retriedTests(report());
  const summary = formatSummary(retried);
  assert.match(summary, /1 test failed and then passed on a retry/);
  assert.match(summary, /\| `a\.spec\.mjs:4` \| tabs › passes after one retry \| default \| 1 of 2 \|/);
  assert.deepEqual(formatAnnotations(retried), [
    "::warning title=Browser test needed a retry::a.spec.mjs:4 › tabs › passes after one retry failed 1 of 2 attempts before passing",
  ]);
});

test("parses the report and the optional summary file", ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(parseArgs(["r.json"]), { report: "r.json", summary: undefined });
  assert.deepEqual(parseArgs(["r.json", "--summary", "s.md"]), { report: "r.json", summary: "s.md" });
  assert.throws(() => parseArgs([]), /usage/);
  assert.throws(() => parseArgs(["r.json", "--summary"]), /needs a file/);
  assert.throws(() => parseArgs(["a.json", "b.json"]), /unexpected argument/);
});

test("run appends the summary and logs one warning per retried test", ROOT_TEST_OPTIONS, () => {
  const appended = [];
  const logged = [];
  run([fixture, "--summary", "summary.md"], { append: (file, text) => appended.push([file, text]), log: (line) => logged.push(line) });
  assert.equal(appended.length, 1);
  assert.equal(appended[0][0], "summary.md");
  assert.match(appended[0][1], /tabs › passes after one retry/);
  assert.equal(logged.length, 2);
  assert.match(logged[0], /^::warning /);
  assert.equal(logged[1], "1 browser test needed a retry.");
});

test("the CLI writes the job summary and exits 0", ROOT_TEST_OPTIONS, () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "playwright-retries-"));
  const summary = path.join(dir, "summary.md");
  const result = spawnSync(process.execPath, [path.join(here, "playwright-retries.mjs"), fixture, "--summary", summary], { encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /::warning title=Browser test needed a retry::a\.spec\.mjs:4/);
  assert.match(fs.readFileSync(summary, "utf8"), /## Browser tests that needed a retry/);
  fs.rmSync(dir, { recursive: true, force: true });
});
