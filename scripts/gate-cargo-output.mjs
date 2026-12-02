import { spawnSync } from 'node:child_process';
import { mkdirSync, readFileSync, readdirSync, realpathSync, writeFileSync } from 'node:fs';
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from 'node:path';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { TARGET_DIR as windowsTargetDir } from './windows-cfg-check.mjs';

const OWNER_FILE = '.hotsheet-gate-cargo-owner.json';
const VERSION = 1;
const WORKSPACE_COMMAND =
  /^(?:cargo (?:build|check|clippy|nextest|test)\b|npm run test:(?:coverage|fixtures|unit)\b|npx playwright test\b|node scripts\/perf-ticketing\.mjs\b)/;

function canonicalPath(path) {
  try {
    return realpathSync.native(path);
  } catch (error) {
    if (error.code !== 'ENOENT' || dirname(path) === path) throw error;
    return join(canonicalPath(dirname(path)), basename(path));
  }
}

function contains(root, directory) {
  const path = relative(root, directory);
  return path === '' || (path !== '..' && !path.startsWith(`..${sep}`) && !isAbsolute(path));
}

function checkoutRoots(repo) {
  const result = spawnSync('git', ['worktree', 'list', '--porcelain', '-z'], {
    cwd: repo,
    env: withoutGitRepositoryEnv(process.env),
    encoding: 'utf8',
  });
  if (result.status !== 0) throw new Error('HS2-XTEMXF: unable to identify the registered Git worktrees.');
  return result.stdout
    .split('\0')
    .filter((entry) => entry.startsWith('worktree '))
    .map((entry) => canonicalPath(entry.slice('worktree '.length)))
    .sort((a, b) => b.length - a.length);
}

function cargoKind(stage) {
  if (stage.command === 'cargo lint') return 'lint';
  if (stage.command === 'node scripts/windows-cfg-check.mjs' && process.platform !== 'win32') return 'windows';
  return WORKSPACE_COMMAND.test(stage.command) ? 'workspace' : null;
}

function cargoMetadata(repo, kind) {
  const args = ['--format-version', '1', '--no-deps', '--locked', '--offline'];
  let command = 'exec cargo metadata "$@"';
  if (kind === 'lint') args.push('--config', 'build.target-dir="target/clippy"');
  if (kind === 'windows') {
    // Its C stubs must have isolated intermediate output as well as an isolated final target.
    command = 'export CARGO_TARGET_DIR="$1" CARGO_BUILD_BUILD_DIR="$1"; shift; exec cargo metadata "$@"';
    args.unshift(join(repo, windowsTargetDir));
  }
  const result = spawnSync('zsh', ['-ic', command, 'hotsheet-cargo-metadata', ...args], {
    cwd: repo,
    env: withoutGitRepositoryEnv(process.env),
    encoding: 'utf8',
    maxBuffer: 8 * 1024 * 1024,
  });
  if (result.status === 0) {
    // Interactive shells may print a session banner before Cargo's one-line JSON.
    for (const line of result.stdout.split('\n').filter((value) => value.startsWith('{'))) {
      try {
        const metadata = JSON.parse(line);
        if (metadata.version === 1) return metadata;
      } catch {
        // Continue to Cargo's metadata line.
      }
    }
  }
  throw new Error(`HS2-XTEMXF: unable to resolve the effective Cargo output paths for ${kind}.`);
}

function ownerFile(directory) {
  try {
    const binding = JSON.parse(readFileSync(join(directory, OWNER_FILE), 'utf8'));
    return binding && typeof binding === 'object' ? binding : {};
  } catch (error) {
    if (error.code === 'ENOENT') return null;
    return {};
  }
}

function populated(directory) {
  try {
    return readdirSync(directory).length > 0;
  } catch (error) {
    if (error.code === 'ENOENT') return false;
    throw error;
  }
}

export function cargoGateOutputs(repo, { metadata = cargoMetadata } = {}) {
  const checkout = canonicalPath(resolve(repo));
  const ordinaryPaths = new Set([
    join(checkout, 'target'),
    join(checkout, 'target/clippy'),
    join(checkout, windowsTargetDir),
  ]);
  const stages = new Map();
  let worktrees;

  function forStage(stage) {
    const kind = cargoKind(stage);
    if (!kind) return null;
    if (!stages.has(kind)) {
      const { workspace_root: workspace, target_directory: target, build_directory: build } = metadata(repo, kind);
      if (![workspace, target, build].every((path) => typeof path === 'string' && isAbsolute(path)))
        throw new Error('HS2-XTEMXF: Cargo metadata omitted the workspace, target, or intermediate build path.');
      if (canonicalPath(workspace) !== checkout)
        throw new Error('HS2-XTEMXF: Cargo resolved a different workspace than this checkout.');
      stages.set(kind, { version: VERSION, checkout, target: canonicalPath(target), build: canonicalPath(build) });
    }
    return stages.get(kind);
  }

  const directories = (checks) =>
    [...new Set(checks.flatMap(({ cargoOutput }) => (cargoOutput ? [cargoOutput.target, cargoOutput.build] : [])))].sort(
      (a, b) => a.length - b.length,
    );
  const owner = (directory) => ({ version: VERSION, checkout, directory });
  const matches = (binding, directory) =>
    binding.version === VERSION && binding.checkout === checkout && binding.directory === directory;

  function status(directory) {
    worktrees ??= checkoutRoots(repo);
    if (canonicalPath(directory) !== directory) return 'path changed';
    const worktree = worktrees.find((root) => contains(root, directory));
    if (worktree && worktree !== checkout) return 'foreign worktree';
    if (contains(directory, checkout)) return 'contains the checkout';
    const binding = ownerFile(directory);
    if (binding && !matches(binding, directory)) return 'foreign or invalid owner';
    for (let path = dirname(directory); ; path = dirname(path)) {
      const ancestor = ownerFile(path);
      if (ancestor && !matches(ancestor, path)) return 'foreign or invalid owner';
      if (dirname(path) === path) break;
    }
    if (binding) return 'owned';
    if (ordinaryPaths.has(directory)) return 'ordinary worktree output';
    return populated(directory) ? 'populated without an owner' : 'fresh';
  }

  function inspect(checks) {
    return directories(checks).map((directory) => ({ directory, status: status(directory) }));
  }

  function assertOwned(checks, { initialize = false } = {}) {
    const expected = directories(checks);
    const refuse = (directory, state) => {
      throw new Error(`HS2-XTEMXF: Cargo output ${directory} is ${state}. Use an empty target owned by this worktree.`);
    };
    for (const directory of expected) {
      const state = status(directory);
      if (state === 'owned') continue;
      if (!initialize || (state !== 'fresh' && state !== 'ordinary worktree output')) refuse(directory, state);
    }
    for (const directory of expected) {
      if (status(directory) === 'owned') continue;
      const state = status(directory);
      if (state !== 'fresh' && state !== 'ordinary worktree output') refuse(directory, state);
      mkdirSync(directory, { recursive: true });
      try {
        writeFileSync(join(directory, OWNER_FILE), `${JSON.stringify(owner(directory))}\n`, { flag: 'wx' });
      } catch (error) {
        if (error.code !== 'EEXIST') throw error;
      }
      const after = status(directory);
      if (after !== 'owned') refuse(directory, after);
    }
    for (const directory of expected) {
      const state = status(directory);
      if (state !== 'owned') refuse(directory, state);
    }
  }

  return { forStage, inspect, assertOwned };
}
