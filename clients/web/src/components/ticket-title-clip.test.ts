import { describe, expect, it, vi } from 'vitest';

import {
  type TitleClipEnvironment,
  type TitleClipMutation,
  titleIsClipped,
  wireTicketTitleClip,
} from './ticket-title-clip';

describe('titleIsClipped (HS2-2V0XVP)', () => {
  it('reports a clamp that hides content and ignores sub-pixel slack', () => {
    expect(titleIsClipped({ scrollHeight: 90, clientHeight: 60 })).toBe(true);
    expect(titleIsClipped({ scrollHeight: 60, clientHeight: 60 })).toBe(false);
    expect(titleIsClipped({ scrollHeight: 61, clientHeight: 60 })).toBe(false);
  });
});

/** A disclosure with its heading, as far as the wiring reads it. */
function disclosure(scrollHeight: number, clientHeight: number, expanded = false) {
  const title = { scrollHeight, clientHeight };
  const node = {
    dataset: { titleExpanded: String(expanded) } as Record<string, string | undefined>,
    isConnected: true,
    querySelector: () => title,
  };
  return { node, title };
}

/** A record on a disclosure, the kind the wiring acts on (HS2-8R0NV7 filters the rest). */
const disclosureRecord = {
  type: 'attributes',
  attributeName: 'data-title-expanded',
  target: { nodeType: 1, matches: () => true, hasAttribute: () => true },
} as unknown as TitleClipMutation;

function harness(items: ReturnType<typeof disclosure>[]) {
  let resize: () => void = () => undefined;
  let mutate: (records: readonly TitleClipMutation[]) => void = () => undefined;
  const frames: (() => void)[] = [];
  const environment: TitleClipEnvironment = {
    createResizeObserver: (callback) => {
      resize = callback;
      return { observe: vi.fn(), unobserve: vi.fn(), disconnect: vi.fn() };
    },
    createMutationObserver: (callback) => {
      mutate = callback;
      return { observe: vi.fn(), disconnect: vi.fn() };
    },
    requestFrame: (callback) => frames.push(callback),
    cancelFrame: vi.fn(),
  };
  const root = { querySelectorAll: () => items.map((item) => item.node) } as unknown as HTMLElement;
  const dispose = wireTicketTitleClip(root, environment);
  return {
    resize: () => {
      resize();
    },
    mutate: () => {
      mutate([disclosureRecord]);
    },
    flush: () => {
      frames.splice(0).forEach((run) => {
        run();
      });
    },
    dispose,
  };
}

describe('wireTicketTitleClip (HS2-2V0XVP)', () => {
  it('flags only clipped titles, follows width changes, keeps an expanded title, and cleans up', () => {
    const short = disclosure(60, 60),
      long = disclosure(120, 72),
      wiring = harness([short, long]);
    expect(short.node.dataset.titleClipped).toBe('false');
    expect(long.node.dataset.titleClipped).toBe('true');
    // A wider pane lets the long title fit; a narrower one clips the short one.
    long.title.scrollHeight = 72;
    short.title.scrollHeight = 90;
    wiring.resize();
    expect(long.node.dataset.titleClipped).toBe('false');
    expect(short.node.dataset.titleClipped).toBe('true');
    // Expanded, the heading shows everything; the collapsed measurement stands so it can collapse.
    short.node.dataset.titleExpanded = 'true';
    short.title.scrollHeight = 90;
    short.title.clientHeight = 90;
    wiring.mutate();
    wiring.flush();
    expect(short.node.dataset.titleClipped).toBe('true');
    // A re-render that drops the flag gets it back on the next frame.
    delete long.node.dataset.titleClipped;
    wiring.mutate();
    wiring.flush();
    expect(long.node.dataset.titleClipped).toBe('false');
    wiring.dispose();
    expect(short.node.dataset.titleClipped).toBeUndefined();
    expect(long.node.dataset.titleClipped).toBeUndefined();
  });
});
