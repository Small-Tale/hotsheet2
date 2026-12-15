import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import { assetDigest } from './release-artifact-manifest.mjs';
import { releaseAssetFixture, syntheticSigner } from './release-artifact-test-fixture.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const workflow = readFileSync(new URL('../.github/workflows/release.yml', import.meta.url), 'utf8');
const inline = workflow.split('          script: |\n')[1]?.split('\n        env:')[0].split('\n').map((line) => line.slice(12)).join('\n');
const AsyncFunction = Object.getPrototypeOf(async function () {}).constructor;
const execute = new AsyncFunction('require', 'github', 'context', 'core', 'fetch', 'process', inline);
const realRequire = createRequire(import.meta.url);

function publisher(t) {
  const f = releaseAssetFixture(t);
  const sha = f.manifest.source_sha;
  const tag = f.manifest.tag;
  const annotated = { object: { type: 'commit', sha }, message: 'Reviewed synthetic notes.' };
  const ref = { object: { type: 'tag', sha: 'b'.repeat(40) } };
  const release = { id: 7, draft: true, tag_name: tag, target_commitish: sha, prerelease: true, body: annotated.message, assets: readdirSync(f.directory).map((name, index) => { const bytes = assetDigest(f.directory, name); return { id: index + 1, name, size: bytes.size, digest: `sha256:${bytes.sha256}` }; }) };
  const config = { repository: 'Small-Tale/hotsheet2', branch: 'main', checksumSigningFingerprint: 'A'.repeat(40) };
  const updates = [];
  const downloads = [];
  let mutateAfter = () => {};
  let sign = syntheticSigner;
  const github = { rest: {
    git: { getRef: async () => ({ data: ref }), getTag: async () => ({ data: annotated }) },
    repos: {
      compareCommitsWithBasehead: async () => ({ data: { status: 'ahead' } }),
      getContent: async () => ({ data: { encoding: 'base64', content: Buffer.from(JSON.stringify(config)).toString('base64') } }),
      getReleaseByTag: async () => ({ data: structuredClone(release) }),
      getRelease: async () => { mutateAfter(); return { data: release }; },
      updateRelease: async (value) => { updates.push(value); release.draft = false; },
    },
  } };
  const fetch = async (url, options) => {
    assert.match(url, /^https:\/\/api.github.com\/repos\/Small-Tale\/hotsheet2\/releases\/assets\/\d+$/);
    assert.equal(options.headers.Authorization, 'Bearer synthetic-token');
    const asset = release.assets.find((entry) => String(entry.id) === url.split('/').at(-1));
    downloads.push(asset.name);
    return { ok: true, body: [readFileSync(join(f.directory, asset.name))] };
  };
  const require = (name) => name === 'node:child_process' ? { execFileSync: (...args) => sign(...args) } : realRequire(name);
  return { ...f, release, config, annotated, updates, downloads, mutateAfter: (value) => { mutateAfter = value; }, signer: (value) => { sign = value; }, run: () => execute(require, github, { ref: `refs/tags/${tag}`, sha }, { info: () => {} }, fetch, { env: { GITHUB_TOKEN: 'synthetic-token' } }) };
}

test('HS2-5PEWKJ release workflow requires all platforms and confines write permission', ROOT_TEST_OPTIONS, () => {
  assert.match(workflow, /on:\n  push:\n    tags: \['v\*'\]/);
  assert.doesNotMatch(workflow, /workflow_dispatch:|pull_request:|continue-on-error:/);
  const publish = workflow.split('  publish:\n')[1];
  assert.match(workflow, /uses: \.\/\.github\/workflows\/platforms.yml\n    with:\n      targets: all/);
  assert.match(publish, /needs: platforms\n    if: needs.platforms.result == 'success'/);
  assert.equal((workflow.match(/contents: write/g) ?? []).length, 1);
  assert.doesNotMatch(publish, /uses: actions\/checkout|npm |npx |cargo |execFileSync\('(?!gpg')/);
  assert.doesNotMatch(inline, /uploadReleaseAsset|deleteReleaseAsset|deleteRelease|createRef|updateRef/);
});

test('HS2-Y17V12 actual inline publisher downloads every asset and publishes once', ROOT_TEST_OPTIONS, async (t) => {
  const f = publisher(t);
  await f.run();
  assert.equal(f.downloads.length, 19);
  assert.deepEqual(f.updates, [{ owner: 'Small-Tale', repo: 'hotsheet2', release_id: 7, draft: false, prerelease: true, make_latest: 'false' }]);
  await f.run();
  assert.equal(f.updates.length, 1, 'published release is never rewritten');
});

test('HS2-Y17V12 actual inline publisher refuses missing signing, acceptance and changed bytes', ROOT_TEST_OPTIONS, async (t) => {
  const missing = publisher(t);
  delete missing.config.checksumSigningFingerprint;
  await assert.rejects(missing.run(), /signer is not configured/);
  assert.equal(missing.downloads.length, 0);
  const changed = publisher(t);
  changed.release.assets[0].digest = `sha256:${'0'.repeat(64)}`;
  await assert.rejects(changed.run(), /Downloaded bytes differ/);
  assert.equal(changed.updates.length, 0);
  const unsigned = publisher(t);
  unsigned.signer(() => '[GNUPG:] VALIDSIG ' + 'B'.repeat(40) + '\n');
  await assert.rejects(unsigned.run(), /signer mismatch/);
  const incomplete = publisher(t);
  incomplete.release.assets.pop();
  await assert.rejects(incomplete.run(), /incomplete/);
});

test('HS2-7MGYJQ actual inline publisher refuses changed draft during verification', ROOT_TEST_OPTIONS, async (t) => {
  const f = publisher(t);
  f.mutateAfter(() => { f.release.assets[0].id += 100; });
  await assert.rejects(f.run(), /changed during verification/);
  assert.equal(f.updates.length, 0);
  const notes = publisher(t);
  notes.release.body = 'Unreviewed replacement';
  await assert.rejects(notes.run(), /reviewed notes mismatch/);
  const target = publisher(t);
  target.annotated.object.sha = 'c'.repeat(40);
  await assert.rejects(target.run(), /candidate mismatch/);
});
