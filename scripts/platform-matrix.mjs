#!/usr/bin/env node
// HS2-31RGRK: the single source of truth for the full-platform workflow's targets.
// `.github/workflows/platforms.yml` runs this in its plan job and expands the two
// matrices it prints. Each target id is a stable job name that HS2-C6P32J keys its
// failure tickets on. Renaming an id orphans those tickets, so add rather than rename.
import { appendFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

// Expanded by bash at run time, so the wrapper works from any working directory.
const linuxTestWrapper = 'dbus-run-session -- bash "$GITHUB_WORKSPACE/.github/scripts/with-secret-service.sh"';

/** The core suite targets, in the order the workflow lists them. */
export const CORE_TARGETS = Object.freeze([
  { target: 'linux-x86_64', os: 'linux', arch: 'x86_64', runner: 'ubuntu-latest', test_wrapper: linuxTestWrapper },
  { target: 'linux-arm64', os: 'linux', arch: 'arm64', runner: 'ubuntu-24.04-arm', test_wrapper: linuxTestWrapper },
  {
    target: 'windows-x86_64',
    os: 'windows',
    arch: 'x86_64',
    runner: 'windows-latest',
    msvc_arch: 'x64',
    vcpkg_triplet: 'x64-windows-static-md',
    vcpkg_host_triplet: 'x64-windows',
    test_wrapper: '',
  },
  {
    target: 'windows-arm64',
    os: 'windows',
    arch: 'arm64',
    runner: 'windows-11-arm',
    msvc_arch: 'arm64',
    vcpkg_triplet: 'arm64-windows-static-md',
    vcpkg_host_triplet: 'arm64-windows',
    test_wrapper: '',
  },
  { target: 'macos-arm64', os: 'macos', arch: 'arm64', runner: 'macos-latest', test_wrapper: '' },
]);

/**
 * The Tauri desktop shell runs as its own target per desktop OS and architecture
 * (maintainer, 2026-11-03: "only done daily"), so a desktop failure stays separate from
 * that OS's core suite. macOS bundles the `.app`; other targets build the shell without an
 * installer until HS2-BYXA4V owns per-architecture installers.
 */
export const TAURI_TARGETS = Object.freeze(
  CORE_TARGETS.map((core) => ({
    ...core,
    target: `tauri-${core.target}`,
    core_target: core.target,
    bundle_args: core.os === 'macos' ? '--bundles app' : '--no-bundle',
  })),
);

/**
 * HS2-6CVSWX: the full Playwright suite (1,869 tests) ran past its 180-minute step on both
 * macos-arm64 and linux-arm64 at two workers in run 48403717260. Each core target now runs it in
 * this many duration-balanced shard jobs (the HS2-ZZ17V8 planner), after the core job builds the
 * fixture binaries once and hands them over as an artifact.
 */
export const BROWSER_SHARDS = 4;

/**
 * HS2-1G56ZD: scheduled runs 49857552619, 50061450671 and 50299252654 lost one to three macOS
 * arm64 shards that never acquired a hosted runner when all four asked at once. The plan emits
 * the macOS shards as their own matrix, which platforms.yml runs at most this many at a time;
 * Linux and Windows shards stay fully parallel.
 */
export const MACOS_BROWSER_MAX_PARALLEL = 2;

/** One browser-suite shard job per selected core target and shard. */
export function browserShards(core) {
  return core.flatMap((entry) =>
    Array.from({ length: BROWSER_SHARDS }, (_, index) => ({
      target: entry.target,
      os: entry.os,
      runner: entry.runner,
      test_wrapper: entry.test_wrapper,
      shard: index + 1,
      total: BROWSER_SHARDS,
    })),
  );
}

// HS2-TNV95E: a focused test on an Intel VM, outside the scheduled and release groups.
const INTEL_GPU_TARGET = Object.freeze({ target: 'macos-intel-gpu', runner: 'macos-26-intel' });
const DEFAULT_IDS = [...CORE_TARGETS, ...TAURI_TARGETS].map((entry) => entry.target);
const NAMED_IDS = [...DEFAULT_IDS, INTEL_GPU_TARGET.target];

/**
 * Selects targets from a comma or whitespace separated list. `all` (or an empty selection,
 * as on a schedule) selects the default targets; `core` and `tauri` select a whole group.
 * The focused Intel GPU target is selected only by its id.
 */
export function selectTargets(selection = 'all') {
  const tokens = String(selection ?? '')
    .split(/[\s,]+/)
    .map((token) => token.trim())
    .filter(Boolean);
  const wanted = new Set();
  for (const token of tokens.length === 0 ? ['all'] : tokens) {
    if (token === 'all') DEFAULT_IDS.forEach((id) => wanted.add(id));
    else if (token === 'core') CORE_TARGETS.forEach(({ target }) => wanted.add(target));
    else if (token === 'tauri') TAURI_TARGETS.forEach(({ target }) => wanted.add(target));
    else if (NAMED_IDS.includes(token)) wanted.add(token);
    else
      throw new Error(`Unknown platform target "${token}". Use all, core, tauri, or one of: ${NAMED_IDS.join(', ')}`);
  }
  const core = CORE_TARGETS.filter(({ target }) => wanted.has(target));
  const tauri = TAURI_TARGETS.filter(({ target }) => wanted.has(target));
  const intelGpu = wanted.has(INTEL_GPU_TARGET.target) ? [INTEL_GPU_TARGET] : [];
  return { core, tauri, intelGpu };
}

/** The `GITHUB_OUTPUT` lines for the plan job. An empty group is skipped, never an empty matrix. */
export function planOutputs(selection) {
  const { core, tauri, intelGpu } = selectTargets(selection);
  return [
    `core=${JSON.stringify({ include: core })}`,
    `has_core=${core.length > 0}`,
    `browsers=${JSON.stringify({ include: browserShards(core.filter(({ os }) => os !== 'macos')) })}`,
    `has_browsers=${core.some(({ os }) => os !== 'macos')}`,
    `browsers_macos=${JSON.stringify({ include: browserShards(core.filter(({ os }) => os === 'macos')) })}`,
    `has_browsers_macos=${core.some(({ os }) => os === 'macos')}`,
    `browser_shards=${BROWSER_SHARDS}`,
    `tauri=${JSON.stringify({ include: tauri })}`,
    `has_tauri=${tauri.length > 0}`,
    `intel_gpu=${JSON.stringify({ include: intelGpu })}`,
    `has_intel_gpu=${intelGpu.length > 0}`,
  ];
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const args = process.argv.slice(2);
  const index = args.indexOf('--targets');
  const selection = index >= 0 ? (args[index + 1] ?? '') : 'all';
  try {
    const lines = planOutputs(selection);
    const output = process.env.GITHUB_OUTPUT;
    if (output) appendFileSync(output, `${lines.join('\n')}\n`);
    for (const line of lines) console.log(line);
  } catch (error) {
    console.error(`::error::${error.message}`);
    process.exit(1);
  }
}
