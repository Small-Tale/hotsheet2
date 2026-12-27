import { mkdirSync, rmSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  aiDrivePackage,
  claimBackendPackage,
  copyPackageFiles,
  notifierPackage,
  ticketSourcePackage,
  verifyPackageSources,
} from './ticket-source-package.mjs';

/** Assemble a new relocatable prefix from binaries produced by the same build. */
export function stageHeadless(root, binaries, destination, extension = process.platform === 'win32' ? '.exe' : '') {
  const packageFiles = [
    ...['hotsheet-cli', 'hotsheet-server'].map((name) => ({
      source: resolve(binaries, `${name}${extension}`),
      destination: resolve(destination, 'bin', `${name}${extension}`),
      executable: true,
    })),
    ...ticketSourcePackage(root, binaries, resolve(destination, 'share/hotsheet2/ticket-sources'), extension),
    ...aiDrivePackage(root, binaries, resolve(destination, 'share/hotsheet2/ai-drives'), extension),
    ...notifierPackage(root, binaries, resolve(destination, 'share/hotsheet2/notifiers'), extension),
    ...claimBackendPackage(root, binaries, resolve(destination, 'share/hotsheet2/claim-backends'), extension),
  ];
  verifyPackageSources(packageFiles);
  mkdirSync(destination);
  try {
    copyPackageFiles(packageFiles);
  } catch (error) {
    rmSync(destination, { recursive: true, force: true });
    throw error;
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.argv.length !== 4) {
    console.error('Usage: node scripts/stage-headless.mjs <built-binary-directory> <new-install-prefix>');
    process.exitCode = 2;
  } else {
    try {
      stageHeadless(fileURLToPath(new URL('..', import.meta.url)), process.argv[2], process.argv[3]);
    } catch (error) {
      console.error(error.message);
      process.exitCode = 1;
    }
  }
}
