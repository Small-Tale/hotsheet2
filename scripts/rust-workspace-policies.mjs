// HS2-ZC8BNC: std-only Rust tests that scan every crate's sources. A change to any Rust source can
// break them, so the local gate runs each whole target through rustc whenever crates/ changes.
// `node scripts/rust-source-policy.mjs --workspace-scans` refuses to run when a test that walks the
// crates/ tree is neither listed here nor exempt below, so a new scanner is never silently skipped.
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

/** `[crate, test target]` pairs, each compiled with rustc alone and run in full. */
export const WORKSPACE_SOURCE_POLICIES = [
  ['hotsheet-aitools', 'host_source_boundary'],
  ['hotsheet-cli', 'unix_program_policy'],
  ['hotsheet-server', 'ai_probe_home_policy'],
  ['hotsheet-sync', 'lock_poison_policy'],
  ['hotsheet-sync', 'one_atomic_replace'],
  ['hotsheet-sync', 'one_path_spelling'],
  ['hotsheet-sync', 'secret_debug_policy'],
  ['hotsheet-ticketing', 'completion_remote_policy'],
  ['hotsheet-ticketing', 'library_print_policy'],
  ['hotsheet-ticketing', 'machine_home_policy'],
  ['hotsheet-ticketing', 'native_keychain_policy'],
  ['hotsheet-ticketing', 'no_bare_git_spawn'],
  ['hotsheet-ticketing', 'provider_kind_policy'],
];

/** Workspace scanners that link crates, so only their own crate's Cargo tests run them. */
export const CARGO_ONLY_WORKSPACE_SCANS = new Map([
  ['crates/hotsheet-http/tests/tls_provider_policy.rs', 'links rustls'],
  ['crates/hotsheet-jobs/tests/waiter.rs', 'links hotsheet_jobs and its shared test fixtures'],
  ['crates/hotsheet-plugins/tests/no_tool_id_branches.rs', 'links hotsheet_plugins'],
  ['crates/hotsheet-plugins/tests/setup_isolation_guard.rs', 'links hotsheet_sync'],
]);

/** A test that starts from its manifest's parent (the crates/ directory) and lists directories. */
export function walksCratesTree(source) {
  const fromCrates =
    /env!\("CARGO_MANIFEST_DIR"\)\)?\s*\.parent\(\)/u.test(source) ||
    /CARGO_MANIFEST_DIR"\)\.join\("\.\."\)/u.test(source) ||
    /join\("\.\.\/\.\."\)/u.test(source);
  return fromCrates && /read_dir|fn rust_sources/u.test(source);
}

/**
 * Inventory problems under `repo`: a crates-tree scanner neither listed nor Cargo-only, a listed or
 * exempt target that no longer scans the tree, or a listed target importing outside std.
 */
export function inventoryProblems(
  repo,
  { listed = WORKSPACE_SOURCE_POLICIES, cargoOnly = CARGO_ONLY_WORKSPACE_SCANS } = {},
) {
  const crates = join(repo, 'crates');
  const targets = readdirSync(crates, { withFileTypes: true })
    .filter((entry) => entry.isDirectory() && existsSync(join(crates, entry.name, 'tests')))
    .flatMap((entry) =>
      readdirSync(join(crates, entry.name, 'tests'))
        .filter((name) => name.endsWith('.rs'))
        .map((name) => `crates/${entry.name}/tests/${name}`),
    )
    .sort();
  const sources = new Map(targets.map((path) => [path, readFileSync(join(repo, path), 'utf8')]));
  const scanners = targets.filter((path) => walksCratesTree(sources.get(path)));
  const run = new Set(listed.map(([crate, target]) => `crates/${crate}/tests/${target}.rs`));
  const problems = [];
  for (const path of scanners)
    if (!run.has(path) && !cargoOnly.has(path))
      problems.push(`${path} scans every crate but is not listed in scripts/rust-workspace-policies.mjs`);
  for (const path of [...run, ...cargoOnly.keys()])
    if (!scanners.includes(path)) problems.push(`${path} is listed but no longer scans the crates tree`);
  for (const path of run) {
    if (cargoOnly.has(path)) problems.push(`${path} is both run and Cargo-only`);
    const outside = (sources.get(path) ?? '')
      .split(/\r?\n/u)
      .filter((line) => /^\s*use\s/u.test(line) && !/^\s*use\s+(?:std|core|super|self|crate)::/u.test(line));
    if (outside.length) problems.push(`${path} imports outside std (${outside.join('; ').trim()}); mark it Cargo-only`);
  }
  return problems;
}
