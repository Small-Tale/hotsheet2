import { describe, expect, it } from 'vitest';

import {
  AI_CONNECTION_GRACE_MS,
  aiConnectionIcon,
  aiConnectionLabel,
  aiConnectionState,
  aiPrimaryIcon,
  deriveAiConnectionStates,
  toolWaiting,
} from './terminal-ai-connection';
import { defined } from './test-defined';

const connection = { agent: 'codex', at: '2026-10-05T08:00:00Z' };

describe('terminal AI connection state (HS2-EV1XK3)', () => {
  it('classifies connected, pending, missing, and not-applicable sessions', () => {
    const ai = { id: 'a', kind: 'ai' as const, alive: true };
    expect(aiConnectionState({ ...ai, ai_connection: connection }, 0, 0)).toBe('connected');
    // A plain shell running codex by hand is connected too, once its hook reports in.
    expect(aiConnectionState({ id: 's', kind: 'shell', alive: true, ai_connection: connection }, 0, 0)).toBe(
      'connected',
    );
    expect(aiConnectionState(ai, 0, AI_CONNECTION_GRACE_MS - 1)).toBe('pending');
    expect(aiConnectionState(ai, 0, AI_CONNECTION_GRACE_MS)).toBe('missing');
    expect(aiConnectionState({ ...ai, alive: false }, 0, AI_CONNECTION_GRACE_MS)).toBeUndefined();
    expect(aiConnectionState({ id: 's', kind: 'shell', alive: true }, 0, AI_CONNECTION_GRACE_MS)).toBeUndefined();
    expect(aiConnectionState({ id: 'o', alive: true }, 0, AI_CONNECTION_GRACE_MS)).toBeUndefined();
  });

  it('walks pending → missing → connected → disconnected → removed → re-added across derivations', () => {
    const firstSeen = new Map<string, number>(),
      group = (sessions: Array<Record<string, unknown>>) => [
        { projectId: 'p', sessions: sessions as Array<{ id: string; alive: boolean; kind?: 'ai' | 'shell' }> },
      ],
      ai = { id: 'codex-1', kind: 'ai' as const, alive: true },
      shell = { id: 'shell-1', kind: 'shell' as const, alive: true };

    // First sight starts the grace period; the caller re-checks when it ends.
    let result = deriveAiConnectionStates(group([ai, shell]), firstSeen, 1000);
    expect(result.groups[0]?.sessions.map((session) => (session as { aiConnection?: string }).aiConnection)).toEqual([
      undefined,
      undefined,
    ]);
    expect(result.nextCheckInMs).toBe(AI_CONNECTION_GRACE_MS);

    // A later derivation inside the grace keeps the original start.
    result = deriveAiConnectionStates(group([ai, shell]), firstSeen, 6000);
    expect(result.nextCheckInMs).toBe(AI_CONNECTION_GRACE_MS - 5000);

    // The grace ends without a report: missing, and nothing left to re-check.
    result = deriveAiConnectionStates(result.groups, firstSeen, 1000 + AI_CONNECTION_GRACE_MS);
    expect((defined(result.groups[0]).sessions[0] as { aiConnection?: string }).aiConnection).toBe('missing');
    expect(result.nextCheckInMs).toBeUndefined();

    // The hook reports in: connected; then the session ends: missing again, with no new grace.
    result = deriveAiConnectionStates(group([{ ...ai, ai_connection: connection }]), firstSeen, 20_000);
    expect((defined(result.groups[0]).sessions[0] as { aiConnection?: string }).aiConnection).toBe('connected');
    result = deriveAiConnectionStates(group([ai]), firstSeen, 21_000);
    expect((defined(result.groups[0]).sessions[0] as { aiConnection?: string }).aiConnection).toBe('missing');

    // A removed terminal is forgotten, so the same id re-added gets a fresh grace period.
    deriveAiConnectionStates(group([]), firstSeen, 22_000);
    expect(firstSeen.size).toBe(0);
    result = deriveAiConnectionStates(group([ai]), firstSeen, 23_000);
    expect((defined(result.groups[0]).sessions[0] as { aiConnection?: string }).aiConnection).toBeUndefined();
    expect(result.nextCheckInMs).toBe(AI_CONNECTION_GRACE_MS);
  });

  it('keys the grace period by project, so the same terminal id in two projects is tracked separately', () => {
    const firstSeen = new Map<string, number>(),
      ai = { id: 'codex-1', kind: 'ai' as const, alive: true };
    deriveAiConnectionStates([{ projectId: 'a', sessions: [ai] }], firstSeen, 0);
    const result = deriveAiConnectionStates(
      [
        { projectId: 'a', sessions: [ai] },
        { projectId: 'b', sessions: [ai] },
      ],
      firstSeen,
      AI_CONNECTION_GRACE_MS,
    );
    expect(result.groups.map((group) => (group.sessions[0] as { aiConnection?: string }).aiConnection)).toEqual([
      'missing',
      undefined,
    ]);
    expect(result.nextCheckInMs).toBe(AI_CONNECTION_GRACE_MS);
  });

  it('labels who is connected and how to connect an unconnected tool', () => {
    expect(aiConnectionLabel('connected', 'claude')).toContain(
      'Claude is connected to Hot Sheet: its permission prompts come to the app',
    );
    expect(aiConnectionLabel('connected', undefined, 'codex')).toContain('Codex is connected');
    expect(aiConnectionLabel('connected')).toContain('The AI session is connected');
    expect(aiConnectionLabel('missing', undefined, 'codex')).toContain('Run /hooks in Codex');
    expect(aiConnectionLabel('missing', undefined, 'claude')).toContain('hotsheet-cli setup --refresh');
    expect(aiConnectionLabel('missing', undefined, 'opencode')).toMatch(/^opencode is not connected/);
    expect(aiConnectionLabel('missing')).toMatch(/^This AI session is not connected/);
    expect(aiConnectionLabel('missing', undefined, 'codex', { ...connection, source: 'permission_request' })).toContain(
      'Last trusted hook report: PermissionRequest at 2026-10-05T08:00:00Z',
    );
    expect(aiConnectionLabel('missing')).toContain('MCP connection does not prove terminal hooks');
    expect(aiConnectionLabel('missing')).toContain('hotsheet-cli hook-diagnose');
    expect(aiConnectionLabel('missing', undefined, 'codex', undefined, true)).toContain(
      'Its hotsheet-mcp tools are connected, but an MCP connection does not prove terminal hooks are active.',
    );
    expect(aiConnectionLabel('connected', 'claude', undefined, undefined, true)).toContain(
      'come to the app and its hotsheet-mcp tools are connected.',
    );
    expect(aiConnectionLabel('connected', 'claude')).not.toContain('hotsheet-mcp');
    expect(aiConnectionLabel('mcp_missing', 'claude', undefined, connection, false)).toMatch(
      /^Claude is not fully connected to Hot Sheet: MCP not connected\. .*Last trusted hook report: SessionStart .*setup --refresh/,
    );
    expect(aiConnectionLabel('mcp_missing')).toMatch(/^The AI session is not fully connected/);
  });

  it('separates hook connectivity from the primary role (HS2-YHQM67)', () => {
    const icon = (...args: Parameters<typeof aiConnectionIcon>) => {
      const { name, tone } = aiConnectionIcon(...args);
      return `${name}:${tone}`;
    };
    expect(icon('connected')).toBe('plug:neutral-on-quiet');
    expect(icon('mcp_missing')).toBe('plug:warning-on-quiet');
    expect(icon('missing')).toBe('unplug:warning-on-quiet');
    // HS2-1WFGX1: the primary role is a second icon (a heart) beside the plug, never a different plug.
    expect(aiPrimaryIcon('connected', true)).toMatchObject({ name: 'heart', tone: 'brand-on-quiet' });
    expect(aiPrimaryIcon('mcp_missing', true)?.name).toBe('heart');
    expect(aiPrimaryIcon('missing', true)).toBeUndefined();
    expect(aiPrimaryIcon('connected', false)).toBeUndefined();
    expect(aiPrimaryIcon('connected')).toBeUndefined();
    expect(aiConnectionLabel('connected', 'claude', undefined, undefined, true, true)).toMatch(
      /^Claude is connected to Hot Sheet: .* Primary session: feedback notifications for this project are sent here\.$/,
    );
    expect(aiConnectionLabel('connected', 'claude', undefined, undefined, true, false)).not.toContain('Primary');
  });

  it('folds hotsheet-mcp presence into one combined state (HS2-670ADP)', () => {
    const hooked = { id: 'a', kind: 'ai' as const, alive: true, ai_connection: connection };
    // Fully connected only when both the hook and hotsheet-mcp report in.
    expect(aiConnectionState({ ...hooked, mcp_connected: true }, 0, 0)).toBe('connected');
    // A server that predates MCP presence omits the field: the hook verdict stands (version skew).
    expect(aiConnectionState(hooked, 0, 0)).toBe('connected');
    // Hooks without MCP get the same startup grace, then count as not fully connected.
    expect(aiConnectionState({ ...hooked, mcp_connected: false }, 0, AI_CONNECTION_GRACE_MS - 1)).toBe('pending');
    expect(aiConnectionState({ ...hooked, mcp_connected: false }, 0, AI_CONNECTION_GRACE_MS)).toBe('mcp_missing');
    // MCP alone never proves hooks route prompts.
    expect(
      aiConnectionState({ id: 'b', kind: 'ai', alive: true, mcp_connected: true }, 0, AI_CONNECTION_GRACE_MS),
    ).toBe('missing');
  });

  it('walks MCP presence transitions across derivations (HS2-670ADP)', () => {
    const firstSeen = new Map<string, number>(),
      state = (session: object, now: number) =>
        (
          defined(
            deriveAiConnectionStates(
              [{ projectId: 'p', sessions: [{ id: 'a', kind: 'ai' as const, alive: true, ...session }] }],
              firstSeen,
              now,
            ).groups[0],
          ).sessions[0] as { aiConnection?: string }
        ).aiConnection;
    expect(state({ ai_connection: connection, mcp_connected: false }, 0)).toBeUndefined();
    expect(state({ ai_connection: connection, mcp_connected: false }, AI_CONNECTION_GRACE_MS)).toBe('mcp_missing');
    expect(state({ ai_connection: connection, mcp_connected: true }, 20_000)).toBe('connected');
    // MCP disconnects after the grace period: straight back to not fully connected.
    expect(state({ ai_connection: connection, mcp_connected: false }, 21_000)).toBe('mcp_missing');
    // The hook goes away too: plain missing.
    expect(state({ mcp_connected: false }, 22_000)).toBe('missing');
    expect(state({ ai_connection: connection, mcp_connected: true }, 23_000)).toBe('connected');
  });

  it('keeps two terminals independent through hook and MCP attribution changes (HS2-HBA9Z8)', () => {
    const firstSeen = new Map<string, number>();
    const states = (hook: boolean, targetMcp: boolean, otherMcp: boolean, now: number) =>
      defined(
        deriveAiConnectionStates(
          [
            {
              projectId: 'synthetic-project',
              sessions: [
                {
                  id: 'target',
                  kind: 'ai' as const,
                  alive: true,
                  mcp_connected: targetMcp,
                  ...(hook ? { ai_connection: { ...connection, source: 'permission_request' as const } } : {}),
                },
                { id: 'other', kind: 'ai' as const, alive: true, mcp_connected: otherMcp },
              ],
            },
          ],
          firstSeen,
          now,
        ).groups[0],
      ).sessions.map((session) => (session as { aiConnection?: string }).aiConnection);
    expect(states(false, false, false, 0)).toEqual([undefined, undefined]);
    expect(states(false, false, false, AI_CONNECTION_GRACE_MS)).toEqual(['missing', 'missing']);
    expect(states(true, false, false, 16_000)).toEqual(['mcp_missing', 'missing']);
    expect(states(true, false, true, 17_000)).toEqual(['mcp_missing', 'missing']);
    expect(states(true, true, false, 18_000)).toEqual(['connected', 'missing']);
    expect(states(true, false, false, 19_000)).toEqual(['mcp_missing', 'missing']);
    expect(states(false, true, false, 20_000)).toEqual(['missing', 'missing']);
    expect(states(true, true, false, 21_000)).toEqual(['connected', 'missing']);
    deriveAiConnectionStates([], firstSeen, 22_000);
    expect(firstSeen.size).toBe(0);
    expect(states(false, false, false, 23_000)).toEqual([undefined, undefined]);
  });
});

describe('toolWaiting (HS2-G2X7RT)', () => {
  it('is true only for a live session whose tool has not reported its start', () => {
    expect(toolWaiting({ alive: true, tool_ready: false })).toBe(true);
    expect(toolWaiting({ alive: true, tool_ready: true })).toBe(false);
    expect(toolWaiting({ alive: true })).toBe(false);
    expect(toolWaiting({ alive: false, tool_ready: false })).toBe(false);
  });
});
