import { describe, expect, it } from 'vitest';

import type { ClientTurnEvent, ToolConnection, TurnStreamEnvelope } from './api';
import type { LaunchAvailability } from './continue-offer';
import {
  createFirstTurnWatches,
  defaultDriveChoice,
  movedFirstTurnToast,
  nextFirstTurnProviders,
  planDefaultDrive,
  turnProviderLimit,
} from './first-turn-fallback';

const NOW = 1_800_000_000_000;
const RESET = NOW + 3_600_000;
const label = (tool: string) => ({ claude: 'Claude Code', codex: 'Codex', gemini: 'Gemini' })[tool] ?? tool;

function order(...providers: LaunchAvailability['providers']): LaunchAvailability {
  return { providers };
}

function terminal(id: string, tool: string, busy = false): ToolConnection {
  return { id, tool, project: '/synthetic', role: 'main', busy, actions: ['message'] };
}

const refusedDone: ClientTurnEvent = {
  type: 'done',
  reason: 'failed',
  message: 'Synthetic limit',
  provider_limit: { kind: 'usage_limit', resets_at_ms: RESET, refused_before_execution: true },
};

describe('the turn limit of a done event (HS2-E0QB55)', () => {
  it('reads a failed turn’s typed limit and ignores anything else', () => {
    expect(turnProviderLimit(refusedDone)).toEqual({
      kind: 'usage_limit',
      resets_at_ms: RESET,
      refused_before_execution: true,
    });
    expect(
      turnProviderLimit({
        type: 'done',
        reason: 'failed',
        provider_limit: { kind: 'rate_limit', refused_before_execution: false },
      }),
    ).toEqual({ kind: 'rate_limit', refused_before_execution: false });
    for (const event of [
      { type: 'done', reason: 'failed' },
      { type: 'done', reason: 'completed', provider_limit: refusedDone.provider_limit },
      { type: 'output', content: 'x', truncated: false },
      { type: 'done', reason: 'failed', provider_limit: { kind: 'other', refused_before_execution: true } },
      { type: 'done', reason: 'failed', provider_limit: { kind: 'usage_limit' } },
      { type: 'done', reason: 'failed', provider_limit: 'usage_limit' },
    ] as ClientTurnEvent[])
      expect(turnProviderLimit(event)).toBeUndefined();
  });
});

describe('Drive walks the saved order when the default is limited (HS2-E0QB55, CHOICE 3)', () => {
  const connections = [
    terminal('claude-busy', 'claude', true),
    terminal('codex-busy', 'codex', true),
    terminal('codex-idle', 'codex'),
    terminal('gemini-busy', 'gemini', true),
  ];

  it('keeps today’s choice for an unlimited default: its terminals, busy or not', () => {
    const plan = planDefaultDrive(
      order({ tool: 'claude', state: 'available' }, { tool: 'codex', state: 'unknown' }),
      'claude',
      connections,
      NOW,
    );
    expect(plan.steps[0]).toEqual({ tool: 'claude', kind: 'session', connection: connections[0] });
    expect(plan.launch).toEqual({ skipped: [], all_limited: false });
    // Without a terminal the default Drives in its Drive chat.
    expect(planDefaultDrive(order({ tool: 'claude', state: 'unknown' }), 'claude', [], NOW).steps).toEqual([
      { tool: 'claude', kind: 'drive' },
    ]);
  });

  it('passes over a limited default to each backup’s idle terminal, then its Drive chat', () => {
    const plan = planDefaultDrive(
      order(
        { tool: 'claude', state: 'limited', until_ms: RESET },
        { tool: 'codex', state: 'unknown' },
        { tool: 'gemini', state: 'degraded' },
      ),
      'claude',
      connections,
      NOW,
    );
    expect(plan.steps).toEqual([
      { tool: 'codex', kind: 'session', connection: connections[2] },
      // A backup’s busy terminal is not idle, so Drive opens its Drive chat instead.
      { tool: 'gemini', kind: 'drive' },
    ]);
    expect(plan.launch).toEqual({
      skipped: [{ tool: 'claude', reason: 'limited', until_ms: RESET }],
      all_limited: false,
    });
  });

  it('tries the default first again once its limit resets', () => {
    const limitedUntilNow = order(
      { tool: 'claude', state: 'limited', until_ms: NOW },
      { tool: 'codex', state: 'unknown' },
    );
    expect(planDefaultDrive(limitedUntilNow, 'claude', [], NOW).steps.map((step) => step.tool)).toEqual([
      'claude',
      'codex',
    ]);
  });

  it('uses the default anyway when every provider reads limited', () => {
    const plan = planDefaultDrive(
      order({ tool: 'claude', state: 'limited', until_ms: RESET }, { tool: 'codex', state: 'limited' }),
      'claude',
      [],
      NOW,
    );
    expect(plan.steps).toEqual([{ tool: 'claude', kind: 'drive' }]);
    expect(plan.launch).toEqual({ skipped: [{ tool: 'codex', reason: 'limited' }], all_limited: true });
  });

  it('has no step for a moved turn once every untried provider is limited', () => {
    const availability = order(
      { tool: 'claude', state: 'unknown' },
      { tool: 'codex', state: 'limited', until_ms: RESET },
    );
    expect(planDefaultDrive(availability, 'claude', [], NOW, ['claude']).steps).toEqual([]);
    expect(planDefaultDrive(availability, 'claude', [], NOW, ['claude', 'codex']).steps).toEqual([]);
  });

  it('falls back to today’s default without a reading, and puts a missing default first', () => {
    expect(planDefaultDrive(undefined, 'claude', connections, NOW).steps).toEqual([
      { tool: 'claude', kind: 'session', connection: connections[0] },
    ]);
    expect(
      planDefaultDrive(order({ tool: 'codex', state: 'unknown' }), 'claude', [], NOW).steps.map((step) => step.tool),
    ).toEqual(['claude', 'codex']);
  });
});

