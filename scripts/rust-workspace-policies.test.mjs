// HS2-ZC8BNC: the workspace-scan inventory recognises crates-tree scanners and names every gap, so
// `node scripts/rust-source-policy.mjs --workspace-scans` never silently skips a new scanner.
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';

import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';
import { CARGO_ONLY_WORKSPACE_SCANS, inventoryProblems, walksCratesTree, WORKSPACE_SOURCE_POLICIES } from './rust-workspace-policies.mjs';

const WALK = 'use std::path::Path;\nlet crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();\nfn rust_sources(dir: &Path) {}\n';

test('HS2-ZC8BNC the scanner heuristic recognises a crates-tree walk only', ROOT_TEST_OPTIONS, () => {
  assert.equal(walksCratesTree(WALK), true);
  assert.equal(walksCratesTree('let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");\nread_dir(root)'), true);
  assert.equal(walksCratesTree('let own = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");\nread_dir(own)'), false);
  assert.equal(walksCratesTree('let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();'), false);
});

test('HS2-ZC8BNC names an unlisted scanner, a stale entry and a non-std listed target', ROOT_TEST_OPTIONS, (t) => {
  const repo = mkdtempSync(join(tmpdir(), 'hs2-zc8bnc-'));
  t.after(() => rmSync(repo, { recursive: true, force: true }));
  const put = (path, text) => {
    mkdirSync(join(repo, path, '..'), { recursive: true });
    writeFileSync(join(repo, path), text);
  };
  put('crates/a/tests/listed.rs', WALK);
  put('crates/a/tests/own_crate.rs', 'let own = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");\nread_dir(own)');
  put('crates/b/tests/cargo_only.rs', `use other::Thing;\n${WALK}`);
  put('crates/c/src/lib.rs', '');
  const listed = [['a', 'listed']];
  const cargoOnly = new Map([['crates/b/tests/cargo_only.rs', 'links other']]);
  assert.deepEqual(inventoryProblems(repo, { listed, cargoOnly }), []);

  put('crates/c/tests/new_scanner.rs', WALK);
  put('crates/a/tests/listed.rs', `use other::Thing;\n${WALK}`);
  const problems = inventoryProblems(repo, { listed: [...listed, ['a', 'own_crate']], cargoOnly });
  assert.deepEqual(problems, [
    'crates/c/tests/new_scanner.rs scans every crate but is not listed in scripts/rust-workspace-policies.mjs',
    'crates/a/tests/own_crate.rs is listed but no longer scans the crates tree',
    'crates/a/tests/listed.rs imports outside std (use other::Thing;); mark it Cargo-only',
  ]);
});

test('HS2-ZC8BNC the checked-in lists are disjoint and give each Cargo-only reason', ROOT_TEST_OPTIONS, () => {
  const run = WORKSPACE_SOURCE_POLICIES.map(([crate, target]) => `crates/${crate}/tests/${target}.rs`);
  assert.equal(new Set(run).size, run.length);
  for (const path of run) assert.equal(CARGO_ONLY_WORKSPACE_SCANS.has(path), false, path);
  for (const [path, reason] of CARGO_ONLY_WORKSPACE_SCANS) assert.match(reason, /\S/u, path);
  assert.ok(run.includes('crates/hotsheet-sync/tests/secret_debug_policy.rs'));
});
