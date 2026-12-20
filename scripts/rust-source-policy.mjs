#!/usr/bin/env node
// HS2-VDYCMQ: run the existing std-only Rust policy assertions without building Cargo dependencies.
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { inventoryProblems, WORKSPACE_SOURCE_POLICIES } from './rust-workspace-policies.mjs';

const policies = new Map([
  [
    'one-path-spelling',
    ['hotsheet-sync', 'one_path_spelling', 'hs2_ecj188_no_canonicalize_outside_the_shared_path_helper'],
  ],
  [
    'workspace-bin-snapshot',
    [
      'hotsheet-cli',
      'workspace_bin_policy/stable_snapshot',
      'hs2_4tctew_tests_spawn_workspace_binaries_only_through_the_stable_snapshot',
    ],
  ],
  [
    'ticketing-git-execution',
    [
      'hotsheet-ticketing',
      'no_bare_git_spawn',
      'hs2_bzd7q4_git_runners_go_through_the_one_error_preserving_helper',
    ],
  ],
  [
    'scrubbed-process-launch',
    [
      'hotsheet-ticketing',
      'no_bare_git_spawn',
      'launching_crates_start_processes_through_the_scrubbed_launch_constructor',
    ],
  ],
]);
// HS2-ZC8BNC: `--workspace-scans` runs every listed whole-workspace scanner target in full.
const workspaceScans = process.argv[2] === '--workspace-scans';
if (workspaceScans) {
  for (const [crate, target] of WORKSPACE_SOURCE_POLICIES) policies.set(`${crate}/${target}`, [crate, target, null]);
}
const names = workspaceScans
  ? WORKSPACE_SOURCE_POLICIES.map(([crate, target]) => `${crate}/${target}`)
  : process.argv.slice(2);
if (!names.length || names.some((name) => !policies.has(name))) {
  console.error(`Usage: node scripts/rust-source-policy.mjs <${[...policies.keys()].join('|')}> [...]`);
  process.exitCode = 2;
} else if (workspaceScans && inventoryProblems(resolve(fileURLToPath(new URL('..', import.meta.url)))).length) {
  for (const problem of inventoryProblems(resolve(fileURLToPath(new URL('..', import.meta.url)))))
    console.error(`HS2-ZC8BNC: ${problem}`);
  process.exitCode = 1;
} else {
  const repo = resolve(fileURLToPath(new URL('..', import.meta.url)));
  const scratch = mkdtempSync(join(tmpdir(), 'hs2-rust-source-policy-'));
  try {
    for (const name of names) {
      const [crate, target, test] = policies.get(name);
      const manifestDir = join(repo, 'crates', crate);
      const executable = basename(target);
      const binary = join(scratch, process.platform === 'win32' ? `${executable}.exe` : executable);
      const build = spawnSync(
        'rustc',
        ['--edition=2024', '--test', join(manifestDir, 'tests', `${target}.rs`), '-o', binary],
        { cwd: repo, env: { ...process.env, CARGO_MANIFEST_DIR: manifestDir }, stdio: 'inherit' },
      );
      if (build.error) throw build.error;
      if (build.status !== 0) {
        process.exitCode = build.status ?? 1;
        break;
      }
      if (test !== null) {
        const listed = spawnSync(binary, ['--list', '--exact', test], { cwd: repo, encoding: 'utf8' });
        if (listed.error) throw listed.error;
        if (listed.status !== 0 || !listed.stdout.split(/\r?\n/u).includes(`${test}: test`)) {
          throw new Error(`Required Rust source policy test is unavailable: ${test}`);
        }
      }
      const result = spawnSync(binary, test === null ? ['-q'] : ['--exact', test], { cwd: repo, stdio: 'inherit' });
      if (result.error) throw result.error;
      if (result.status !== 0) {
        process.exitCode = result.status ?? 1;
        break;
      }
    }
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}