describe('a refused first turn moves to the next provider (HS2-E0QB55, CHOICE 2)', () => {
  const availability = order(
    { tool: 'claude', state: 'limited', until_ms: RESET },
    { tool: 'codex', state: 'unknown' },
    { tool: 'gemini', state: 'limited', until_ms: RESET },
  );

  it('names the untried providers that do not read limited, in the saved order', () => {
    expect(nextFirstTurnProviders(availability, ['claude'], NOW)).toEqual(['codex']);
    expect(nextFirstTurnProviders(availability, ['claude', 'codex'], NOW)).toEqual([]);
    // A tried provider is never chosen again, even when it does not read limited yet.
    expect(nextFirstTurnProviders(order({ tool: 'claude', state: 'available' }), ['claude'], NOW)).toEqual([]);
  });

  it('says where the turn went and why, once', () => {
    expect(
      movedFirstTurnToast('codex', 'claude', { kind: 'usage_limit', refused_before_execution: true }, label, NOW),
    ).toBe('Started on Codex. Claude Code is at its usage limit.');
    expect(
      movedFirstTurnToast(
        'codex',
        'claude',
        { kind: 'usage_limit', resets_at_ms: RESET, refused_before_execution: true },
        label,
        NOW,
        'en-US',
      ),
    ).toMatch(/^Started on Codex\. Claude Code is at its usage limit until .+\.$/);
  });

  it('watches a first turn and hands back only a refusal of that turn', () => {
    const watches = createFirstTurnWatches();
    const watch = {
      projectId: 'p',
      connectionId: 'chat-1',
      turnId: 'turn-1',
      tool: 'claude',
      content: 'Summarize the synthetic plan.',
      kind: 'chat' as const,
      tried: ['claude'],
    };
    const envelope = (event: ClientTurnEvent, turnId = 'turn-1', connectionId = 'chat-1'): TurnStreamEnvelope => ({
      connection_id: connectionId,
      turn_id: turnId,
      event,
    });
    watches.watch(watch);
    // Other events, another connection, and an earlier turn’s late done leave the watch alone.
    expect(watches.take(envelope({ type: 'output', content: 'x', truncated: false }))).toBeUndefined();
    expect(watches.take(envelope(refusedDone, 'turn-1', 'chat-2'))).toBeUndefined();
    expect(watches.take(envelope(refusedDone, 'turn-0'))).toBeUndefined();
    expect(watches.has('chat-1')).toBe(true);
    expect(watches.take(envelope(refusedDone))).toEqual({
      watch,
      limit: { kind: 'usage_limit', resets_at_ms: RESET, refused_before_execution: true },
    });
    // The watch ends with its turn.
    expect(watches.has('chat-1')).toBe(false);
    expect(watches.take(envelope(refusedDone))).toBeUndefined();

    // A limit after work, another failure, or a finished turn ends the watch without a move.
    for (const event of [
      { type: 'done', reason: 'failed', provider_limit: { kind: 'usage_limit', refused_before_execution: false } },
      { type: 'done', reason: 'failed', message: 'Synthetic failure' },
      { type: 'done', reason: 'completed' },
    ] as ClientTurnEvent[]) {
      watches.watch(watch);
      expect(watches.take(envelope(event))).toBeUndefined();
      expect(watches.has('chat-1')).toBe(false);
    }
    watches.watch(watch);
    watches.forget('chat-1');
    expect(watches.take(envelope(refusedDone))).toBeUndefined();
    // A done without a turn id still belongs to the watched turn.
    watches.watch({ ...watch, turnId: undefined });
    expect(watches.take({ connection_id: 'chat-1', event: refusedDone })?.watch.connectionId).toBe('chat-1');
  });
});

