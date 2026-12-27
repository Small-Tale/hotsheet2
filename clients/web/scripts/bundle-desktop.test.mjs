import { normalize } from 'node:path';

import { expect, it, vi } from 'vitest';

import { bundleDesktop } from './bundle-desktop.mjs';

const identity = 'Developer ID Application: Synthetic Publisher';

it.each([['--bundles', 'dmg'], ['--bundles=nsis'], ['-b', 'appimage']])(
  'HS2-Y17V12 preserves an explicit native installer selection %j',
  async (...args) => {
    const bundle = vi.fn();
    await bundleDesktop(args, { platform: 'linux', bundle });
    expect(bundle).toHaveBeenCalledExactlyOnceWith(['bundle', ...args], 'npm run desktop:build');
  },
);

it('HS2-SM36RV signs only staged provider executables before the app bundle', async () => {
  const sign = vi.fn();
  const bundle = vi.fn();
  const args = ['--config', 'test-bundle.json', '--skip-stapling'];

  await bundleDesktop(args, { platform: 'darwin', signingIdentity: identity, sign, bundle });

  const providers = ['github', 'gitlab', 'jira'];
  // HS2-FDNC72: the packaged ai_drive executable is signed with the providers.
  const executables = [
    ...providers.map((provider) => `ticket-sources/${provider}/bin/hs-ticket-source-${provider}`),
    'ai-drives/ai-drive/bin/hs-ai-drive',
    // HS2-4JVJEV: and the packaged notifier executable.
    'notifiers/notifiers/bin/hs-notifier',
    // HS2-EPAEFN: and the packaged claim-backends bridge.
    'claim-backends/claim-backends/bin/hs-claim-backend',
  ];
  expect(sign).toHaveBeenCalledTimes(executables.length);
  for (const [index, executable] of executables.entries()) {
    const destination = normalize(`src-tauri/resources/${executable}`);
    expect(sign).toHaveBeenNthCalledWith(
      index + 1,
      '/usr/bin/codesign',
      ['--force', '--sign', identity, '--options', 'runtime', '--timestamp', expect.stringContaining(destination)],
      { stdio: 'inherit' },
    );
  }
  expect(sign.mock.invocationCallOrder.at(-1)).toBeLessThan(bundle.mock.invocationCallOrder[0]);
  expect(bundle).toHaveBeenCalledExactlyOnceWith(['bundle', '--bundles', 'app', ...args], 'npm run desktop:build');
});

it.each([
  ['darwin', identity, ['--no-sign']],
  ['darwin', identity, ['--help']],
  ['darwin', '', []],
  ['darwin', '-', []],
  ['win32', identity, []],
  ['linux', identity, []],
])('HS2-SM36RV skips provider signing for %s, identity %s, options %j', async (platform, signingIdentity, args) => {
  const sign = vi.fn();
  const bundle = vi.fn();

  await bundleDesktop(args, { platform, signingIdentity, sign, bundle });

  expect(sign).not.toHaveBeenCalled();
  expect(bundle).toHaveBeenCalledExactlyOnceWith(['bundle', '--bundles', 'app', ...args], 'npm run desktop:build');
});

it('HS2-SM36RV stops before bundling if a provider cannot be signed', async () => {
  const failure = new Error('synthetic signer failure');
  const sign = vi
    .fn()
    .mockImplementationOnce(() => undefined)
    .mockImplementationOnce(() => {
      throw failure;
    });
  const bundle = vi.fn();

  await expect(bundleDesktop([], { platform: 'darwin', signingIdentity: identity, sign, bundle })).rejects.toBe(
    failure,
  );

  expect(sign).toHaveBeenCalledTimes(2);
  expect(bundle).not.toHaveBeenCalled();
});
