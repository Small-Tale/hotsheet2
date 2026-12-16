/**
 * Setup notices that an AI tool may not start Hot Sheet's MCP server when launched outside a shell
 * in this checkout (HS2-PN848F), as the graphical client shows them (HS2-CATASJ).
 */

/** `path` is shared with other MCP servers, and the tool has no per-checkout local MCP layer. */
export interface SharedMcpWithoutLocalLayerNotice {
  kind: 'shared_mcp_without_local_layer';
  tool: string;
  path: string;
}

/** The tool has a local layer, but setup could not register the absolute override there. */
export interface McpLocalOverrideSkippedNotice {
  kind: 'mcp_local_override_skipped';
  tool: string;
  path: string;
  localPath: string;
  reason: string;
}

export type McpLaunchNotice = SharedMcpWithoutLocalLayerNotice | McpLocalOverrideSkippedNotice;

const text = (record: Record<string, unknown>, key: string) => {
  const value = record[key];
  return typeof value === 'string' && value.trim() ? value : undefined;
};

/** One setup report notice (`SetupNotice` in `crates/hotsheet-plugins/src/setup.rs`), when it is an
 * MCP launch notice with every field present; anything else is not one. */
export function mcpLaunchNotice(notice: unknown): McpLaunchNotice | undefined {
  if (!notice || typeof notice !== 'object') return undefined;
  const record = notice as Record<string, unknown>,
    tool = text(record, 'tool'),
    path = text(record, 'path');
  if (!tool || !path) return undefined;
  if (record.kind === 'shared_mcp_without_local_layer') return { kind: record.kind, tool, path };
  if (record.kind === 'mcp_local_override_skipped') {
    const localPath = text(record, 'local_path'),
      reason = text(record, 'reason');
    return localPath && reason ? { kind: record.kind, tool, path, localPath, reason } : undefined;
  }
  return undefined;
}

/** The same notice is the same kind, tool and files; a changed reason alone is not a new notice. */
export function mcpLaunchNoticeKey(notice: McpLaunchNotice): string {
  return [notice.kind, notice.tool, notice.path, notice.kind === 'mcp_local_override_skipped' ? notice.localPath : '']
    .map((part) => encodeURIComponent(part))
    .join('|');
}

/** What the CLI prints for the notice (`SetupNotice::message`), so both surfaces say the same thing. */
export function mcpLaunchNoticeMessage(notice: McpLaunchNotice): string {
  const shared = `${notice.path} is shared with other MCP servers, so its Hot Sheet entry runs the portable \`hotsheet-mcp --project .\`.`;
  if (notice.kind === 'shared_mcp_without_local_layer')
    return `${shared} ${notice.tool} has no per-checkout local MCP config for absolute paths, so it starts Hot Sheet only when hotsheet-mcp is on its PATH and it launches the server in this checkout. An app opened from the Dock or Finder may have neither; start ${notice.tool} from a shell in this checkout or add hotsheet-mcp's directory to the GUI PATH.`;
  return `${shared} Setup did not add the absolute ${notice.tool} local override to ${notice.localPath} because ${notice.reason}. An app opened from the Dock or Finder may not find hotsheet-mcp or this checkout.`;
}

const DISMISSED = 'hotsheet.workspace.mcp-launch-notices-dismissed.v1.';

function dismissedKeys(storage: Pick<Storage, 'getItem'>, projectId: string): Set<string> {
  try {
    const stored: unknown = JSON.parse(storage.getItem(DISMISSED + projectId) ?? '[]');
    return new Set(Array.isArray(stored) ? stored.filter((key): key is string => typeof key === 'string') : []);
  } catch {
    return new Set();
  }
}

/** The notices still to show: each is shown until dismissed once for the project, since setup
 * reports these conditions again on every refresh (HS2-CATASJ). */
export function visibleMcpLaunchNotices(
  storage: Pick<Storage, 'getItem'>,
  projectId: string,
  notices: readonly McpLaunchNotice[] | undefined,
): McpLaunchNotice[] {
  if (!notices?.length) return [];
  const dismissed = dismissedKeys(storage, projectId);
  return notices.filter((notice) => !dismissed.has(mcpLaunchNoticeKey(notice)));
}

/** Remember these notices as seen for the project, keeping earlier dismissals. */
export function dismissMcpLaunchNotices(
  storage: Pick<Storage, 'getItem' | 'setItem'>,
  projectId: string,
  notices: readonly McpLaunchNotice[],
): void {
  if (notices.length === 0) return;
  const keys = dismissedKeys(storage, projectId);
  for (const notice of notices) keys.add(mcpLaunchNoticeKey(notice));
  storage.setItem(DISMISSED + projectId, JSON.stringify([...keys].sort()));
}
