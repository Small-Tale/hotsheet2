import { afterEach, describe, expect, it, vi } from 'vitest';

import indexHtml from '../index.html?raw';
import { boundedBackoffMs, TRANSIENT_RETRY_LIMIT } from './bounded-backoff';
import {
  formatLaunchWait,
  LAUNCH_ELAPSED_TICK_MS,
  LAUNCH_PHASE_THRESHOLD_MS,
  LAUNCH_PHASES,
  LAUNCH_SLOW_PHASE_MS,
  LAUNCH_STEPS,
  showLaunchPhase,
  watchServerStartPhases,
} from './launch-screen';

/** The shipped document's body, so the tests exercise the markup the browser paints first. */
function shippedDocument(): Document {
  return new DOMParser().parseFromString(indexHtml, 'text/html');
}

const screenOf = (doc: ParentNode) => doc.querySelector<HTMLElement>('[data-launch-screen]')!;
const progressOf = (doc: ParentNode) => doc.querySelector('[data-launch-progress]')!;
const statusOf = (doc: ParentNode) => doc.querySelector('[data-launch-status]')!;

describe('launch screen (HS2-EXADES)', () => {
  it('paints the document phase inside the application root before any script runs', () => {
    const doc = shippedDocument();
    const screen = screenOf(doc);
    // Inside #app, so the first mount (the application or the pairing screen) replaces it.
    expect(screen.closest('#app')).not.toBeNull();
    expect(screen.dataset.launchPhase).toBe('document');
    expect(screen.getAttribute('role')).toBe('status');
    expect(statusOf(doc).textContent).toBe(LAUNCH_PHASES.document.status);
    expect(progressOf(doc).getAttribute('role')).toBe('progressbar');
    expect(progressOf(doc).getAttribute('aria-valuenow')).toBe(String(LAUNCH_PHASES.document.step));
    expect(progressOf(doc).getAttribute('aria-valuemax')).toBe(String(LAUNCH_STEPS));
    // The icon is decorative; the title and status carry the meaning.
    expect(doc.querySelector('.launch-screen-icon')?.getAttribute('alt')).toBe('');
    // Its rules ship in the document itself: no stylesheet has loaded when it first paints.
    expect(doc.head.querySelector('style')?.textContent).toContain('.launch-screen {');
  });

  it('moves through the server phases, and back, keeping status and progress in step', () => {
    const doc = shippedDocument();
    for (const phase of ['finding', 'starting', 'joining', 'connecting'] as const) {
      showLaunchPhase(doc, phase);
      expect(screenOf(doc).dataset.launchPhase).toBe(phase);
      expect(statusOf(doc).textContent).toBe(LAUNCH_PHASES[phase].status);
      expect(progressOf(doc).getAttribute('aria-valuenow')).toBe(String(LAUNCH_PHASES[phase].step));
    }
    showLaunchPhase(doc, 'connecting');
    expect(statusOf(doc).textContent).toBe(LAUNCH_PHASES.connecting.status);
    showLaunchPhase(doc, 'document');
    expect(screenOf(doc).dataset.launchPhase).toBe('document');
    expect(statusOf(doc).textContent).toBe(LAUNCH_PHASES.document.status);
    expect(progressOf(doc).getAttribute('aria-valuenow')).toBe(String(LAUNCH_PHASES.document.step));
  });

  it('orders the phases before the final mount step', () => {
    const steps = Object.values(LAUNCH_PHASES).map((phase) => phase.step);
    expect(steps).toEqual([...steps].sort((a, b) => a - b));
    expect(Math.max(...steps)).toBeLessThan(LAUNCH_STEPS);
  });

  it('does nothing once a mount has replaced the screen', () => {
    const doc = shippedDocument();
    doc.querySelector('#app')!.replaceChildren(doc.createElement('div'));
    expect(() => {
      showLaunchPhase(doc, 'starting');
    }).not.toThrow();
    expect(doc.querySelector('[data-launch-screen]')).toBeNull();
  });
});

