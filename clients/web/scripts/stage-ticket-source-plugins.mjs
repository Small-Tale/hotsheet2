import { chmodSync, copyFileSync, existsSync, mkdirSync } from 'node:fs';
import { resolve } from 'node:path';

import { desktopTarget } from './desktop-node-runtime.mjs';

const providers = ['github', 'gitlab', 'jira'];

/** Stage the first-party manifests and executables together for the normal plugin loader. */
export function stageTicketSourcePlugins(root, resources, platform = process.platform, arch = process.arch) {
  const { extension } = desktopTarget(platform, arch);
  const sources = providers.map((provider) => {
    const program = `hs-ticket-source-${provider}${extension}`;
    return {
      program,
      binary: resolve(root, 'target/release', program),
      manifest: resolve(root, 'crates/hotsheet-extsync/bundled', provider, 'manifest.toml'),
      destination: resolve(resources, 'ticket-sources', provider),
    };
  });
  for (const { binary, manifest } of sources) {
    for (const source of [binary, manifest]) {
      if (!existsSync(source)) throw new Error(`Missing bundled ticket-source resource: ${source}`);
    }
  }
  for (const { program, binary, manifest, destination } of sources) {
    const executable = resolve(destination, 'bin', program);
    mkdirSync(resolve(destination, 'bin'), { recursive: true });
    copyFileSync(manifest, resolve(destination, 'manifest.toml'));
    copyFileSync(binary, executable);
    chmodSync(executable, 0o755);
  }
}
