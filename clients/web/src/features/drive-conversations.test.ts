import { signal } from 'kerfjs';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { AiLaunchSelection, AiToolDefaults, ToolConnection, TurnStreamEnvelope } from '../api';
import type { TerminalDashboardGroup } from '../components/terminal-dashboard';
import type { LaunchAvailability } from '../continue-offer';
import type { Project } from '../interactions/types';
import { type DrawerAIChat, sidebarDriveConnectionId } from '../project-drive';
import { defined } from '../test-defined';
import { createDriveConversationsController } from './drive-conversations';

/**
 * HS2-E0QB55: Drive walks the saved order past a limited default (CHOICE 3), and a first turn its
 * provider refused before any work moves to the next provider (CHOICE 2). The server is a fetch
 * stub; every name and message is synthetic.
 */
const current: Project = {
  id: 'p',
  name: 'Synthetic',
  root: '/work/p',
  apiPath: '/api/p',
  stores: [],
  compatibility: { kind: 'compatible', revisionMismatch: false, sourceStale: false, canRestartServer: false },
};
const NOW = 1_800_000_000_000;
const labels: Record<string, string> = { claude: 'Claude Code', codex: 'Codex' };
const label = (tool: string) => labels[tool] ?? tool;

const fetchMock = vi.fn<typeof fetch>();
const requestUrl = (input: string | URL | Request) =>
  typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
let availability: LaunchAvailability;
const posted: { path: string; body: Record<string, unknown> }[] = [];

function connection(id: string, tool: string, extra: Partial<ToolConnection> = {}): ToolConnection {
  return { id, tool, project: current.root, role: 'main', busy: false, actions: ['send_turn'], ...extra };
}

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  posted.length = 0;
  availability = {
    providers: [
      { tool: 'claude', state: 'unknown' },
      { tool: 'codex', state: 'unknown' },
    ],
  };
  fetchMock.mockReset();
  fetchMock.mockImplementation((input, init) => {
    const path = requestUrl(input).replace(current.apiPath, '');
    const body = typeof init?.body === 'string' ? (JSON.parse(init.body) as Record<string, unknown>) : {};
    if (init?.method === 'POST') posted.push({ path, body });
    if (path.endsWith('/ai/launch-availability')) return Promise.resolve(Response.json(availability));
    const turn = /^\/drive\/connections\/([^/]+)\/turns$/.exec(path);
    if (turn)
      return Promise.resolve(Response.json(connection(decodeURIComponent(defined(turn[1])), 'x', { busy: true })));
    if (/^\/connections\/[^/]+\/message$/.test(path))
      return Promise.resolve(Response.json({ delivered: true, mechanism: 'synthetic', confirmed: true }));
    return Promise.reject(new Error(`unexpected request ${path}`));
  });
  vi.stubGlobal('fetch', fetchMock);
  const stored = new Map<string, string>();
  vi.stubGlobal('localStorage', {
    getItem: (key: string) => stored.get(key) ?? null,
    setItem: (key: string, value: string) => stored.set(key, value),
    removeItem: (key: string) => stored.delete(key),
  });
  vi.stubGlobal('document', { querySelector: () => null, querySelectorAll: () => [], dispatchEvent: vi.fn() });
  vi.stubGlobal(
    'requestAnimationFrame',
    vi.fn(() => 1),
  );
  vi.stubGlobal('cancelAnimationFrame', vi.fn());
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

