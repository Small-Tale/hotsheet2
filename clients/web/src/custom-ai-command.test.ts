import { describe, expect, it } from 'vitest';

import type { AiCommandRun, AiToolDefaults, AiToolDescriptor, ToolConnection } from './api';
import {
  aiCommandRunMessage,
  customAiCommandSignal,
  customAiCommandTicket,
  HOTSHEET_SKILL_SIGNAL,
  seedAiCommandRun,
} from './custom-ai-command';
import { defined } from './test-defined';

const connection = (value: Partial<ToolConnection> & Pick<ToolConnection, 'id'>): ToolConnection => ({
  tool: 'codex',
  project: '/work/demo.hs2',
  role: 'main',
  busy: false,
  actions: ['send_turn'],
  ...value,
  id: value.id,
});

const defaults: AiToolDefaults = {
  tool: 'codex',
  model: 'codex-default',
  effort: 'low',
  permission_mode: 'on-request',
  fallback_tools: ['Claude', 'claude', 'gemini'],
  providers: { claude: { model: 'sonnet', effort: 'high', permission_mode: 'plan' } },
};

const tools: AiToolDescriptor[] = [
  {
    id: 'codex',
    display_name: 'Codex',
    models: [
      { id: 'codex-default', label: 'Codex Default', effort_levels: ['low', 'medium'] },
      { id: 'codex-review', label: 'Codex Review', effort_levels: ['high'] },
    ],
    default_effort: 'low',
    permission_modes: [{ id: 'on-request', label: 'Ask', description: 'Ask when needed.' }],
  },
  {
    id: 'claude',
    display_name: 'Claude',
    models: [{ id: 'sonnet', label: 'Sonnet', effort_levels: ['low', 'high'] }],
    permission_modes: [
      { id: 'default', label: 'Default', description: 'Use normal permissions.' },
      { id: 'plan', label: 'Plan', description: 'Read and plan only.' },
    ],
  },
];

describe('custom AI commands', () => {
  it('becomes an urgent Up Next task that preserves the configured prompt', () => {
    expect(
      customAiCommandTicket({ id: 'review', title: ' Review changes ', kind: 'ai', prompt: ' Inspect the diff ' }),
    ).toEqual({
      title: 'Review changes',
      details: 'Inspect the diff',
      category: 'task',
      priority: 'urgent',
      up_next: true,
      tags: ['hs2-command:review'],
    });
    expect(HOTSHEET_SKILL_SIGNAL).toBe('$hotsheet');
  });

  it('prefers an idle sendable main connection for the configured tool', () => {
    const connections = [
      connection({ id: 'busy-main', busy: true }),
      connection({ id: 'worker', role: 'worker' }),
      connection({ id: 'claude-main', tool: 'Claude' }),
      connection({ id: 'codex-main' }),
    ];
    expect(customAiCommandSignal(connections, { tool: 'CODEX' }, defaults, tools)?.connection.id).toBe('codex-main');
    expect(customAiCommandSignal(connections, {}, { tool: 'claude' }, tools)?.connection.id).toBe('claude-main');
  });

  it('does not signal a busy, read-only, or mismatched connection', () => {
    const connections = [
      connection({ id: 'busy', busy: true }),
      connection({ id: 'readonly', actions: ['interrupt'] }),
      connection({ id: 'claude', tool: 'claude' }),
    ];
    expect(customAiCommandSignal(connections, { tool: 'codex' }, { tool: 'codex' }, tools)).toBeUndefined();
  });

  it('HS2-3WZT3W chooses the first idle configured backup and uses only its settings', () => {
    const claude = connection({ id: 'claude-backup', tool: 'Claude' });
    const connections = [
      connection({ id: 'codex-busy', busy: true }),
      connection({ id: 'gemini', tool: 'gemini' }),
      claude,
    ];
    const command = { tool: 'codex', model: 'codex-review', effort: 'high' };
    expect(customAiCommandSignal(connections, command, defaults, tools)).toEqual({
      connection: claude,
      selection: { model: 'sonnet', effort: 'high', permission_mode: 'plan' },
    });
    const [busy, gemini] = connections;
    expect(customAiCommandSignal([defined(busy), defined(gemini)], command, defaults, tools)).toEqual({
      connection: gemini,
      selection: {},
    });
    expect(customAiCommandSignal([defined(busy)], command, defaults, tools)).toBeUndefined();
  });

  it('HS2-3WZT3W keeps inherited overrides off a backup promoted by discovery', () => {
    const claude = connection({ id: 'claude-backup', tool: 'claude' });
    expect(
      customAiCommandSignal(
        [claude],
        { model: 'codex-review', effort: 'high' },
        {
          tool: 'claude',
          model: 'sonnet',
          effort: 'low',
          permission_mode: 'plan',
          configured_tool_order: ['codex', 'claude'],
        },
        tools,
      ),
    ).toEqual({
      connection: claude,
      selection: { model: 'sonnet', effort: 'low', permission_mode: 'plan' },
    });
  });

  it('uses the explicit provider before project backups and keeps its model and effort compatible', () => {
    const codex = connection({ id: 'codex' });
    const claude = connection({ id: 'claude', tool: 'claude' });
    expect(customAiCommandSignal([claude, codex], { model: 'codex-review' }, defaults, tools)).toEqual({
      connection: codex,
      selection: { model: 'codex-review', effort: 'high', permission_mode: 'on-request' },
    });
    expect(customAiCommandSignal([codex, claude], { tool: 'claude', effort: 'low' }, defaults, tools)).toEqual({
      connection: claude,
      selection: { model: 'sonnet', effort: 'low', permission_mode: 'plan' },
    });
  });
});

