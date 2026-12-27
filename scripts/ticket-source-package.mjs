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

/**
 * HS2-FDNC72: the first-party `ai_drive` plugin (`hs-ai-drive`) as one package directory,
 * `ai-drive/`, under `resources`. Discovery grants nothing; it runs only once approved.
 */
export function aiDrivePackage(root, binaries, resources, extension) {
  const program = `hs-ai-drive${extension}`;
  const destination = resolve(resources, 'ai-drive');
  return [
    {
      source: resolve(root, 'crates/hotsheet-ai-drive/bundled/ai-drive/manifest.toml'),
      destination: resolve(destination, 'manifest.toml'),
    },
    {
      source: resolve(binaries, program),
      destination: resolve(destination, 'bin', program),
      executable: true,
    },
  ];
}

/**
 * HS2-4JVJEV: the first-party `notifier` plugin (`hs-notifier`) as one package directory,
 * `notifiers/`, under `resources`. Discovery grants nothing; it runs only once approved.
 */
export function notifierPackage(root, binaries, resources, extension) {
  const program = `hs-notifier${extension}`;
  const destination = resolve(resources, 'notifiers');
  return [
    {
      source: resolve(root, 'crates/hotsheet-notifiers/bundled/notifiers/manifest.toml'),
      destination: resolve(destination, 'manifest.toml'),
    },
    {
      source: resolve(binaries, program),
      destination: resolve(destination, 'bin', program),
      executable: true,
    },
  ];
}

/**
 * HS2-EPAEFN: the first-party `claim_backend` bridge (`hs-claim-backend`) as one package
 * directory, `claim-backends/`, under `resources`. Discovery grants nothing; external claim
 * backends run through it only once it is approved.
 */
export function claimBackendPackage(root, binaries, resources, extension) {
  const program = `hs-claim-backend${extension}`;
  const destination = resolve(resources, 'claim-backends');
  return [
    {
      source: resolve(root, 'crates/hotsheet-resource-claims/bundled/claim-backends/manifest.toml'),
      destination: resolve(destination, 'manifest.toml'),
    },
    {
      source: resolve(binaries, program),
      destination: resolve(destination, 'bin', program),
      executable: true,
    },
  ];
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
