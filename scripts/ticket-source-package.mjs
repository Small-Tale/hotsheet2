import { chmodSync, copyFileSync, mkdirSync, statSync } from 'node:fs';
import { dirname, resolve } from 'node:path';

const providers = ['github', 'gitlab', 'jira'];

/** Build the shared copy plan for the provider resources in either application layout. */
export function ticketSourcePackage(root, binaries, resources, extension) {
  return providers.flatMap((provider) => {
    const program = `hs-ticket-source-${provider}${extension}`;
    const destination = resolve(resources, provider);
    return [
      {
        source: resolve(root, 'crates/hotsheet-extsync/bundled', provider, 'manifest.toml'),
        destination: resolve(destination, 'manifest.toml'),
      },
      {
        source: resolve(binaries, program),
        destination: resolve(destination, 'bin', program),
        executable: true,
      },
    ];
  });
}

export function verifyPackageSources(files) {
  for (const { source } of files) {
    if (!statSync(source, { throwIfNoEntry: false })?.isFile()) throw new Error(`Missing package resource: ${source}`);
  }
}

export function copyPackageFiles(files) {
  for (const { source, destination, executable } of files) {
    mkdirSync(dirname(destination), { recursive: true });
    copyFileSync(source, destination);
    if (executable) chmodSync(destination, 0o755);
  }
}
