import { execFile } from 'node:child_process';
import { createHash } from 'node:crypto';
import { resolve } from 'node:path';
import { promisify } from 'node:util';

import { cargoDebugBinary, cargoTargetDirectory } from './cargo-debug-binary.mjs';
import { assertFixtureCli, assertFixtureServer } from './test-fixture-capabilities.mjs';

const executeFile = promisify(execFile);

/**
 * HS2-QW65DY: bound for a hook that awaits this cold, separate-target debug build. Measured on hosted
 * runners: about 245 s on Linux x86_64, 490 s to over 600 s on the 3-core macOS arm64 runner.
 */
export const ALTERNATE_REVISION_BUILD_TIMEOUT_MS = 20 * 60_000;

/** HS2-GBNYX0: Cargo owns freshness; never reuse an artifact merely because it exists. */
export async function alternateRevisionFixture(
  root,
  normalRevision,
  {
    environment = process.env,
    execute = executeFile,
    assertServer = assertFixtureServer,
    assertCli = assertFixtureCli,
  } = {},
) {
  if (typeof normalRevision !== 'string' || !normalRevision.trim())
    throw new Error('The normal fixture must report its build revision.');
  const revision = `hs2-gbnyx0-${createHash('sha256').update(normalRevision).digest('hex')}`,
    target = resolve(cargoTargetDirectory(root, environment), 'alternate-revision'),
    env = {
      ...environment,
      CARGO_TARGET_DIR: target,
      CARGO_BUILD_BUILD_DIR: target,
      HOT_SHEET_BUILD_REVISION: revision,
    },
    binaries = {
      HOTSHEET_SERVER_BIN: cargoDebugBinary(root, 'hotsheet-server', env),
      HOTSHEET_CLI_BIN: cargoDebugBinary(root, 'hotsheet-cli', env),
      HOTSHEET_MIGRATE_BIN: cargoDebugBinary(root, 'hotsheet-migrate', env),
    };
  // A separate target preserves every ordinary artifact while Cargo reuses unchanged inputs.
  // Build once for this file, before either host starts; unrelated suites never pay this cost.
  await execute(
    'cargo',
    [
      'build',
      '--manifest-path',
      resolve(root, 'Cargo.toml'),
      '-p',
      'hotsheet-cli',
      '-p',
      'hotsheet-server',
      '--bins',
      '--features',
      'hotsheet-aitools/test-permission-vault',
    ],
    { cwd: root, env, maxBuffer: 8 * 1024 * 1024 },
  );
  assertServer(binaries.HOTSHEET_SERVER_BIN);
  assertCli(binaries.HOTSHEET_CLI_BIN);
  const result = await execute(binaries.HOTSHEET_SERVER_BIN, ['--revision-status'], {
    env,
    maxBuffer: 64 * 1024,
  });
  if (JSON.parse(result.stdout).build_revision !== revision)
    throw new Error('The alternate fixture did not embed the requested different build revision.');
  return { revision, binaries };
}
