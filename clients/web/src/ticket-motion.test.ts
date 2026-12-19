/* eslint-disable @typescript-eslint/unbound-method -- DOM method spies are intentionally extracted for assertions. (HS2-FP6MS6) */
import { describe, expect, it, vi } from 'vitest';

import { defined } from './test-defined';
import {
  animateTicketMotion,
  captureTicketMotion,
  TICKET_MOTION_LAYER,
  type TicketMotionSnapshot,
} from './ticket-motion';

const rect = (left: number, top: number, width = 100, height = 50) =>
  ({ left, top, width, height, right: left + width, bottom: top + height }) as DOMRect;
const pendingAnimation = () =>
  ({ finished: new Promise<void>(() => undefined), cancel: vi.fn() }) as unknown as Animation;

interface MockRow {
  container: HTMLElement;
  visual: HTMLElement;
  animate: ReturnType<typeof vi.fn>;
  document: Document;
}

function mockDocument(drawerTop?: number) {
  const children: HTMLElement[] = [];
  const workspace = { getBoundingClientRect: () => rect(5, 10, 800, 500) } as unknown as HTMLElement;
  const drawer =
    drawerTop === undefined
      ? null
      : ({ getBoundingClientRect: () => rect(5, drawerTop, 800, 200) } as unknown as HTMLElement);
  const document = {
    body: { append: vi.fn((node: HTMLElement) => children.push(node)) },
    head: { append: vi.fn() },
    querySelector: vi.fn((selector: string) =>
      selector === '.app-shell__workspace'
        ? workspace
        : selector === '[data-region-id="app-bottom-drawer"][data-collapsed="false"]'
          ? drawer
          : null,
    ),
    querySelectorAll: vi.fn(() => children),
    createElement: vi.fn((tag: string) =>
      tag === 'div' ? motionLayer() : { dataset: {}, textContent: '', remove: vi.fn() },
    ),
    defaultView: {
      CSS: { escape: (value: string) => value },
      getComputedStyle: () => ({ borderRadius: '10px' }),
      requestAnimationFrame: vi.fn(() => 1),
      cancelAnimationFrame: vi.fn(),
    },
  } as unknown as Document;
  return document;
}

function motionLayer() {
  const layer = {
    dataset: {} as DOMStringMap,
    style: { cssText: '' },
    ariaHidden: 'false',
    parentElement: null as HTMLElement | null,
    append: vi.fn((node: HTMLElement) => {
      Object.defineProperty(node, 'parentElement', { configurable: true, value: layer });
    }),
    remove: vi.fn(),
    getBoundingClientRect: () => rect(5, 10, 800, 500),
  };
  return layer as unknown as HTMLElement;
}

function ghost(slug = 'HS2-A', document = mockDocument()) {
  const visual = {
    dataset: { ticketSlug: slug, component: 'summary-row' },
    style: {},
    removeAttribute: vi.fn(),
    childElementCount: 0,
    textContent: 'Ticket Title',
  } as unknown as HTMLElement;
  const style = {
    dataset: {},
    style: {},
    removeAttribute: vi.fn(),
    childElementCount: 0,
    textContent: '',
  } as unknown as HTMLElement;
  const ghost = {
    ariaHidden: 'false',
    inert: false,
    dataset: {} as DOMStringMap,
    style: { cssText: '' },
    ownerDocument: document,
    prepend: vi.fn(),
    querySelectorAll: vi.fn(() => [visual]),
    querySelector: vi.fn((selector: string) => (selector === '.ticket-list-row' ? visual : null)),
    animate: vi.fn(() => pendingAnimation()),
    remove: vi.fn(),
    removeAttribute: vi.fn(),
    childElementCount: 1,
    textContent: '',
  } as unknown as HTMLElement;
  (ghost as unknown as { visual: HTMLElement; styleNode: HTMLElement }).visual = visual;
  (ghost as unknown as { styleNode: HTMLElement }).styleNode = style;
  return ghost;
}

