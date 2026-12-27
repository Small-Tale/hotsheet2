import { execFileSync } from 'node:child_process';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { run } from '@tauri-apps/cli';

import {
  aiDrivePackage,
  claimBackendPackage,
  notifierPackage,
  ticketSourcePackage,
} from '../../../scripts/ticket-source-package.mjs';

const web = fileURLToPath(new URL('..', import.meta.url));
const root = resolve(web, '../..');

export async function bundleDesktop(
  args,
  {
    platform = process.platform,
    signingIdentity = process.env.APPLE_SIGNING_IDENTITY,
    sign = execFileSync,
    bundle = run,
  } = {},
) {
  const skipSigning = args.some((arg) => ['--no-sign', '--help', '-h', '--version', '-V'].includes(arg));
  if (platform === 'darwin' && signingIdentity && signingIdentity !== '-' && !skipSigning) {
    const sources = [
      ...ticketSourcePackage(
        root,
        resolve(root, 'target/release'),
        resolve(web, 'src-tauri/resources/ticket-sources'),
        '',
      ),
      // HS2-FDNC72: the packaged ai_drive plugin is a resource executable too.
      ...aiDrivePackage(root, resolve(root, 'target/release'), resolve(web, 'src-tauri/resources/ai-drives'), ''),
      // HS2-4JVJEV: so is the packaged notifier plugin.
      ...notifierPackage(root, resolve(root, 'target/release'), resolve(web, 'src-tauri/resources/notifiers'), ''),
      // HS2-EPAEFN: and the packaged claim-backends bridge.
      ...claimBackendPackage(
        root,
        resolve(root, 'target/release'),
        resolve(web, 'src-tauri/resources/claim-backends'),
        '',
      ),
    ];
    // HS2-SM36RV: Tauri treats the packaged providers as resources when it signs the app.
    for (const { destination, executable } of sources) {
      if (executable) {
        sign(
          '/usr/bin/codesign',
          ['--force', '--sign', signingIdentity, '--options', 'runtime', '--timestamp', destination],
          {
            stdio: 'inherit',
          },
        );
      }
    }
  }
  // HS2-Y17V12: release packaging selects dmg/nsis/appimage without duplicating the flag.
  const hasBundleSelection = args.some((arg) => arg === '--bundles' || arg === '-b' || arg.startsWith('--bundles='));
  await bundle(['bundle', ...(hasBundleSelection ? [] : ['--bundles', 'app']), ...args], 'npm run desktop:build');
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  await bundleDesktop(process.argv.slice(2));
}
