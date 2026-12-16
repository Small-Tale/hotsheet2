import { readFileSync } from 'node:fs';

import { effect } from 'kerfjs';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { ServerBusyBars } from './components/server-busy-bars';
import { ServerBusyMessage } from './components/server-busy-message';
import {
  beginServerRequest,
  computeServerBusyBarCount,
  describeServerRequest,
  endServerRequest,
  resetServerBusy,
  serverBusy,
  serverBusyMessage,
  serverInFlightCount,
} from './server-busy';

describe('computeServerBusyBarCount', () => {
  it('returns zero for a non-positive or non-finite width', () => {
    expect(computeServerBusyBarCount(0)).toBe(0);
    expect(computeServerBusyBarCount(-40)).toBe(0);
    expect(computeServerBusyBarCount(Number.NaN)).toBe(0);
  });

  it('fills the width with 3px bars and 2px gaps without overflowing', () => {
    // N bars span 5N-2 px; the count is floor((width + 2) / 5) and never exceeds the width.
    expect(computeServerBusyBarCount(3)).toBe(1);
    expect(computeServerBusyBarCount(7)).toBe(1);
    expect(computeServerBusyBarCount(8)).toBe(2);
    expect(computeServerBusyBarCount(100)).toBe(20);
    expect(computeServerBusyBarCount(1920)).toBe(384);
    for (const width of [1, 2, 5, 13, 101, 777, 1920]) {
      const count = computeServerBusyBarCount(width);
      if (count > 0) expect(count * 3 + (count - 1) * 2).toBeLessThanOrEqual(width);
    }
  });
});

describe('server busy state', () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    // Drain any outstanding requests and settle the linger timer between tests.
    while (serverInFlightCount() > 0) endServerRequest();
    vi.runOnlyPendingTimers();
    vi.useRealTimers();
    serverBusy.value = false;
  });

  it('is busy while any request is in flight and lingers briefly after the last one settles', () => {
    expect(serverBusy.value).toBe(false);
    beginServerRequest();
    expect(serverBusy.value).toBe(true);
    beginServerRequest();
    endServerRequest();
    // Still one in flight → still busy, no linger timer engaged yet.
    expect(serverInFlightCount()).toBe(1);
    expect(serverBusy.value).toBe(true);
    endServerRequest();
    // Idle now, but the indicator lingers to avoid flicker across rapid bursts.
    expect(serverInFlightCount()).toBe(0);
    expect(serverBusy.value).toBe(true);
    vi.advanceTimersByTime(320);
    expect(serverBusy.value).toBe(false);
  });

  it('cancels the pending hide when a new request starts during the linger', () => {
    beginServerRequest();
    endServerRequest();
    expect(serverBusy.value).toBe(true);
    vi.advanceTimersByTime(100);
    beginServerRequest();
    vi.advanceTimersByTime(400);
    // A request started mid-linger keeps it visible.
    expect(serverBusy.value).toBe(true);
    endServerRequest();
    vi.advanceTimersByTime(320);
    expect(serverBusy.value).toBe(false);
  });
});

describe('ServerBusyBars', () => {
  it('draws the requested number of inert, staggered bars and reflects the busy flag', () => {
    const markup = String(ServerBusyBars({ count: 4, busy: true }));
    expect(markup).toContain('data-component="server-busy-bars"');
    expect(markup).toContain('aria-hidden="true"');
    expect(markup).toContain('data-visible="true"');
    expect((markup.match(/server-busy-bars__bar/g) ?? []).length).toBe(4);
    expect(markup).toContain('--bar-index:0');
    expect(markup).toContain('--bar-index:3');
    const hidden = String(ServerBusyBars({ count: 2, busy: false }));
    expect(hidden).toContain('data-visible="false"');
    expect((hidden.match(/server-busy-bars__bar/g) ?? []).length).toBe(2);
    expect(String(ServerBusyBars({ count: 0, busy: false }))).not.toContain('server-busy-bars__bar');
  });

  it('uses the star yellow token, pins below the top safe-area inset, allocates no space, and respects reduced motion', () => {
    const css = ['server-busy-bars.css', 'server-busy-message.css']
      .map((name) => readFileSync(new URL(`./components/${name}`, import.meta.url), 'utf8'))
      .join('\n');
    expect(css).toContain('background: var(--hs-ticket-state-up-next)');
    expect(css).toContain('position: fixed');
    expect(css).toContain('inset: var(--hotsheet-safe-area-top) 0 auto 0');
    expect(css).toContain('inset: var(--hotsheet-safe-area-top) auto auto 50%');
    expect(css).toContain('height: 4px');
    expect(css).toContain('pointer-events: none');
    expect(css).toMatch(/\.server-busy-bars__bar \{[^}]*flex: 0 0 3px/);
    expect(css).toMatch(/\.server-busy-bars \{[^}]*gap: remify\(2px\)/);
    expect(css).toContain('animation-play-state: paused');
    expect(css).toContain('@media (prefers-reduced-motion: reduce)');
  });
});

