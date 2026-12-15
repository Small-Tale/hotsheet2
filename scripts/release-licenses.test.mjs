import assert from 'node:assert/strict';
import { join } from 'node:path';
import test from 'node:test';
import { releaseFixture } from './release-test-fixture.mjs';
import { releaseLicenseInventory } from './release-licenses.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

test('HS2-Y17V12 license inventory includes shipped notices and names review gaps without local paths', ROOT_TEST_OPTIONS, (t) => {
  const f = releaseFixture(t);
  f.write('LICENSE', 'Synthetic project notice');
  const metadata = { packages: [{ name: 'synthetic', version: '2.0.0', license: 'MIT', manifest_path: join(f.root, 'Cargo.toml') }] };
  for (const project of ['clients/web', 'migrator']) {
    f.write(`${project}/node_modules/example/package.json`, { name: 'example', version: '1.0.0' });
    f.write(`${project}/node_modules/example/NOTICE`, 'Synthetic attribution');
  }
  const result = releaseLicenseInventory(f.root, metadata, metadata, 'Synthetic Node notice');
  assert.equal(result.packages.length, 3, 'duplicate packages are listed once');
  assert.deepEqual(result.review_required, ['npm:example@1.0.0']);
  assert.match(result.native_library_review, /pending/);
  assert.equal(JSON.stringify(result).includes(f.root), false);
  assert.throws(() => releaseLicenseInventory(f.root, metadata, metadata, ''), /Node license/);
});
