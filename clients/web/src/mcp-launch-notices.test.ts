import { describe, expect, it } from 'vitest';

import { McpLaunchNoticeBanner } from './components/mcp-launch-notice-banner';
import {
  dismissMcpLaunchNotices,
  type McpLaunchNotice,
  mcpLaunchNotice,
  mcpLaunchNoticeKey,
  mcpLaunchNoticeMessage,
  visibleMcpLaunchNotices,
} from './mcp-launch-notices';

const shared: McpLaunchNotice = { kind: 'shared_mcp_without_local_layer', tool: 'Codex', path: '.codex/config.toml' };
const skipped: McpLaunchNotice = {
  kind: 'mcp_local_override_skipped',
  tool: 'Claude Code',
  path: '.mcp.json',
  localPath: '~/.claude.json',
  reason: 'its local scope already defines a same-named server',
};

function memoryStorage() {
  const values = new Map<string, string>();
  return {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => {
      values.set(key, value);
    },
    values,
  };
}

describe('HS2-CATASJ MCP launch notices', () => {
  it('reads both server notice shapes and refuses incomplete or other kinds', () => {
    expect(
      mcpLaunchNotice({ kind: 'shared_mcp_without_local_layer', tool: 'Codex', path: '.codex/config.toml' }),
    ).toEqual(shared);
    expect(
      mcpLaunchNotice({
        kind: 'mcp_local_override_skipped',
        tool: 'Claude Code',
        path: '.mcp.json',
        local_path: '~/.claude.json',
        reason: 'its local scope already defines a same-named server',
      }),
    ).toEqual(skipped);
    for (const notice of [
      null,
      'shared_mcp_without_local_layer',
      { kind: 'shared_mcp_without_local_layer', tool: 'Codex' },
      { kind: 'shared_mcp_without_local_layer', tool: ' ', path: '.codex/config.toml' },
      { kind: 'mcp_local_override_skipped', tool: 'Claude Code', path: '.mcp.json', reason: 'x' },
      { kind: 'codex_hooks_changed', tool: 'Codex', path: '.codex/hooks.json' },
    ])
      expect(mcpLaunchNotice(notice)).toBeUndefined();
  });

  it('words each notice as the CLI does', () => {
    // `SetupNotice::message` in crates/hotsheet-plugins/src/setup.rs.
    expect(mcpLaunchNoticeMessage(shared)).toBe(
      ".codex/config.toml is shared with other MCP servers, so its Hot Sheet entry runs the portable `hotsheet-mcp --project .`. Codex has no per-checkout local MCP config for absolute paths, so it starts Hot Sheet only when hotsheet-mcp is on its PATH and it launches the server in this checkout. An app opened from the Dock or Finder may have neither; start Codex from a shell in this checkout or add hotsheet-mcp's directory to the GUI PATH.",
    );
    expect(mcpLaunchNoticeMessage(skipped)).toBe(
      '.mcp.json is shared with other MCP servers, so its Hot Sheet entry runs the portable `hotsheet-mcp --project .`. Setup did not add the absolute Claude Code local override to ~/.claude.json because its local scope already defines a same-named server. An app opened from the Dock or Finder may not find hotsheet-mcp or this checkout.',
    );
  });

  it('keys a notice by kind, tool and files, not by its reason', () => {
    expect(mcpLaunchNoticeKey(skipped)).toBe(mcpLaunchNoticeKey({ ...skipped, reason: 'another reason' }));
    expect(mcpLaunchNoticeKey(skipped)).not.toBe(mcpLaunchNoticeKey({ ...skipped, localPath: '~/.other.json' }));
    expect(mcpLaunchNoticeKey(shared)).not.toBe(mcpLaunchNoticeKey({ ...shared, tool: 'OpenCode' }));
    // A separator inside a value cannot make two notices collide.
    expect(mcpLaunchNoticeKey({ ...shared, tool: 'a|b', path: 'c' })).not.toBe(
      mcpLaunchNoticeKey({ ...shared, tool: 'a', path: 'b|c' }),
    );
  });

  it('shows each notice until it is dismissed once for its project, and a new one again', () => {
    const storage = memoryStorage();
    expect(visibleMcpLaunchNotices(storage, 'p1', undefined)).toEqual([]);
    expect(visibleMcpLaunchNotices(storage, 'p1', [shared, skipped])).toEqual([shared, skipped]);
    dismissMcpLaunchNotices(storage, 'p1', [shared]);
    expect(visibleMcpLaunchNotices(storage, 'p1', [shared, skipped])).toEqual([skipped]);
    // Another project keeps its own notices.
    expect(visibleMcpLaunchNotices(storage, 'p2', [shared])).toEqual([shared]);
    dismissMcpLaunchNotices(storage, 'p1', [skipped]);
    expect(visibleMcpLaunchNotices(storage, 'p1', [shared, skipped])).toEqual([]);
    // A changed notice (another tool) shows again; earlier dismissals stay.
    const opencode: McpLaunchNotice = { ...shared, tool: 'OpenCode', path: 'opencode.json' };
    expect(visibleMcpLaunchNotices(storage, 'p1', [shared, opencode])).toEqual([opencode]);
    dismissMcpLaunchNotices(storage, 'p1', []);
    expect(visibleMcpLaunchNotices(storage, 'p1', [opencode])).toEqual([opencode]);
  });

  it('treats an unreadable dismissal record as none', () => {
    const storage = memoryStorage();
    storage.setItem('hotsheet.workspace.mcp-launch-notices-dismissed.v1.p1', '{not json');
    expect(visibleMcpLaunchNotices(storage, 'p1', [shared])).toEqual([shared]);
    storage.setItem('hotsheet.workspace.mcp-launch-notices-dismissed.v1.p1', JSON.stringify({ shared: true }));
    expect(visibleMcpLaunchNotices(storage, 'p1', [shared])).toEqual([shared]);
    dismissMcpLaunchNotices(storage, 'p1', [shared]);
    expect(visibleMcpLaunchNotices(storage, 'p1', [shared])).toEqual([]);
  });

  it('renders a warning banner naming the tool with a Dismiss keyed to the notice', () => {
    const markup = String(McpLaunchNoticeBanner({ notice: skipped }));
    expect(markup).toContain('data-component="mcp-launch-notice-banner"');
    expect(markup).toContain('Claude Code May Not Start Hot Sheet Outside a Shell');
    expect(markup).toContain('~/.claude.json');
    expect(markup).toMatch(/data-action="dismiss-mcp-launch-notice"/);
    expect(markup).toContain(`data-notice="${mcpLaunchNoticeKey(skipped)}"`);
  });
});