describe('describeServerRequest', () => {
  it('names the kind of work from method and path', () => {
    expect(describeServerRequest('GET', '/__hotsheet/project-api/p/tickets')).toBe('Loading tickets');
    expect(describeServerRequest('PATCH', '/__hotsheet/project-api/p/tickets/HS2-1')).toBe('Saving ticket');
    expect(describeServerRequest('POST', '/__hotsheet/project-api/p/tickets/HS2-1/notes')).toBe('Saving note');
    expect(describeServerRequest('GET', '/__hotsheet/project-api/p/repository-status')).toBe('Checking repository');
    expect(describeServerRequest('POST', '/__hotsheet/project-api/p/search')).toBe('Searching tickets');
    expect(describeServerRequest('POST', '/__hotsheet/tool/turn')).toBe('Talking to the AI tool');
    // Saving AI defaults is a write, not a load (HS2-GHA1D3).
    expect(describeServerRequest('PUT', '/__hotsheet/project-api/p/ai-settings')).toBe('Saving AI settings');
    expect(describeServerRequest('GET', '/__hotsheet/project-api/p/ai-settings')).toBe('Loading AI tools');
    expect(describeServerRequest('GET', '/__hotsheet/unknown')).toBe('Loading…');
    expect(describeServerRequest('POST', '/__hotsheet/unknown')).toBe('Saving changes');
  });
});

describe('serverBusyMessage', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    while (serverInFlightCount() > 0) endServerRequest();
    serverBusyMessage.value = '';
  });
  afterEach(() => {
    while (serverInFlightCount() > 0) endServerRequest();
    vi.runAllTimers();
    vi.useRealTimers();
  });
  it('never subscribes the effect that starts or finishes a request (HS2-QF44T7)', () => {
    // A request started inside an effect used to make that effect depend on the in-flight
    // counter, so every response re-ran it and it issued the request again in a tight loop.
    let runs = 0;
    const dispose = effect(() => {
      runs += 1;
      beginServerRequest('Measuring repositories');
    });
    expect(runs).toBe(1);
    endServerRequest();
    beginServerRequest();
    endServerRequest();
    vi.advanceTimersByTime(400);
    expect(runs).toBe(1);
    dispose();
    endServerRequest();
    expect(serverInFlightCount()).toBe(0);
  });
  it('reflects the latest labeled request and clears after the idle linger', () => {
    beginServerRequest('Loading tickets');
    expect(serverBusyMessage.value).toBe('Loading tickets');
    beginServerRequest('Checking repository');
    expect(serverBusyMessage.value).toBe('Checking repository');
    endServerRequest();
    endServerRequest();
    expect(serverBusyMessage.value).toBe('Checking repository'); // still set during the linger
    vi.advanceTimersByTime(400);
    expect(serverBusy.value).toBe(false);
    expect(serverBusyMessage.value).toBe('');
  });
  it('renders the label pill only when visible with a message', () => {
    expect(String(ServerBusyMessage({ message: 'Loading tickets', visible: true }))).toContain('data-visible="true"');
    expect(String(ServerBusyMessage({ message: 'Loading tickets', visible: true }))).toContain('Loading tickets');
    expect(String(ServerBusyMessage({ message: 'Loading tickets', visible: false }))).toContain('data-visible="false"');
    expect(String(ServerBusyMessage({ message: '', visible: true }))).toContain('data-visible="false"');
  });
  it('keeps the label text dark on the always-yellow pill in every theme (HS2-TF43Y0)', () => {
    const css = readFileSync(new URL('./components/server-busy-message.css', import.meta.url), 'utf8');
    // The pill background is the up-next yellow; the text uses the theme-stable dark companion token, not
    // the theme-flipping warning-on-normal color that was unreadable in dark mode.
    expect(css).toMatch(
      /\.server-busy-message \{[^}]*color: var\(--hs-ticket-state-up-next-on\);[^}]*background: var\(--hs-ticket-state-up-next\);/,
    );
    expect(css).not.toContain('--wa-color-warning-on-normal');
  });
});

describe('resetServerBusy (HS2-K40115)', () => {
  it('returns to idle at once and cancels the pending idle linger', () => {
    vi.useFakeTimers();
    try {
      beginServerRequest('Loading tickets');
      endServerRequest();
      beginServerRequest('Saving');
      resetServerBusy();
      expect(serverInFlightCount()).toBe(0);
      expect(serverBusy.value).toBe(false);
      expect(serverBusyMessage.value).toBe('');
      beginServerRequest('Again');
      vi.advanceTimersByTime(1000);
      expect(serverBusy.value).toBe(true);
      endServerRequest();
      vi.advanceTimersByTime(1000);
      expect(serverBusy.value).toBe(false);
    } finally {
      resetServerBusy();
      vi.useRealTimers();
    }
  });
});
