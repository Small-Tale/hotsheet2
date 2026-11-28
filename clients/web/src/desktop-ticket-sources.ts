import { realpathSync, statSync } from 'node:fs';
import { basename, dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

/** Identify the resource directory of the installed macOS bridge and its bundled Node. */
export function packagedTicketSources(
  moduleUrl: string,
  nodeExecutable: string,
  platform = process.platform,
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
    const root = resolve(resources, 'ticket-sources');
    if (realpathSync(root) === root && statSync(root).isDirectory()) return root;
  } catch {
    // Development and older bundles may have no packaged ticket-source resources.
  }
  return undefined;
}