describe('HS2-17Y2EC AI command run message', () => {
  const result = (value: Partial<AiCommandRun>): AiCommandRun => ({
    action: 'create_ticket',
    delivery: 'queued',
    ticket: { slug: 'HS2-RUN001' } as AiCommandRun['ticket'],
    run: { id: 'run', command_id: 'review', state: 'completed', output: [] },
    ...value,
  });
  const label = (tool: string) => (tool === 'codex' ? 'Codex' : tool);

  it('HS2-3WZT3W retains the accepting provider when a stream update beats the launch response', () => {
    const launched: AiCommandRun['run'] = {
      ...result({}).run,
      launch: { kind: 'ai', tool: 'codex' },
    };
    const observed: AiCommandRun['run'] = { ...launched, launch: { kind: 'ai', tool: 'claude' } };
    expect(seedAiCommandRun([observed], launched)).toEqual([observed]);
    expect(seedAiCommandRun([], launched)).toEqual([launched]);
  });

  it('names the outcome of each action', () => {
    expect(aiCommandRunMessage(result({}), label)).toBe('Queued HS2-RUN001.');
    expect(
      aiCommandRunMessage(
        result({
          action: 'new_ai_session',
          delivery: 'started',
          run: {
            id: 'run',
            command_id: 'review',
            state: 'completed',
            output: [],
            launch: { kind: 'ai', tool: 'codex' },
          },
        }),
        label,
      ),
    ).toBe('Started HS2-RUN001 in a Codex session.');
    expect(aiCommandRunMessage(result({ action: 'new_ai_session', delivery: 'started' }), label)).toBe(
      'Started HS2-RUN001 in an AI session.',
    );
    expect(
      aiCommandRunMessage(
        result({ action: 'reuse_or_new_ai_session', delivery: 'failed', reason: 'ai_handoff_failed' }),
        label,
      ),
    ).toBe('Queued HS2-RUN001; no AI session could start it (the AI session did not start).');
    expect(aiCommandRunMessage(result({ delivery: 'failed', reason: 'outside_focused_milestones' }), label)).toBe(
      'Queued HS2-RUN001; no AI session could start it (the ticket is outside the project’s focused milestones).',
    );
    expect(aiCommandRunMessage(result({ delivery: 'failed', reason: 'milestone_focus_unavailable' }), label)).toBe(
      'Queued HS2-RUN001; no AI session could start it (the project’s work focus is unavailable).',
    );
    expect(aiCommandRunMessage(result({ delivery: 'failed', reason: 'new_code' }), label)).toBe(
      'Queued HS2-RUN001; no AI session could start it (new_code).',
    );
    expect(aiCommandRunMessage(result({ delivery: 'failed' }), label)).toBe(
      'Queued HS2-RUN001; no AI session could start it.',
    );
  });
});
