import { spawnSync } from 'node:child_process';
import { readdirSync, statSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { cargoDebugBinary, cargoTargetDirectory } from './cargo-debug-binary.mjs';
import { assertFixtureCli, assertFixtureServer } from './test-fixture-capabilities.mjs';

// HS2-A0M8CM: several suites spawn the real debug hotsheet-cli, hotsheet-server, and
// hotsheet-migrate binaries. Building them inside one test file raced every other file that
// was already running: cargo relinked (or first created) the binaries mid-run and those files
// saw ENOENT / "not built at". Vitest runs this once, before any worker starts, so the
// binaries are current and nothing in the suite rewrites them while tests use them.
//
// HS2-3PX1E4: only the `binaries` Vitest project (vitest.config.ts) carries this setup, so a
// run that selects no binary-spawning file never starts cargo. When it does run, it skips the
// build if every binary is newer than every Rust build input.
const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), '../../..');

// HS2-86W6R9: hs-fake-agent is the cross-platform stand-in `codex` of the remote parity suite.
export const TEST_BINARIES = ['hotsheet-cli', 'hotsheet-server', 'hotsheet-migrate', 'hs-fake-agent'];

/** Everything whose change can change the binaries: sources, manifests, and embedded assets. */
export const BUILD_INPUTS = [
  'Cargo.toml',
  'Cargo.lock',
  'rust-toolchain.toml',
  '.cargo/config.toml',
  'crates',
  'plugins',
  '.claude/skills/hotsheet',
  '.agents/skills/hotsheet',
];

const SKIPPED_DIRECTORIES = new Set(['target', 'node_modules', '.git']);

/** Newest modification time (ms) under `inputs`, or `Infinity` when nothing can be read. */
export function newestInputMtime(root, inputs = BUILD_INPUTS, fs = { statSync, readdirSync }) {
  let newest = -Infinity;
  const visit = (path) => {
    let stat;
    try {
      stat = fs.statSync(path);
    } catch {
      return;
    }
    if (!stat.isDirectory()) {
      newest = Math.max(newest, stat.mtimeMs);
      return;
    }
    for (const entry of fs.readdirSync(path)) {
      if (!SKIPPED_DIRECTORIES.has(entry)) visit(join(path, entry));
    }
  };
  for (const input of inputs) visit(join(root, input));
  return newest === -Infinity ? Infinity : newest;
}

/** The binaries are fresh when each exists and is newer than every build input. */
export function binariesAreFresh(
  root,
  { environment = process.env, fs = { statSync, readdirSync }, platform = process.platform } = {},
) {
  let oldestBinary = Infinity;
  for (const name of TEST_BINARIES) {
    try {
      oldestBinary = Math.min(oldestBinary, fs.statSync(cargoDebugBinary(root, name, environment, platform)).mtimeMs);
    } catch {
      return false;
    }
  }
  return oldestBinary > newestInputMtime(root, BUILD_INPUTS, fs);
}

/**
 * `HOTSHEET_VITEST_BUILD`: `auto` (default) builds unless the binaries are fresh, `always`
 * forces the cargo build, and `skip` skips rebuilding but still requires isolated capabilities.
 */
export function buildDecision(env, fresh) {
  const mode = env.HOTSHEET_VITEST_BUILD ?? 'auto';
  if (mode === 'always') return 'build';
  if (mode === 'skip') return 'skip';
  if (mode !== 'auto') throw new Error(`HOTSHEET_VITEST_BUILD must be auto, always, or skip (got ${mode}).`);
  return fresh() ? 'skip' : 'build';
}

export default function buildTestBinaries() {
  const binary = cargoDebugBinary(repoRoot, 'hotsheet-server');
  const cli = cargoDebugBinary(repoRoot, 'hotsheet-cli');
  const fresh = () => {
    if (!binariesAreFresh(repoRoot)) return false;
    try {
      assertFixtureServer(binary);
      assertFixtureCli(cli);
      return true;
    } catch {
      return false;
    }
  };
  if (buildDecision(process.env, fresh) === 'skip') {
    assertFixtureServer(binary);
    assertFixtureCli(cli);
    return;
  }
  const result = spawnSync(
    'cargo',
    [
      'build',
      '--manifest-path',
      resolve(repoRoot, 'Cargo.toml'),
      '-p',
      'hotsheet-cli',
      '-p',
      'hotsheet-server',
      '-p',
      'hotsheet-terminals',
      '--bins',
      '--features',
      'hotsheet-aitools/test-permission-vault',
    ],
    {
      cwd: repoRoot,
      env: { ...process.env, CARGO_TARGET_DIR: cargoTargetDirectory(repoRoot) },
      stdio: 'inherit',
    },
  );
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`cargo build of the test binaries exited with status ${result.status}.`);
  assertFixtureServer(binary);
  assertFixtureCli(cli);
}
