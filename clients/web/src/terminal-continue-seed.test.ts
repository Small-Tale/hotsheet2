import { describe, expect, it } from 'vitest';

import { parseTerminalInfo } from './server-response-parsers';
import { continueSeedToast, parseContinueSeed } from './terminal-continue-seed';

describe('terminal continue seed (HS2-7NSYRN)', () => {
  it('parses seeded and unseeded replies and rejects malformed ones', () => {
    expect(parseContinueSeed({ status: 'seeded', source_tool: 'claude', turns: 4, omitted_turns: 2 })).toEqual({
      status: 'seeded',
      source_tool: 'claude',
      turns: 4,
      omitted_turns: 2,
    });
    expect(
      parseContinueSeed({ status: 'unseeded', turns: 0, omitted_turns: 0, reason: 'no_session_record', extra: 1 }),
    ).toEqual({ status: 'unseeded', turns: 0, omitted_turns: 0, reason: 'no_session_record' });
    for (const value of [
      undefined,
      null,
      'seeded',
      { status: 'other', turns: 0, omitted_turns: 0 },
      { status: 'seeded', turns: '1', omitted_turns: 0 },
      { status: 'seeded', turns: 1 },
      { status: 'unseeded', turns: 0, omitted_turns: 0 },
      { status: 'unseeded', turns: 0, omitted_turns: 0, reason: 'unknown_reason' },
    ])
      expect(parseContinueSeed(value)).toBeUndefined();
  });

  it('reads the seed on a created terminal reply and refuses a malformed one', () => {
    const reply = { id: 't1', alive: true, busy: false, tool: 'codex' };
    expect(parseTerminalInfo({ ...reply, seed: { status: 'seeded', turns: 1, omitted_turns: 0 } }).seed).toEqual({
      status: 'seeded',
      turns: 1,
      omitted_turns: 0,
    });
    expect(parseTerminalInfo(reply).seed).toBeUndefined();
    expect(() => parseTerminalInfo({ ...reply, seed: { status: 'seeded' } })).toThrow();
  });

  it('says whether the new shell was seeded, how much was left out, and why not', () => {
    const seeded = { status: 'seeded', turns: 6, omitted_turns: 0 } as const;
    expect(continueSeedToast(seeded, 'Codex', 'Claude Code')).toBe(
      'Continued on Codex with the Claude Code transcript.',
    );
    expect(continueSeedToast({ ...seeded, omitted_turns: 9 }, 'Codex', 'Claude Code')).toBe(
      'Continued on Codex with the latest 6 turns of the Claude Code transcript.',
    );
    const unseeded = (reason: NonNullable<Parameters<typeof continueSeedToast>[0]>['reason']) =>
      continueSeedToast({ status: 'unseeded', turns: 0, omitted_turns: 0, reason }, 'Codex', 'Claude Code');
    expect(unseeded('no_session_record')).toBe(
      'Opened a Codex shell without the transcript. The Claude Code session reported none.',
    );
    expect(unseeded('transcript_unavailable')).toBe(
      'Opened a Codex shell without the transcript. Claude Code keeps none that Hot Sheet can read.',
    );
    expect(unseeded('transcript_empty')).toBe(
      'Opened a Codex shell. The Claude Code session had no conversation to carry over.',
    );
    expect(unseeded('target_cannot_receive')).toBe(
      'Opened a Codex shell without the Claude Code transcript. Codex cannot receive it.',
    );
    expect(continueSeedToast(undefined, 'Codex', 'Claude Code')).toBe(
      'Opened a Codex shell without the Claude Code transcript.',
    );
  });
});