/** A scripted bridge: each `step` answers the next pending request, as the long poll would. */
function scriptedBridge() {
  const requests: string[] = [];
  const waiting: Array<{ resolve: (response: Response) => void; reject: (error: unknown) => void }> = [];
  const request = vi.fn((url: RequestInfo | URL, init?: RequestInit) => {
    requests.push(typeof url === 'string' ? url : url instanceof URL ? url.href : url.url);
    return new Promise<Response>((resolve, reject) => {
      waiting.push({ resolve, reject });
      init?.signal?.addEventListener('abort', () => {
        reject(new DOMException('aborted', 'AbortError'));
      });
    });
  });
  // Flush microtasks only: `vi.waitFor` would advance the fake clock past the display threshold.
  const settled = async () => {
    for (let turn = 0; turn < 50 && waiting.length === 0; turn += 1) await Promise.resolve();
  };
  const answer = async (body: unknown, status = 200) => {
    await settled();
    expect(waiting.length).toBeGreaterThan(0);
    waiting.shift()!.resolve(Response.json(body, { status }));
    await settled();
  };
  return { request: request as unknown as typeof fetch, requests, answer, pending: () => waiting.length };
}

describe('launch screen server phases (HS2-BMZV1D)', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it('shows a phase that lasts past the threshold and skips one that does not', async () => {
    vi.useFakeTimers();
    const doc = shippedDocument(),
      bridge = scriptedBridge(),
      controller = new AbortController();
    const watching = watchServerStartPhases(doc, { signal: controller.signal, request: bridge.request });
    await bridge.answer({ revision: 1, phase: 'finding' });
    // Sub-second: the next phase arrives before the threshold, so `finding` never shows.
    await vi.advanceTimersByTimeAsync(LAUNCH_PHASE_THRESHOLD_MS - 1);
    await bridge.answer({ revision: 2, phase: 'starting' });
    expect(screenOf(doc).dataset.launchPhase).toBe('document');
    await vi.advanceTimersByTimeAsync(LAUNCH_PHASE_THRESHOLD_MS);
    expect(screenOf(doc).dataset.launchPhase).toBe('starting');
    expect(statusOf(doc).textContent).toBe(LAUNCH_PHASES.starting.status);
    // The phase changes while the screen is up.
    await bridge.answer({ revision: 3, phase: 'connecting' });
    await vi.advanceTimersByTimeAsync(LAUNCH_PHASE_THRESHOLD_MS);
    expect(screenOf(doc).dataset.launchPhase).toBe('connecting');
    // The first request reads the current phase at once; later ones wait on the cursor.
    expect(bridge.requests[0]).toBe('/__hotsheet/server-start?wait_ms=0');
    expect(bridge.requests[1]).toMatch(/^\/__hotsheet\/server-start\?after=1&wait_ms=\d+$/);
    expect(bridge.requests[3]).toMatch(/after=3&/);
    controller.abort();
    await watching;
  });

  it('HS2-ZE8NHK resumes the same phase poll after a transient bridge failure', async () => {
    vi.useFakeTimers();
    const doc = shippedDocument(),
      bridge = scriptedBridge(),
      controller = new AbortController();
    const watching = watchServerStartPhases(doc, { signal: controller.signal, request: bridge.request });
    try {
      await bridge.answer({ revision: 3, phase: 'joining' });
      await vi.advanceTimersByTimeAsync(LAUNCH_PHASE_THRESHOLD_MS);
      expect(screenOf(doc).dataset.launchPhase).toBe('joining');
      await bridge.answer({ error: 'temporarily unavailable' }, 503);
      await vi.advanceTimersByTimeAsync(boundedBackoffMs(1) - 1);
      expect(bridge.requests).toHaveLength(2);
      expect(screenOf(doc).dataset.launchPhase).toBe('joining');
      await vi.advanceTimersByTimeAsync(1);
      expect(bridge.requests).toHaveLength(3);
      expect(bridge.requests[2]).toContain('after=3&');
      await bridge.answer({ revision: 4, phase: 'connecting' });
      await vi.advanceTimersByTimeAsync(LAUNCH_PHASE_THRESHOLD_MS);
      expect(screenOf(doc).dataset.launchPhase).toBe('connecting');
    } finally {
      controller.abort();
      await watching;
    }
  });

  it('HS2-ZE8NHK falls back after the transient retry budget is exhausted', async () => {
    vi.useFakeTimers();
    const doc = shippedDocument(),
      bridge = scriptedBridge(),
      controller = new AbortController();
    const watching = watchServerStartPhases(doc, { signal: controller.signal, request: bridge.request });
    try {
      for (let failure = 1; failure <= TRANSIENT_RETRY_LIMIT; failure += 1) {
        await bridge.answer({ error: 'temporarily unavailable' }, 503);
        if (failure < TRANSIENT_RETRY_LIMIT) await vi.advanceTimersByTimeAsync(boundedBackoffMs(failure));
      }
      await watching;
      expect(screenOf(doc).dataset.launchPhase).toBe('document');
      await vi.advanceTimersByTimeAsync(LAUNCH_PHASE_THRESHOLD_MS);
      expect(screenOf(doc).dataset.launchPhase).toBe('starting');
      expect(bridge.requests).toHaveLength(TRANSIENT_RETRY_LIMIT);
    } finally {
      controller.abort();
      await watching;
    }
  });

  it('HS2-ZE8NHK falls back without retrying an unsupported response', async () => {
    vi.useFakeTimers();
    const doc = shippedDocument(),
      bridge = scriptedBridge(),
      controller = new AbortController();
    const watching = watchServerStartPhases(doc, { signal: controller.signal, request: bridge.request });
    await bridge.answer(null);
    await watching;
    await vi.advanceTimersByTimeAsync(LAUNCH_PHASE_THRESHOLD_MS);
    expect(screenOf(doc).dataset.launchPhase).toBe('starting');
    expect(bridge.requests).toHaveLength(1);
    controller.abort();
  });

  it('HS2-ZE8NHK cancels a backed-off poll when the application mounts', async () => {
    vi.useFakeTimers();
    const doc = shippedDocument(),
      bridge = scriptedBridge(),
      controller = new AbortController();
    const watching = watchServerStartPhases(doc, { signal: controller.signal, request: bridge.request });
    await bridge.answer({ error: 'temporarily unavailable' }, 503);
    expect(vi.getTimerCount()).toBe(1);
    doc.querySelector('#app')!.replaceChildren(doc.createElement('div'));
    controller.abort();
    await watching;
    expect(vi.getTimerCount()).toBe(0);
    expect(bridge.requests).toHaveLength(1);
  });

  it('stops when the application mounts during a pending poll, leaving nothing armed', async () => {
    vi.useFakeTimers();
    const doc = shippedDocument(),
      bridge = scriptedBridge(),
      controller = new AbortController();
    const watching = watchServerStartPhases(doc, { signal: controller.signal, request: bridge.request });
    await bridge.answer({ revision: 1, phase: 'joining' });
    expect(bridge.pending()).toBe(1);
    // Mount: the screen is replaced and the caller aborts the watch mid-poll and mid-threshold.
    doc.querySelector('#app')!.replaceChildren(doc.createElement('div'));
    controller.abort();
    await watching;
    expect(vi.getTimerCount()).toBe(0);
    expect(bridge.requests).toHaveLength(2);
  });

  it('shows nothing for idle, ready or failed, and the generic phase without a start route', async () => {
    vi.useFakeTimers();
    const doc = shippedDocument(),
      bridge = scriptedBridge(),
      controller = new AbortController();
    const watching = watchServerStartPhases(doc, { signal: controller.signal, request: bridge.request });
    for (const [revision, phase] of [
      [1, 'idle'],
      [2, 'ready'],
      [3, 'failed'],
    ] as const) {
      await bridge.answer({ revision, phase });
      await vi.advanceTimersByTimeAsync(LAUNCH_PHASE_THRESHOLD_MS);
      expect(screenOf(doc).dataset.launchPhase).toBe('document');
    }
    controller.abort();
    await watching;

    // A host without the route (or a remote device) keeps today's generic phase, after the threshold.
    const other = shippedDocument(),
      missing = scriptedBridge(),
      second = new AbortController();
    const fallback = watchServerStartPhases(other, { signal: second.signal, request: missing.request });
    await missing.answer({ error: 'not found' }, 404);
    await fallback;
    expect(screenOf(other).dataset.launchPhase).toBe('document');
    await vi.advanceTimersByTimeAsync(LAUNCH_PHASE_THRESHOLD_MS);
    expect(screenOf(other).dataset.launchPhase).toBe('starting');
    expect(missing.requests).toHaveLength(1);
    second.abort();
  });

  it('HS2-EVNG66 shows how long a slow phase has lasted, and keeps it across an unchanged long poll', async () => {
    vi.useFakeTimers();
    const doc = shippedDocument(),
      bridge = scriptedBridge(),
      controller = new AbortController();
    const watching = watchServerStartPhases(doc, {
      signal: controller.signal,
      request: bridge.request,
      now: () => Date.now(),
    });
    // A lock holder that is slow to bind: the bridge reports joining and holds it.
    await bridge.answer({ revision: 3, phase: 'joining' });
    await vi.advanceTimersByTimeAsync(LAUNCH_PHASE_THRESHOLD_MS);
    expect(screenOf(doc).dataset.launchPhase).toBe('joining');
    expect(statusOf(doc).textContent).toBe(LAUNCH_PHASES.joining.status);
    await vi.advanceTimersByTimeAsync(LAUNCH_SLOW_PHASE_MS - LAUNCH_PHASE_THRESHOLD_MS - 1);
    expect(statusOf(doc).textContent).toBe(LAUNCH_PHASES.joining.status);
    await vi.advanceTimersByTimeAsync(1);
    expect(statusOf(doc).textContent).toBe(`${LAUNCH_PHASES.joining.status} 10 s`);
    await vi.advanceTimersByTimeAsync(LAUNCH_ELAPSED_TICK_MS);
    expect(statusOf(doc).textContent).toBe(`${LAUNCH_PHASES.joining.status} 11 s`);
    // The long poll times out with the same phase: the waited time keeps counting from the start.
    await bridge.answer({ revision: 3, phase: 'joining' });
    await vi.advanceTimersByTimeAsync(60_000);
    expect(statusOf(doc).textContent).toBe(`${LAUNCH_PHASES.joining.status} 1 min 11 s`);
    expect(progressOf(doc).getAttribute('aria-valuenow')).toBe(String(LAUNCH_PHASES.joining.step));
    // A new phase starts its own count, without the waited time until it too is slow.
    await bridge.answer({ revision: 4, phase: 'connecting' });
    await vi.advanceTimersByTimeAsync(LAUNCH_PHASE_THRESHOLD_MS);
    expect(statusOf(doc).textContent).toBe(LAUNCH_PHASES.connecting.status);
    // Mount: nothing stays armed, so no redraw outlives the screen.
    doc.querySelector('#app')!.replaceChildren(doc.createElement('div'));
    controller.abort();
    await watching;
    expect(vi.getTimerCount()).toBe(0);
  });

  it('HS2-EVNG66 stops counting once a mount removes the screen, even before the watch aborts', async () => {
    vi.useFakeTimers();
    const doc = shippedDocument(),
      bridge = scriptedBridge(),
      controller = new AbortController();
    const watching = watchServerStartPhases(doc, { signal: controller.signal, request: bridge.request });
    await bridge.answer({ revision: 1, phase: 'starting' });
    await vi.advanceTimersByTimeAsync(LAUNCH_SLOW_PHASE_MS);
    expect(statusOf(doc).textContent).toBe(`${LAUNCH_PHASES.starting.status} 10 s`);
    doc.querySelector('#app')!.replaceChildren(doc.createElement('div'));
    await vi.advanceTimersByTimeAsync(LAUNCH_ELAPSED_TICK_MS);
    // Only the pending long poll's abort listener remains; the counting timer ended with the screen.
    expect(vi.getTimerCount()).toBe(0);
    controller.abort();
    await watching;
  });

  it('HS2-EVNG66 keeps Reload and the failure detail hidden once the bundle stylesheets load', () => {
    // A stylesheet button rule gave the hidden Reload a display beside a long wait; the document's
    // own unlayered rule keeps `hidden` authoritative until the failure phase unhides it.
    const doc = shippedDocument();
    expect(doc.head.querySelector('style')?.textContent).toMatch(/\.launch-screen \[hidden\] \{\s*display: none;/);
    expect(doc.querySelector('[data-launch-reload]')?.hasAttribute('hidden')).toBe(true);
    expect(doc.querySelector('[data-launch-detail]')?.hasAttribute('hidden')).toBe(true);
  });

  it('formats a waited time in whole seconds and minutes', () => {
    expect(formatLaunchWait(0)).toBe('0 s');
    expect(formatLaunchWait(-5)).toBe('0 s');
    expect(formatLaunchWait(10_999)).toBe('10 s');
    expect(formatLaunchWait(59_999)).toBe('59 s');
    expect(formatLaunchWait(60_000)).toBe('1 min 0 s');
    expect(formatLaunchWait(154_000)).toBe('2 min 34 s');
  });

  it('never starts when the screen is already gone', async () => {
    const doc = shippedDocument(),
      bridge = scriptedBridge();
    doc.querySelector('#app')!.replaceChildren();
    await watchServerStartPhases(doc, { signal: new AbortController().signal, request: bridge.request });
    expect(bridge.requests).toHaveLength(0);
  });
});
