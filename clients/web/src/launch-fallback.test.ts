import { describe, expect, it } from 'vitest';

import { launchFallbackToast, parseLaunchOutcome, skippedProvidersSentence } from './launch-fallback';
import { defined } from './test-defined';

const LABELS: Record<string, string> = { claude: 'Claude Code', codex: 'Codex', gemini: 'Gemini CLI' };
const label = (tool: string) => LABELS[tool] ?? tool;
const NOW = new Date(2026, 11, 8, 12, 0).getTime();

describe('default launch fallback (HS2-1D2JED)', () => {
  it('parses the reply, keeping only well-formed skipped providers', () => {
    expect(parseLaunchOutcome(undefined)).toBeUndefined();
    expect(parseLaunchOutcome({ skipped: [] })).toBeUndefined();
    expect(parseLaunchOutcome({ skipped: 'x', all_limited: false })).toBeUndefined();
    expect(
      parseLaunchOutcome({
        skipped: [
          { tool: 'claude', reason: 'limited', until_ms: 5 },
          { tool: 'codex', reason: 'failed', message: 'boom' },
          { tool: 'gemini', reason: 'other' },
          null,
        ],
        all_limited: false,
      }),
    ).toEqual({
      skipped: [
        { tool: 'claude', reason: 'limited', until_ms: 5 },
        { tool: 'codex', reason: 'failed', message: 'boom' },
      ],
      all_limited: false,
    });
  });

  it('says nothing when the default started or there is no launch outcome', () => {
    expect(launchFallbackToast('claude', undefined, label, NOW)).toBeUndefined();
    expect(launchFallbackToast('claude', { skipped: [], all_limited: false }, label, NOW)).toBeUndefined();
  });

  it('names the backup and why the default was skipped, as the approved mock reads', () => {
    const until = new Date(2026, 11, 8, 15, 40).getTime();
    expect(
      launchFallbackToast(
        'codex',
        { skipped: [{ tool: 'claude', reason: 'limited', until_ms: until }], all_limited: false },
        label,
        NOW,
        'en-US',
      ),
    ).toBe('Started on Codex. Claude Code is at its usage limit until 3:40 PM.');
    expect(
      launchFallbackToast('codex', { skipped: [{ tool: 'claude', reason: 'limited' }], all_limited: false }, label),
    ).toBe('Started on Codex. Claude Code is at its usage limit.');
    expect(
      launchFallbackToast('codex', { skipped: [{ tool: 'claude', reason: 'failed' }], all_limited: false }, label),
    ).toBe('Started on Codex. Claude Code could not start.');
  });

  it('names several skipped providers together', () => {
    const limited = [
      { tool: 'claude', reason: 'limited' as const },
      { tool: 'codex', reason: 'limited' as const },
    ];
    expect(launchFallbackToast('gemini', { skipped: limited, all_limited: false }, label)).toBe(
      'Started on Gemini CLI. Claude Code and Codex are at their usage limits.',
    );
    expect(
      launchFallbackToast(
        'gemini',
        { skipped: [defined(limited[0]), { tool: 'codex', reason: 'failed' }], all_limited: false },
        label,
      ),
    ).toBe('Started on Gemini CLI. Claude Code and Codex could not be used.');
  });

  it('warns once when every provider looked limited and the default started anyway', () => {
    expect(
      launchFallbackToast('claude', { skipped: [{ tool: 'codex', reason: 'limited' }], all_limited: true }, label),
    ).toBe('Every AI tool looks limited. Started Claude Code anyway; it may stop at its limit.');
  });
});

describe('the skipped-provider sentence (HS2-99S0ME)', () => {
  it('says why providers were passed over, as the toast does, and nothing when none were', () => {
    const until = new Date(2026, 11, 8, 15, 40).getTime();
    expect(skippedProvidersSentence([], label, NOW)).toBeUndefined();
    expect(
      skippedProvidersSentence([{ tool: 'claude', reason: 'limited', until_ms: until }], label, NOW, 'en-US'),
    ).toBe('Claude Code is at its usage limit until 3:40 PM.');
    expect(skippedProvidersSentence([{ tool: 'claude', reason: 'limited' }], label, NOW)).toBe(
      'Claude Code is at its usage limit.',
    );
    expect(
      skippedProvidersSentence(
        [
          { tool: 'claude', reason: 'limited' },
          { tool: 'gemini', reason: 'limited' },
        ],
        label,
        NOW,
      ),
    ).toBe('Claude Code and Gemini CLI are at their usage limits.');
  });
});