function row(
  slug: string,
  parent: string,
  containerBox: DOMRect,
  visualBox = rect(containerBox.left + 4, containerBox.top + 4, containerBox.width - 8, containerBox.height - 8),
  document = mockDocument(),
): MockRow {
  const animate = vi.fn(() => pendingAnimation());
  const visual = {
    dataset: { ticketSlug: slug, component: 'summary-row' },
    style: { visibility: '' },
    ownerDocument: document,
    getBoundingClientRect: () => visualBox,
  } as unknown as HTMLElement;
  const container = {
    dataset: { component: 'ticket-list-row-container' },
    style: { visibility: '' },
    ownerDocument: document,
    getBoundingClientRect: () => containerBox,
    querySelector: vi.fn(() => visual),
    closest: vi.fn((selector: string) => (selector === '[data-column-id]' ? { dataset: { columnId: parent } } : null)),
    animate,
  } as unknown as HTMLElement;
  return { container, visual, animate, document };
}

function root(rows: MockRow[]) {
  return {
    querySelector: () => ({
      dataset: { presentation: 'edge-to-edge' },
      querySelector: () => ({ dataset: { component: 'ticket-board' } }),
    }),
    querySelectorAll: (selector: string) =>
      selector === '[data-component="ticket-list-row-container"]' ? rows.map((item) => item.container) : [],
  } as unknown as ParentNode;
}

function snapshot(rows: Array<[string, MockRow, string]>): TicketMotionSnapshot {
  return {
    scope: 'edge-to-edge:ticket-board',
    rows: new Map(
      rows.map(([slug, item, parent]) => [
        slug,
        {
          rect: item.container.getBoundingClientRect(),
          parent,
          container: item.container,
          visual: item.visual,
          borderRadius: '10px',
        },
      ]),
    ),
  };
}

