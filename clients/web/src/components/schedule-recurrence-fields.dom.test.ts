// HS2-R3YXP8: the Time Range disclosure keeps its node, in place, while the repeat kind changes the fields above it.
// Chromium's moveBefore() of a closed <details> left its content rendered (the Starts field showed under a collapsed
// Time Range, KF-497T4B), so the morph must never move it.
import { Select } from '@kerfjs/ui/select';
import { morph } from 'kerfjs';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { newScheduleDraft, type ScheduleFormDraft, withRepeats } from '../command-schedule-form';
import { ScheduleRecurrenceFields } from './schedule-recurrence-fields';

// HS2-JQKPTS: the Time Zone Select lists every zone the runtime knows (about 420 options), which made each render
// about 2,200 nodes and 200 KB. This test morphs that 18 times, and under jsdom it took about 0.4 s alone and over
// 5 s at load average 64. The zone list is not what this test checks; a short list keeps the same structure.
beforeEach(() => {
  vi.spyOn(Intl, 'supportedValuesOf').mockReturnValue(['America/New_York', 'Europe/Berlin', 'Asia/Tokyo']);
});

afterEach(() => {
  vi.restoreAllMocks();
  document.body.replaceChildren();
});

const draft = (repeats: ScheduleFormDraft['repeats']): ScheduleFormDraft =>
  withRepeats({ ...newScheduleDraft(new Date(2027, 0, 5, 9, 30)), scheduleType: 'repeating' }, repeats);

// The dialog renders more fields after the recurrence fields; a same-tag sibling there is what the morph's lookahead
// could otherwise recycle.
const render = (repeats: ScheduleFormDraft['repeats']) =>
  `${String(ScheduleRecurrenceFields({ draft: draft(repeats) }))}${String(
    Select({ name: 'action', label: 'Action', value: 'a', choices: [{ value: 'a', label: 'A' }] }),
  )}`;

describe('ScheduleRecurrenceFields Time Range identity (HS2-R3YXP8)', () => {
  it('keeps the Time Range node in place, with its open state, across every repeat kind change', () => {
    const host = document.createElement('form');
    host.innerHTML = render('daily');
    document.body.append(host);
    const range = () => host.querySelector<HTMLDetailsElement>('[data-schedule-time-range]');
    const first = range();
    expect(first?.tagName).toBe('DETAILS');
    for (const [index, repeats] of (
      ['minutely', 'hourly', 'weekly', 'monthly', 'yearly', 'weekly', 'daily', 'monthly', 'hourly'] as const
    ).entries()) {
      // A person's open state survives a kind change too; alternate it.
      first!.open = index % 2 === 1;
      const removed: Node[] = [];
      const observer = new MutationObserver((records) => {
        for (const record of records) removed.push(...record.removedNodes);
      });
      observer.observe(host, { childList: true, subtree: true });
      morph(host, render(repeats));
      for (const record of observer.takeRecords()) removed.push(...record.removedNodes);
      observer.disconnect();
      expect(range(), repeats).toBe(first);
      expect(
        removed.filter((node) => node.contains(first)),
        repeats,
      ).toEqual([]);
      expect(first!.open, repeats).toBe(index % 2 === 1);
      expect(first!.querySelector('input[name="startDate"]'), repeats).not.toBeNull();
    }
  });
});
