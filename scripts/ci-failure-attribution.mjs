#!/usr/bin/env node
// HS2-HAHX20: best-effort attribution of a red batch CI run to the batch's source tickets.
//
//   node scripts/ci-failure-attribution.mjs --manifest <batch.json> --store <ticket-store>
//        (--run <github-run-id> | --log <failed-log> [--earlier-log <file>]... [--report <file>]... --run-id <id>)
//        [--coverage <per-test lcov>]...
//        [--project <checkout>] [--dry-run] [--cli <hotsheet-cli>] [--actor-role <role> --actor-id <id>]
//
// It parses the failed CI output (scripts/ci-failure-parse.mjs), ranks the batch's tickets for each
// distinct failure, and files one follow-up bug per failure with typed follow-up links and a back-link
// note on each suspect. Every write is idempotent by run and failure identity, so a re-run reuses and
// repairs what an earlier run filed. A failure that cleared on re-run is flaky: it gets no attributed
// follow-up, only the flake bug docs/test-quarantine.md requires (reused across runs). `--dry-run`
// prints the proposals and writes nothing. docs/33-ci-failure-attribution.md describes the contract.
import { createHash } from 'node:crypto';
import { existsSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, posix, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { command } from './ci-completion-proposal.mjs';
import { combineAttempts, identity, parseLog, parseReport } from './ci-failure-parse.mjs';
import { exerciseIndexForRepo } from './gate-browser-exercise.mjs';

export const TAG = 'ci-failure-attribution';
export const FLAKY_TAG = 'flaky-test';
export const MARKER = 'ci-failure-attribution:';
/** Signal weights, strongest first. Confidence is a suspect's weight over max(1, the suspects' total). */
export const SIGNALS = {
  failure_file_changed: 0.9,
  imports_changed: 0.6,
  exercised_by_spec: 0.6,
  covers_changed: 0.55,
  module_uses_changed: 0.5,
  same_crate: 0.45,
  crate_dependency: 0.3,
  area_owner: 0.2,
  no_signal: 0.1,
};
const SHA = /^[0-9a-f]{40}$/i;
const SLUG = /\b([A-Z][A-Z0-9]*-[A-Z0-9]{6,})\b/;
const hash = (value) => createHash('sha256').update(value).digest('hex');

// ---------------------------------------------------------------------------------------------
// Batch manifest

/**
 * The batch manifest batch mode writes (HS2-9G0M3V). Changed files are optional per ticket; without
 * them they are read from the shipping commits.
 */
export function validateManifest(manifest) {
  if (manifest?.version !== 1) throw new Error('manifest version must be 1');
  if (typeof manifest.batch_id !== 'string' || !manifest.batch_id) throw new Error('manifest needs a batch_id');
  if (!Array.isArray(manifest.tickets) || !manifest.tickets.length)
    throw new Error('manifest needs at least one ticket');
  for (const [index, entry] of manifest.tickets.entries()) {
    const where = `manifest ticket ${index + 1}`;
    const { project_id: projectId, connection_id: connectionId, native_id: nativeId } = entry.ticket ?? {};
    if (!connectionId || !nativeId) throw new Error(`${where} needs a qualified ticket (connection_id, native_id)`);
    if (!projectId && !manifest.project_id) throw new Error(`${where} needs a project_id (or a manifest project_id)`);
    if (typeof entry.slug !== 'string' || !entry.slug) throw new Error(`${where} needs a slug`);
    for (const field of ['source_commits', 'shipping_commits'])
      if (!Array.isArray(entry[field]) || entry[field].some((sha) => !SHA.test(sha)))
        throw new Error(`${where} needs full ${field}`);
    if (entry.changed_files !== undefined && !Array.isArray(entry.changed_files))
      throw new Error(`${where} changed_files must be a list`);
  }
  return manifest;
}

/** The files a batch ticket changed: declared, or the union over its shipping commits. */
export function changedFiles(entry, { project, run = command } = {}) {
  if (entry.changed_files) return [...new Set(entry.changed_files)].sort();
  const files = new Set();
  for (const sha of entry.shipping_commits) {
    const result = run('git', ['diff-tree', '--no-commit-id', '--name-only', '-r', '-m', '--root', sha], project);
    if (result.status !== 0) throw new Error(`cannot read the files of ${sha}: ${result.stderr?.trim() ?? ''}`);
    for (const file of result.stdout.split('\n')) if (file.trim()) files.add(file.trim());
  }
  return [...files].sort();
}

// ---------------------------------------------------------------------------------------------
// Repository view: file set, reads, the import graph, and the browser exercise index.

export function repoView(project, { run = command } = {}) {
  const listed = run('git', ['ls-files'], project);
  if (listed.status !== 0) throw new Error(`git ls-files failed in ${project}`);
  const files = new Set(listed.stdout.split('\n').filter(Boolean));
  const cache = new Map();
  return {
    files,
    read(path) {
      if (!cache.has(path)) {
        try {
          cache.set(path, readFileSync(join(project, path), 'utf8'));
        } catch {
          cache.set(path, null);
        }
      }
      return cache.get(path);
    },
    exercise: (changes) => exerciseIndexForRepo(project, changes),
  };
}

const PACKAGES = ['clients/web', 'migrator', 'spikes/kerf-webawesome'];

/** A repository path for a printed path: exact, under a package root, or the longest known suffix. */
export function resolvePath(token, files, prefixes = ['', ...PACKAGES]) {
  if (!token) return null;
  const clean = token
    .replace(/^file:\/\//, '')
    .replace(/^\.\//, '')
    .replace(/:\d+(?::\d+)?$/, '');
  for (const prefix of prefixes) {
    const candidate = prefix ? `${prefix}/${clean}` : clean;
    if (files.has(candidate)) return candidate;
  }
  if (clean.startsWith('/')) {
    let best = null;
    for (const file of files) if (clean.endsWith(`/${file}`) && (!best || file.length > best.length)) best = file;
    return best;
  }
  return null;
}

/** Candidate source files for a nextest test id (`<binary-id> <test path>`). */
export function nextestFiles(test, files) {
  const [binary = '', path = ''] = test.split(' ');
  const [crate, target] = binary.split('::');
  const root = `crates/${crate}`;
  const found = [];
  if (target && !target.startsWith('bin/')) {
    for (const candidate of [`${root}/tests/${target}.rs`, `${root}/tests/${target}/main.rs`])
      if (files.has(candidate)) found.push(candidate);
    return found;
  }
  const modules = path.split('::').slice(0, -1);
  const base = target?.startsWith('bin/') ? `${root}/src/bin/${target.slice(4)}` : `${root}/src`;
  // The deepest module path that names a file wins; `tests` modules may be their own file, either
  // `foo/tests.rs` or a `#[path]` sibling `foo_tests.rs` (HS2-73RY95), named with the module it tests.
  for (let depth = modules.length; depth > 0; depth -= 1) {
    const stem = `${base}/${modules.slice(0, depth).join('/')}`;
    const hit = [`${stem}.rs`, `${stem}/mod.rs`].find((candidate) => files.has(candidate));
    if (hit) return [hit];
    if (depth > 1 && modules[depth - 1] === 'tests') {
      const parent = `${base}/${modules.slice(0, depth - 1).join('/')}`;
      const sibling = `${parent}_tests.rs`;
      if (files.has(sibling)) {
        const tested = [`${parent}.rs`, `${parent}/mod.rs`].find((candidate) => files.has(candidate));
        return tested ? [sibling, tested] : [sibling];
      }
    }
  }
  const entry = [`${base}.rs`, `${base}/main.rs`, `${root}/src/lib.rs`, `${root}/src/main.rs`].find((candidate) =>
    files.has(candidate),
  );
  return entry ? [entry] : [];
}

/** Repository files a failure names, and the printed paths that match no repository file. */
export function failureFiles(failure, files) {
  const resolved = new Set();
  const unknown = [];
  const prefixes = (() => {
    if (failure.framework === 'playwright') return ['clients/web', ''];
    if (
      failure.framework === 'vitest' ||
      failure.framework === 'tsc' ||
      failure.framework === 'eslint' ||
      failure.framework === 'prettier'
    ) {
      const hint = `${failure.job} ${failure.step}`;
      const preferred = PACKAGES.find((pkg) =>
        new RegExp(pkg.split('/').at(-1).replace('kerf-webawesome', 'spike|kerf'), 'i').test(hint),
      );
      return preferred ? [preferred, '', ...PACKAGES.filter((pkg) => pkg !== preferred)] : ['', ...PACKAGES];
    }
    return ['', ...PACKAGES];
  })();
  const tokens = [failure.file, ...(failure.locations ?? [])].filter(Boolean);
  for (const token of tokens) {
    const hit = resolvePath(token, files, prefixes);
    if (hit) resolved.add(hit);
    else unknown.push(token);
  }
  if (failure.framework === 'nextest' && failure.test)
    for (const file of nextestFiles(failure.test, files)) resolved.add(file);
  return { files: [...resolved].sort(), unknown };
}

export const crateOf = (path) => /^crates\/([^/]+)\//.exec(path ?? '')?.[1] ?? null;

/** The repository area that owns a path: a crate, a package, or a top-level directory. */
export function areaOf(path) {
  const crate = crateOf(path);
  if (crate) return `crates/${crate}`;
  const pkg = PACKAGES.find((root) => path === root || path.startsWith(`${root}/`));
  if (pkg) return pkg;
  return path.includes('/') ? path.split('/')[0] : '.';
}

/** The area a failure belongs to when it names no file: from the job and step names. */
export function jobAreas(failure) {
  const text = `${failure.job} ${failure.step}`;
  if (/migrator/i.test(text)) return ['migrator'];
  if (/spike|kerf.webawesome/i.test(text)) return ['spikes/kerf-webawesome'];
  if (/playwright|browser|chromium|webkit|web client|\bweb\b/i.test(text)) return ['clients/web'];
  if (/clippy|\bfmt\b|rust|cargo|nextest|\btest\b/i.test(text)) return ['crates'];
  return [];
}

/** Path crates each crate depends on (transitively), from `crates/<name>/Cargo.toml`. */
export function crateDependencies(repo) {
  const manifests = [...repo.files]
    .map((file) => [/^crates\/([^/]+)\/Cargo\.toml$/.exec(file)?.[1], file])
    .filter(([crate]) => crate);
  const known = new Set(manifests.map(([crate]) => crate));
  const direct = new Map();
  for (const [crate, file] of manifests) {
    const text = repo.read(file) ?? '';
    const names = [...text.matchAll(/^([A-Za-z0-9_-]+?)(?:\.workspace)?\s*=/gm)].map((match) => match[1]);
    direct.set(crate, new Set(names.filter((name) => name !== crate && known.has(name))));
  }
  const closure = new Map();
  const walk = (crate, seen = new Set()) => {
    for (const dep of direct.get(crate) ?? [])
      if (!seen.has(dep)) {
        seen.add(dep);
        walk(dep, seen);
      }
    return seen;
  };
  for (const crate of direct.keys()) closure.set(crate, walk(crate));
  return closure;
}

// Static imports, re-exports and dynamic import(); type-only imports never run (as in HS2-N7EY18).
const IMPORT =
  /(?:^|[;\s])(?:import|export)\s+(?!type\s)(?:[\w*{}\s,$]+?\s+from\s+)?['"](\.{1,2}\/[^'"]+)['"]|\bimport\(\s*['"](\.{1,2}\/[^'"]+)['"]\s*\)/g;
const SCRIPT = /\.(?:[cm]?[jt]sx?)$/;
export const IMPORT_CLOSURE_LIMIT = 4000;

/** Repository files a script's relative runtime imports reach, transitively. */
export function importClosure(file, repo) {
  const seen = new Set();
  const queue = [file];
  while (queue.length && seen.size < IMPORT_CLOSURE_LIMIT) {
    const current = queue.shift();
    const text = repo.read(current);
    if (!text) continue;
    for (const match of text.matchAll(IMPORT)) {
      const base = posix.normalize(posix.join(posix.dirname(current), match[1] ?? match[2]));
      const candidates = [
        base,
        `${base}.ts`,
        `${base}.tsx`,
        `${base}.mjs`,
        `${base}.js`,
        base.replace(/\.js$/, '.ts'),
        base.replace(/\.js$/, '.tsx'),
        `${base}/index.ts`,
        `${base}/index.tsx`,
        `${base}/index.mjs`,
        `${base}/index.js`,
      ];
      const hit = candidates.find((candidate) => repo.files.has(candidate));
      if (hit && !seen.has(hit) && hit !== file) {
        seen.add(hit);
        if (SCRIPT.test(hit)) queue.push(hit);
      }
    }
  }
  return seen;
}

// HS2-73RY95: Rust module paths. `crate::`, `super::`, `self::` and the crate's own name (from its
// integration tests), in `use` items, brace groups included, and in expressions, name module files.
// Uses are direct: the failing file's, and those of the module it tests (its `super`), never chained
// through the crate. The graph stays inside the failing crate (other crates are `crate_dependency`),
// and crate roots are excluded, so the signal points at a module rather than the whole crate.
const RUST_PATH = /\b(crate|super|self|[a-z][a-z0-9_]*)((?:::[A-Za-z_][A-Za-z0-9_]*)*)(?:::(\*|\{([^{}]*)\}))?/g;
const PATH_MOD = /#\[path\s*=\s*"([^"]+)"\]\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_]\w*)\s*;/g;

/** The module path of a crate source file by its location, or null outside `src/`. */
function rustModule(file) {
  const match = /^crates\/([^/]+)\/src\/(.+)\.rs$/.exec(file);
  if (!match) return null;
  const parts = match[2].split('/');
  if (parts.at(-1) === 'mod') parts.pop();
  if (parts.length === 1 && (parts[0] === 'lib' || parts[0] === 'main')) return { crate: match[1], path: [] };
  return { crate: match[1], path: parts };
}

/** `#[path = "…"] mod name;` targets in one crate's sources: file → declaring file and module name. */
function pathDeclarations(crate, repo) {
  const declared = new Map();
  for (const file of repo.files) {
    if (!file.startsWith(`crates/${crate}/src/`) || !file.endsWith('.rs')) continue;
    const text = repo.read(file);
    if (!text?.includes('#[path')) continue;
    for (const [, target, name] of text.matchAll(PATH_MOD)) {
      declared.set(posix.normalize(posix.join(posix.dirname(file), target)), { declarer: file, name });
    }
  }
  return declared;
}

/** A file's module path, following `#[path]` declarations (a `foo_tests.rs` is `foo::tests`). */
function moduleOf(file, declared, depth = 0) {
  const by = declared.get(file);
  if (by && depth < 16) {
    const parent = moduleOf(by.declarer, declared, depth + 1);
    if (parent) return { crate: parent.crate, path: [...parent.path, by.name] };
  }
  return rustModule(file);
}

/** The module file a module path names, or its deepest named ancestor; never the crate root. */
function rustModuleFile(crate, segments, files) {
  for (let depth = segments.length; depth > 0; depth -= 1) {
    const stem = `crates/${crate}/src/${segments.slice(0, depth).join('/')}`;
    const hit = [`${stem}.rs`, `${stem}/mod.rs`].find((candidate) => files.has(candidate));
    if (hit) return hit;
  }
  return null;
}

/** Workspace crates by their Rust name (`hotsheet-core` is `hotsheet_core`). */
function workspaceCrates(files) {
  const crates = new Map();
  for (const file of files) {
    const crate = /^crates\/([^/]+)\/Cargo\.toml$/.exec(file)?.[1];
    if (crate) crates.set(crate.replaceAll('-', '_'), crate);
  }
  return crates;
}

/** Module files of its own crate that a Rust source file, or the module it tests, uses directly. */
export function rustModuleClosure(file, repo, crates = workspaceCrates(repo.files), declared = null) {
  const home = crateOf(file);
  const seen = new Set();
  if (!home) return seen;
  declared ??= pathDeclarations(home, repo);
  const expand = [file];
  const expanded = new Set();
  while (expand.length) {
    const current = expand.shift();
    if (expanded.has(current)) continue;
    expanded.add(current);
    const text = repo.read(current);
    if (!text) continue;
    // An integration test is its own crate: `crate::` there names nothing in the crate under test.
    const own = moduleOf(current, declared);
    for (const match of text.matchAll(RUST_PATH)) {
      const [, head, tail, suffix, group] = match;
      if (!tail && !suffix) continue;
      let base;
      if (head === 'crate') base = own ? [] : null;
      else if (head === 'self') base = own ? own.path : null;
      else if (head === 'super') base = own ? own.path.slice(0, -1) : null;
      else if (crates.get(head) === home) base = [];
      else continue;
      if (base === null) continue;
      const resolved = [...base];
      for (const part of tail.split('::').filter(Boolean)) {
        if (part === 'super') resolved.pop();
        else if (part !== 'self') resolved.push(part);
      }
      const items = (group ?? '')
        .split(',')
        .map((item) => item.trim().split('::')[0])
        .filter((item) => /^[A-Za-z_]\w*$/.test(item) && item !== 'self');
      for (const path of [resolved, ...items.map((item) => [...resolved, item])]) {
        const hit = rustModuleFile(home, path, repo.files);
        if (!hit || hit === file) continue;
        seen.add(hit);
        // The module a tests module sits in is the code under test: its own uses count too.
        if (head === 'super' && current === file) expand.push(hit);
      }
    }
  }
  return seen;
}

// HS2-73RY95: per-test coverage. lcov groups records by test name (`TN:`); a suite-level report has no
// test names, so it cannot say what one failing test covers and is left out of ranking.

/** Per-test covered files from lcov text: test name → repository files with at least one hit line. */
export function parseLcov(text, files, coverage = new Map()) {
  let name = '';
  let source = null;
  let hit = 0;
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (line.startsWith('TN:')) name = line.slice(3).trim();
    else if (line.startsWith('SF:')) {
      source = resolvePath(line.slice(3).trim(), files);
      hit = 0;
    } else if (line.startsWith('DA:')) {
      if (Number(line.slice(3).split(',')[1]) > 0) hit += 1;
    } else if (line === 'end_of_record') {
      if (name && source && hit) {
        const key = resolvePath(name, files) ?? name;
        if (!coverage.has(key)) coverage.set(key, new Set());
        coverage.get(key).add(source);
      }
      source = null;
      hit = 0;
    }
  }
  return coverage;
}

/** The files the failing test covers, from per-test coverage keyed by test file or test id. */
export function coveredFiles(failure, located, coverage) {
  const covered = new Set();
  if (!coverage?.size) return covered;
  const test = failure.test ?? '';
  const keys = [...located.files, test, test.split(' ').slice(1).join(' ')].filter(Boolean);
  for (const key of keys) for (const file of coverage.get(key) ?? []) covered.add(file);
  return covered;
}

// ---------------------------------------------------------------------------------------------
// Ranking

const level = (confidence) => (confidence >= 60 ? 'high' : confidence >= 30 ? 'medium' : 'low');

/** The strongest signal tying one ticket's changes to one failure. */
function bestSignal(failure, located, changes, repo, context) {
  const changed = new Set(changes);
  const hit = located.files.find((file) => changed.has(file));
  if (hit) return { signal: 'failure_file_changed', detail: hit, reason: `changed ${hit}, which the failure names` };
  for (const file of located.files.filter((path) => SCRIPT.test(path))) {
    const reach = context.closure(file);
    const imported = changes.find((path) => reach.has(path));
    if (imported)
      return { signal: 'imports_changed', detail: imported, reason: `changed ${imported}, which ${file} imports` };
  }
  if (failure.framework === 'playwright' && located.files.length) {
    const spec = located.files[0].replace(/^clients\/web\//, '');
    const index = context.exercise(changes);
    const title = (failure.test ?? '').split(' › ').slice(1).join(' › ');
    const exercised =
      index.files.includes(spec) ||
      (spec === 'tests/providers.spec.ts' &&
        (index.providerWhole || index.providerTitles.some((entry) => title.includes(entry)))) ||
      index.demoTitles?.some((entry) => spec === 'tests/ux-demo.spec.ts' && title.includes(entry));
    if (exercised) {
      const source = changes.find((path) => path.startsWith('clients/web/src/')) ?? changes[0];
      return {
        signal: 'exercised_by_spec',
        detail: source,
        reason: `changed ${source}, which ${spec} exercises (HS2-N7EY18 index)`,
      };
    }
  }
  const covered = context.covered(failure, located);
  const coveredChange = changes.find((path) => covered.has(path));
  if (coveredChange) {
    return {
      signal: 'covers_changed',
      detail: coveredChange,
      reason: `changed ${coveredChange}, which the failing test covers`,
    };
  }
  for (const file of located.files.filter((path) => path.endsWith('.rs'))) {
    const reach = context.modules(file);
    const used = changes.find((path) => reach.has(path));
    if (used) return { signal: 'module_uses_changed', detail: used, reason: `changed ${used}, a module ${file} uses` };
  }
  const crates = new Set(located.files.map(crateOf).filter(Boolean));
  if (failure.framework === 'nextest' && failure.binary) crates.add(failure.binary.split('::')[0]);
  for (const crate of crates) {
    const same = changes.find((path) => crateOf(path) === crate);
    if (same) return { signal: 'same_crate', detail: same, reason: `changed ${same} in the failing crate ${crate}` };
  }
  for (const crate of crates) {
    const deps = context.crateDeps().get(crate) ?? new Set();
    const dep = changes.find((path) => deps.has(crateOf(path)));
    if (dep)
      return {
        signal: 'crate_dependency',
        detail: dep,
        reason: `changed ${dep} in ${crateOf(dep)}, a dependency of ${crate}`,
      };
  }
  const areas = located.files.length ? [...new Set(located.files.map(areaOf))] : jobAreas(failure);
  const owned = changes.find((path) =>
    areas.some((area) => areaOf(path) === area || (area === 'crates' && crateOf(path))),
  );
  if (owned)
    return { signal: 'area_owner', detail: owned, reason: `touched the failure's area ${areas.join(', ')} (${owned})` };
  return { signal: 'no_signal', detail: null, reason: 'no change reaches the failure; equally suspect' };
}

/**
 * Ranked suspects for one failure. `tickets` are manifest entries with `changes` resolved; the
 * manifest order (batch order) breaks ties.
 */
export function rankFailure(failure, tickets, repo, context = rankingContext(repo)) {
  const located = failureFiles(failure, repo.files);
  const scored = tickets.map((entry, order) => {
    const best = bestSignal(failure, located, entry.changes, repo, context);
    return { entry, order, ...best, weight: SIGNALS[best.signal] };
  });
  const signalled = scored.filter((suspect) => suspect.signal !== 'no_signal');
  const pool = signalled.length ? signalled : scored;
  const total = pool.reduce((sum, suspect) => sum + suspect.weight, 0);
  const suspects = pool
    .sort((a, b) => b.weight - a.weight || a.order - b.order)
    .map((suspect, rank) => {
      const confidence = Math.round((100 * suspect.weight) / Math.max(1, total));
      return {
        rank: rank + 1,
        slug: suspect.entry.slug,
        ticket: suspect.entry.qualified,
        signal: suspect.signal,
        confidence,
        level: level(confidence),
        reason: suspect.reason,
      };
    });
  let reasoning;
  if (!signalled.length)
    reasoning = `No batch ticket's changes reach the failure's files, imports, crate, or area; all ${tickets.length} tickets are equally suspect.`;
  else {
    const [top] = suspects;
    const tied = suspects.filter((suspect) => suspect.signal === top.signal).map((suspect) => suspect.slug);
    reasoning = `${top.slug} ${top.reason}${tied.length > 1 ? `; tied on ${top.signal} with ${tied.slice(1).join(', ')}` : ''}.`;
  }
  return { files: located.files, unknownFiles: located.unknown, suspects, reasoning };
}

export function rankingContext(repo, { coverage = new Map() } = {}) {
  const closures = new Map();
  const modules = new Map();
  const declarations = new Map();
  const exercises = new Map();
  let deps = null;
  let crates = null;
  return {
    covered: (failure, located) => coveredFiles(failure, located, coverage),
    modules(file) {
      crates ??= workspaceCrates(repo.files);
      const crate = crateOf(file);
      if (crate && !declarations.has(crate)) declarations.set(crate, pathDeclarations(crate, repo));
      if (!modules.has(file))
        modules.set(file, rustModuleClosure(file, repo, crates, declarations.get(crate) ?? new Map()));
      return modules.get(file);
    },
    closure(file) {
      if (!closures.has(file)) closures.set(file, importClosure(file, repo));
      return closures.get(file);
    },
    exercise(changes) {
      const key = changes.join('\n');
      if (!exercises.has(key)) exercises.set(key, repo.exercise(changes));
      return exercises.get(key);
    },
    crateDeps() {
      deps ??= crateDependencies(repo);
      return deps;
    },
  };
}

// ---------------------------------------------------------------------------------------------
// Proposals

/** The idempotency key of an attributed failure (run + identity) or a flaky test (identity only). */
export function failureKey(runId, failure) {
  return hash(`${runId}\n${identity(failure)}`).slice(0, 16);
}
export function flakyKey(failure) {
  return hash(`flaky\n${identity(failure)}`).slice(0, 16);
}

const code = (text) => `\`${String(text).replaceAll('`', "'")}\``;
const cell = (text) => String(text).replaceAll('|', '\\|');
const short = (text, limit = 90) => (text.length > limit ? `${text.slice(0, limit - 1)}…` : text);
const label = (failure) =>
  failure.kind === 'test' ? failure.test : `${failure.framework} in ${failure.job} / ${failure.step}`;
const runLine = (run) =>
  `CI run ${run.url ? `[${run.id}](${run.url})` : code(run.id)}${run.attempt ? `, attempt ${run.attempt}` : ''}${run.headSha ? `, head ${code(run.headSha)}` : ''}`;

export function proposeFailure(failure, ranking, { batchId, run }) {
  const key = failureKey(run.id, failure);
  const lines = [
    'Batch CI failure, attributed best effort by `scripts/ci-failure-attribution.mjs` (HS2-HAHX20). Confirm the cause before acting.',
    '',
    `- **Failure:** ${code(identity(failure))}`,
    `- **Job:** ${code(failure.job || 'report')} / step ${code(failure.step || 'report')}${failure.projects?.length ? ` (${failure.projects.join(', ')})` : ''}`,
    `- **Files:** ${ranking.files.length ? ranking.files.map(code).join(', ') : 'none resolved'}${ranking.unknownFiles.length ? `; not in the repository: ${ranking.unknownFiles.map(code).join(', ')}` : ''}`,
    `- **Batch:** ${code(batchId)}; ${runLine(run)}`,
    `- **Excerpt:** ${code(failure.excerpt || label(failure))}`,
    '',
    '## Suspects',
    '',
    '| Rank | Ticket | Confidence | Signal |',
    '| --- | --- | --- | --- |',
    ...ranking.suspects.map(
      (suspect) =>
        `| ${suspect.rank} | ${suspect.slug} (${code(qualifiedRef(suspect.ticket))}) | ${suspect.confidence}% ${suspect.level} | ${cell(suspect.reason)} |`,
    ),
    '',
    `**Reasoning:** ${ranking.reasoning}`,
    '',
    `${MARKER} ${key}`,
  ];
  return {
    kind: 'failure',
    key,
    identity: identity(failure),
    title: short(`CI failure: ${short(label(failure), 80)} (batch ${batchId})`, 140),
    details: lines.join('\n'),
    tags: [TAG],
    suspects: ranking.suspects,
    files: ranking.files,
    unknownFiles: ranking.unknownFiles,
    reasoning: ranking.reasoning,
    failure: {
      framework: failure.framework,
      kind: failure.kind,
      job: failure.job,
      step: failure.step,
      test: failure.test,
      excerpt: failure.excerpt,
    },
  };
}

export function proposeFlaky(failure, { batchId, run }) {
  const key = flakyKey(failure);
  return {
    kind: 'flaky',
    key,
    identity: identity(failure),
    title: short(`Flaky in CI: ${short(label(failure), 90)}`, 140),
    details: [
      'A CI failure that cleared on re-run (HS2-HAHX20). Per docs/test-quarantine.md a test that needed a retry gets a follow-up for its root cause; it is not attributed to batch tickets.',
      '',
      `- **Test:** ${code(identity(failure))}`,
      `- **First seen:** batch ${code(batchId)}; ${runLine(run)}`,
      `- **Why flaky:** ${failure.reason ?? 'reported flaky by the test runner'}`,
      '',
      // The run suffix lets a re-run of the same CI run recognize this occurrence as recorded.
      `${MARKER} ${key} run ${run.id}`,
    ].join('\n'),
    tags: [TAG, FLAKY_TAG],
    suspects: [],
    occurrence: `Flaky again in batch ${code(batchId)}; ${runLine(run)}.\n\n${MARKER} ${key} run ${run.id}`,
    failure: {
      framework: failure.framework,
      kind: failure.kind,
      job: failure.job,
      step: failure.step,
      test: failure.test,
      excerpt: failure.excerpt,
    },
  };
}

export const qualifiedRef = (ticket) => `@${ticket.project_id}/${ticket.connection_id}:${ticket.native_id}`;

/** Parse, rank and propose for one batch: the pure core batch mode calls. */
export function attribute({ manifest, parsed, run, repo, coverage }) {
  validateManifest(manifest);
  const tickets = manifest.tickets.map((entry) => ({
    ...entry,
    qualified: {
      project_id: entry.ticket.project_id ?? manifest.project_id,
      connection_id: entry.ticket.connection_id,
      native_id: entry.ticket.native_id,
    },
    changes: entry.changes ?? entry.changed_files ?? [],
  }));
  const context = rankingContext(repo, { coverage });
  const seen = new Set();
  const failures = [];
  for (const failure of parsed.failures) {
    const id = identity(failure);
    if (seen.has(id)) continue;
    seen.add(id);
    failures.push(
      proposeFailure(failure, rankFailure(failure, tickets, repo, context), { batchId: manifest.batch_id, run }),
    );
  }
  const flaky = [];
  for (const failure of parsed.flaky) {
    const id = identity(failure);
    if (seen.has(id)) continue;
    seen.add(id);
    flaky.push(proposeFlaky(failure, { batchId: manifest.batch_id, run }));
  }
  return { version: 1, batch_id: manifest.batch_id, run, proposals: [...failures, ...flaky] };
}

// ---------------------------------------------------------------------------------------------
// Filing through hotsheet-cli (provider-neutral: one Hot Sheet store; links route by qualified id)

export function storeConnection(store) {
  return hash(realpathSync(store)).slice(0, 16);
}

function cli(store, args, { run, actor, input }) {
  const full = [
    '-C',
    store,
    ...args,
    ...(actor.role ? ['--actor-role', actor.role] : []),
    ...(actor.id ? ['--actor-id', actor.id] : []),
  ];
  const result = run('hotsheet-cli', full, store, input);
  if (result.status !== 0)
    throw new Error(
      `hotsheet-cli ${args[0]} failed: ${result.stderr?.trim() || result.stdout?.trim() || `exit ${result.status}`}`,
    );
  return result.stdout ?? '';
}
const read = (store, args, run) => {
  const result = run('hotsheet-cli', ['-C', store, ...args], store);
  if (result.status !== 0)
    throw new Error(`hotsheet-cli ${args[0]} failed: ${result.stderr?.trim() || `exit ${result.status}`}`);
  return result.stdout ?? '';
};
const nativeId = (markdown) => /^id: (\S+)$/m.exec(markdown)?.[1] ?? null;

/** The existing follow-up for a key, found by tag and marker so a re-run never files twice. */
function findExisting(store, proposal, run) {
  const listed = read(store, ['ls', '--tag', TAG, '--text', `${MARKER} ${proposal.key}`], run);
  for (const line of listed.split('\n')) {
    const slug = SLUG.exec(line)?.[1];
    if (!slug) continue;
    const shown = read(store, ['show', slug], run);
    const body = shown.split('<!-- hotsheet:body:begin -->')[1]?.split('<!-- hotsheet:body:end -->')[0] ?? '';
    if (body.includes(`${MARKER} ${proposal.key}`)) return { slug, id: nativeId(shown), markdown: shown };
  }
  return null;
}

function backLink(proposal, followUpSlug, suspect) {
  return [
    '## CI failure suspect',
    '',
    `Follow-up ${followUpSlug} records the batch CI failure ${code(proposal.identity)}. This ticket is suspect ${suspect.rank} of ${proposal.suspects.length} at ${suspect.confidence}% (${suspect.level}): ${suspect.reason}. Best-effort attribution (HS2-HAHX20); confirm before acting.`,
    '',
    `${MARKER} ${proposal.key}`,
  ].join('\n');
}

/** File or reuse one proposal, then make sure every link and back-link note exists. */
export function fileProposal(proposal, { store, projectId, connection, run = command, actor = {} }) {
  const outcome = {
    key: proposal.key,
    kind: proposal.kind,
    title: proposal.title,
    links: [],
    notes: [],
    unsupported: [],
  };
  let existing = findExisting(store, proposal, run);
  if (existing) {
    outcome.action = 'existing';
    if (proposal.kind === 'flaky' && !existing.markdown.includes(proposal.occurrence.split('\n').at(-1))) {
      cli(store, ['edit', existing.slug, '--note-file', '-'], { run, actor, input: proposal.occurrence });
      outcome.notes.push(existing.slug);
    }
  } else {
    const args = [
      'new',
      '--title',
      proposal.title,
      '--category',
      'bug',
      '--priority',
      'high',
      '--details',
      proposal.details,
    ];
    for (const tag of proposal.tags) args.push('--tag', tag);
    const created = cli(store, args, { run, actor });
    const slug = SLUG.exec(created)?.[1];
    if (!slug) throw new Error(`hotsheet-cli new printed no ticket slug: ${created.trim()}`);
    const shown = read(store, ['show', slug], run);
    existing = { slug, id: nativeId(shown), markdown: shown };
    outcome.action = 'created';
  }
  outcome.slug = existing.slug;
  for (const suspect of proposal.suspects) {
    if (suspect.ticket.connection_id !== connection) {
      outcome.unsupported.push({
        slug: suspect.slug,
        ticket: suspect.ticket,
        reason: `follow-up links and notes need the suspect's own connection ${suspect.ticket.connection_id}; this store is ${connection}`,
      });
      continue;
    }
    const target = qualifiedRef({
      project_id: projectId ?? suspect.ticket.project_id,
      connection_id: connection,
      native_id: existing.id,
    });
    let shown = read(store, ['show', suspect.ticket.native_id], run);
    const frontmatter = /^---\n([\s\S]*?)\n---/.exec(shown)?.[1] ?? '';
    if (!frontmatter.includes(`native_id: ${existing.id}`)) {
      cli(store, ['link-follow-up', suspect.ticket.native_id, target], { run, actor });
      shown = read(store, ['show', suspect.ticket.native_id], run);
    }
    outcome.links.push(suspect.slug);
    const notes = shown.split('<!-- hotsheet:notes:begin -->')[1] ?? '';
    if (!notes.includes(`${MARKER} ${proposal.key}`)) {
      cli(store, ['edit', suspect.ticket.native_id, '--note-file', '-'], {
        run,
        actor,
        input: backLink(proposal, existing.slug, suspect),
      });
      outcome.notes.push(suspect.slug);
    }
  }
  return outcome;
}

export function fileAll(result, { store, projectId, run = command, actor = {} }) {
  const connection = storeConnection(store);
  return result.proposals.map((proposal) => fileProposal(proposal, { store, projectId, connection, run, actor }));
}

// ---------------------------------------------------------------------------------------------
// CI inputs

/** Parse the failed output of a GitHub Actions run through `gh`, comparing attempts for flakes. */
// HS2-WJFE7P: the coverage job of a red run uploads per-test lcov of its failing Rust tests under this name
// (scripts/failing-test-coverage.mjs). Green runs, and runs from before it existed, have none.
export const FAILING_COVERAGE_ARTIFACT = 'failing-test-coverage-lcov';

/** The per-test lcov texts a run uploaded, or none when the run has no such artifact. */
export function fetchRunCoverage(
  runId,
  { project, run = command, scratch = () => mkdtempSync(join(tmpdir(), 'hs2-attribution-coverage-')) } = {},
) {
  const directory = scratch();
  try {
    const downloaded = run(
      'gh',
      ['run', 'download', String(runId), '--name', FAILING_COVERAGE_ARTIFACT, '--dir', directory],
      project,
    );
    if (downloaded.status !== 0 || !existsSync(directory)) return [];
    return readdirSync(directory)
      .filter((name) => name.endsWith('.lcov'))
      .sort()
      .map((name) => readFileSync(join(directory, name), 'utf8'));
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

export function fetchRun(runId, { project, run = command, scratch } = {}) {
  const viewed = run(
    'gh',
    ['run', 'view', String(runId), '--json', 'databaseId,attempt,conclusion,status,headSha,url'],
    project,
  );
  if (viewed.status !== 0) throw new Error(`gh run view ${runId} failed: ${viewed.stderr?.trim() ?? ''}`);
  const info = JSON.parse(viewed.stdout);
  if (info.status !== 'completed') throw new Error(`run ${runId} is ${info.status}; attribute it after CI completes`);
  const attempts = Math.max(1, Number(info.attempt) || 1);
  const log = (attempt) => {
    const result = run('gh', ['run', 'view', String(runId), '--attempt', String(attempt), '--log-failed'], project);
    if (result.status !== 0)
      throw new Error(`gh run view ${runId} --attempt ${attempt} --log-failed failed: ${result.stderr?.trim() ?? ''}`);
    return parseLog(result.stdout);
  };
  const earlier = [];
  for (let attempt = 1; attempt < attempts; attempt += 1) earlier.push(log(attempt));
  const latest = info.conclusion === 'success' ? { failures: [], flaky: [] } : log(attempts);
  return {
    run: {
      id: String(info.databaseId ?? runId),
      url: info.url ?? null,
      attempt: attempts,
      headSha: info.headSha ?? null,
      conclusion: info.conclusion,
    },
    parsed: combineAttempts(latest, earlier),
    coverage: info.conclusion === 'success' ? [] : fetchRunCoverage(runId, { project, run, scratch }),
  };
}

/** Qualify a test-root-relative report file with the same spelling as Playwright's job log. */
function resolvePlaywrightReportFile(file, rootDir, files) {
  if (typeof file !== 'string' || typeof rootDir !== 'string') return file;
  const root = rootDir.replaceAll('\\', '/').replace(/\/+$/, '');
  if (root !== 'clients/web/tests' && !root.endsWith('/clients/web/tests')) return file;
  const relative = file.replaceAll('\\', '/');
  if (relative.split('/').some((part) => !part || part === '.' || part === '..')) return file;
  // Preserve qualified paths and do not infer paths by basename from unknown roots.
  if (resolvePath(relative, files, ['clients/web', ''])) return file;
  const spec = `tests/${relative}`;
  return files.has(`clients/web/${spec}`) ? spec : file;
}

/** Parse saved logs and reports (offline, or reports the CI uploaded). */
export function parseInputs({ log, earlierLogs = [], reports = [], files = new Set(), readFile = (path) => readFileSync(path, 'utf8') }) {
  const latest = log ? parseLog(readFile(log)) : { failures: [], flaky: [] };
  for (const report of reports) {
    const parsed = parseReport(readFile(report), {
      resolvePlaywrightFile: (file, rootDir) => resolvePlaywrightReportFile(file, rootDir, files),
    });
    latest.failures.push(...parsed.failures);
    latest.flaky.push(...parsed.flaky);
  }
  return combineAttempts(
    latest,
    earlierLogs.map((path) => parseLog(readFile(path))),
  );
}

// ---------------------------------------------------------------------------------------------
// CLI

const REPEATABLE = new Set(['earlier-log', 'report', 'coverage']);
const FLAGS = new Set(['dry-run']);

export function parseArgs(argv) {
  const options = { 'earlier-log': [], report: [], coverage: [] };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (!arg.startsWith('--')) throw new Error(`unexpected argument ${arg}`);
    const name = arg.slice(2);
    if (FLAGS.has(name)) {
      options[name] = true;
      continue;
    }
    const value = argv[index + 1];
    if (value === undefined || value.startsWith('--')) throw new Error(`${arg} needs a value`);
    index += 1;
    if (REPEATABLE.has(name)) options[name].push(value);
    else if (options[name] !== undefined) throw new Error(`duplicate ${arg}`);
    else options[name] = value;
  }
  if (!options.manifest) throw new Error('--manifest is required');
  if (!options.run && !options.log && !options.report.length)
    throw new Error('give --run <id>, or --log and/or --report');
  if (options.run && (options.log || options.report.length || options['earlier-log'].length))
    throw new Error('--run reads logs from GitHub; do not combine it with --log, --earlier-log or --report');
  if (!options.run && !options['run-id'])
    throw new Error('--run-id is required with --log or --report (it keys idempotency)');
  if (!options['dry-run'] && !options.store) throw new Error('--store is required unless --dry-run');
  return options;
}

export function main(argv, { run: spawn = command, log = console.log, cwd = process.cwd(), env = process.env } = {}) {
  const options = parseArgs(argv);
  // An explicit binary avoids a stale `hotsheet-cli` earlier on PATH.
  const binary = options.cli ?? env.HOTSHEET_CLI ?? 'hotsheet-cli';
  const run = (program, args, where, input) => spawn(program === 'hotsheet-cli' ? binary : program, args, where, input);
  const project = resolve(cwd, options.project ?? '.');
  const manifest = validateManifest(JSON.parse(readFileSync(resolve(cwd, options.manifest), 'utf8')));
  const repo = repoView(project, { run });
  for (const entry of manifest.tickets) entry.changes = changedFiles(entry, { project, run });
  let input;
  if (options.run) input = fetchRun(options.run, { project, run });
  else {
    const at = (path) => resolve(cwd, path);
    input = {
      run: {
        id: String(options['run-id']),
        url: options['run-url'] ?? null,
        attempt: null,
        headSha: manifest.shipping_sha ?? null,
      },
      parsed: parseInputs({
        log: options.log && at(options.log),
        earlierLogs: options['earlier-log'].map(at),
        reports: options.report.map(at),
        files: repo.files,
      }),
    };
  }
  const coverage = new Map();
  for (const path of options.coverage) parseLcov(readFileSync(resolve(cwd, path), 'utf8'), repo.files, coverage);
  for (const text of input.coverage ?? []) parseLcov(text, repo.files, coverage);
  const result = attribute({ manifest, parsed: input.parsed, run: input.run, repo, coverage });
  if (options['dry-run']) {
    result.dryRun = true;
    log(JSON.stringify(result, null, 2));
    return result;
  }
  const store = resolve(cwd, options.store);
  if (!existsSync(store)) throw new Error(`store ${store} does not exist`);
  result.filed = fileAll(result, {
    store,
    projectId: manifest.project_id,
    run,
    actor: { role: options['actor-role'], id: options['actor-id'] },
  });
  log(JSON.stringify(result, null, 2));
  return result;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === resolve(process.argv[1])) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
