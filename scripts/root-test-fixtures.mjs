#!/usr/bin/env node
// HS2-WC74CR: regenerate scripts/root-test-fixtures.json from what the root tooling tests read.
//
//   node scripts/root-test-fixtures.mjs --write   # record the tooling tests and write the manifest
//   node scripts/root-test-fixtures.mjs --check   # compare file readers without writing
//
// It runs every root tooling test once with the read recorder (scripts/root-test-reads.mjs) in record
// mode and writes each tracked fixture a test read, with its readers. This includes the exact
// isolated attribution inputs under scripts/. It omits file-reader pairs covered by directories.
// The tooling stage reports missing declarations. The separate check compares both directions.
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { ROOT_TEST_READS_PRELOAD, ROOT_TOOLING_TESTS } from './gate-plan.mjs';
import {
  buildManifest,
  formatManifest,
  LOG_ENV,
  MANIFEST_PATH,
  readManifest,
  RECORD_ENV,
  TEST_ENV,
  undeclaredReads,
} from './root-test-reads.mjs';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');

function checkManifest(manifest, reads, log) {
  const missing = ROOT_TOOLING_TESTS.filter((test) => !Object.hasOwn(reads, test));
  if (missing.length) {
    log(`Incomplete root tooling recording. Missing reads for: ${missing.join(', ')}.`);
    return 1;
  }

  const unused = [];
  for (const [file, readers] of Object.entries(manifest.fixtures)) {
    const unobserved = readers.filter((test) => !reads[test]?.includes(file));
    if (unobserved.length) unused.push(`  ${file} (${unobserved.join(', ')})`);
  }
  const undeclared = ROOT_TOOLING_TESTS.flatMap((test) =>
    undeclaredReads(manifest, test, reads[test]).map((file) => `  ${file} (${test})`),
  ).sort();
  const host = `${process.platform}/${process.arch}`;
  if (unused.length) log(`Root tooling fixture readers unobserved on ${host}:\n${unused.join('\n')}`);
  if (undeclared.length) log(`Root tooling fixture readers undeclared on ${host}:\n${undeclared.join('\n')}`);
  if (unused.length || undeclared.length) return 1;
  log(`All declared root tooling fixture readers were observed on ${host}.`);
  return 0;
}

export function main(argv = process.argv.slice(2), { log = console.log } = {}) {
  const check = argv[0] === '--check';
  if (argv.length !== 1 || (!check && argv[0] !== '--write')) {
    log('Usage: node scripts/root-test-fixtures.mjs --write|--check');
    return 2;
  }
  const current = check ? JSON.parse(readFileSync(join(root, MANIFEST_PATH), 'utf8')) : null;
  const record = mkdtempSync(join(tmpdir(), 'hs2-root-test-fixtures-'));
  try {
    const env = { ...process.env, [RECORD_ENV]: record };
    delete env[TEST_ENV];
    delete env[LOG_ENV];
    const files = ROOT_TOOLING_TESTS.map((name) => `scripts/${name}.test.mjs`);
    const run = spawnSync(process.execPath, ['--test', '--import', ROOT_TEST_READS_PRELOAD, ...files], {
      cwd: root,
      env,
      stdio: 'inherit',
    });
    if (check && run.status !== 0) {
      log('Root tooling tests failed before fixture comparison.');
      return run.status ?? 1;
    }
    const reads = {};
    for (const file of readdirSync(record))
      reads[file.replace(/\.json$/, '')] = JSON.parse(readFileSync(join(record, file), 'utf8'));
    if (check) return checkManifest(current, reads, log);
    writeFileSync(
      join(root, MANIFEST_PATH),
      formatManifest(buildManifest(reads, readManifest(root).directories ?? {})),
    );
    log(`Wrote ${MANIFEST_PATH}.`);
    if (run.status === 0) return 0;
    // A test that asserts on the manifest fails until it exists; a failed case may also have stopped
    // before a read. Fix the failure and regenerate; the tooling stage flags anything still missing.
    log('Some root tooling tests failed; fix them and regenerate before relying on the manifest.');
    return run.status ?? 1;
  } finally {
    rmSync(record, { recursive: true, force: true });
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) process.exitCode = main();
