import { describe, expect, it } from 'vitest';

import {
  chatContinueView,
  haltContinueTool,
  isLimitHalt,
  type LaunchAvailability,
  nextAvailableProvider,
  nextResetMs,
  parseLaunchAvailability,
  readsLimited,
  trackLimitBlockedChats,
} from './continue-offer';

const NOW = 1_800_000_000_000;
const RESET = NOW + 3_600_000;

function order(...providers: LaunchAvailability['providers']): LaunchAvailability {
  return { providers };
}

const codexLimited = order(
  { tool: 'codex', state: 'limited', until_ms: RESET },
  { tool: 'claude', state: 'available' },
  { tool: 'gemini', state: 'unknown' },
);

describe('Continue with the next available provider (HS2-NAR3Y0)', () => {
  it('parses the reply and refuses a malformed one', () => {
    expect(
      parseLaunchAvailability({
        providers: [
          { tool: 'codex', state: 'limited', until_ms: RESET },
          { tool: 'claude', state: 'degraded' },
        ],
      }),
    ).toEqual(order({ tool: 'codex', state: 'limited', until_ms: RESET }, { tool: 'claude', state: 'degraded' }));
    expect(parseLaunchAvailability({ providers: [] })).toEqual(order());
    for (const bad of [
      null,
      {},
      { providers: 'x' },
      { providers: [{ tool: 'codex', state: 'exhausted' }] },
      { providers: [{ state: 'available' }] },
      { providers: [{ tool: 'codex', state: 'limited', until_ms: 'soon' }] },
      { providers: [null] },
    ])
      expect(() => parseLaunchAvailability(bad)).toThrow(/launch availability/);
  });

  it('reads Limited only until the reset passes', () => {
    expect(readsLimited(codexLimited, 'codex', NOW)).toBe(true);
    expect(readsLimited(codexLimited, 'codex', RESET)).toBe(false);
    expect(readsLimited(codexLimited, 'claude', NOW)).toBe(false);
    expect(readsLimited(codexLimited, 'missing', NOW)).toBe(false);
    // A limit without a known reset stays Limited until an event changes the reading.
    expect(readsLimited(order({ tool: 'codex', state: 'limited' }), 'codex', NOW + 1e12)).toBe(true);
  });

  it('names the first provider of the saved order that is not blocked and not Limited', () => {
    expect(nextAvailableProvider(codexLimited, 'codex', NOW)).toBe('claude');
    const twoLimited = order(
      { tool: 'claude', state: 'limited', until_ms: RESET },
      { tool: 'codex', state: 'limited', until_ms: RESET + 1 },
      { tool: 'gemini', state: 'degraded' },
    );
    // Degraded and Unknown are tried, as the default-launch walk tries them.
    expect(nextAvailableProvider(twoLimited, 'claude', NOW)).toBe('gemini');
    expect(nextAvailableProvider(order({ tool: 'claude', state: 'limited' }), 'claude', NOW)).toBeUndefined();
    expect(
      nextAvailableProvider(
        order({ tool: 'claude', state: 'limited' }, { tool: 'codex', state: 'limited', until_ms: RESET }),
        'claude',
        NOW,
      ),
    ).toBeUndefined();
    // Once the other provider's reset passes it is available again.
    expect(
      nextAvailableProvider(
        order({ tool: 'claude', state: 'limited' }, { tool: 'codex', state: 'limited', until_ms: RESET }),
        'claude',
        RESET,
      ),
    ).toBe('codex');
  });

  it('finds the earliest future reset for the local re-render', () => {
    expect(
      nextResetMs(
        order(
          { tool: 'a', state: 'limited', until_ms: RESET + 5 },
          { tool: 'b', state: 'limited', until_ms: RESET },
          { tool: 'c', state: 'limited', until_ms: NOW - 1 },
          { tool: 'd', state: 'limited' },
          { tool: 'e', state: 'available' },
        ),
        NOW,
      ),
    ).toBe(RESET);
    expect(nextResetMs(order({ tool: 'a', state: 'available' }), NOW)).toBeUndefined();
  });

  it('treats only typed limit error types as limit halts', () => {
    for (const type of ['rate_limit', 'rate_limit_exceeded', 'usage_limit_exceeded', ' Usage_Limit_Exceeded '])
      expect(isLimitHalt(type)).toBe(true);
    for (const type of ['overloaded', 'server_overloaded', 'unknown', '']) expect(isLimitHalt(type)).toBe(false);
  });

  describe('a blocked chat', () => {
    const chat = { connectionId: 'c1', tool: 'codex', error: 'The turn failed.' };

    it('shows its failure with Continue while its provider reads Limited', () => {
      expect(chatContinueView(chat, new Set(), codexLimited, NOW)).toEqual({
        error: 'The turn failed.',
        continueWith: 'claude',
      });
    });

    it('keeps the failure but offers nothing when no other provider is available', () => {
      const allLimited = order(
        { tool: 'codex', state: 'limited', until_ms: RESET },
        { tool: 'claude', state: 'limited', until_ms: RESET },
      );
      expect(chatContinueView(chat, new Set(['c1']), allLimited, NOW)).toEqual({ error: 'The turn failed.' });
    });

    it('hides the limit failure and Continue once the provider reads Available again', () => {
      expect(chatContinueView(chat, new Set(['c1']), codexLimited, RESET)).toEqual({});
      const recovered = order({ tool: 'codex', state: 'available' }, { tool: 'claude', state: 'available' });
      expect(chatContinueView(chat, new Set(['c1']), recovered, NOW)).toEqual({});
    });

    it('keeps an unrelated failure, and shows nothing before the reading arrives', () => {
      const recovered = order({ tool: 'codex', state: 'available' }, { tool: 'claude', state: 'available' });
      expect(chatContinueView(chat, new Set(), recovered, NOW)).toEqual({ error: 'The turn failed.' });
      expect(chatContinueView(chat, new Set(['c1']), undefined, NOW)).toEqual({ error: 'The turn failed.' });
      expect(chatContinueView({ connectionId: 'c1', tool: 'codex' }, new Set(['c1']), codexLimited, NOW)).toEqual({});
    });

    it('remembers a failure seen while Limited until the failure clears, then forgets it', () => {
      const reading = () => codexLimited;
      const first = trackLimitBlockedChats(new Set(), [chat], reading, NOW);
      expect([...first]).toEqual(['c1']);
      // Unchanged input returns the same set, so the caller skips the write.
      expect(trackLimitBlockedChats(first, [chat], reading, NOW)).toBe(first);
      // After the reset the chat is still remembered, so its limit failure stays hidden.
      expect(trackLimitBlockedChats(first, [chat], reading, RESET)).toBe(first);
      // A later turn clears the failure: the chat is forgotten.
      const cleared = trackLimitBlockedChats(first, [{ ...chat, error: undefined }], reading, RESET);
      expect(cleared.size).toBe(0);
      // A failure while the provider reads Available is not a limit failure.
      expect(trackLimitBlockedChats(new Set(), [chat], reading, RESET).size).toBe(0);
      // No reading yet: nothing is learned.
      expect(trackLimitBlockedChats(new Set(), [chat], () => undefined, NOW).size).toBe(0);
      // Interleaved chats: one joins while another leaves.
      const other = { connectionId: 'c2', tool: 'codex', error: 'Also failed.' };
      const both = trackLimitBlockedChats(first, [{ ...chat, error: undefined }, other], reading, NOW);
      expect([...both]).toEqual(['c2']);
    });
  });

  describe('a terminal halt', () => {
    it('offers Continue for a limit halt while its tool reads Limited', () => {
      expect(haltContinueTool({ error_type: 'usage_limit_exceeded' }, 'codex', codexLimited, NOW)).toBe('claude');
    });

    it('offers nothing for another halt, an unknown tool, a missing reading or a recovered tool', () => {
      expect(haltContinueTool({ error_type: 'overloaded' }, 'codex', codexLimited, NOW)).toBeUndefined();
      expect(haltContinueTool({ error_type: 'rate_limit' }, undefined, codexLimited, NOW)).toBeUndefined();
      expect(haltContinueTool({ error_type: 'rate_limit' }, 'codex', undefined, NOW)).toBeUndefined();
      expect(haltContinueTool({ error_type: 'rate_limit' }, 'codex', codexLimited, RESET)).toBeUndefined();
    });
  });
});
