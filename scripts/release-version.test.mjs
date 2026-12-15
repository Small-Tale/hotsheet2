import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import { releaseFixture as fixture } from './release-test-fixture.mjs';
import { releaseVersion, syncReleaseVersion, versionChanges } from './release-version.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

test('HS2-Y17V12 committed product manifests and locks match the canonical release version', ROOT_TEST_OPTIONS, () => {
  const root = fileURLToPath(new URL('..', import.meta.url));
  const config = JSON.parse(readFileSync(new URL('../release.json', import.meta.url), 'utf8'));
  assert.equal(config.repository, 'Small-Tale/hotsheet2');
  assert.equal(config.branch, 'main');
  assert.deepEqual([...versionChanges(root, config.version)], []);
});


test('HS2-Y17V12 native metadata preserves semantic version and numeric build ordering', ROOT_TEST_OPTIONS, () => {
  const beta = releaseVersion('2.3.4-beta.2');
  assert.equal(beta.version, '2.3.4-beta.2');
  assert.equal(beta.base, '2.3.4');
  assert.equal(beta.bundleVersion, '2.3.4002');
  assert.equal(releaseVersion('2.3.4').bundleVersion, '2.3.4999');
  assert.equal(releaseVersion('2.3.5-beta.1').bundleVersion, '2.3.5001');
  for (const value of ['2.0', 'v2.0.0', '02.0.0', '2.0.0-beta.0', '2.0.0-beta.01', '2.0.0-beta.999', '2.0.0-rc.1', '2.0.0+build', '65536.0.0', '../2.0.0']) assert.throws(() => releaseVersion(value), undefined, value);
});

test('HS2-Y17V12 synchronizes every product manifest and lock without resolving dependencies', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const before = f.read('Cargo.toml');
  const plan = versionChanges(f.root, '2.0.0');
  assert.equal(f.read('Cargo.toml'), before, 'planning is read-only');
  assert.equal(plan.size, 11);
  syncReleaseVersion(f.root, '2.0.0', { write: true });
  assert.deepEqual(syncReleaseVersion(f.root, '2.0.0'), [], 'repeat is byte-idempotent');
  assert.match(f.read('Cargo.lock'), /name = "synthetic"\nversion = "2.0.0"/);
  assert.match(f.read('Cargo.lock'), /name = "example"\nversion = "1.0.0"\nsource = "registry\+synthetic"\nchecksum = "untouched"/);
  assert.equal(JSON.parse(f.read('clients/web/package.json')).version, '2.0.0');
  assert.equal(JSON.parse(f.read('migrator/package-lock.json')).packages['node_modules/example'].integrity, 'synthetic');
});

test('HS2-Y17V12 artifact beta stamping keeps the canonical source version record', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const record = f.read('release.json');
  assert.throws(() => syncReleaseVersion(f.root, '2.0.0-beta.3', { write: true }), /isolated artifact/);
  syncReleaseVersion(f.root, '2.0.0-beta.3', { write: true, artifact: true });
  assert.equal(f.read('release.json'), record);
  assert.match(f.read('Cargo.toml'), /version = "2.0.0-beta.3"/);
  assert.equal(JSON.parse(f.read('migrator/package.json')).version, '2.0.0-beta.3');
  const config = JSON.parse(f.read('clients/web/src-tauri/tauri.conf.json'));
  assert.equal(config.version, '2.0.0');
  assert.equal(config.bundle.macOS.bundleVersion, '2.0.3');
  assert.deepEqual(syncReleaseVersion(f.root, '2.0.0-beta.3', { artifact: true }), []);
});

test('HS2-Y17V12 missing lock packages and inconsistent manifests refuse before any write', ROOT_TEST_OPTIONS, (t) => {
  const f = fixture(t);
  const original = f.read('package.json');
  f.write('clients/web/src-tauri/Cargo.lock', 'version = 4\n');
  assert.throws(() => syncReleaseVersion(f.root, '2.1.0', { write: true }), /missing local package/);
  assert.equal(f.read('package.json'), original);
  f.write('package-lock.json', { name: 'wrong', packages: {} });
  assert.throws(() => versionChanges(f.root, '2.1.0'), /identity mismatch/);
  assert.equal(f.read('package.json'), original);
});