function setup(options: { usesDefaults?: boolean; connections?: ToolConnection[]; chats?: DrawerAIChat[] } = {}) {
  const chats = signal<Record<string, DrawerAIChat[]>>({ p: options.chats ?? [] });
  const toasts: string[] = [];
  const created: { selection: AiLaunchSelection; options?: { connectionId?: string; quietFailure?: boolean } }[] = [];
  const failing = new Set<string>();
  const normalized = (value: Partial<AiToolDefaults> = {}): AiToolDefaults => ({
    tool: value.tool ?? 'claude',
    model: `${value.tool ?? 'claude'}-saved`,
  });
  const controller = createDriveConversationsController({
    projects: signal([current]),
    project: () => current,
    error: signal(''),
    terminalDrawerChatsByProject: chats,
    terminalDrawerSelected: signal('grid'),
    terminalGroups: signal<TerminalDashboardGroup[]>([]),
    createDrawerAIChat: (selection, createOptions) => {
      created.push({ selection, options: createOptions });
      if (failing.has(selection.tool)) return Promise.resolve(undefined);
      const id = createOptions?.connectionId ?? `hotsheet-drawer-chat-${selection.tool}`,
        tab: DrawerAIChat = {
          id: `ai-chat:${id}`,
          connectionId: id,
          tool: selection.tool,
          name: label(selection.tool),
        };
      chats.value = { ...chats.value, p: [...defined(chats.value.p), tab] };
      controller.driveConnectionsByProject.value = {
        ...controller.driveConnectionsByProject.value,
        p: [...defined(controller.driveConnectionsByProject.value.p), connection(id, selection.tool)],
      };
      return Promise.resolve(tab);
    },
    selectDrawerItem: vi.fn(),
    setTerminalDrawerVisible: vi.fn(),
    showToast: (message) => toasts.push(message),
    confirm: () => Promise.resolve(true),
    driveUsesDefaults: () => options.usesDefaults ?? true,
    aiConfiguration: () => ({
      restoreAiConfiguration: () => true,
      refreshAiConfiguration: () => Promise.resolve(),
      effectiveDriveSelection: () => normalized(),
      normalizedAiSelection: normalized,
      conversationAiSelection: () => ({ tool: 'claude' }) as never,
      aiToolLabel: label,
    }),
  });
  controller.driveConnectionsByProject.value = { p: options.connections ?? [] };
  return { controller, chats, toasts, created, failing };
}

const turns = () => posted.filter((item) => item.path.endsWith('/turns'));

describe('Drive with no provider override (HS2-E0QB55, CHOICE 3)', () => {
  it('Drives the default as before while it is not limited', async () => {
    const { controller, created, toasts } = setup();
    await controller.toggleSidebarDrive();
    expect(created.map((item) => [item.selection.tool, item.options?.connectionId])).toEqual([
      ['claude', sidebarDriveConnectionId('p', 'claude')],
    ]);
    expect(turns().map((item) => item.path)).toEqual([
      `/drive/connections/${sidebarDriveConnectionId('p', 'claude')}/turns`,
    ]);
    expect(toasts).toEqual([]);
  });

  it('passes over a limited default to the backup’s Drive chat, with its own saved settings', async () => {
    availability = {
      providers: [
        { tool: 'claude', state: 'limited', until_ms: NOW + 3_600_000 },
        { tool: 'codex', state: 'unknown' },
      ],
    };
    const { controller, created, toasts } = setup();
    await controller.toggleSidebarDrive();
    expect(created).toHaveLength(1);
    expect(created[0]?.selection).toEqual({ tool: 'codex', model: 'codex-saved' });
    expect(created[0]?.options?.connectionId).toBe(sidebarDriveConnectionId('p', 'codex'));
    expect(turns()[0]?.body.model).toBe('codex-saved');
    expect(toasts).toHaveLength(1);
    expect(toasts[0]).toMatch(/^Started on Codex\. Claude Code is at its usage limit until .+\.$/);
  });

  it('prefers the backup’s idle message-capable terminal over a new Drive chat', async () => {
    availability = {
      providers: [
        { tool: 'claude', state: 'limited' },
        { tool: 'codex', state: 'unknown' },
      ],
    };
    const terminal = connection('codex-terminal', 'codex', { actions: ['message'] });
    const { controller, created, toasts } = setup({ connections: [terminal] });
    await controller.toggleSidebarDrive();
    expect(created).toEqual([]);
    expect(posted.map((item) => item.path)).toEqual(['/connections/codex-terminal/message']);
    expect(toasts).toEqual([
      'Sent the Hot Sheet instruction to Codex session.',
      'Started on Codex. Claude Code is at its usage limit.',
    ]);
  });

  it('moves on when a backup’s Drive chat cannot start, and names it in the toast', async () => {
    availability = {
      providers: [
        { tool: 'claude', state: 'limited' },
        { tool: 'codex', state: 'unknown' },
        { tool: 'gemini', state: 'unknown' },
      ],
    };
    const { controller, created, failing, toasts } = setup();
    failing.add('codex');
    await controller.toggleSidebarDrive();
    expect(created.map((item) => [item.selection.tool, item.options?.quietFailure])).toEqual([
      ['codex', true],
      ['gemini', false],
    ]);
    expect(toasts).toEqual(['Started on gemini. Claude Code and Codex could not be used.']);
  });

  it('never falls back from a Drive provider override (CHOICE 1)', async () => {
    availability = {
      providers: [
        { tool: 'claude', state: 'limited' },
        { tool: 'codex', state: 'unknown' },
      ],
    };
    const { controller, created } = setup({ usesDefaults: false });
    await controller.toggleSidebarDrive();
    expect(posted.some((item) => item.path.endsWith('/ai/launch-availability'))).toBe(false);
    expect(fetchMock.mock.calls.some(([input]) => requestUrl(input).endsWith('/ai/launch-availability'))).toBe(false);
    expect(created.map((item) => item.selection.tool)).toEqual(['claude']);
  });
});