describe('ticket motion', () => {
  it('does not capture or animate a bulk collection replacement (HS2-E76C4K)', () => {
    const previous = Array.from({ length: 101 }, (_, index) =>
        row(`HS2-BULK${index}`, 'ticket-list', rect(10, 20 + index * 72)),
      ),
      incoming = row('HS2-MATCH', 'ticket-list', rect(10, 20));
    const before = captureTicketMotion(root(previous), 'queue');
    animateTicketMotion(before, root([incoming]), false, 'queue');
    expect(before.rows.size).toBe(0);
    expect(incoming.animate).not.toHaveBeenCalled();
  });

  it('renders a bulk arrival into an empty collection without cloning or animating any row (HS2-8Y2XST)', () => {
    const document = mockDocument(),
      arrive = (count: number) =>
        Array.from({ length: count }, (_, index) => {
          const slug = `HS2-FILL${count}-${index}`,
            item = row(slug, 'not-started', rect(10, 20 + index * 72, 190, 63), undefined, document),
            overlay = ghost(slug, document);
          (item.container as unknown as { cloneNode: () => HTMLElement }).cloneNode = () => overlay;
          return { item, overlay };
        });
    const bulk = arrive(13);
    animateTicketMotion(
      { scope: 'edge-to-edge:ticket-board', rows: new Map() },
      root(bulk.map(({ item }) => item)),
      false,
    );
    for (const { item, overlay } of bulk) {
      expect(overlay.animate).not.toHaveBeenCalled();
      expect(item.container.style.visibility).not.toBe('hidden');
    }
    // The bulk exit counts arrivals by slug before any row is measured (HS2-KCXMAT).
    const measured = bulk.map(({ item }) => vi.spyOn(item.container, 'getBoundingClientRect'));
    animateTicketMotion(
      { scope: 'edge-to-edge:ticket-board', rows: new Map() },
      root(bulk.map(({ item }) => item)),
      false,
    );
    for (const spy of measured) expect(spy).not.toHaveBeenCalled();
    // A handful of arrivals is ordinary ticket work and still fades in.
    const few = arrive(3);
    animateTicketMotion(
      { scope: 'edge-to-edge:ticket-board', rows: new Map() },
      root(few.map(({ item }) => item)),
      false,
    );
    for (const { overlay } of few) expect(overlay.animate).toHaveBeenCalled();
  });

  it('still measures and animates retained rows when a bulk of them stays put (HS2-KCXMAT)', () => {
    // Thirteen retained rows plus one arrival is not a bulk arrival: only arrivals count.
    const retained = Array.from({ length: 13 }, (_, index) =>
        row(`HS2-KEEP${index}`, 'ticket-list', rect(10, 20 + index * 72)),
      ),
      before = snapshot(retained.map((item, index) => [`HS2-KEEP${index}`, item, 'ticket-list'])),
      moved = retained.map((item, index) => row(`HS2-KEEP${index}`, 'ticket-list', rect(10, 92 + index * 72))),
      arrival = row('HS2-NEW', 'ticket-list', rect(10, 20));
    (arrival.container as unknown as { cloneNode: () => HTMLElement }).cloneNode = () => ghost('HS2-NEW');
    animateTicketMotion(before, root([arrival, ...moved]), false);
    for (const item of moved) expect(item.animate).toHaveBeenCalled();
  });

  it('reads no layout after a render that kept the same rows in the same columns (HS2-4B8Q5D)', () => {
    const previous = Array.from({ length: 30 }, (_, index) =>
        row(`HS2-SAME${index}`, 'started', rect(10, 20 + index * 72)),
      ),
      before = snapshot(previous.map((item, index) => [`HS2-SAME${index}`, item, 'started'])),
      // Selection or an in-place edit re-rendered every row and even moved them on screen.
      current = previous.map((_, index) => row(`HS2-SAME${index}`, 'started', rect(10, 40 + index * 80))),
      measured = current.map((item) => vi.spyOn(item.container, 'getBoundingClientRect')),
      styled = vi.spyOn(defined(current[0]).document.defaultView as Window, 'getComputedStyle');
    animateTicketMotion(before, root(current), false);
    for (const spy of measured) expect(spy).not.toHaveBeenCalled();
    expect(styled).not.toHaveBeenCalled();
    for (const item of current) expect(item.animate).not.toHaveBeenCalled();
    // Reordering alone stays still too; a column move or a removal is still measured and animated.
    animateTicketMotion(before, root([...current].reverse()), false);
    for (const spy of measured) expect(spy).not.toHaveBeenCalled();
    const reparented = current.map((item, index) =>
      index === 0 ? row('HS2-SAME0', 'completed', rect(210, 20)) : item,
    );
    (defined(reparented[0]).container as unknown as { cloneNode: () => HTMLElement }).cloneNode = () =>
      ghost('HS2-SAME0');
    animateTicketMotion(before, root(reparented), false);
    expect(measured[1]).toHaveBeenCalled();
  });

  it('reads computed border radius once per row presentation while capturing', () => {
    const document = mockDocument(),
      rows = Array.from({ length: 20 }, (_, index) =>
        row(`HS2-R${index}`, 'started', rect(10, 20 + index * 72), undefined, document),
      );
    for (const [index, item] of rows.entries())
      (item.visual as unknown as { className: string }).className = index % 2 ? 'ticket-list-row' : 'row selected';
    const styled = vi.spyOn(document.defaultView as Window, 'getComputedStyle'),
      captured = captureTicketMotion(root(rows));
    expect(captured.rows.size).toBe(20);
    expect(styled).toHaveBeenCalledTimes(2);
    expect([...captured.rows.values()].every((item) => item.borderRadius === '10px')).toBe(true);
  });

  it('does not clone or animate rows when the ticket collection view changes', () => {
    const previous = row('HS2-A', 'ticket-list', rect(10, 20)),
      incoming = row('HS2-B', 'ticket-list', rect(10, 20));
    const before = captureTicketMotion(root([previous]), 'queue');
    animateTicketMotion(before, root([incoming]), false, 'archive');
    expect(incoming.animate).not.toHaveBeenCalled();
  });

  it('captures keyed outer-container geometry instead of the inset article geometry', () => {
    const item = row('HS2-A', 'started', rect(10, 20, 180, 72), rect(14, 24, 172, 64));
    const captured = captureTicketMotion(root([item])).rows.get('HS2-A');
    expect(captured?.rect).toEqual(rect(10, 20, 180, 72));
    expect(captured?.container).toBe(item.container);
    expect(captured?.visual).toBe(item.visual);
  });

  it('lifts a cross-column move as a container-stable fixed overlay', () => {
    const document = mockDocument(),
      previous = row('HS2-A', 'started', rect(10, 20, 180, 72), undefined, document),
      current = row('HS2-A', 'completed', rect(210, 80, 220, 88), undefined, document),
      overlay = ghost('HS2-A', document);
    (current.container as unknown as { cloneNode: () => HTMLElement }).cloneNode = () => overlay;
    animateTicketMotion(snapshot([['HS2-A', previous, 'started']]), root([current]), false);
    const layer = defined(
      (document.body.append as unknown as ReturnType<typeof vi.fn>).mock.calls[0],
    )[0] as HTMLElement;
    expect(current.container.style.visibility).toBe('hidden');
    expect(layer.dataset.ticketMotionLayer).toBe('');
    expect(layer.style.cssText).toContain('overflow:hidden');
    expect(layer.style.cssText).toContain('width:800px');
    expect(layer.append as unknown as ReturnType<typeof vi.fn>).toHaveBeenCalledWith(overlay);
    expect(overlay.dataset.ticketMotionGhost).toBe('move');
    expect(overlay.dataset.ticketMotionSlug).toBe('HS2-A');
    expect(overlay.style.width).toBe('220px');
    expect(overlay.style.height).toBe('88px');
    expect(overlay.style.left).toBe('205px');
    expect(overlay.style.top).toBe('70px');
    expect(overlay.animate).toHaveBeenCalledWith(
      [
        { transform: 'translate(-200px, -60px)', zIndex: TICKET_MOTION_LAYER },
        { transform: 'translate(0, 0)', zIndex: TICKET_MOTION_LAYER },
      ],
      expect.objectContaining({ duration: 240 }),
    );
    const clonedVisual = (overlay as unknown as { visual: HTMLElement }).visual;
    expect(clonedVisual.dataset.ticketSlug).toBeUndefined();
    expect(clonedVisual.dataset.component).toBeUndefined();
    expect(clonedVisual.style.borderRadius).toBe('10px');
  });

  it('uses exact outer-wrapper FLIP distance before fading an incoming row', () => {
    const document = mockDocument(),
      previous = row('HS2-A', 'not-started', rect(10, 20, 190, 53), undefined, document),
      retained = row('HS2-A', 'not-started', rect(10, 91, 190, 53), undefined, document),
      incoming = row('HS2-B', 'not-started', rect(10, 20, 190, 63), undefined, document),
      overlay = ghost('HS2-B', document);
    (incoming.container as unknown as { cloneNode: () => HTMLElement }).cloneNode = () => overlay;
    animateTicketMotion(snapshot([['HS2-A', previous, 'not-started']]), root([incoming, retained]), false);
    expect(retained.animate).toHaveBeenCalledWith(
      [{ transform: 'translate(0px, -71px)' }, { transform: 'translate(0, 0)' }],
      expect.objectContaining({ delay: 0, duration: 240, fill: 'backwards' }),
    );
    expect(incoming.container.style.visibility).toBe('hidden');
    expect(overlay.dataset.ticketMotionGhost).toBe('incoming');
    expect(overlay.animate).toHaveBeenCalledWith(
      [{ opacity: 0 }, { opacity: 1 }],
      expect.objectContaining({ delay: 240, duration: 160, fill: 'backwards' }),
    );
  });

  it('clips ticket ghosts at the visible terminal drawer boundary', () => {
    const document = mockDocument(280),
      previous = row('HS2-A', 'started', rect(10, 240, 180, 72), undefined, document),
      current = row('HS2-A', 'completed', rect(210, 260, 220, 88), undefined, document),
      overlay = ghost('HS2-A', document);
    (current.container as unknown as { cloneNode: () => HTMLElement }).cloneNode = () => overlay;
    animateTicketMotion(snapshot([['HS2-A', previous, 'started']]), root([current]), false);
    const layer = defined(
      (document.body.append as unknown as ReturnType<typeof vi.fn>).mock.calls[0],
    )[0] as HTMLElement;
    expect(layer.style.cssText).toContain('top:10px');
    expect(layer.style.cssText).toContain('height:270px');
    expect(layer.style.cssText).toContain('overflow:hidden');
  });

  it('fades the first incoming row when the visible collection was empty', () => {
    const document = mockDocument(),
      incoming = row('HS2-FIRST', 'not-started', rect(10, 20, 190, 63), undefined, document),
      overlay = ghost('HS2-FIRST', document);
    (incoming.container as unknown as { cloneNode: () => HTMLElement }).cloneNode = () => overlay;
    animateTicketMotion({ scope: 'edge-to-edge:ticket-board', rows: new Map() }, root([incoming]), false);
    expect(incoming.container.style.visibility).toBe('hidden');
    expect(overlay.dataset.ticketMotionGhost).toBe('incoming');
    expect(overlay.animate).toHaveBeenCalledWith(
      [{ opacity: 0 }, { opacity: 1 }],
      expect.objectContaining({ delay: 0, duration: 160, fill: 'backwards' }),
    );
  });

  it('fades an outgoing container ghost before closing its exact source space', () => {
    const document = mockDocument(),
      removed = row('HS2-A', 'started', rect(10, 20, 190, 67), undefined, document),
      overlay = ghost('HS2-A', document),
      previousSibling = row('HS2-B', 'started', rect(10, 95, 190, 44), undefined, document),
      retained = row('HS2-B', 'started', rect(10, 20, 190, 44), undefined, document);
    (removed.container as unknown as { cloneNode: () => HTMLElement }).cloneNode = () => overlay;
    animateTicketMotion(
      snapshot([
        ['HS2-A', removed, 'started'],
        ['HS2-B', previousSibling, 'started'],
      ]),
      root([retained]),
      false,
    );
    expect(overlay.dataset.ticketMotionGhost).toBe('outgoing');
    expect(overlay.animate).toHaveBeenCalledWith(
      [
        { opacity: 1, transform: 'scale(1)' },
        { opacity: 0, transform: 'scale(.985)' },
      ],
      expect.objectContaining({ duration: 160 }),
    );
    expect(retained.animate).toHaveBeenCalledWith(
      [{ transform: 'translate(0px, 75px)' }, { transform: 'translate(0, 0)' }],
      expect.objectContaining({ delay: 160, duration: 240 }),
    );
  });

  it('cancels a stale FLIP animation before replacing it on the same keyed wrapper', () => {
    const document = mockDocument(),
      old = row('HS2-A', 'started', rect(10, 20), undefined, document),
      retained = row('HS2-A', 'started', rect(10, 80), undefined, document),
      incoming = row('HS2-B', 'started', rect(10, 20), undefined, document),
      incomingGhost = ghost('HS2-B', document);
    (incoming.container as unknown as { cloneNode: () => HTMLElement }).cloneNode = () => incomingGhost;
    animateTicketMotion(snapshot([['HS2-A', old, 'started']]), root([incoming, retained]), false);
    const first = defined(retained.animate.mock.results[0]).value as Animation;
    const secondIncoming = row('HS2-D', 'started', rect(10, 80), undefined, document),
      secondGhost = ghost('HS2-D', document),
      beforeSecond = row('HS2-A', 'started', rect(10, 80), undefined, document);
    (secondIncoming.container as unknown as { cloneNode: () => HTMLElement }).cloneNode = () => secondGhost;
    (retained.container as unknown as { getBoundingClientRect: () => DOMRect }).getBoundingClientRect = () =>
      rect(10, 140);
    animateTicketMotion(snapshot([['HS2-A', beforeSecond, 'started']]), root([secondIncoming, retained]), false);
    expect(first.cancel).toHaveBeenCalled();
  });

  it('does not animate reduced motion or unrelated layout changes', () => {
    const previous = row('HS2-A', 'started', rect(10, 20)),
      current = row('HS2-A', 'started', rect(210, 80));
    animateTicketMotion(snapshot([['HS2-A', previous, 'started']]), root([current]), true);
    expect(current.animate).not.toHaveBeenCalled();
    animateTicketMotion(snapshot([['HS2-A', previous, 'started']]), root([current]), false);
    expect(current.animate).not.toHaveBeenCalled();
  });

  it('keys rows by data-ticket-key so two sources sharing a slug move independently (HS2-XQH0MD)', () => {
    const document = mockDocument(),
      keyed = (item: MockRow, key: string) => {
        item.visual.dataset.ticketKey = key;
        return item;
      },
      alphaBefore = keyed(row('HS2-SHARED', 'started', rect(10, 20), undefined, document), 'alpha:7'),
      betaBefore = keyed(row('HS2-SHARED', 'not-started', rect(210, 20), undefined, document), 'beta:7'),
      before = captureTicketMotion(root([alphaBefore, betaBefore]));
    // Each source is its own entry; a slug key would have collapsed them into one.
    expect([...before.rows.keys()]).toEqual(['alpha:7', 'beta:7']);

    // Beta moves to another column; Alpha, with the same slug, stays where it was.
    const alphaAfter = keyed(row('HS2-SHARED', 'started', rect(10, 20), undefined, document), 'alpha:7'),
      betaAfter = keyed(row('HS2-SHARED', 'completed', rect(410, 80), undefined, document), 'beta:7'),
      overlay = ghost('HS2-SHARED', document);
    (overlay as unknown as { visual: HTMLElement }).visual.dataset.ticketKey = 'beta:7';
    (betaAfter.container as unknown as { cloneNode: () => HTMLElement }).cloneNode = () => overlay;
    animateTicketMotion(before, root([alphaAfter, betaAfter]), false);

    expect(overlay.dataset.ticketMotionGhost).toBe('move');
    expect(overlay.dataset.ticketMotionKey).toBe('beta:7');
    expect(overlay.dataset.ticketMotionSlug).toBe('HS2-SHARED');
    // The clone carries no row identity, so key lookups never land on the ghost.
    expect((overlay as unknown as { visual: HTMLElement }).visual.dataset.ticketKey).toBeUndefined();
    expect(betaAfter.container.style.visibility).toBe('hidden');
    expect(alphaAfter.container.style.visibility).toBe('');
    expect(alphaAfter.animate).not.toHaveBeenCalled();
    // The hide rule names Beta's key, never the shared slug, so Alpha's row stays visible.
    const hideRules = (document.head.append as unknown as ReturnType<typeof vi.fn>).mock.calls.map(
      ([node]) => (node as HTMLElement).textContent,
    );
    expect(hideRules).toHaveLength(1);
    expect(hideRules[0]).toContain('[data-ticket-key="beta:7"]');
    expect(hideRules[0]).toContain(':not([data-ticket-key])[data-ticket-slug="beta:7"]');
    expect(hideRules[0]).not.toContain('HS2-SHARED');
  });

  it('falls back to the slug for rows drawn without a key (HS2-XQH0MD)', () => {
    const previous = row('HS2-A', 'started', rect(10, 20)),
      before = captureTicketMotion(root([previous]));
    expect([...before.rows.keys()]).toEqual(['HS2-A']);
  });
});
