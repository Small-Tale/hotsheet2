import { describe, expect, it } from 'vitest';

import { ACTION_LOG_LIMIT, appendActionLogEntries, describeDemoAction, normalizedText } from './action-log';

/** A minimal element for `describeDemoAction`, which reads only attributes and text. */
const element = (attributes: Record<string, string>, text = '') =>
  ({ getAttribute: (name: string) => attributes[name] ?? null, textContent: text }) as unknown as Element;

describe('UX demo action log (HS2-89692E)', () => {
  it('numbers entries newest first and skips blank text', () => {
    const first = appendActionLogEntries(
      [],
      [
        { kind: 'action', text: 'Remove (remove-tag)' },
        { kind: 'report', text: '   ' },
        { kind: 'report', text: 'Remove  requested\nfor demo-tag' },
      ],
    );
    expect(first).toEqual([
      { sequence: 2, kind: 'report', text: 'Remove requested for demo-tag' },
      { sequence: 1, kind: 'action', text: 'Remove (remove-tag)' },
    ]);
    const second = appendActionLogEntries(first, [{ kind: 'action', text: 'Remove (remove-tag)' }]);
    expect(second.map((entry) => entry.sequence)).toEqual([3, 2, 1]);
    expect(second[0]).toEqual({ sequence: 3, kind: 'action', text: 'Remove (remove-tag)' });
    expect(appendActionLogEntries(second, [])).toBe(second);
  });

  it('keeps only the newest entries past the limit, then refills after a reset', () => {
    const additions = Array.from({ length: ACTION_LOG_LIMIT + 5 }, (_, index) => ({
      kind: 'action' as const,
      text: `Action ${index + 1}`,
    }));
    const log = appendActionLogEntries([], additions);
    expect(log).toHaveLength(ACTION_LOG_LIMIT);
    expect(log[0]).toEqual({ sequence: ACTION_LOG_LIMIT + 5, kind: 'action', text: `Action ${ACTION_LOG_LIMIT + 5}` });
    expect(log.at(-1)?.text).toBe('Action 6');
    expect(appendActionLogEntries(log, [{ kind: 'report', text: 'Next' }], 3).map((entry) => entry.text)).toEqual([
      'Next',
      `Action ${ACTION_LOG_LIMIT + 5}`,
      `Action ${ACTION_LOG_LIMIT + 4}`,
    ]);
    expect(appendActionLogEntries([], [{ kind: 'report', text: 'Again' }])).toEqual([
      { sequence: 1, kind: 'report', text: 'Again' },
    ]);
  });

  it('names an action by accessible name, then text, then hook', () => {
    expect(describeDemoAction(element({ 'data-action': 'remove-tag', 'aria-label': 'Remove needs-design' }, 'x'))).toBe(
      'Remove needs-design (remove-tag)',
    );
    expect(describeDemoAction(element({ 'data-action': 'archive' }, '  Archive\n  Ticket '))).toBe(
      'Archive Ticket (archive)',
    );
    expect(describeDemoAction(element({ 'data-action': 'toggle' }, ''))).toBe('toggle');
    expect(describeDemoAction(element({ 'data-action': 'retry' }, 'retry'))).toBe('retry');
    expect(describeDemoAction(element({}, 'Plain'))).toBe('Plain');
    expect(describeDemoAction(element({ 'data-action': 'open' }, 'a'.repeat(80)))).toBe(`${'a'.repeat(59)}… (open)`);
  });

  it('treats whitespace-only and missing text as blank', () => {
    expect(normalizedText(undefined)).toBe('');
    expect(normalizedText(null)).toBe('');
    expect(normalizedText(' ')).toBe('');
    expect(normalizedText(' a \n b ')).toBe('a b');
  });
});
