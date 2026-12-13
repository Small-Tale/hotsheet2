import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test, { after } from "node:test";

import { validateMatrix } from "./check-test-coverage.mjs";
import { ROOT_TEST_OPTIONS } from "./root-test-options.mjs";

/** HS2-SMJDWT: each fixture root is removed by its test's teardown; the suite then proves none is left. */
const createdRoots = [];
function tempRoot(t) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "hs2-coverage-"));
  createdRoots.push(root);
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  return root;
}
after(() => {
  assert.deepEqual(createdRoots.filter((root) => fs.existsSync(root)), []);
});

function fixture(status = "double-covered", e2e = "`e2e.rs`") {
  return `<!-- coverage-matrix:begin -->
| ID | Requirement | Feature | Unit evidence | E2E evidence | Manual evidence | Status |
|---|---|---|---|---|---|---|
| feature-a | req.md | A feature | \`unit.rs\` | ${e2e} | — | ${status} |
<!-- coverage-matrix:end -->`;
}

test("accepts a coherent double-covered feature", ROOT_TEST_OPTIONS, (t) => {
  const root = tempRoot(t);
  for (const file of ["req.md", "unit.rs", "e2e.rs"]) fs.writeFileSync(path.join(root, file), "");
  assert.deepEqual(validateMatrix(root, fixture()), { count: 1, failures: [] });
});

test("accepts semicolon-separated requirement documents", ROOT_TEST_OPTIONS, (t) => {
  const root = tempRoot(t);
  for (const file of ["req.md", "client.md", "unit.rs", "e2e.rs"]) fs.writeFileSync(path.join(root, file), "");
  const matrix = fixture().replace("req.md", "req.md; client.md");
  assert.deepEqual(validateMatrix(root, matrix), { count: 1, failures: [] });
});

test("accepts evidence descriptions after a file reference", ROOT_TEST_OPTIONS, (t) => {
  const root = tempRoot(t);
  for (const file of ["req.md", "unit.rs", "e2e.rs"]) fs.writeFileSync(path.join(root, file), "");
  const matrix = fixture().replace("`unit.rs`", "`unit.rs # runs the --check mode`");
  assert.deepEqual(validateMatrix(root, matrix), { count: 1, failures: [] });
});

test("HS2-ZJNRS6 accepts exact, wildcard, ticket-family, and descriptive evidence anchors", ROOT_TEST_OPTIONS, (t) => {
  const root = tempRoot(t);
  fs.writeFileSync(path.join(root, "req.md"), "");
  fs.writeFileSync(path.join(root, "unit.rs"), "fn round_trips_settings() {}\nfn hs2_abc123_keeps_legacy_settings() {}\n");
  fs.writeFileSync(path.join(root, "e2e.rs"), "fn restores_page_after_reload() {}\n");
  const matrix = fixture("double-covered", "`e2e.rs # restores_page_*`; `e2e.rs # stays closed after the dialog is dismissed`")
    .replace("req.md", "req.md#heading_outside_the_evidence_scope")
    .replace("`unit.rs`", "`unit.rs # round_trips_settings`; `unit.rs#hs2_abc123`");
  assert.deepEqual(validateMatrix(root, matrix), { count: 1, failures: [] });
});

test("HS2-ZJNRS6 rejects stale anchors and substrings within another identifier", ROOT_TEST_OPTIONS, (t) => {
  const root = tempRoot(t);
  fs.writeFileSync(path.join(root, "req.md"), "");
  fs.writeFileSync(path.join(root, "unit.rs"), "fn round_trips_settings_variant() {}\n");
  fs.writeFileSync(path.join(root, "e2e.rs"), "fn never_restores_page_after_reload() {}\nfn restores_page_() {}\n");
  const matrix = fixture("double-covered", "`e2e.rs # restores_page_*`; `e2e.rs # removed_browser_case`")
    .replace("`unit.rs`", "`unit.rs # round_trips_settings`");
  assert.deepEqual(validateMatrix(root, matrix).failures, [
    "feature-a: missing unit evidence anchor unit.rs#round_trips_settings",
    "feature-a: missing E2E evidence anchor e2e.rs#restores_page_*",
    "feature-a: missing E2E evidence anchor e2e.rs#removed_browser_case",
  ]);
});

test("accepts a Hot Sheet ticket slug for externally attached manual evidence", ROOT_TEST_OPTIONS, (t) => {
  const root = tempRoot(t);
  for (const file of ["req.md", "unit.rs", "e2e.rs"]) fs.writeFileSync(path.join(root, file), "");
  const matrix = fixture().replace("| — | double-covered |", "| HS2-ABC123 # attached evidence | double-covered |");
  assert.deepEqual(validateMatrix(root, matrix), { count: 1, failures: [] });
});

test("accepts multiple semicolon-separated Hot Sheet evidence tickets", ROOT_TEST_OPTIONS, (t) => {
  const root = tempRoot(t);
  for (const file of ["req.md", "unit.rs", "e2e.rs"]) fs.writeFileSync(path.join(root, file), "");
  const matrix = fixture().replace("| — | double-covered |", "| HS2-ABC123; HS2-DEF456 | double-covered |");
  assert.deepEqual(validateMatrix(root, matrix), { count: 1, failures: [] });
});

test("rejects a dishonest double-covered status", ROOT_TEST_OPTIONS, (t) => {
  const root = tempRoot(t);
  for (const file of ["req.md", "unit.rs"]) fs.writeFileSync(path.join(root, file), "");
  const result = validateMatrix(root, fixture("double-covered", "—"));
  assert.ok(result.failures.some((failure) => failure.includes("requires unit and E2E")));
});

test("rejects feature rows after the coverage matrix end marker", ROOT_TEST_OPTIONS, (t) => {
  const root = tempRoot(t);
  for (const file of ["req.md", "unit.rs", "e2e.rs"]) fs.writeFileSync(path.join(root, file), "");
  const matrix = `${fixture()}\n| hidden-feature | req.md | Hidden | \`unit.rs\` | \`e2e.rs\` | — | double-covered |`;
  const result = validateMatrix(root, matrix);
  assert.ok(result.failures.includes("hidden-feature: feature row is outside coverage matrix markers"));
});


test("validates padded feature rows and ignores formatted table separators", ROOT_TEST_OPTIONS, (t) => {
  const root = tempRoot(t);
  for (const file of ["req.md", "unit.rs", "e2e.rs"]) fs.writeFileSync(path.join(root, file), "");
  const matrix = fixture()
    .replace("|---|---|---|---|---|---|---|", "| --------- | --- | --- | --- | --- | --- | --- |")
    .replace("| feature-a |", "| feature-a             |");
  assert.deepEqual(validateMatrix(root, matrix), { count: 1, failures: [] });
  assert.ok(validateMatrix(root, matrix.replace("req.md", "missing.md")).failures.some((failure) => failure.includes("missing requirement missing.md")));
  const outside = `${matrix}\n| outside-feature          | req.md | Hidden | unit.rs | e2e.rs | — | double-covered |`;
  assert.ok(validateMatrix(root, outside).failures.includes("outside-feature: feature row is outside coverage matrix markers"));
});
