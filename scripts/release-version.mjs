#!/usr/bin/env node
// HS2-Y17V12: one product version; beta stamping is confined to the artifact checkout.
import { readFileSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export function releaseVersion(value) {
  const match = /^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:-beta\.([1-9][0-9]*))?$/.exec(value ?? '');
  if (!match) throw new Error('Release version must be X.Y.Z or X.Y.Z-beta.N without leading zeroes.');
  const [major, minor, patch] = match.slice(1, 4).map(Number);
  const beta = match[4] ? Number(match[4]) : null;
  if (![major, minor, patch].every((part) => Number.isSafeInteger(part) && part <= 65535) || (beta !== null && (!Number.isSafeInteger(beta) || beta > 998))) throw new Error('Release version exceeds native installer limits (components 0–65535; beta 1–998).');
  const base = `${major}.${minor}.${patch}`;
  // Numeric Apple build iterations sort beta.N before stable, then before the next patch.
  const bundleVersion = `${major}.${minor}.${patch * 1000 + (beta ?? 999)}`;
  return { version: value, base, major, minor, patch, beta, bundleVersion, tag: `v${value}`, prerelease: beta !== null };
}

function replaceSectionVersion(source, section, version, path) {
  let count = 0;
  const escaped = section.replaceAll('.', '\\.');
  const output = source.replace(new RegExp(`(\\[${escaped}\\]\\n)([\\s\\S]*?)(?=\\n\\[|$)`), (_all, header, body) => {
    const changed = body.replace(/^version = "[^"]+"$/m, () => { count += 1; return `version = "${version}"`; });
    return header + changed;
  });
  if (count !== 1) throw new Error(`${path}: expected one ${section} version`);
  return output;
}

function lockVersions(source, names, version, path) {
  const found = new Set();
  const output = source.replace(/\[\[package\]\]\n[\s\S]*?(?=\n\[\[package\]\]|$)/g, (block) => {
    const name = /^name = "([^"]+)"$/m.exec(block)?.[1];
    if (!names.has(name) || /^source = /m.test(block)) return block;
    if (found.has(name)) throw new Error(`${path}: duplicate local package ${name}`);
    found.add(name);
    return block.replace(/^version = "[^"]+"$/m, `version = "${version}"`);
  });
  for (const name of names) if (!found.has(name)) throw new Error(`${path}: missing local package ${name}`);
  return output;
}

/** Calculate every change before writing any file. No dependency resolution or network. */
export function versionChanges(root, version, { artifact = false } = {}) {
  const parsed = releaseVersion(version);
  if (parsed.prerelease && !artifact) throw new Error('Beta versions are stamped only in an isolated artifact checkout; beta tagging never bumps source files.');
  const changes = new Map();
  const read = (path) => readFileSync(resolve(root, path), 'utf8');
  const update = (path, next) => { if (read(path) !== next) changes.set(path, next); };
  const json = (path, transform) => {
    const value = JSON.parse(read(path));
    const before = JSON.stringify(value);
    transform(value);
    if (JSON.stringify(value) !== before) update(path, `${JSON.stringify(value, null, 2)}\n`);
  };
  if (!artifact) json('release.json', (value) => { value.version = parsed.base; });
  for (const directory of ['', 'clients/web/', 'migrator/']) {
    const manifest = JSON.parse(read(`${directory}package.json`));
    const lock = JSON.parse(read(`${directory}package-lock.json`));
    if (lock.name !== manifest.name || lock.packages?.['']?.name !== manifest.name) throw new Error(`${directory}package-lock.json: root package identity mismatch`);
    json(`${directory}package.json`, (value) => { value.version = version; });
    json(`${directory}package-lock.json`, (value) => { value.version = version; value.packages[''].version = version; });
  }
  const cargo = read('Cargo.toml');
  const members = /\[workspace\][\s\S]*?members\s*=\s*\[([\s\S]*?)\]/.exec(cargo)?.[1];
  if (!members) throw new Error('Cargo.toml: missing explicit workspace members');
  const names = new Set();
  for (const [, member] of members.matchAll(/"([^"]+)"/g)) {
    if (!/^crates\/[a-z0-9-]+$/.test(member)) throw new Error(`Unsupported workspace member ${member}`);
    const manifest = read(`${member}/Cargo.toml`);
    const name = /^name = "([^"]+)"$/m.exec(manifest)?.[1];
    if (!name || !/^version\.workspace = true$/m.test(manifest)) throw new Error(`${member}: expected a named lockstep workspace package`);
    names.add(name);
  }
  update('Cargo.toml', replaceSectionVersion(cargo, 'workspace.package', version, 'Cargo.toml'));
  update('Cargo.lock', lockVersions(read('Cargo.lock'), names, version, 'Cargo.lock'));
  const desktop = 'clients/web/src-tauri/';
  const desktopManifest = read(`${desktop}Cargo.toml`);
  const desktopName = /^name = "([^"]+)"$/m.exec(desktopManifest)?.[1];
  if (!desktopName) throw new Error('Desktop package name is missing');
  update(`${desktop}Cargo.toml`, replaceSectionVersion(desktopManifest, 'package', version, `${desktop}Cargo.toml`));
  update(`${desktop}Cargo.lock`, lockVersions(read(`${desktop}Cargo.lock`), new Set([desktopName]), version, `${desktop}Cargo.lock`));
  json(`${desktop}tauri.conf.json`, (value) => {
    // The product/runtime retains SemVer. Apple short versions require numeric X.Y.Z.
    value.version = parsed.base;
    value.bundle.macOS.bundleVersion = parsed.bundleVersion;
  });
  return changes;
}

export function syncReleaseVersion(root, version, { write = false, artifact = false } = {}) {
  const changes = versionChanges(root, version, { artifact });
  if (write) for (const [path, contents] of changes) writeFileSync(resolve(root, path), contents);
  return [...changes.keys()];
}

export function versionMain(argv, root = process.cwd()) {
  const options = new Map();
  for (let index = 0; index < argv.length; index += 1) {
    const key = argv[index];
    if (!['--write', '--check', '--artifact', '--version'].includes(key) || options.has(key)) throw new Error('Usage: release-version.mjs [--version X.Y.Z] <--check|--write> [--artifact]');
    options.set(key, key === '--version' ? argv[++index] : true);
  }
  const write = options.has('--write');
  const artifact = options.has('--artifact');
  const supplied = options.get('--version');
  if ((options.has('--version') && !supplied) || write === options.has('--check')) throw new Error('Choose exactly one of --check or --write and supply a value for --version.');
  const version = supplied ?? JSON.parse(readFileSync(resolve(root, 'release.json'), 'utf8')).version;
  const paths = syncReleaseVersion(root, version, { write, artifact });
  if (paths.length && !write) throw new Error(`Release versions or locks differ; run node scripts/release-version.mjs --write. Files: ${paths.join(', ')}`);
  console.log(`${write ? 'Synchronized' : 'Verified'} release version ${version} (${paths.length} changed files).`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try { versionMain(process.argv.slice(2)); }
  catch (error) { console.error(error.message); process.exitCode = 1; }
}