describe('the Drive button names the provider the walk will use (HS2-99S0ME, option B)', () => {
  const connections = [terminal('codex-idle', 'codex'), terminal('gemini-busy', 'gemini', true)];

  it('names the default without a reading or while it does not read Limited', () => {
    expect(defaultDriveChoice(undefined, 'claude', connections, NOW)).toEqual({
      step: { tool: 'claude', kind: 'drive' },
      passedOver: [],
      allLimited: false,
    });
    expect(
      defaultDriveChoice(
        order({ tool: 'claude', state: 'degraded' }, { tool: 'codex', state: 'limited', until_ms: RESET }),
        'claude',
        connections,
        NOW,
      ),
    ).toEqual({ step: { tool: 'claude', kind: 'drive' }, passedOver: [], allLimited: false });
  });

  it('names the backup the walk starts on, and only the providers it passes over ahead of it', () => {
    const choice = defaultDriveChoice(
      order(
        { tool: 'claude', state: 'limited', until_ms: RESET },
        { tool: 'codex', state: 'available' },
        { tool: 'gemini', state: 'limited' },
      ),
      'claude',
      connections,
      NOW,
    );
    // The same first step a press takes: the backup's idle terminal.
    expect(choice.step).toEqual({ tool: 'codex', kind: 'session', connection: connections[0] });
    expect(choice.passedOver).toEqual([{ tool: 'claude', reason: 'limited', until_ms: RESET }]);
    expect(choice.allLimited).toBe(false);
    // A busy backup terminal is not a walked-to step, so the backup's Drive chat is.
    expect(
      defaultDriveChoice(
        order({ tool: 'claude', state: 'limited' }, { tool: 'gemini', state: 'unknown' }),
        'claude',
        connections,
        NOW,
      ).step,
    ).toEqual({ tool: 'gemini', kind: 'drive' });
  });

  it('returns to the default once its reset passes, and moves again when it reads Limited again', () => {
    const limited = order({ tool: 'claude', state: 'limited', until_ms: RESET }, { tool: 'codex', state: 'available' });
    expect(defaultDriveChoice(limited, 'claude', [], NOW).step.tool).toBe('codex');
    expect(defaultDriveChoice(limited, 'claude', [], RESET).step.tool).toBe('claude');
    const recovered = order({ tool: 'claude', state: 'available' }, { tool: 'codex', state: 'available' });
    expect(defaultDriveChoice(recovered, 'claude', [], NOW).step.tool).toBe('claude');
    const again = order({ tool: 'claude', state: 'limited' }, { tool: 'codex', state: 'available' });
    expect(defaultDriveChoice(again, 'claude', [], NOW)).toMatchObject({
      step: { tool: 'codex' },
      passedOver: [{ tool: 'claude', reason: 'limited' }],
    });
  });

  it('keeps the first provider when every one reads Limited, and says so instead of naming them', () => {
    expect(
      defaultDriveChoice(
        order({ tool: 'claude', state: 'limited' }, { tool: 'codex', state: 'limited', until_ms: RESET }),
        'claude',
        [],
        NOW,
      ),
    ).toEqual({ step: { tool: 'claude', kind: 'drive' }, passedOver: [], allLimited: true });
  });
});
