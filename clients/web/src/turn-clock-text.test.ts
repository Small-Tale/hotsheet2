import { effect, signal } from 'kerfjs';
import { describe, expect, it } from 'vitest';

import { createTurnClockText } from './turn-clock-text';

describe('running-turn clock text (HS2-AP0W1V)', () => {
  it('advances a bound value at each tick without asking for an app render', () => {
    const text = createTurnClockText();
    let now = 1_000;
    const label = text.live(() => `Working · ${now / 1000}s`),
      seen: string[] = [];
    const stop = effect(() => {
      seen.push(label.value);
    });
    now = 2_000;
    expect(text.advance()).toBe(false);
    now = 3_000;
    expect(text.advance()).toBe(false);
    expect(seen).toEqual(['Working · 1s', 'Working · 2s', 'Working · 3s']);
    stop();
  });

  it('follows a signal a bound value reads between ticks', () => {
    const text = createTurnClockText(),
      lastActivity = signal('just now'),
      label = text.live(() => `last activity ${lastActivity.value}`);
    expect(label.value).toBe('last activity just now');
    lastActivity.value = '8s ago';
    expect(label.value).toBe('last activity 8s ago');
  });

  it('asks for an app render only when a plain value the last render showed changed', () => {
    const text = createTurnClockText();
    let state = 'working';
    text.beginRender();
    expect(text.fixed(() => state)).toBe('working');
    expect(text.advance()).toBe(false);
    state = 'stuck';
    expect(text.advance()).toBe(true);
    // Until the app renders, every tick still reports the stale value.
    expect(text.advance()).toBe(true);
    // The render shows the new state; the next tick is quiet again.
    text.beginRender();
    expect(text.fixed(() => state)).toBe('stuck');
    expect(text.advance()).toBe(false);
  });

  it('forgets plain values a later render no longer shows', () => {
    const text = createTurnClockText();
    let short = 'Working · 8s';
    text.beginRender();
    text.fixed(() => short);
    // The dialog closed: the next render records nothing, so its old header cannot force renders.
    text.beginRender();
    short = 'Working · 9s';
    expect(text.advance()).toBe(false);
  });

  it('checks every recorded value, empty and repeated renders included', () => {
    const text = createTurnClockText();
    expect(text.advance()).toBe(false);
    let first = 'a',
      second = 'b';
    text.beginRender();
    text.beginRender();
    text.fixed(() => first);
    text.fixed(() => second);
    second = 'c';
    expect(text.advance()).toBe(true);
    text.beginRender();
    text.fixed(() => first);
    text.fixed(() => second);
    first = 'z';
    expect(text.advance()).toBe(true);
  });
  it('reports a stale plain value without advancing the bound values (HS2-BWXC69)', () => {
    const text = createTurnClockText();
    let reads = 0,
      state = 'working';
    const bound = text.live(() => {
      reads += 1;
      return state;
    });
    expect(bound.value).toBe('working');
    text.beginRender();
    text.fixed(() => state);
    const before = reads;
    expect(text.stale()).toBe(false);
    state = 'tool';
    expect(text.stale()).toBe(true);
    // Checking is read-only: no clock tick re-ran the bound value.
    expect(bound.value).toBe('working');
    expect(reads).toBe(before);
    text.beginRender();
    text.fixed(() => state);
    expect(text.stale()).toBe(false);
  });
});
