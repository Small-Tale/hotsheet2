import { realpathSync, statSync } from 'node:fs';
import { basename, dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

/** Identify the resource directory of the installed macOS bridge and its bundled Node. */
export function packagedTicketSources(
  moduleUrl: string,
  nodeExecutable: string,
  platform = process.platform,
): string | undefined {
  return packagedResourceTree(moduleUrl, nodeExecutable, 'ticket-sources', platform);
}

/** HS2-FDNC72: the packaged `ai_drive` plugin tree beside the bundled ticket sources. */
export function packagedAiDrives(
  moduleUrl: string,
  nodeExecutable: string,
  platform = process.platform,
): string | undefined {
  return packagedResourceTree(moduleUrl, nodeExecutable, 'ai-drives', platform);
}

/** HS2-4JVJEV: the packaged `notifier` plugin tree beside the bundled ticket sources. */
export function packagedNotifiers(
  moduleUrl: string,
  nodeExecutable: string,
  platform = process.platform,
): string | undefined {
  return packagedResourceTree(moduleUrl, nodeExecutable, 'notifiers', platform);
}

/** HS2-EPAEFN: the packaged `claim_backend` bridge tree beside the bundled ticket sources. */
export function packagedClaimBackends(
  moduleUrl: string,
  nodeExecutable: string,
  platform = process.platform,
): string | undefined {
  return packagedResourceTree(moduleUrl, nodeExecutable, 'claim-backends', platform);
}

function packagedResourceTree(
  moduleUrl: string,
  nodeExecutable: string,
  tree: string,
  platform: NodeJS.Platform,
): string | undefined {
  if (platform !== 'darwin') return undefined;
  try {
    const bridge = realpathSync(fileURLToPath(moduleUrl));
    const resources = dirname(dirname(bridge));
    const contents = dirname(resources);
    if (
      !basename(dirname(contents)).endsWith('.app') ||
      basename(contents) !== 'Contents' ||
      bridge !== resolve(contents, 'Resources/dist-host/local-host.mjs') ||
      realpathSync(nodeExecutable) !== resolve(contents, 'MacOS/node')
    )
      return undefined;
    const root = resolve(resources, tree);
    if (realpathSync(root) === root && statSync(root).isDirectory()) return root;
  } catch {
    // Development and older bundles may have no packaged plugin resources.
  }
  return undefined;
}
