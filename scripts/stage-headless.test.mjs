import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import { stageHeadless } from './stage-headless.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const repo = fileURLToPath(new URL('..', import.meta.url));

for (const extension of ['', '.exe']) {
  test(`HS2-5P32MR headless package stages a complete relocatable prefix (${extension || 'Unix'})`, ROOT_TEST_OPTIONS, (t) => {
    const root = mkdtempSync(join(tmpdir(), 'hotsheet-headless-'));
    t.after(() => rmSync(root, { recursive: true, force: true }));
    const build = join(root, 'build');
    const target = join(root, 'stage');
    const relocated = join(root, 'relocated');
    mkdirSync(build);
    const providers = ['github', 'gitlab', 'jira'];
    const names = [
      'hotsheet-cli',
      'hotsheet-server',
      ...providers.map((provider) => `hs-ticket-source-${provider}`),
      'hs-ai-drive',
      'hs-notifier',
      'hs-claim-backend',
    ];
    for (const name of names.slice(0, -4)) writeFileSync(join(build, `${name}${extension}`), name);
    assert.throws(() => stageHeadless(repo, build, target, extension), /hs-ticket-source-jira/);
    assert.equal(existsSync(target), false);
    writeFileSync(join(build, `hs-ticket-source-jira${extension}`), 'hs-ticket-source-jira');
    // HS2-FDNC72: the packaged ai_drive plugin is required as well.
    assert.throws(() => stageHeadless(repo, build, target, extension), /hs-ai-drive/);
    assert.equal(existsSync(target), false);
    writeFileSync(join(build, `hs-ai-drive${extension}`), 'hs-ai-drive');
    // HS2-4JVJEV: and so is the packaged notifier plugin.
    assert.throws(() => stageHeadless(repo, build, target, extension), /hs-notifier/);
    assert.equal(existsSync(target), false);
    writeFileSync(join(build, `hs-notifier${extension}`), 'hs-notifier');
    // HS2-EPAEFN: and so is the packaged claim-backends bridge.
    assert.throws(() => stageHeadless(repo, build, target, extension), /hs-claim-backend/);
    assert.equal(existsSync(target), false);
    writeFileSync(join(build, `hs-claim-backend${extension}`), 'hs-claim-backend');

    stageHeadless(repo, build, target, extension);
    renameSync(target, relocated);
    assert.throws(() => stageHeadless(repo, build, relocated, extension), { code: 'EEXIST' });
    assert.equal(readFileSync(join(relocated, 'bin', `hotsheet-cli${extension}`), 'utf8'), 'hotsheet-cli');
    assert.equal(readFileSync(join(relocated, 'bin', `hotsheet-server${extension}`), 'utf8'), 'hotsheet-server');
    for (const provider of providers) {
      const plugin = join(relocated, 'share/hotsheet2/ticket-sources', provider);
      const program = `hs-ticket-source-${provider}${extension}`;
      const executable = join(plugin, 'bin', program);
      const manifest = readFileSync(join(plugin, 'manifest.toml'), 'utf8');
      assert.ok(manifest.includes(`"bin/${program}"`));
      assert.equal(readFileSync(executable, 'utf8'), `hs-ticket-source-${provider}`);
      if (process.platform !== 'win32') assert.equal(statSync(executable).mode & 0o111, 0o111);
    }
    const drive = join(relocated, 'share/hotsheet2/ai-drives/ai-drive');
    const driveExecutable = join(drive, 'bin', `hs-ai-drive${extension}`);
    assert.equal(
      readFileSync(join(drive, 'manifest.toml'), 'utf8'),
      readFileSync(join(repo, 'crates/hotsheet-ai-drive/bundled/ai-drive/manifest.toml'), 'utf8'),
    );
    assert.equal(readFileSync(driveExecutable, 'utf8'), 'hs-ai-drive');
    if (process.platform !== 'win32') assert.equal(statSync(driveExecutable).mode & 0o111, 0o111);
    const notifiers = join(relocated, 'share/hotsheet2/notifiers/notifiers');
    const notifierExecutable = join(notifiers, 'bin', `hs-notifier${extension}`);
    assert.equal(
      readFileSync(join(notifiers, 'manifest.toml'), 'utf8'),
      readFileSync(join(repo, 'crates/hotsheet-notifiers/bundled/notifiers/manifest.toml'), 'utf8'),
    );
    assert.equal(readFileSync(notifierExecutable, 'utf8'), 'hs-notifier');
    if (process.platform !== 'win32') assert.equal(statSync(notifierExecutable).mode & 0o111, 0o111);
    const claimBackends = join(relocated, 'share/hotsheet2/claim-backends/claim-backends');
    const bridgeExecutable = join(claimBackends, 'bin', `hs-claim-backend${extension}`);
    assert.equal(
      readFileSync(join(claimBackends, 'manifest.toml'), 'utf8'),
      readFileSync(join(repo, 'crates/hotsheet-resource-claims/bundled/claim-backends/manifest.toml'), 'utf8'),
    );
    assert.equal(readFileSync(bridgeExecutable, 'utf8'), 'hs-claim-backend');
    if (process.platform !== 'win32') assert.equal(statSync(bridgeExecutable).mode & 0o111, 0o111);
  });
}