describe('a refused first turn moves to the next provider (HS2-E0QB55, CHOICE 2)', () => {
  const original = 'hotsheet-drawer-chat-original';
  const defaultChat: DrawerAIChat = {
    id: `ai-chat:${original}`,
    connectionId: original,
    tool: 'claude',
    name: 'Claude Code chat',
    fallback: true,
  };
  const refused = (turnId: string): TurnStreamEnvelope => ({
    connection_id: original,
    turn_id: turnId,
    event: {
      type: 'done',
      reason: 'failed',
      message: 'Synthetic limit',
      provider_limit: { kind: 'usage_limit', refused_before_execution: true },
    },
  });

  async function sendFirstTurn(chats: DrawerAIChat[] = [defaultChat]) {
    const setupResult = setup({ connections: [connection(original, 'claude')], chats });
    setupResult.controller.setConversationDraft('Summarize the synthetic plan.', original);
    await setupResult.controller.sendConversationTurn(original);
    const turnId = String(defined(turns()[0]).body.turn_id);
    return { ...setupResult, turnId };
  }

  it('sends the same message to the next provider and replaces the empty original tab', async () => {
    availability = {
      providers: [
        { tool: 'claude', state: 'limited' },
        { tool: 'codex', state: 'unknown' },
      ],
    };
    const { controller, chats, created, toasts, turnId } = await sendFirstTurn();
    expect(controller.claimTurnEvent(refused(turnId))).toBe(true);
    await vi.waitFor(() => {
      expect(turns()).toHaveLength(2);
    });
    expect(created.map((item) => item.selection.tool)).toEqual(['codex']);
    expect(turns()[1]?.path).toBe('/drive/connections/hotsheet-drawer-chat-codex/turns');
    expect(turns()[1]?.body.content).toBe('Summarize the synthetic plan.');
    await vi.waitFor(() => {
      expect(chats.value.p?.map((chat) => chat.connectionId)).toEqual(['hotsheet-drawer-chat-codex']);
    });
    expect(toasts).toEqual(['Started on Codex. Claude Code is at its usage limit.']);
    // The original's transcript, which only held the moved message, leaves with its tab.
    expect(Object.keys(controller.conversationStates.value)).toEqual(['hotsheet-drawer-chat-codex']);
  });

  it('leaves the failure where it is when no other provider is available', async () => {
    availability = {
      providers: [
        { tool: 'claude', state: 'limited' },
        { tool: 'codex', state: 'limited', until_ms: NOW + 60_000 },
      ],
    };
    const { controller, chats, created, toasts, turnId } = await sendFirstTurn();
    expect(controller.claimTurnEvent(refused(turnId))).toBe(true);
    await vi.waitFor(() => {
      expect(controller.conversationStates.value[original]?.activeAssistantId).toBeUndefined();
    });
    expect(created).toEqual([]);
    expect(chats.value.p).toEqual([defaultChat]);
    expect(toasts).toEqual([]);
    expect(turns()).toHaveLength(1);
  });

  it('does not move a limit after work, a named-provider chat, or a later turn', async () => {
    const { controller, turnId } = await sendFirstTurn();
    expect(
      controller.claimTurnEvent({
        ...refused(turnId),
        event: {
          type: 'done',
          reason: 'failed',
          provider_limit: { kind: 'usage_limit', refused_before_execution: false },
        },
      }),
    ).toBe(false);

    // A chat opened on a named provider is the person's pick (CHOICE 1).
    posted.length = 0;
    const named = await sendFirstTurn([{ ...defaultChat, fallback: undefined }]);
    expect(named.controller.claimTurnEvent(refused(named.turnId))).toBe(false);
  });
});
