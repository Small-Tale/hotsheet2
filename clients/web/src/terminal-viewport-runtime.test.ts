import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { MOBILE_TERMINAL_COLUMNS_CHANGE_EVENT } from './mobile-terminal-columns';
import { TERMINAL_CLEAR_EVENT } from './terminal-clear';
import { TERMINAL_EDIT_MENU_EVENT } from './terminal-clipboard';
import { applyTerminalLimits } from './terminal-limits';
import {
  TERMINAL_SEARCH_EVENT,
  TERMINAL_SEARCH_HIGHLIGHT_LIMIT,
  TERMINAL_SEARCH_MINIMUM_CONTRAST,
  TERMINAL_SEARCH_READY_EVENT,
  TERMINAL_SEARCH_RESULTS_EVENT,
  type TerminalSearchDetail,
} from './terminal-search';
import {
  TERMINAL_DRAWER_RESIZE_END_EVENT,
  TERMINAL_ENDED_CLOSE_CODE,
  TERMINAL_RAIL_RESIZE_END_EVENT,
  TERMINAL_VIEWPORT_PARK_EVENT,
  TERMINAL_VIEWPORT_PRESENTATION_EVENT,
  TERMINAL_VIEWPORT_REPARENT_EVENT,
  TERMINAL_VIEWPORT_RESUME_EVENT,
} from './terminal-viewport';
import { mountStaticTerminalViewportRuntime, mountTerminalViewportRuntime } from './terminal-viewport-runtime';
import { defined } from './test-defined';

const allocated = vi.hoisted(() => ({
  proposed: { cols: 80, rows: 24 },
  openElement: false,
  // Expose xterm's internal user-input signal (HS2-0GZZHV); off, every datum counts as typed input.
  userInputSignal: false,
  fits: [] as Array<{ fit: ReturnType<typeof vi.fn> }>,
  terminals: [] as Array<{
    cols: number;
    rows: number;
    dispose: ReturnType<typeof vi.fn>;
    render: ReturnType<typeof vi.fn>;
    input: ReturnType<typeof vi.fn>;
    registerMarker: ReturnType<typeof vi.fn>;
    resize: ReturnType<typeof vi.fn>;
    reset: ReturnType<typeof vi.fn>;
    scrollToLine: ReturnType<typeof vi.fn>;
    write: ReturnType<typeof vi.fn>;
    buffer: { active: { baseY: number; cursorY: number; viewportY: number } };
    focus: ReturnType<typeof vi.fn>;
    options: Record<string, unknown>;
    dataHandler?: (value: string) => void;
    userInputListeners: Array<() => void>;
  }>,
}));
vi.mock('@xterm/xterm', () => ({
  Terminal: class {
    cols = 80;
    rows = 24;
    dispose = vi.fn();
    render = vi.fn();
    input = vi.fn();
    registerMarker = vi.fn(() => ({ line: 8, dispose: vi.fn() }));
    resize = vi.fn((cols: number, rows: number) => {
      this.cols = cols;
      this.rows = rows;
    });
    reset = vi.fn();
    scrollToLine = vi.fn();
    write = vi.fn();
    buffer = { active: { baseY: 20, cursorY: 3, viewportY: 20 } };
    focus = vi.fn();
    blur = vi.fn();
    scrollToBottom = vi.fn();
    scrollLines = vi.fn();
    paste = vi.fn();
    clear = vi.fn();
    modes = { applicationCursorKeysMode: false };
    selection = '';
    hasSelection = vi.fn(() => this.selection !== '');
    select = vi.fn((col: number, row: number, length: number) => {
      this.selection = `${String(col)},${String(row)}+${String(length)}`;
    });
    clearSelection = vi.fn(() => {
      this.selection = '';
    });
    getSelection = vi.fn(() => this.selection);
    // The active search match's buffer range (HS2-X96PS0).
    selectionPosition: { start: { x: number; y: number }; end: { x: number; y: number } } | undefined;
    getSelectionPosition = vi.fn(() => this.selectionPosition);
    element?: { style: Record<string, string> };
    options: Record<string, unknown>;
    userInputListeners: Array<() => void> = [];
    // xterm internals the runtime reaches: the user-input signal (HS2-0GZZHV) and the viewport it
    // re-syncs after each render (HS2-7JS89G).
    _core: {
      coreService?: { onUserInput: (listener: () => void) => { dispose: () => void } };
      _viewport: { _sync: ReturnType<typeof vi.fn> };
    } = { _viewport: { _sync: vi.fn() } };
    constructor(options: Record<string, unknown> = {}) {
      this.options = { ...options };
      if (allocated.userInputSignal)
        this._core.coreService = {
          onUserInput: (listener) => {
            this.userInputListeners.push(listener);
            return {
              dispose: () => {
                this.userInputListeners = this.userInputListeners.filter((other) => other !== listener);
              },
            };
          },
        };
      allocated.terminals.push(this);
    }
    open() {
      if (allocated.openElement) this.element = { style: {} };
    }
    loadAddon() {}
    renderHandler?: () => void;
    onRender(handler?: () => void) {
      this.renderHandler = handler;
      return { dispose: this.render };
    }
    // xterm notifies every scroll listener; the search tracks whether its active match is on screen (HS2-X96PS0).
    scrollHandlers: Array<() => void> = [];
    scrollHandler?: () => void;
    onScroll(handler: () => void) {
      this.scrollHandlers.push(handler);
      this.scrollHandler = () => {
        for (const listener of this.scrollHandlers) listener();
      };
      return { dispose: vi.fn() };
    }
    // xterm notifies every resize listener; the search (HS2-SWY5DQ) listens beside the viewport re-sync.
    resizeHandlers: Array<() => void> = [];
    resizeHandler?: () => void;
    onResize(handler: () => void) {
      this.resizeHandlers.push(handler);
      this.resizeHandler = () => {
        for (const listener of this.resizeHandlers) listener();
      };
      return { dispose: vi.fn() };
    }
    dataHandler?: (value: string) => void;
    onData(handler: (value: string) => void) {
      this.dataHandler = handler;
      return { dispose: this.input };
    }
  },
}));
// Theme resolution needs a real style engine; the runtime only has to apply and follow it (HS2-QNSS9C).
const terminalTheme = vi.hoisted(() => ({
  theme: { background: 'rgb(0, 0, 0)' },
  stopFollowing: [] as Array<() => void>,
  // HS2-M5QPED: the search highlight colors and the scheme watcher that repaints them.
  searchColors: { matchBackground: '#fde68a', activeMatchBackground: '#f59e0b' },
  schemeWatchers: [] as Array<{ apply: () => void; stop: ReturnType<typeof vi.fn> }>,
}));
vi.mock('./terminal-theme', async (importOriginal) => ({
  // HS2-1930X3: the inverse-text contrast rules are pure; the runtime uses the real ones.
  inverseSearchMatchContrastCss: (await importOriginal<typeof import('./terminal-theme')>())
    .inverseSearchMatchContrastCss,
  terminalSelectionOpaqueColors: (await importOriginal<typeof import('./terminal-theme')>())
    .terminalSelectionOpaqueColors,
  resolveTerminalTheme: () => terminalTheme.theme,
  resolveTerminalSearchDecorations: () => ({ ...terminalTheme.searchColors }),
  followTerminalTheme: () => {
    const stop = vi.fn();
    terminalTheme.stopFollowing.push(stop);
    return stop;
  },
  watchTerminalScheme: (apply: () => void) => {
    const stop = vi.fn();
    terminalTheme.schemeWatchers.push({ apply, stop });
    return stop;
  },
}));
vi.mock('@xterm/addon-fit', () => ({
  FitAddon: class {
    fit = vi.fn();
    constructor() {
      allocated.fits.push(this);
    }
    dispose() {}
    proposeDimensions() {
      return allocated.proposed;
    }
  },
}));
const webglAddons = vi.hoisted(() => [] as Array<{ disposed: boolean }>);
// HS2-TWZSZF: the search addon loads lazily on a viewport's first query.
const searchAddons = vi.hoisted(
  () =>
    [] as Array<{
      findNext: ReturnType<typeof vi.fn>;
      findPrevious: ReturnType<typeof vi.fn>;
      clearDecorations: ReturnType<typeof vi.fn>;
      options: unknown;
      resultsListeners: Array<(results: { resultIndex: number; resultCount: number }) => void>;
      resultsSubscription: { dispose: ReturnType<typeof vi.fn> };
    }>,
);
vi.mock('@xterm/addon-search', () => ({
  SearchAddon: class {
    findNext = vi.fn((query: string) => query !== 'missing');
    findPrevious = vi.fn(() => true);
    clearDecorations = vi.fn();
    resultsListeners: Array<(results: { resultIndex: number; resultCount: number }) => void> = [];
    resultsSubscription = { dispose: vi.fn() };
    onDidChangeResults = (listener: (results: { resultIndex: number; resultCount: number }) => void) => {
      this.resultsListeners.push(listener);
      return this.resultsSubscription;
    };
    constructor(public options: unknown) {
      searchAddons.push(this);
    }
    activate() {}
    dispose() {}
  },
}));
vi.mock('@xterm/addon-webgl', () => ({
  WebglAddon: class {
    disposed = false;
    constructor() {
      webglAddons.push(this);
    }
    onContextLoss() {}
    dispose() {
      this.disposed = true;
    }
  },
}));

const resize: Array<{ disconnect: ReturnType<typeof vi.fn>; callback: () => void }> = [],
  intersections: Array<{
    disconnect: ReturnType<typeof vi.fn>;
    callback: (entries: Array<{ isIntersecting: boolean }>) => void;
  }> = [],
  sockets: Array<EventTarget & { close: ReturnType<typeof vi.fn>; readyState: number; url: string }> = [],
  scheduledTimeouts: Array<() => void> = [];
const windowMock = {
  innerWidth: 390,
  addEventListener: vi.fn(),
  removeEventListener: vi.fn(),
  requestAnimationFrame: vi.fn(() => 1),
  cancelAnimationFrame: vi.fn(),
  setTimeout: vi.fn((callback: () => void) => {
    scheduledTimeouts.push(callback);
    return scheduledTimeouts.length;
  }),
  setInterval: vi.fn(() => 1),
  clearTimeout: vi.fn(),
  clearInterval: vi.fn(),
};
let throwSocket = false,
  throwObservation = false;

beforeEach(() => {
  windowMock.innerWidth = 390;
  allocated.terminals.length = 0;
  allocated.proposed = { cols: 80, rows: 24 };
  allocated.openElement = false;
  allocated.userInputSignal = false;
  resize.length = 0;
  intersections.length = 0;
  sockets.length = 0;
  scheduledTimeouts.length = 0;
  throwSocket = false;
  throwObservation = false;
  vi.stubGlobal('getComputedStyle', () => ({ getPropertyValue: () => '#000' }));
  vi.clearAllMocks();
  // clearAllMocks keeps per-test mockImplementation overrides (frame/timer stubs); reset every
  // window stub to its original implementation so each test starts identically in any order
  // (HS2-M2KHW1).
  for (const value of Object.values(windowMock)) if (vi.isMockFunction(value)) value.mockReset();
  vi.stubGlobal('window', windowMock);
  vi.stubGlobal(
    'ResizeObserver',
    class {
      disconnect = vi.fn();
      observed: unknown[] = [];
      constructor(readonly callback: () => void) {
        resize.push(this);
      }
      observe(target: unknown) {
        if (throwObservation) throw new Error('observe failed');
        this.observed.push(target);
      }
    },
  );
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      disconnect = vi.fn();
      constructor(readonly callback: (entries: Array<{ isIntersecting: boolean }>) => void) {
        intersections.push(this);
      }
      observe() {}
    },
  );
  vi.stubGlobal(
    'WebSocket',
    class extends EventTarget {
      static OPEN = 1;
      static CLOSED = 3;
      readyState = 0;
      close = vi.fn();
      constructor(readonly url: string) {
        super();
        if (throwSocket) throw new Error('socket failed');
        sockets.push(this);
      }
      send() {}
    },
  );
});
afterEach(() => vi.unstubAllGlobals());

/** A style element the runtime appends to a fake viewport (HS2-1930X3). */
interface FakeStyle {
  dataset: Record<string, string>;
  textContent: string;
  remove: ReturnType<typeof vi.fn>;
}

function element() {
  const appended: FakeStyle[] = [];
  const mock = {
    dataset: { displayMode: 'interactive' } as Record<string, string>,
    appended,
    append: vi.fn((child: FakeStyle) => appended.push(child)),
    ownerDocument: {
      createElement: () => ({ dataset: {}, textContent: '', remove: vi.fn() }) satisfies FakeStyle,
    },
    style: {},
    classList: { contains: () => false },
    closest: () => null,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
    dispatchEvent: vi.fn(),
    setAttribute: vi.fn(),
    removeAttribute: vi.fn(),
  };
  return {
    viewport: mock as unknown as HTMLElement,
    appended,
    removed: mock.removeEventListener,
    listeners: mock.addEventListener,
  };
}

describe('live terminal history changes (HS2-ZWVDTZ)', () => {
  it('updates dedicated, magnified, and static emulators without remounting and stops after disposal', () => {
    applyTerminalLimits(undefined, { remote: true, phone: false });
    const dedicated = element().viewport,
      magnified = element().viewport,
      staticViewport = element().viewport;
    (magnified as unknown as { closest: (selector: string) => unknown }).closest = (selector) =>
      selector === '[data-fixed-aspect-terminal-card="magnified"]' ? {} : null;
    const disposeDedicated = mountTerminalViewportRuntime(dedicated, {
        url: 'ws://lan/terminal',
        viewerId: 'dedicated',
      }),
      disposeMagnified = mountTerminalViewportRuntime(magnified, { url: 'ws://lan/terminal', viewerId: 'magnified' }),
      disposeStatic = mountStaticTerminalViewportRuntime(staticViewport, { output: 'ready' }),
      [dedicatedTerminal, magnifiedTerminal, staticTerminal] = allocated.terminals;
    const setHistory = (history: number) =>
      applyTerminalLimits(
        {
          physical_memory_bytes: null,
          defaults: { history_lines: 5_000, replay_bytes: 960_000, warm_terminals: 12 },
          configured: { history_lines: history, replay_bytes: null, warm_terminals: null },
          effective: { history_lines: history, replay_bytes: 960_000, warm_terminals: 12 },
        },
        { remote: true, phone: false },
      );
    expect(allocated.terminals).toHaveLength(3);
    expect(dedicatedTerminal?.options.scrollback).toBe(5_000);
    expect(magnifiedTerminal?.options.scrollback).toBe(1_000);
    expect(staticTerminal?.options.scrollback).toBe(1_000);
    setHistory(20_000);
    expect([
      defined(dedicatedTerminal).options.scrollback,
      defined(magnifiedTerminal).options.scrollback,
      defined(staticTerminal).options.scrollback,
    ]).toEqual([20_000, 4_000, 4_000]);
    expect([
      dedicated.dataset.scrollbackLimit,
      magnified.dataset.scrollbackLimit,
      staticViewport.dataset.scrollbackLimit,
    ]).toEqual(['20000', '4000', '4000']);
    setHistory(2_500);
    expect([
      defined(dedicatedTerminal).options.scrollback,
      defined(magnifiedTerminal).options.scrollback,
      defined(staticTerminal).options.scrollback,
    ]).toEqual([2_500, 500, 500]);
    disposeMagnified();
    setHistory(12_000);
    expect(dedicatedTerminal?.options.scrollback).toBe(12_000);
    expect(magnifiedTerminal?.options.scrollback).toBe(500);
    expect(staticTerminal?.options.scrollback).toBe(2_400);
    expect(allocated.terminals).toHaveLength(3);
    disposeDedicated();
    disposeStatic();
    applyTerminalLimits(undefined, { remote: true, phone: false });
    expect(dedicatedTerminal?.options.scrollback).toBe(12_000);
    expect(staticTerminal?.options.scrollback).toBe(2_400);
  });
});

describe('reparented live viewports (HS2-AMNNBR, HS2-TBQQ00)', () => {
  it("re-observes a scaled preview's new frame instead of recreating the emulator", () => {
    const { viewport, listeners } = element();
    const frames = [
      { clientWidth: 400, clientHeight: 240 },
      { clientWidth: 800, clientHeight: 480 },
    ];
    Object.assign(viewport.dataset, { displayMode: 'scaled-preview', gridPolicy: 'dashboard-80x24' });
    Object.defineProperty(viewport, 'parentElement', { configurable: true, get: () => frames[0] });
    const dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'one' });
    const observer = resize.at(-1) as unknown as { observed: unknown[]; disconnect: ReturnType<typeof vi.fn> };
    expect(observer.observed).toEqual([frames[0]]);
    const reparent = listeners.mock.calls.find(
      ([name]) => name === TERMINAL_VIEWPORT_REPARENT_EVENT,
    )?.[1] as () => void;
    frames.shift();
    reparent();
    expect(observer.disconnect).toHaveBeenCalledTimes(1);
    expect(observer.observed).toEqual([{ clientWidth: 400, clientHeight: 240 }, frames[0]]);
    expect(allocated.terminals.at(-1)?.dispose).not.toHaveBeenCalled();
    expect(allocated.terminals).toHaveLength(1);
    dispose();
  });
});

describe('Clear Terminal (HS2-N2AG8V)', () => {
  it.each(['interactive', 'scaled-preview'])(
    'clears a %s viewport on every request and stops listening after disposal',
    (displayMode) => {
      const { viewport, listeners } = element();
      Object.assign(
        viewport.dataset,
        { displayMode },
        displayMode === 'scaled-preview' ? { gridPolicy: 'dashboard-80x24' } : {},
      );
      const dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'one' });
      const terminal = allocated.terminals.at(-1) as unknown as { clear: ReturnType<typeof vi.fn> };
      const clear = listeners.mock.calls.find(([name]) => name === TERMINAL_CLEAR_EVENT)?.[1] as () => void;
      clear();
      clear();
      expect(terminal.clear).toHaveBeenCalledTimes(2);
      dispose();
    },
  );
});

describe('terminal search (HS2-TWZSZF)', () => {
  it('loads the search addon on the first query, steps both ways, clears the selection, and ignores previews', () => {
    searchAddons.length = 0;
    terminalTheme.schemeWatchers.length = 0;
    const { viewport, listeners, appended } = element();
    const dispatched = (viewport as unknown as { dispatchEvent: ReturnType<typeof vi.fn> }).dispatchEvent;
    const dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'one' });
    // HS2-M5QPED: once it can search, the viewport announces it so an open search reaches it.
    const ready = dispatched.mock.calls
      .map(([event]) => event as Event)
      .filter((event) => event.type === TERMINAL_SEARCH_READY_EVENT);
    expect(ready).toHaveLength(1);
    expect(ready[0]?.bubbles).toBe(true);
    const search = listeners.mock.calls.find(([name]) => name === TERMINAL_SEARCH_EVENT)?.[1] as (event: Event) => void;
    const ask = (query: string, direction: 'next' | 'previous' = 'next', incremental = true) => {
      const detail: TerminalSearchDetail = { query, direction, incremental };
      search(new CustomEvent(TERMINAL_SEARCH_EVENT, { detail }));
      return detail.found;
    };
    const terminal = allocated.terminals.at(-1) as unknown as {
      clearSelection: ReturnType<typeof vi.fn>;
      options: Record<string, unknown>;
    };
    // An empty query before any search clears nothing and loads nothing, and leaves the proposed API off.
    expect(ask('')).toBe(false);
    expect(searchAddons).toHaveLength(0);
    expect(terminal.options.allowProposedApi).toBeUndefined();
    expect(ask('nano')).toBe(true);
    // HS2-M5QPED: the first search turns on xterm's proposed API, which match decorations need.
    expect(terminal.options.allowProposedApi).toBe(true);
    // While matches are highlighted, text keeps WCAG AA contrast against them.
    expect(terminal.options.minimumContrastRatio).toBe(TERMINAL_SEARCH_MINIMUM_CONTRAST);
    // HS2-1930X3: one scoped style keeps inverse default-color text legible on each highlight color.
    expect(appended).toHaveLength(1);
    const scope = (viewport as unknown as { dataset: Record<string, string> }).dataset.terminalSearchContrast;
    expect(scope).toMatch(/^\d+$/);
    expect(appended[0]?.textContent).toContain(
      `[data-terminal-search-contrast="${scope}"] .xterm-rows span.xterm-fg-257`,
    );
    expect(appended[0]?.textContent).toContain('background-color:#fde68a');
    expect(appended[0]?.textContent).toContain('background-color:#f59e0b');
    expect(ask('nano', 'next', false)).toBe(true);
    expect(ask('nano', 'previous', false)).toBe(true);
    expect(ask('missing')).toBe(false);
    expect(ask('missing', 'next', false)).toBe(false);
    expect(searchAddons).toHaveLength(1);
    // A manual step that misses once (stepping back from a single match) retries and wraps; an
    // absent query fails both tries, and a typed (incremental) miss is not retried.
    defined(searchAddons[0]).findPrevious.mockReturnValueOnce(false);
    expect(ask('nano', 'previous', false)).toBe(true);
    expect(searchAddons[0]?.findNext.mock.calls.filter(([query]) => query === 'missing')).toHaveLength(3);
    const addon = defined(searchAddons[0]);
    expect(addon.options).toEqual({ highlightLimit: TERMINAL_SEARCH_HIGHLIGHT_LIMIT });
    expect(addon.findNext).toHaveBeenNthCalledWith(1, 'nano', expect.objectContaining({ incremental: true }));
    expect(addon.findNext).toHaveBeenNthCalledWith(2, 'nano', expect.objectContaining({ incremental: false }));
    expect(addon.findPrevious).toHaveBeenCalledWith('nano', expect.objectContaining({ incremental: false }));
    // Every search highlights all matches in the theme's colors.
    expect(addon.findNext.mock.calls[0]?.[1]).toEqual({
      incremental: true,
      decorations: { matchBackground: '#fde68a', activeMatchBackground: '#f59e0b' },
    });
    // The addon's results (including re-counts after new output) bubble out of the viewport.
    dispatched.mockClear();
    defined(addon.resultsListeners[0])({ resultIndex: 2, resultCount: 12 });
    const reported = dispatched.mock.calls[0]?.[0] as CustomEvent<unknown>;
    expect(reported.type).toBe(TERMINAL_SEARCH_RESULTS_EVENT);
    expect(reported.bubbles).toBe(true);
    expect(reported.detail).toEqual({ resultIndex: 2, resultCount: 12 });
    // A scheme change repaints the highlights in the new colors without moving the active match.
    terminalTheme.searchColors = { matchBackground: '#5c4813', activeMatchBackground: '#b45309' };
    addon.findNext.mockClear();
    const watcher = terminalTheme.schemeWatchers.at(-1)!;
    (viewport as unknown as { isConnected: boolean }).isConnected = true;
    watcher.apply();
    expect(addon.clearDecorations).toHaveBeenCalledTimes(1);
    // The same style follows the new colors.
    expect(appended).toHaveLength(1);
    expect(appended[0]?.textContent).toContain('background-color:#5c4813');
    expect(appended[0]?.textContent).not.toContain('background-color:#fde68a');
    expect(addon.findNext).toHaveBeenCalledWith('nano', {
      incremental: true,
      decorations: { matchBackground: '#5c4813', activeMatchBackground: '#b45309' },
    });
    // Emptying the field clears the highlights and the selection; a later scheme change repaints nothing.
    terminal.clearSelection.mockClear();
    addon.clearDecorations.mockClear();
    expect(ask('')).toBe(false);
    expect(terminal.clearSelection).toHaveBeenCalledTimes(1);
    expect(addon.clearDecorations).toHaveBeenCalledTimes(1);
    // The contrast style leaves with the highlights.
    expect(appended[0]?.remove).toHaveBeenCalledTimes(1);
    // The terminal's own contrast setting returns, and a refill raises it again.
    expect(terminal.options.minimumContrastRatio).toBe(1);
    expect(ask('nano')).toBe(true);
    expect(terminal.options.minimumContrastRatio).toBe(TERMINAL_SEARCH_MINIMUM_CONTRAST);
    expect(appended).toHaveLength(2);
    expect((viewport as unknown as { dataset: Record<string, string> }).dataset.terminalSearchContrast).toBe(scope);
    expect(ask('')).toBe(false);
    expect(terminal.options.minimumContrastRatio).toBe(1);
    addon.findNext.mockClear();
    watcher.apply();
    expect(addon.findNext).not.toHaveBeenCalled();
    expect(appended[1]?.remove).toHaveBeenCalledTimes(1);
    dispose();
    expect(addon.resultsSubscription.dispose).toHaveBeenCalledTimes(1);
    expect(watcher.stop).toHaveBeenCalledTimes(1);
    terminalTheme.searchColors = { matchBackground: '#fde68a', activeMatchBackground: '#f59e0b' };

    const preview = element();
    Object.assign(preview.viewport.dataset, { displayMode: 'scaled-preview', gridPolicy: 'dashboard-80x24' });
    const disposePreview = mountTerminalViewportRuntime(preview.viewport, {
      url: 'ws://lan/terminal',
      viewerId: 'two',
    });
    expect(preview.listeners.mock.calls.some(([name]) => name === TERMINAL_SEARCH_EVENT)).toBe(false);
    disposePreview();
  });

  it('HS2-SWY5DQ re-anchors the active match after a resize, before a report or a step, without scrolling', async () => {
    searchAddons.length = 0;
    const { viewport, listeners } = element();
    const dispatched = (viewport as unknown as { dispatchEvent: ReturnType<typeof vi.fn> }).dispatchEvent;
    const dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'one' });
    const search = listeners.mock.calls.find(([name]) => name === TERMINAL_SEARCH_EVENT)?.[1] as (event: Event) => void;
    const ask = (query: string, direction: 'next' | 'previous' = 'next', incremental = true) => {
      const detail: TerminalSearchDetail = { query, direction, incremental };
      search(new CustomEvent(TERMINAL_SEARCH_EVENT, { detail }));
      return detail.found;
    };
    const terminal = allocated.terminals.at(-1) as unknown as {
      clearSelection: ReturnType<typeof vi.fn>;
      scrollToLine: ReturnType<typeof vi.fn>;
      buffer: { active: { viewportY: number } };
      resizeHandler?: () => void;
    };
    const published = () =>
      dispatched.mock.calls
        .map(([event]) => event as CustomEvent<{ resultIndex: number; resultCount: number }>)
        .filter((event) => event.type === TERMINAL_SEARCH_RESULTS_EVENT)
        .map((event) => event.detail.resultIndex);
    // A fake addon over three matches: each search reports the match it selects, as xterm's does.
    let selected = -1;
    const report = (resultIndex: number) => {
      for (const listener of defined(searchAddons[0]).resultsListeners) listener({ resultIndex, resultCount: 3 });
    };
    expect(ask('File')).toBe(true);
    const addon = defined(searchAddons[0]);
    addon.findNext.mockImplementation(() => {
      selected = (selected + 1) % 3;
      report(selected);
      return true;
    });
    addon.findPrevious.mockImplementation(() => {
      selected = (selected + 2) % 3;
      report(selected);
      return true;
    });
    terminal.clearSelection.mockImplementation(() => {
      selected = -1;
    });
    ask('File', 'next', false);
    ask('File', 'next', false);
    expect(published()).toEqual([0, 1]);

    // The addon's own re-search after a resize lands on the last match; the viewport holds that report
    // back and re-anchors on the second match once the addon has returned, keeping the scroll line.
    dispatched.mockClear();
    terminal.resizeHandler!();
    terminal.buffer.active.viewportY = 7;
    terminal.scrollToLine.mockClear();
    selected = -1;
    report(2);
    expect(published()).toEqual([]);
    await Promise.resolve();
    expect(published()).toEqual([1]);
    expect(terminal.scrollToLine).toHaveBeenCalledWith(7);
    expect(selected).toBe(1);
    // A later report outside a resize is published as it is.
    report(2);
    expect(published()).toEqual([1, 2]);
    selected = 1;
    report(1);

    // A step pressed after a resize but before the re-search goes on from the active match, not the first,
    // counting against a freshly highlighted buffer.
    dispatched.mockClear();
    addon.clearDecorations.mockClear();
    terminal.resizeHandler!();
    selected = -1;
    ask('File', 'next', false);
    expect(addon.clearDecorations).toHaveBeenCalledTimes(1);
    expect(published()).toEqual([1, 2]);
    // The addon's late re-search (after the redraw that followed the resize) moved it: re-anchored again.
    selected = -1;
    report(0);
    await Promise.resolve();
    expect(published()).toEqual([1, 2, 2]);
    // Once a re-search confirms the match, reports are published as they are.
    report(2);
    report(0);
    expect(published()).toEqual([1, 2, 2, 2, 0]);
    selected = 2;
    report(2);

    // Shift-Enter after a resize steps back from the active match.
    dispatched.mockClear();
    terminal.resizeHandler!();
    selected = -1;
    ask('File', 'previous', false);
    expect(published()).toEqual([2, 1]);

    // Emptying the field forgets the match; a resize then re-anchors nothing.
    expect(ask('')).toBe(false);
    dispatched.mockClear();
    addon.findNext.mockClear();
    terminal.resizeHandler!();
    expect(ask('File')).toBe(true);
    expect(addon.findNext).toHaveBeenCalledTimes(1);
    dispose();
  });
});

describe('terminal search re-applied to a resumed terminal (HS2-7HPXCY)', () => {
  it('keeps the remembered match when the unchanged query is applied again, and steps only on an edit or a step', () => {
    searchAddons.length = 0;
    const { viewport, listeners } = element();
    const dispatched = (viewport as unknown as { dispatchEvent: ReturnType<typeof vi.fn> }).dispatchEvent;
    const dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'one' });
    const search = listeners.mock.calls.find(([name]) => name === TERMINAL_SEARCH_EVENT)?.[1] as (event: Event) => void;
    const ask = (query: string, direction: 'next' | 'previous' = 'next', incremental = true) => {
      const detail: TerminalSearchDetail = { query, direction, incremental };
      search(new CustomEvent(TERMINAL_SEARCH_EVENT, { detail }));
      return detail.found;
    };
    const terminal = allocated.terminals.at(-1) as unknown as { clearSelection: ReturnType<typeof vi.fn> };
    const published = () =>
      dispatched.mock.calls
        .map(([event]) => event as CustomEvent<{ resultIndex: number; resultCount: number }>)
        .filter((event) => event.type === TERMINAL_SEARCH_RESULTS_EVENT)
        .map((event) => event.detail.resultIndex);
    // A fake addon over three matches that steps from the terminal's selection, as xterm's does.
    let selected = -1;
    const report = (resultIndex: number) => {
      for (const listener of defined(searchAddons[0]).resultsListeners) listener({ resultIndex, resultCount: 3 });
    };
    expect(ask('File')).toBe(true);
    const addon = defined(searchAddons[0]);
    addon.findNext.mockImplementation(() => {
      selected = (selected + 1) % 3;
      report(selected);
      return true;
    });
    terminal.clearSelection.mockImplementation(() => {
      selected = -1;
    });
    ask('File', 'next', false);
    ask('File', 'next', false);
    expect(published()).toEqual([0, 1]);

    // The terminal resumes into full screen with its selection gone; the open search is applied again.
    // Without the remembered match, the addon would step from the top to another match.
    dispatched.mockClear();
    selected = 2;
    addon.clearDecorations.mockClear();
    expect(ask('File')).toBe(true);
    expect(addon.clearDecorations).toHaveBeenCalledTimes(1);
    expect(selected).toBe(1);
    expect(published()).toEqual([1]);
    // Applying it once more is idempotent.
    expect(ask('File')).toBe(true);
    expect(published()).toEqual([1, 1]);

    // An explicit step still moves on, and an edit searches incrementally as typed.
    ask('File', 'next', false);
    expect(published()).toEqual([1, 1, 2]);
    addon.findNext.mockClear();
    expect(ask('Files')).toBe(true);
    expect(addon.findNext).toHaveBeenCalledTimes(1);
    expect(addon.findNext).toHaveBeenCalledWith('Files', expect.objectContaining({ incremental: true }));

    // With no remembered match (an emptied field), the same query searches afresh.
    expect(ask('')).toBe(false);
    addon.findNext.mockClear();
    expect(ask('Files')).toBe(true);
    expect(addon.findNext).toHaveBeenCalledTimes(1);
    dispose();
  });
});

describe('terminal search after a resize (HS2-X96PS0)', () => {
  it('reveals the re-anchored active match only when the reader was looking at it before the resize', async () => {
    searchAddons.length = 0;
    const { viewport, listeners } = element();
    const dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'one' });
    const search = listeners.mock.calls.find(([name]) => name === TERMINAL_SEARCH_EVENT)?.[1] as (event: Event) => void;
    const ask = (direction: 'next' | 'previous' = 'next') => {
      const detail: TerminalSearchDetail = { query: 'File', direction, incremental: false };
      search(new CustomEvent(TERMINAL_SEARCH_EVENT, { detail }));
    };
    const terminal = allocated.terminals.at(-1) as unknown as {
      clearSelection: ReturnType<typeof vi.fn>;
      scrollToLine: ReturnType<typeof vi.fn>;
      buffer: { active: { viewportY: number } };
      rows: number;
      selectionPosition: { start: { x: number; y: number }; end: { x: number; y: number } } | undefined;
      resizeHandler?: () => void;
      scrollHandler?: () => void;
    };
    // Three matches on buffer rows 5, 40 and 80 of a 24-row viewport.
    const rowsOf = [5, 40, 80];
    let selected = -1;
    const select = (index: number) => {
      selected = index;
      terminal.selectionPosition =
        index < 0
          ? undefined
          : { start: { x: 0, y: defined(rowsOf[index]) }, end: { x: 4, y: defined(rowsOf[index]) } };
    };
    const report = (resultIndex: number) => {
      for (const listener of defined(searchAddons[0]).resultsListeners) listener({ resultIndex, resultCount: 3 });
    };
    terminal.buffer.active.viewportY = 30;
    ask();
    const addon = defined(searchAddons[0]);
    addon.findNext.mockImplementation(() => {
      select((selected + 1) % 3);
      report(selected);
      return true;
    });
    terminal.clearSelection.mockImplementation(() => {
      select(-1);
    });
    ask();
    ask();
    expect(selected).toBe(1);

    // Visible before the resize (rows 30-53 show row 40); the reflow scrolls to 60 and the addon's own
    // re-search moves the match, so the re-anchor scrolls the match back to the middle of the viewport.
    terminal.resizeHandler!();
    terminal.buffer.active.viewportY = 60;
    terminal.scrollHandler!();
    terminal.scrollToLine.mockClear();
    select(-1);
    report(2);
    await Promise.resolve();
    expect(selected).toBe(1);
    expect(terminal.scrollToLine).toHaveBeenLastCalledWith(40 - 12);

    // A re-search that keeps the active match also reveals it.
    terminal.buffer.active.viewportY = 28;
    terminal.scrollHandler!();
    terminal.resizeHandler!();
    terminal.buffer.active.viewportY = 60;
    terminal.scrollToLine.mockClear();
    report(1);
    expect(terminal.scrollToLine).toHaveBeenCalledWith(40 - 12);

    // A match already on screen after the reflow is not scrolled.
    terminal.buffer.active.viewportY = 28;
    terminal.scrollHandler!();
    terminal.resizeHandler!();
    terminal.buffer.active.viewportY = 35;
    terminal.scrollToLine.mockClear();
    report(1);
    expect(terminal.scrollToLine).not.toHaveBeenCalled();

    // The reader scrolled away from the match: a resize keeps the scroll position the reflow left.
    terminal.buffer.active.viewportY = 0;
    terminal.scrollHandler!();
    terminal.resizeHandler!();
    terminal.buffer.active.viewportY = 60;
    terminal.scrollToLine.mockClear();
    select(-1);
    report(2);
    await Promise.resolve();
    expect(selected).toBe(1);
    expect(terminal.scrollToLine).toHaveBeenLastCalledWith(60);
    expect(terminal.scrollToLine).not.toHaveBeenCalledWith(40 - 12);
    dispose();
  });
});

describe('transactional terminal initialization (HS2-3ZBQDG)', () => {
  it('disposes allocations after socket setup throws, then mounts and disposes a fresh viewer exactly once', () => {
    const { viewport, removed } = element();
    throwSocket = true;
    expect(() => mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'one' })).toThrow(
      'socket failed',
    );
    expect(allocated.terminals[0]?.dispose).toHaveBeenCalledTimes(1);
    // Two render subscriptions, each disposed once: the paint listener and the HS2-7JS89G viewport re-sync.
    expect(allocated.terminals[0]?.render).toHaveBeenCalledTimes(2);
    expect(allocated.terminals[0]?.input).toHaveBeenCalledTimes(1);
    expect(resize[0]?.disconnect).toHaveBeenCalledTimes(1);
    expect(intersections[0]?.disconnect).toHaveBeenCalledTimes(1);
    // The HS2-KRQRWH page-lifecycle reconnect hooks, rail and drawer resize-end, and the HS2-WMN626 mobile
    // column-change listener.
    expect(windowMock.removeEventListener.mock.calls.map(([name]) => name as string)).toEqual([
      'pageshow',
      'focus',
      'online',
      MOBILE_TERMINAL_COLUMNS_CHANGE_EVENT,
      TERMINAL_RAIL_RESIZE_END_EVENT,
      TERMINAL_DRAWER_RESIZE_END_EVENT,
    ]);
    expect(windowMock.cancelAnimationFrame).toHaveBeenCalledWith(1);
    // Interaction listeners plus the HS2-KFBRSB touch-scroll listeners are all removed on teardown.
    expect(removed.mock.calls.map(([name]) => name as string).sort()).toEqual(
      [
        'click',
        // HS2-KKP8YJ: the long-press suppresses the native touch context menu.
        'contextmenu',
        'focusin',
        'focusin',
        // HS2-KRQRWH: focus and pointer activity reconnect a closed socket.
        'focusin',
        'pointerdown',
        'focusout',
        // HS2-N2AG8V: Clear Terminal reaches every viewport of the terminal.
        'hotsheet-terminal-clear',
        'hotsheet-terminal-key',
        'hotsheet-terminal-paste',
        'hotsheet-terminal-read-text',
        // HS2-TWZSZF: the drawer search reaches the interactive emulator.
        'hotsheet-terminal-search',
        // HS2-1YX5VS: typing, pasting, and text entry are the human input that keeps sizing authority.
        'input',
        'keydown',
        'paste',
        TERMINAL_VIEWPORT_PARK_EVENT,
        // HS2-EYD24K: the owner moves the emulator between the drawer and a grid tile.
        TERMINAL_VIEWPORT_PRESENTATION_EVENT,
        TERMINAL_VIEWPORT_REPARENT_EVENT,
        TERMINAL_VIEWPORT_RESUME_EVENT,
        'pointerdown',
        'touchcancel',
        'touchend',
        'touchmove',
        'touchstart',
      ].sort(),
    );
    throwSocket = false;
    const dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'two' });
    dispose();
    dispose();
    expect(allocated.terminals[1]?.dispose).toHaveBeenCalledTimes(1);
    expect(resize[1]?.disconnect).toHaveBeenCalledTimes(1);
    expect(intersections[1]?.disconnect).toHaveBeenCalledTimes(1);
    expect(sockets[0]?.close).toHaveBeenCalledTimes(1);
  });

  it('turns a still touch hold into a bubbling edit-menu request and suppresses its tap (HS2-KKP8YJ)', () => {
    const { viewport, listeners } = element(),
      dispatched: Event[] = [];
    (viewport as unknown as { dispatchEvent: (event: Event) => boolean }).dispatchEvent = (event) => {
      dispatched.push(event);
      return true;
    };
    const dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'press' });
    const handler = (name: string) =>
        listeners.mock.calls.find(([type]) => type === name)![1] as (event: unknown) => void,
      touch = (x: number, y: number) => ({ clientX: x, clientY: y }),
      prevented = () => vi.fn();
    const editRequests = () => dispatched.filter((event) => event.type === TERMINAL_EDIT_MENU_EVENT);

    // An 80×24 grid of 10×20 px cells at the origin, scrolled to buffer line 20, with "hello world" on
    // every line (HS2-EYR96N).
    const terminal = allocated.terminals.at(-1)! as unknown as {
      element: Record<string, unknown>;
      buffer: { active: Record<string, unknown> };
      select: ReturnType<typeof vi.fn>;
      clearSelection: ReturnType<typeof vi.fn>;
    };
    terminal.element = {
      style: {},
      querySelector: () => ({ getBoundingClientRect: () => ({ left: 0, top: 0, width: 800, height: 480 }) }),
    };
    terminal.buffer.active.getLine = () => ({ isWrapped: false, translateToString: () => 'hello world' });

    // Hold still: the timer selects the word under the finger ("hello" at row 23) instead of opening the
    // menu; the native menu is suppressed.
    handler('touchstart')({ touches: [touch(30, 60)], timeStamp: 0 });
    const contextMenu = { preventDefault: prevented() };
    handler('contextmenu')(contextMenu);
    expect(contextMenu.preventDefault).toHaveBeenCalledTimes(1);
    scheduledTimeouts.at(-1)!();
    expect(terminal.select).toHaveBeenLastCalledWith(0, 23, 5);
    expect(editRequests()).toHaveLength(0);
    // Dragging on extends the selection to the cell under the finger and never scrolls.
    const afterFire = { touches: [touch(30, 140)], timeStamp: 50, preventDefault: prevented() };
    handler('touchmove')(afterFire);
    expect(afterFire.preventDefault).toHaveBeenCalledTimes(1);
    expect(terminal.select).toHaveBeenLastCalledWith(0, 23, 4 * 80 + 3 + 1);
    // The lift opens the edit menu where the finger lifted, flagged with the selection, and is no tap.
    const lift = { changedTouches: [touch(30, 140)], timeStamp: 60, preventDefault: prevented() };
    handler('touchend')(lift);
    expect(lift.preventDefault).toHaveBeenCalledTimes(1);
    expect(editRequests()).toHaveLength(1);
    const request = editRequests()[0] as CustomEvent<{ x: number; y: number; selection: boolean }>;
    expect(request.bubbles).toBe(true);
    expect(request.detail).toEqual({ x: 30, y: 140, selection: true });
    expect(terminal.clearSelection).not.toHaveBeenCalled();

    // A quick tap drops the selection, keeps its default (focus), and leaves the desktop right-click menu
    // alone afterwards.
    handler('touchstart')({ touches: [touch(10, 10)], timeStamp: 100 });
    expect(terminal.clearSelection).toHaveBeenCalledTimes(1);
    const tap = { changedTouches: [touch(10, 10)], timeStamp: 120, preventDefault: prevented() };
    handler('touchend')(tap);
    expect(tap.preventDefault).not.toHaveBeenCalled();
    expect(windowMock.clearTimeout).toHaveBeenCalled();
    const rightClick = { preventDefault: prevented() };
    handler('contextmenu')(rightClick);
    expect(rightClick.preventDefault).not.toHaveBeenCalled();

    // A drag scrolls instead: the hold is abandoned and never fires.
    handler('touchstart')({ touches: [touch(10, 10)], timeStamp: 200 });
    const timer = scheduledTimeouts.length;
    const drag = { touches: [touch(10, 60)], timeStamp: 230, preventDefault: prevented() };
    handler('touchmove')(drag);
    expect(drag.preventDefault).toHaveBeenCalledTimes(1);
    handler('touchend')({ changedTouches: [touch(10, 60)], timeStamp: 240, preventDefault: prevented() });
    expect(scheduledTimeouts).toHaveLength(timer);
    expect(editRequests()).toHaveLength(1);

    // A second finger cancels a pending hold.
    handler('touchstart')({ touches: [touch(10, 10)], timeStamp: 300 });
    handler('touchstart')({ touches: [touch(10, 10), touch(80, 80)], timeStamp: 310 });
    const pinchEnd = { changedTouches: [touch(10, 10)], timeStamp: 320, preventDefault: prevented() };
    handler('touchend')(pinchEnd);
    expect(pinchEnd.preventDefault).not.toHaveBeenCalled();
    dispose();
  });

  it('applies the resolved light/dark theme and stops following it on dispose (HS2-QNSS9C)', () => {
    terminalTheme.stopFollowing.length = 0;
    const live = mountTerminalViewportRuntime(element().viewport, {
        url: 'ws://localhost/terminal',
        viewerId: 'theme',
      }),
      preview = mountStaticTerminalViewportRuntime(element().viewport, { output: 'hello' });
    expect(allocated.terminals.map((terminal) => terminal.options.theme)).toEqual([
      terminalTheme.theme,
      terminalTheme.theme,
    ]);
    expect(terminalTheme.stopFollowing).toHaveLength(2);
    live();
    preview();
    for (const stop of terminalTheme.stopFollowing) expect(stop).toHaveBeenCalledTimes(1);
  });

  it('cleans a static mount when observation fails after terminal/render allocation, then supports refill', () => {
    throwObservation = true;
    expect(() => mountStaticTerminalViewportRuntime(element().viewport, { output: 'hello' })).toThrow('observe failed');
    expect(allocated.terminals[0]?.dispose).toHaveBeenCalledTimes(1);
    expect(allocated.terminals[0]?.render).toHaveBeenCalledTimes(1);
    expect(resize[0]?.disconnect).toHaveBeenCalledTimes(1);
    throwObservation = false;
    const dispose = mountStaticTerminalViewportRuntime(element().viewport, { output: 'recovered' });
    dispose();
    dispose();
    expect(allocated.terminals[1]?.dispose).toHaveBeenCalledTimes(1);
    expect(resize[1]?.disconnect).toHaveBeenCalledTimes(1);
    expect(windowMock.cancelAnimationFrame).toHaveBeenCalledWith(1);
  });

  it('atomically replaces emulator state with explicit lag and reconnect replay bytes (HS2-BQR774)', () => {
    const { viewport } = element(),
      dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'viewer' }),
      terminal = defined(allocated.terminals[0]),
      replay = new TextEncoder().encode('authoritative replay\r\n').buffer;
    defined(sockets[0]).readyState = 1;
    defined(sockets[0]).dispatchEvent(new Event('open'));
    defined(sockets[0]).dispatchEvent(new MessageEvent('message', { data: replay }));
    expect(terminal.reset).not.toHaveBeenCalled();
    expect(terminal.write).toHaveBeenCalledTimes(1);

    defined(sockets[0]).dispatchEvent(
      new MessageEvent('message', { data: JSON.stringify({ terminal_replay: 'replace' }) }),
    );
    defined(sockets[0]).dispatchEvent(new MessageEvent('message', { data: replay }));
    expect(terminal.reset).not.toHaveBeenCalled();
    expect(terminal.write).toHaveBeenCalledTimes(2);
    const reset = [0x1b, 0x63, 0x1b, 0x5b, 0x33, 0x4a, 0x1b, 0x5b, 0x32, 0x4a, 0x1b, 0x5b, 0x48];
    expect([...defined(terminal.write.mock.calls[1])[0]]).toEqual([...reset, ...new Uint8Array(replay)]);

    for (let cycle = 0; cycle < 2; cycle += 1) {
      sockets.at(-1)!.dispatchEvent(new Event('close'));
      scheduledTimeouts.at(-1)!();
      sockets.at(-1)!.readyState = 1;
      sockets.at(-1)!.dispatchEvent(new Event('open'));
      sockets.at(-1)!.dispatchEvent(new MessageEvent('message', { data: replay }));
    }
    expect(terminal.reset).not.toHaveBeenCalled();
    expect(terminal.write).toHaveBeenCalledTimes(4);
    expect([...defined(terminal.write.mock.calls[2])[0]]).toEqual([...reset, ...new Uint8Array(replay)]);
    expect([...defined(terminal.write.mock.calls[3])[0]]).toEqual([...reset, ...new Uint8Array(replay)]);

    sockets.at(-1)!.dispatchEvent(new Event('close'));
    scheduledTimeouts.at(-1)!();
    sockets.at(-1)!.readyState = 1;
    sockets.at(-1)!.dispatchEvent(new Event('open'));
    sockets.at(-1)!.dispatchEvent(new MessageEvent('message', { data: new ArrayBuffer(0) }));
    expect([...defined(terminal.write.mock.calls[4])[0]]).toEqual(reset);
    dispose();
  });

  it('ignores repeated size heartbeats and anchors a scrolled viewport across a real resize (HS2-CJBZPW)', () => {
    const { viewport } = element();
    mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'viewer' });
    const terminal = defined(allocated.terminals[0]),
      size = (cols: number, rows: number) =>
        defined(sockets[0]).dispatchEvent(
          new MessageEvent('message', {
            data: JSON.stringify({ pty_size: { cols, rows }, driven_by: 'viewer' }),
          }),
        );
    terminal.buffer.active = { baseY: 40, cursorY: 4, viewportY: 12 };
    size(80, 24);
    expect(terminal.resize).not.toHaveBeenCalled();
    expect(terminal.registerMarker).not.toHaveBeenCalled();

    allocated.proposed = { cols: 100, rows: 30 };
    size(100, 30);
    expect(terminal.registerMarker).toHaveBeenCalledWith(-32);
    expect(terminal.resize).toHaveBeenCalledWith(100, 30);
    expect(terminal.scrollToLine).toHaveBeenCalledWith(8);
    expect(terminal.registerMarker.mock.results[0]?.value.dispose).toHaveBeenCalledTimes(1);

    terminal.buffer.active = { baseY: 40, cursorY: 4, viewportY: 40 };
    allocated.proposed = { cols: 120, rows: 35 };
    size(120, 35);
    expect(terminal.resize).toHaveBeenCalledWith(120, 35);
    expect(terminal.registerMarker).toHaveBeenCalledTimes(1);
  });

  it('splits a replay at a ConPTY repaint, aligns it, and holds live output until it is parsed (HS2-8QY2ZX)', () => {
    const { viewport } = element();
    mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'viewer' });
    const terminal = defined(allocated.terminals[0]),
      socket = defined(sockets[0]),
      decode = (value: unknown) => (typeof value === 'string' ? value : new TextDecoder().decode(value as Uint8Array)),
      writes = () => terminal.write.mock.calls.map((call) => decode(call[0])),
      parse = (index: number) => {
        (defined(terminal.write.mock.calls[index])[1] as () => void)();
      },
      bytes = (text: string) => new TextEncoder().encode(text).buffer;
    // 24 rows: the mocked emulator's cursor sits on row 20 when the repaint is reached.
    (terminal.buffer.active as Record<string, unknown>).type = 'normal';
    terminal.buffer.active.cursorY = 20;
    socket.readyState = 1;
    socket.dispatchEvent(new Event('open'));
    socket.dispatchEvent(
      new MessageEvent('message', {
        data: bytes('history\r\n\u001b[8;24;80t\u001b[Hrow\u001b[K\u001b[2;1H\u001b[?25h'),
      }),
    );
    socket.dispatchEvent(new MessageEvent('message', { data: bytes('live\r\n') }));
    expect(writes()).toEqual(['history\r\n']);
    parse(0);
    // Rows above ConPTY's cursor row (row 1) are fed into scrollback before the repaint.
    expect(writes().slice(1)).toEqual([
      `\u001b[24;1H${'\n'.repeat(19)}`,
      '\u001b[8;24;80t\u001b[Hrow\u001b[K\u001b[2;1H\u001b[?25h',
    ]);
    parse(2);
    expect(writes().slice(3)).toEqual(['live\r\n']);

    // A server that names a Unix PTY replays the same bytes in one write.
    socket.dispatchEvent(
      new MessageEvent('message', { data: JSON.stringify({ pty_size: { cols: 80, rows: 24 }, driven_by: 'viewer' }) }),
    );
    socket.dispatchEvent(new MessageEvent('message', { data: JSON.stringify({ terminal_replay: 'replace' }) }));
    socket.dispatchEvent(new MessageEvent('message', { data: bytes('history\r\n\u001b[8;24;80t\u001b[H') }));
    expect(writes().at(-1)?.endsWith('history\r\n\u001b[8;24;80t\u001b[H')).toBe(true);
    expect(writes()).toHaveLength(5);
  });
});

function requiredGeometryFixture<T>(value: T | undefined, name: string): T {
  if (value === undefined) throw new Error(`Missing terminal geometry fixture: ${name}`);
  return value;
}

describe('terminal geometry settling (HS2-GSRZX6)', () => {
  it('claims a stable layout once per frame, with no delayed re-settle that would resize the PTY again', () => {
    const frames = new Map<number, () => void>(),
      sent: string[] = [];
    let nextFrame = 0;
    windowMock.requestAnimationFrame.mockImplementation(((callback: () => void) => {
      nextFrame += 1;
      frames.set(nextFrame, callback);
      return nextFrame;
    }) as never);
    windowMock.cancelAnimationFrame.mockImplementation(((handle: number) => {
      frames.delete(handle);
    }) as never);
    const { viewport } = element(),
      dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'viewer' }),
      socket = requiredGeometryFixture(sockets[0], 'socket') as unknown as EventTarget & {
        readyState: number;
        send: (value: string) => void;
      },
      terminal = requiredGeometryFixture(allocated.terminals[0], 'terminal'),
      runFrames = () => {
        const due = [...frames.values()];
        frames.clear();
        for (const frame of due) frame();
      },
      claims = () => sent.filter((value) => value.includes('"viewer"'));
    socket.send = (value: string) => sent.push(value);
    socket.readyState = 1;
    socket.dispatchEvent(new Event('open'));
    runFrames();
    expect(claims()).toHaveLength(1);
    expect(viewport.dataset.gridSize).toBe('80x24');
    expect(scheduledTimeouts, 'geometry schedules no delayed second pass').toHaveLength(0);

    // Burst of layout changes in one frame: one coalesced pass, one claim, at the new size.
    allocated.proposed = { cols: 100, rows: 30 };
    (terminal.resize as unknown as (cols: number, rows: number) => void)(100, 30);
    requiredGeometryFixture(resize[0], 'resize observer').callback();
    requiredGeometryFixture(resize[0], 'resize observer').callback();
    runFrames();
    expect(claims()).toHaveLength(2);
    expect(JSON.parse(requiredGeometryFixture(claims()[1], 'second sizing claim')) as unknown).toMatchObject({
      resize: { cols: 100, rows: 30 },
    });
    expect(scheduledTimeouts).toHaveLength(0);
    dispose();
    windowMock.cancelAnimationFrame.mockReset();
  });

  it('holds geometry through a sidebar rail drag and refits once when it ends (HS2-85Y420)', () => {
    const frames = new Map<number, () => void>(),
      sent: string[] = [],
      listeners = new Map<string, () => void>(),
      body = { dataset: {} as Record<string, string> };
    let nextFrame = 0;
    windowMock.requestAnimationFrame.mockImplementation(((callback: () => void) => {
      nextFrame += 1;
      frames.set(nextFrame, callback);
      return nextFrame;
    }) as never);
    windowMock.cancelAnimationFrame.mockImplementation(((handle: number) => {
      frames.delete(handle);
    }) as never);
    windowMock.addEventListener.mockImplementation(((name: string, listener: () => void) => {
      listeners.set(name, listener);
    }) as never);
    vi.stubGlobal('window', {
      ...windowMock,
      document: { body, visibilityState: 'visible', addEventListener: vi.fn(), removeEventListener: vi.fn() },
    });
    const { viewport } = element(),
      dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'viewer' }),
      socket = requiredGeometryFixture(sockets[0], 'socket') as unknown as EventTarget & {
        readyState: number;
        send: (value: string) => void;
      },
      terminal = requiredGeometryFixture(allocated.terminals[0], 'terminal'),
      runFrames = () => {
        const due = [...frames.values()];
        frames.clear();
        for (const frame of due) frame();
      },
      claims = () => sent.filter((value) => value.includes('"viewer"')),
      railEnd = () => {
        requiredGeometryFixture(listeners.get(TERMINAL_RAIL_RESIZE_END_EVENT), 'rail resize-end listener')();
      },
      layoutChange = (cols: number) => {
        allocated.proposed = { cols, rows: 24 };
        (terminal.resize as unknown as (cols: number, rows: number) => void)(cols, 24);
        requiredGeometryFixture(resize[0], 'resize observer').callback();
        runFrames();
      };
    socket.send = (value: string) => sent.push(value);
    socket.readyState = 1;
    socket.dispatchEvent(new Event('open'));
    runFrames();
    expect(claims()).toHaveLength(1);

    // An end with nothing held refits nothing.
    railEnd();
    runFrames();
    expect(claims()).toHaveLength(1);

    // Every frame of a rail drag is held: no claim, and no pass left pending.
    body.dataset.resizingRegion = 'horizontal';
    for (const cols of [96, 98, 100]) layoutChange(cols);
    expect(claims()).toHaveLength(1);
    expect(frames.size).toBe(0);
    expect(viewport.dataset.gridSize).toBe('80x24');

    // Release: one refit and one claim at the settled size; a repeated end is a no-op.
    delete body.dataset.resizingRegion;
    railEnd();
    railEnd();
    runFrames();
    expect(claims()).toHaveLength(2);
    expect(JSON.parse(requiredGeometryFixture(claims()[1], 'second sizing claim')) as unknown).toMatchObject({
      resize: { cols: 100, rows: 24 },
    });
    expect(viewport.dataset.gridSize).toBe('100x24');

    // The drawer's own drag does not hold a terminal outside the drawer; it fits per frame.
    body.dataset.resizingRegion = 'vertical';
    layoutChange(90);
    expect(claims()).toHaveLength(3);
    expect(viewport.dataset.gridSize).toBe('90x24');
    dispose();
    windowMock.cancelAnimationFrame.mockReset();
  });
});

describe('initial terminal auto-focus retries (HS2-Y9VK3C)', () => {
  function mountAutoFocused(innerWidth = 1440) {
    // Automatic focus is a larger-device behavior; phones focus only on the user's tap (HS2-YD7RZ7).
    windowMock.innerWidth = innerWidth;
    allocated.openElement = true;
    const frames: Array<() => void> = [],
      body = {},
      documentListeners = new Map<string, (event: { target: unknown }) => void>(),
      doc = {
        activeElement: body as unknown,
        body,
        addEventListener: (type: string, handler: (event: { target: unknown }) => void) => {
          documentListeners.set(type, handler);
        },
        removeEventListener: (type: string) => {
          documentListeners.delete(type);
        },
      };
    windowMock.requestAnimationFrame.mockImplementation(((callback: () => void) => {
      frames.push(callback);
      return frames.length;
    }) as never);
    vi.stubGlobal('document', doc);
    vi.stubGlobal(
      'Element',
      class {
        readonly fake = true;
      },
    );
    const { viewport, listeners } = element(),
      dispose = mountTerminalViewportRuntime(viewport, {
        url: 'ws://lan/terminal',
        viewerId: 'viewer',
        autoFocus: true,
      }),
      terminal = allocated.terminals[0],
      runRetries = () => {
        for (const frame of frames.splice(0)) frame();
        for (const timeout of scheduledTimeouts.splice(0)) timeout();
      },
      focusLanded = () => {
        for (const [type, handler] of listeners.mock.calls as Array<[string, () => void]>)
          if (type === 'focusin') handler();
      };
    return { terminal, doc, body, runRetries, focusLanded, dispose };
  }

  it('ignores an automatic focus request in the mobile layout (HS2-YD7RZ7)', () => {
    const { terminal, runRetries, dispose } = mountAutoFocused(390);
    runRetries();
    expect(terminal?.focus).not.toHaveBeenCalled();
    dispose();
  });

  it('stops retrying once the requested focus landed, so an unmounted Exit control cannot pull focus back', () => {
    const { terminal, doc, body, runRetries, focusLanded, dispose } = mountAutoFocused();
    expect(terminal?.focus).toHaveBeenCalledTimes(1);
    focusLanded();
    // The user taps Exit; the pill unmounts and focus falls back to <body> before the settle retry.
    doc.activeElement = body;
    runRetries();
    runRetries();
    expect(terminal?.focus).toHaveBeenCalledTimes(1);
    dispose();
  });

  it('keeps retrying while the requested focus has not landed yet', () => {
    const { terminal, runRetries, dispose } = mountAutoFocused();
    expect(terminal?.focus).toHaveBeenCalledTimes(1);
    runRetries();
    expect(terminal?.focus.mock.calls.length).toBeGreaterThan(1);
    dispose();
  });
});

describe('newly created terminal focus versus its creating menu (HS2-FB4DKM)', () => {
  function mount() {
    windowMock.innerWidth = 1440;
    allocated.openElement = true;
    const frames: Array<() => void> = [],
      documentListeners = new Map<string, (event: { target: unknown }) => void>(),
      body = {},
      doc = {
        activeElement: body as unknown,
        body,
        addEventListener: (type: string, handler: (event: { target: unknown }) => void) => {
          documentListeners.set(type, handler);
        },
        removeEventListener: (type: string) => {
          documentListeners.delete(type);
        },
      };
    windowMock.requestAnimationFrame.mockImplementation(((callback: () => void) => {
      frames.push(callback);
      return frames.length;
    }) as never);
    vi.stubGlobal('document', doc);
    class FakeElement {
      readonly fake = true;
    }
    vi.stubGlobal('Element', FakeElement);
    const { viewport, listeners } = element();
    Object.assign(viewport, { contains: () => false });
    const dispose = mountTerminalViewportRuntime(viewport, {
        url: 'ws://lan/terminal',
        viewerId: 'viewer',
        autoFocus: true,
      }),
      terminal = allocated.terminals[0],
      // A fake focus holder inside `ancestor` (a menu item, a dropdown) or inside nothing at all.
      holder = (ancestor?: { selector: string; value: object }) =>
        Object.assign(new FakeElement(), {
          isConnected: true,
          closest: (selector: string) => (ancestor && selector.includes(ancestor.selector) ? ancestor.value : null),
        }),
      runFrames = () => {
        for (const frame of frames.splice(0)) frame();
      },
      focusLanded = () => {
        for (const [type, handler] of listeners.mock.calls as Array<[string, () => void]>)
          if (type === 'focusin') handler();
      };
    return { terminal, doc, body, holder, runFrames, focusLanded, documentListeners, dispose };
  }

  it('retries focus while a menu item of the creating menu still holds it', () => {
    const { terminal, doc, holder, runFrames, dispose } = mount();
    expect(terminal?.focus).toHaveBeenCalledTimes(1);
    doc.activeElement = holder({ selector: '[role="menuitem"]', value: {} });
    runFrames();
    expect(terminal?.focus).toHaveBeenCalledTimes(2);
    dispose();
  });

  it('never steals focus from a real field the user moved to', () => {
    const { terminal, doc, holder, runFrames, dispose } = mount();
    doc.activeElement = holder();
    runFrames();
    expect(terminal?.focus).toHaveBeenCalledTimes(1);
    dispose();
  });

  it('reclaims focus a closed PopupMenu restores to its trigger after focus landed, but not for an open menu', () => {
    const { terminal, holder, focusLanded, documentListeners, dispose } = mount();
    focusLanded();
    const reclaim = documentListeners.get('focusin');
    expect(reclaim).toBeDefined();
    // A Kerf PopupMenu root reports its open state on its opener's aria-expanded (Kerf UI beta.106).
    const menuRoot = (expanded: boolean) => ({
      querySelector: () => ({ getAttribute: (name: string) => (name === 'aria-expanded' ? String(expanded) : null) }),
    });
    reclaim?.({ target: holder({ selector: '[data-component="popup-menu"]', value: menuRoot(true) }) });
    expect(terminal?.focus).toHaveBeenCalledTimes(1);
    reclaim?.({ target: holder({ selector: '[data-component="popup-menu"]', value: menuRoot(false) }) });
    expect(terminal?.focus).toHaveBeenCalledTimes(2);
    reclaim?.({ target: holder() });
    expect(terminal?.focus).toHaveBeenCalledTimes(2);
    dispose();
    expect(documentListeners.has('focusin')).toBe(false);
  });

  it('ends the reclaim window at the first user press or keystroke', () => {
    for (const type of ['pointerdown', 'keydown']) {
      const { terminal, holder, focusLanded, documentListeners, dispose } = mount();
      focusLanded();
      documentListeners.get(type)?.({ target: holder() });
      expect(documentListeners.has('focusin')).toBe(false);
      expect(terminal?.focus).toHaveBeenCalledTimes(1);
      dispose();
      allocated.terminals.length = 0;
    }
  });
});

describe('parked terminal viewports (HS2-WGTQ6X)', () => {
  it('does not open an I/O socket for a viewport parked before its runtime loads (HS2-3Z0TNH)', () => {
    const { viewport } = element();
    viewport.dataset.parked = 'true';
    const dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'viewer' });
    expect(sockets).toHaveLength(0);
    expect(viewport.dataset.connection).toBe('parked');
    dispose();
  });

  it('requests the whole snapshot if parked before the replay tail is replaced (HS2-3Z0TNH)', () => {
    const { viewport, listeners } = element();
    const dispose = mountTerminalViewportRuntime(viewport, {
      url: 'ws://lan/terminal',
      viewerId: 'viewer',
      progressiveReplay: true,
    });
    const fire = (type: string) => {
      for (const [name, handler] of listeners.mock.calls as Array<[string, (event: Event) => void]>)
        if (name === type) handler(new CustomEvent(type));
    };
    const open = (index: number) => {
      const socket = defined(sockets[index]);
      socket.readyState = 1;
      socket.dispatchEvent(new Event('open'));
      return socket;
    };
    const replay = (socket: EventTarget, kind: 'tail' | 'replace') => {
      socket.dispatchEvent(
        new MessageEvent('message', {
          data: JSON.stringify({
            terminal_frame: { kind, encoding: 'identity', bytes: 3, stream: '123456789abcdef0', end_offset: 200 },
          }),
        }),
      );
      socket.dispatchEvent(new MessageEvent('message', { data: new Uint8Array([65, 66, 67]).buffer }));
    };

    const initial = open(0);
    replay(defined(initial), 'tail');
    fire(TERMINAL_VIEWPORT_PARK_EVENT);
    replay(defined(initial), 'replace');
    fire(TERMINAL_VIEWPORT_RESUME_EVENT);
    expect(new URL(defined(sockets[1]).url).searchParams.get('resume_from')).toBeNull();

    replay(defined(open(1)), 'replace');
    fire(TERMINAL_VIEWPORT_PARK_EVENT);
    fire(TERMINAL_VIEWPORT_RESUME_EVENT);
    expect(new URL(defined(sockets[2]).url).searchParams.get('resume_from')).toBe('123456789abcdef0:200');
    dispose();
  });

  it('starts a cold tile as an inert DOM-rendered full instance and restores WebGL in the drawer', () => {
    webglAddons.length = 0;
    windowMock.innerWidth = 1440;
    vi.stubGlobal('navigator', { userAgent: 'Mozilla/5.0 Gecko/20100101 Firefox/150.0' });
    const frames: Array<() => void> = [];
    windowMock.requestAnimationFrame.mockImplementation(((callback: () => void) => {
      frames.push(callback);
      return frames.length;
    }) as never);
    const handlers = new Map<string, (event: Event) => void>();
    let inTile = true,
      inMagnified = false;
    const viewport = {
      dataset: { displayMode: 'interactive' } as Record<string, string>,
      style: {},
      classList: { contains: (name: string) => name === 'terminal-viewport--dedicated' },
      closest: (selector: string) =>
        (selector === '[data-component="terminal-tile"]' && (inTile || inMagnified)) ||
        (selector === '[data-fixed-aspect-terminal-card="magnified"]' && inMagnified)
          ? {}
          : null,
      addEventListener: (type: string, handler: (event: Event) => void) => handlers.set(type, handler),
      removeEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
      setAttribute: vi.fn(),
      removeAttribute: vi.fn(),
    } as unknown as HTMLElement;
    const dispose = mountTerminalViewportRuntime(viewport, {
      url: 'ws://lan/terminal',
      viewerId: 'cold-tile',
      initialTilePresentation: true,
      autoFocus: true,
    });
    expect(viewport.dataset.renderer).toBe('dom');
    expect(viewport.dataset.presentation).toBe('tile');
    expect(viewport.inert).toBe(true);
    expect(allocated.terminals[0]?.options.disableStdin).toBe(true);
    expect(allocated.terminals[0]?.focus).not.toHaveBeenCalled();
    expect(webglAddons).toHaveLength(0);
    expect(sockets).toHaveLength(1);

    inTile = false;
    inMagnified = true;
    handlers.get(TERMINAL_VIEWPORT_PRESENTATION_EVENT)!(
      new CustomEvent(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { detail: { tile: false } }),
    );
    for (const frame of frames.splice(0)) frame();
    expect(viewport.dataset.renderer).toBe('dom');
    expect(viewport.dataset.scrollbackLimit).toBe('1000');
    expect(viewport.inert).toBe(false);
    expect(sockets).toHaveLength(1);

    inMagnified = false;
    handlers.get(TERMINAL_VIEWPORT_PRESENTATION_EVENT)!(
      new CustomEvent(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { detail: { tile: false } }),
    );
    for (const frame of frames.splice(0)) frame();
    expect(viewport.dataset.renderer).toBe('webgl');
    expect(viewport.dataset.scrollbackLimit).toBe('5000');
    expect(viewport.dataset.presentation).toBeUndefined();
    expect(viewport.inert).toBe(false);
    expect(sockets).toHaveLength(1);
    dispose();
  });

  it("HS2-E2YQMF clears a grid-created viewport's inert state when it mounts interactively", () => {
    windowMock.innerWidth = 1440;
    windowMock.requestAnimationFrame.mockImplementation(() => 1);
    const attributes = new Map<string, string>([['aria-hidden', 'true']]);
    // `createDedicatedTerminalTileViewport` makes the element inert and hidden before any runtime mounts.
    const viewport = {
      dataset: { displayMode: 'interactive' } as Record<string, string>,
      style: {},
      inert: true,
      classList: { contains: (name: string) => name === 'terminal-viewport--dedicated' },
      closest: () => null,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
      getAttribute: (name: string) => attributes.get(name) ?? null,
      setAttribute: (name: string, value: string) => attributes.set(name, value),
      removeAttribute: (name: string) => attributes.delete(name),
    } as unknown as HTMLElement;
    // Its tile runtime was disposed; the drawer now mounts the same element interactively.
    const dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'adopted' });
    expect(viewport.inert).toBe(false);
    expect(attributes.has('aria-hidden')).toBe(false);
    expect(viewport.dataset.presentation).toBeUndefined();
    dispose();
    allocated.terminals.length = 0;
  });

  it('releases the I/O socket and WebGL while parked, then restores both on resume (HS2-3Z0TNH)', () => {
    webglAddons.length = 0;
    windowMock.innerWidth = 1440;
    vi.stubGlobal('navigator', { userAgent: 'Mozilla/5.0 Gecko/20100101 Firefox/150.0' });
    const frames: Array<() => void> = [];
    windowMock.requestAnimationFrame.mockImplementation(((callback: () => void) => {
      frames.push(callback);
      return frames.length;
    }) as never);
    const dispatched: string[] = [],
      handlers = new Map<string, (event: Event) => void>(),
      viewport = {
        dataset: { displayMode: 'interactive' } as Record<string, string>,
        style: {},
        classList: { contains: (name: string) => name === 'terminal-viewport--dedicated' },
        closest: () => null,
        addEventListener: (type: string, handler: (event: Event) => void) => handlers.set(type, handler),
        removeEventListener: vi.fn(),
        dispatchEvent: (event: Event) => dispatched.push(event.type),
      } as unknown as HTMLElement,
      dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'viewer' }),
      socket = defined(sockets[0]);
    expect(viewport.dataset.renderer).toBe('webgl');
    socket.readyState = 1;
    socket.dispatchEvent(new Event('open'));

    handlers.get(TERMINAL_VIEWPORT_PARK_EVENT)!(new CustomEvent(TERMINAL_VIEWPORT_PARK_EVENT));
    expect(webglAddons[0]?.disposed).toBe(true);
    expect(viewport.dataset.renderer).toBe('dom');
    expect(viewport.dataset.connection).toBe('parked');
    expect(socket.close).toHaveBeenCalledTimes(1);
    expect(windowMock.clearInterval).toHaveBeenCalledTimes(1);

    // Resume paints with the DOM renderer first, then restores WebGL on the next frame.
    frames.length = 0;
    handlers.get(TERMINAL_VIEWPORT_RESUME_EVENT)!(
      new CustomEvent(TERMINAL_VIEWPORT_RESUME_EVENT, { detail: { focus: true } }),
    );
    expect(viewport.dataset.renderer).toBe('dom');
    expect(allocated.terminals[0]?.focus).toHaveBeenCalled();
    expect(sockets).toHaveLength(2);
    expect(viewport.dataset.connection).toBe('connecting');
    // The previous transport can deliver its close after the new one was created.
    socket.dispatchEvent(new Event('close'));
    expect(viewport.dataset.connection).toBe('connecting');
    // HS2-M5QPED: a resumed terminal announces that an open terminal search can reach it.
    expect(dispatched.filter((type) => type === TERMINAL_SEARCH_READY_EVENT)).toHaveLength(2);
    for (const frame of frames.splice(0)) frame();
    expect(webglAddons).toHaveLength(2);
    expect(viewport.dataset.renderer).toBe('webgl');

    // A fast second hide closes the new socket even while its handshake is pending.
    handlers.get(TERMINAL_VIEWPORT_PARK_EVENT)!(new CustomEvent(TERMINAL_VIEWPORT_PARK_EVENT));
    expect(sockets[1]?.close).toHaveBeenCalledTimes(1);
    defined(sockets[1]).dispatchEvent(new Event('open'));
    defined(sockets[1]).dispatchEvent(new Event('close'));
    expect(viewport.dataset.connection).toBe('parked');
    expect(scheduledTimeouts, 'no background reconnect').toHaveLength(0);
    expect(sockets).toHaveLength(2);
    dispose();
  });

  it('keeps reconnecting a visible viewport whose socket closes', () => {
    const { viewport } = element();
    mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'viewer' });
    defined(sockets[0]).readyState = 1;
    defined(sockets[0]).dispatchEvent(new Event('open'));
    defined(sockets[0]).dispatchEvent(new Event('close'));
    expect(viewport.dataset.connection).toBe('reconnecting');
    scheduledTimeouts.at(-1)!();
    expect(sockets).toHaveLength(2);
  });
});

describe('unpainted until the first geometry pass (HS2-MHPHZB)', () => {
  it('constructs a static magnified demo at the same 80x24 grid', () => {
    const viewport = element().viewport;
    (viewport as unknown as { closest: (selector: string) => unknown }).closest = (selector) =>
      selector === '[data-fixed-aspect-terminal-card="magnified"]' ? {} : null;
    const dispose = mountStaticTerminalViewportRuntime(viewport, { output: 'ready' });
    const terminal = allocated.terminals.at(-1)!;
    expect([terminal.cols, terminal.rows, terminal.options.fontSize]).toEqual([80, 24, 24]);
    expect(viewport.dataset.geometryReady).toBe('false');
    dispose();
  });

  it('marks a fresh magnified viewport not ready, keeps a settled one ready, and leaves dedicated ones paintable', () => {
    const dedicated = element().viewport;
    const disposeDedicated = mountTerminalViewportRuntime(dedicated, {
      url: 'ws://lan/terminal',
      viewerId: 'dedicated',
    });
    expect(dedicated.dataset.geometryReady).toBeUndefined();
    disposeDedicated();
    const magnifiedElement = () => {
      const created = element().viewport;
      (created as unknown as { closest: (selector: string) => unknown }).closest = (selector: string) =>
        selector === '[data-fixed-aspect-terminal-card="magnified"]' ? {} : null;
      return created;
    };
    const fresh = magnifiedElement();
    const disposeFresh = mountTerminalViewportRuntime(fresh, { url: 'ws://lan/terminal', viewerId: 'fresh' });
    expect(fresh.dataset.geometryReady).toBe('false');
    disposeFresh();
    const settled = magnifiedElement();
    settled.dataset.geometryReady = 'true';
    const disposeSettled = mountTerminalViewportRuntime(settled, { url: 'ws://lan/terminal', viewerId: 'settled' });
    expect(settled.dataset.geometryReady).toBe('true');
    disposeSettled();
  });
});

describe('scaled-preview canvas fits its frame (HS2-S7E53Q)', () => {
  // The 1000×600 mocked screen filling the 1280×768 canvas (less the 1px guard).
  const canvasFill = Math.min(1279 / 1000, 767 / 600);
  // A mirroring preview fits that grid footprint, not the whole canvas, to its frame (HS2-RBS46R).
  const mirrorFrameScale = (width: number, height: number) =>
    Math.min(width / (1000 * canvasFill), height / (600 * canvasFill));
  function previewElement(gridPolicy?: string) {
    const created = element().viewport,
      frame = { clientWidth: 318, clientHeight: 240 };
    Object.assign(created.dataset, { displayMode: 'scaled-preview' }, gridPolicy ? { gridPolicy } : {});
    Object.assign(created as unknown as Record<string, unknown>, { parentElement: frame, removeAttribute: vi.fn() });
    return { viewport: created, frame };
  }
  function captureFrames() {
    const frames = new Map<number, () => void>();
    let next = 0;
    windowMock.requestAnimationFrame.mockImplementation(((callback: () => void) => {
      next += 1;
      frames.set(next, callback);
      return next;
    }) as never);
    windowMock.cancelAnimationFrame.mockImplementation(((handle: number) => {
      frames.delete(handle);
    }) as never);
    return () => {
      for (let pass = 0; pass < 3 && frames.size; pass += 1) {
        const due = [...frames.values()];
        frames.clear();
        for (const callback of due) callback();
      }
    };
  }
  function giveScreen(terminal: (typeof allocated.terminals)[number]) {
    Object.assign((terminal as unknown as { element: Record<string, unknown> }).element, {
      querySelector: () => ({ offsetWidth: 1000, offsetHeight: 600 }),
    });
  }

  it('scales a live TerminalPreview (no grid policy) to its frame and follows resizes without claiming sizing', async () => {
    allocated.openElement = true;
    const runFrames = captureFrames(),
      { viewport, frame } = previewElement(),
      dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'close-preview' }),
      sent: string[] = [];
    giveScreen(requiredGeometryFixture(allocated.terminals[0], 'terminal'));
    expect(viewport.style.width).toBe('1280px');
    expect(viewport.style.height).toBe('768px');
    const socket = requiredGeometryFixture(sockets[0], 'socket') as unknown as EventTarget & {
      readyState: number;
      send: (value: string) => void;
    };
    socket.send = (value: string) => sent.push(value);
    socket.readyState = 1;
    socket.dispatchEvent(new Event('open'));
    runFrames();
    // A 318px frame scales the 1280px canvas by 318/1280 instead of showing a native-size crop.
    expect(viewport.style.transform).toBe(`scale(${318 / 1280})`);
    expect(viewport.dataset.previewScale).toBe(String(318 / 1280));
    // A height-bound frame scales by height.
    Object.assign(frame, { clientWidth: 1200, clientHeight: 360 });
    requiredGeometryFixture(resize[0], 'resize observer').callback();
    runFrames();
    expect(viewport.style.transform).toBe(`scale(${360 / 768})`);
    // Shrinking back (repeated, coalesced observations) tracks the new frame.
    Object.assign(frame, { clientWidth: 318, clientHeight: 240 });
    requiredGeometryFixture(resize[0], 'resize observer').callback();
    requiredGeometryFixture(resize[0], 'resize observer').callback();
    runFrames();
    expect(viewport.style.transform).toBe(`scale(${318 / 1280})`);
    // A server size message reconciles the inner mismatch scale without dropping the canvas scale.
    socket.dispatchEvent(
      new MessageEvent('message', {
        data: JSON.stringify({ pty_size: { cols: 200, rows: 60 }, driven_by: 'drawer' }),
      }),
    );
    await Promise.resolve();
    expect(viewport.style.transform).toBe(`scale(${318 / 1280})`);
    // The borrowed terminal keeps its geometry: the preview never claims PTY sizing (HS2-6C0WZN).
    expect(viewport.dataset.sizingFocus).toBe('false');
    expect(sent.length).toBeGreaterThan(0);
    expect(sent.every((value) => !value.includes('"focus":true'))).toBe(true);
    dispose();
  });

  it('keeps the dashboard tile preview on the same scale contract', () => {
    allocated.openElement = true;
    const runFrames = captureFrames(),
      { viewport } = previewElement('dashboard-80x24'),
      dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'tile' });
    giveScreen(requiredGeometryFixture(allocated.terminals[0], 'terminal'));
    const socket = requiredGeometryFixture(sockets[0], 'socket');
    socket.readyState = 1;
    socket.dispatchEvent(new Event('open'));
    runFrames();
    expect(viewport.style.transform).toBe(`scale(${318 / 1280})`);
    expect(viewport.dataset.scale).toBe(String(318 / 1280));
    expect(viewport.dataset.previewScale).toBe(String(318 / 1280));
    dispose();
  });

  it('keeps a gesture-mounted dashboard preview claim passive (HS2-5APRKK, HS2-1YX5VS)', () => {
    // Opening a phone's Workspace Grid mounts this read-only preview under the user's click. That
    // click did not open the terminal, so the preview must not take PTY sizing from the device a
    // human last used; its claims stay passive like a drawer tile's (HS2-JQCGQF).
    vi.stubGlobal('navigator', { userAgent: 'Mozilla/5.0 Chrome/150.0', userActivation: { isActive: true } });
    allocated.openElement = true;
    const runFrames = captureFrames(),
      { viewport } = previewElement('dashboard-80x24'),
      dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'phone-tile' }),
      sent: string[] = [];
    giveScreen(requiredGeometryFixture(allocated.terminals[0], 'terminal'));
    const socket = requiredGeometryFixture(sockets[0], 'socket') as unknown as EventTarget & {
      readyState: number;
      send: (value: string) => void;
    };
    socket.send = (value: string) => sent.push(value);
    socket.readyState = 1;
    socket.dispatchEvent(new Event('open'));
    runFrames();
    requiredGeometryFixture(intersections.at(-1), 'intersection observer').callback([{ isIntersecting: true }]);
    runFrames();
    const claims = sent
      .map((value) => JSON.parse(value) as { resize?: { focus: boolean; visible: boolean; interacting: boolean } })
      .flatMap((message) => (message.resize ? [message.resize] : []));
    expect(claims.length).toBeGreaterThan(0);
    expect(claims.at(-1)).toMatchObject({ focus: true, visible: true });
    expect(claims.every((claim) => !claim.interacting)).toBe(true);
    dispose();
  });

  it('scales a static (demo) TerminalPreview canvas to its frame and tracks resizes', () => {
    allocated.openElement = true;
    const runFrames = captureFrames(),
      { viewport, frame } = previewElement(),
      dispose = mountStaticTerminalViewportRuntime(viewport, { output: 'PASS\r\n' });
    giveScreen(requiredGeometryFixture(allocated.terminals[0], 'terminal'));
    runFrames();
    expect(viewport.style.transform).toBe(`scale(${mirrorFrameScale(318, 240)})`);
    expect(viewport.dataset.geometryReady).toBe('true');
    Object.assign(frame, { clientWidth: 640, clientHeight: 600 });
    requiredGeometryFixture(resize[0], 'resize observer').callback();
    runFrames();
    expect(viewport.style.transform).toBe(`scale(${mirrorFrameScale(640, 600)})`);
    dispose();
  });

  it('leaves a static interactive viewport untransformed', () => {
    allocated.openElement = true;
    const runFrames = captureFrames(),
      { viewport } = element(),
      dispose = mountStaticTerminalViewportRuntime(viewport, { output: 'hello' });
    giveScreen(requiredGeometryFixture(allocated.terminals[0], 'terminal'));
    runFrames();
    expect(viewport.style.transform).toBeUndefined();
    expect(viewport.dataset.previewScale).toBeUndefined();
    dispose();
  });

  describe('a non-claiming preview mirrors the PTY grid at a legible font (HS2-XHBDRV)', () => {
    function claims(sent: string[]) {
      return sent
        .map((value) => (JSON.parse(value) as { resize?: Record<string, unknown> }).resize)
        .filter((value): value is Record<string, unknown> => Boolean(value));
    }
    function mountLivePreview() {
      allocated.openElement = true;
      vi.stubGlobal('getComputedStyle', () => ({
        getPropertyValue: () => '#000',
        paddingLeft: '0px',
        paddingRight: '0px',
        paddingTop: '0px',
        paddingBottom: '0px',
      }));
      const runFrames = captureFrames(),
        { viewport } = previewElement();
      Object.assign(viewport as unknown as Record<string, unknown>, { clientWidth: 1280, clientHeight: 768 });
      const dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'close-preview' }),
        terminal = defined(allocated.terminals[0]),
        sent: string[] = [];
      giveScreen(terminal);
      const socket = sockets[0] as unknown as EventTarget & { readyState: number; send: (value: string) => void };
      socket.send = (value: string) => sent.push(value);
      socket.readyState = 1;
      const size = async (cols: number, rows: number) => {
        socket.dispatchEvent(
          new MessageEvent('message', { data: JSON.stringify({ pty_size: { cols, rows }, driven_by: 'drawer' }) }),
        );
        await Promise.resolve();
      };
      return { viewport, terminal, socket, sent, runFrames, size, dispose };
    }

    it('renders the 80×24 fallback at the dashboard font, scaled to fill the canvas, before a PTY size arrives', () => {
      const { viewport, terminal, socket, sent, runFrames, dispose } = mountLivePreview();
      // The 177-column 12px fit is gone: the grid starts at the dashboard tile's 80×24 and font.
      expect(terminal.options).toMatchObject({ cols: 80, rows: 24, fontSize: 24 });
      expect(viewport.dataset.fontSize).toBe('24');
      expect(viewport.dataset.geometryReady).toBe('false');
      socket.dispatchEvent(new Event('open'));
      runFrames();
      expect(terminal.resize).toHaveBeenLastCalledWith(80, 24);
      const style = (terminal as unknown as { element: { style: Record<string, string> } }).element.style;
      expect(style.transform).toBe(`scale(${canvasFill})`);
      expect(style.transformOrigin).toBe('top left');
      expect(viewport.dataset.geometryReady).toBe('true');
      // The canvas still takes the frame's preview scale on top of the grid fill (HS2-S7E53Q).
      expect(viewport.style.transform).toBe(`scale(${mirrorFrameScale(318, 240)})`);
      expect(viewport.dataset.gridSize).toBe('80x24');
      // Its heartbeat claim is non-focus and non-interacting, so it cannot drive the PTY.
      expect(claims(sent).at(-1)).toMatchObject({ cols: 80, rows: 24, focus: false, interacting: false });
      dispose();
    });

    it('adopts each reported PTY size, keeps filling the canvas, and never claims sizing (HS2-6C0WZN)', async () => {
      const { viewport, terminal, socket, sent, runFrames, size, dispose } = mountLivePreview();
      socket.dispatchEvent(new Event('open'));
      runFrames();
      // A wider borrowed PTY: the local grid matches it, so its output renders without rewrapping.
      await size(132, 40);
      expect(terminal.resize).toHaveBeenLastCalledWith(132, 40);
      expect(viewport.dataset.gridSize).toBe('132x40');
      expect(viewport.dataset.ptySize).toBe('132x40');
      expect(viewport.dataset.driving).toBe('false');
      // A later layout pass keeps the mirrored grid instead of refitting 177 columns, and re-claims it.
      defined(resize[0]).callback();
      runFrames();
      expect(terminal.resize).toHaveBeenLastCalledWith(132, 40);
      expect(claims(sent).at(-1)).toMatchObject({ cols: 132, rows: 40, focus: false, interacting: false });
      // A repeated report is a no-op; a narrower PTY shrinks the grid back.
      const calls = defined(terminal).resize.mock.calls.length;
      await size(132, 40);
      expect(terminal.resize.mock.calls.length).toBe(calls);
      await size(80, 24);
      expect(terminal.resize).toHaveBeenLastCalledWith(80, 24);
      defined(resize[0]).callback();
      runFrames();
      expect(viewport.dataset.gridSize).toBe('80x24');
      expect(viewport.style.transform).toBe(`scale(${mirrorFrameScale(318, 240)})`);
      // Across every transition the preview only ever reported the PTY's own size, without focus.
      expect(claims(sent).every((claim) => claim.focus === false && claim.interacting === false)).toBe(true);
      expect(viewport.dataset.sizingFocus).toBe('false');
      dispose();
    });

    it('publishes the mirrored grid aspect on the preview container, live and static (HS2-RBS46R)', async () => {
      const attachPreview = (viewport: HTMLElement) => {
        const container = { style: { setProperty: vi.fn() } },
          preview = { dataset: {} as Record<string, string>, parentElement: container };
        (viewport as unknown as { closest: (selector: string) => unknown }).closest = (selector: string) =>
          selector === '[data-component="terminal-preview"]' ? preview : null;
        return { preview, container };
      };
      const live = mountLivePreview(),
        { preview, container } = attachPreview(live.viewport);
      live.socket.dispatchEvent(new Event('open'));
      live.runFrames();
      // The 1000×600 mocked screen publishes its own 5:3 aspect, once per distinct value.
      expect(preview.dataset.gridAspect).toBe('1.6667');
      expect(container.style.setProperty).toHaveBeenCalledWith('--terminal-preview-grid-aspect', '1.6667');
      const published = container.style.setProperty.mock.calls.length;
      defined(resize[0]).callback();
      live.runFrames();
      expect(container.style.setProperty.mock.calls.length).toBe(published);
      // A differently shaped mirrored grid republishes its new aspect.
      Object.assign((live.terminal as unknown as { element: Record<string, unknown> }).element, {
        querySelector: () => ({ offsetWidth: 721, offsetHeight: 450 }),
      });
      await live.size(80, 24);
      defined(resize[0]).callback();
      live.runFrames();
      expect(preview.dataset.gridAspect).toBe('1.6022');
      expect(container.style.setProperty).toHaveBeenLastCalledWith('--terminal-preview-grid-aspect', '1.6022');
      live.dispose();

      allocated.openElement = true;
      const runFrames = captureFrames(),
        { viewport } = previewElement(),
        demo = attachPreview(viewport),
        dispose = mountStaticTerminalViewportRuntime(viewport, { output: 'PASS\r\n' });
      giveScreen(allocated.terminals.at(-1)!);
      runFrames();
      expect(demo.preview.dataset.gridAspect).toBe('1.6667');
      expect(demo.container.style.setProperty).toHaveBeenCalledWith('--terminal-preview-grid-aspect', '1.6667');
      dispose();
    });

    it('renders a static (demo) TerminalPreview on the same 80×24 dashboard-font grid', () => {
      allocated.openElement = true;
      const runFrames = captureFrames(),
        { viewport } = previewElement(),
        dispose = mountStaticTerminalViewportRuntime(viewport, { output: 'PASS\r\n' }),
        terminal = defined(allocated.terminals[0]);
      giveScreen(terminal);
      runFrames();
      expect(terminal.options).toMatchObject({ cols: 80, rows: 24, fontSize: 24 });
      const style = (terminal as unknown as { element: { style: Record<string, string> } }).element.style;
      expect(style.transform).toBe(`scale(${canvasFill})`);
      expect(style.transformOrigin).toBe('top left');
      expect(viewport.style.transform).toBe(`scale(${mirrorFrameScale(318, 240)})`);
      expect(viewport.dataset.gridSize).toBe('80x24');
      expect(viewport.dataset.fontSize).toBe('24');
      dispose();
    });
  });
});

describe('a closed socket reconnects on user activity instead of waiting out its backoff (HS2-KRQRWH)', () => {
  function mountDedicated() {
    const { viewport, listeners } = element();
    const dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'viewer' });
    const open = () => {
      const socket = sockets.at(-1)!;
      socket.readyState = 1;
      socket.dispatchEvent(new Event('open'));
      return socket;
    };
    const close = () => {
      const socket = sockets.at(-1)!;
      socket.readyState = 3;
      socket.dispatchEvent(new Event('close'));
    };
    const fire = (type: string) => {
      for (const [name, handler] of listeners.mock.calls as Array<[string, (event: Event) => void]>)
        if (name === type) handler(new CustomEvent(type));
    };
    const fireWindow = (type: string) => {
      for (const [name, handler] of windowMock.addEventListener.mock.calls as Array<[string, () => void]>)
        if (name === type) handler();
    };
    return { viewport, dispose, open, close, fire, fireWindow };
  }

  it('reconnects at once on window focus, pointer, or focus while the backoff timer is pending', () => {
    const view = mountDedicated();
    view.open();
    expect(sockets).toHaveLength(1);
    view.close();
    expect(view.viewport.dataset.connection).toBe('reconnecting');
    expect(scheduledTimeouts).toHaveLength(1);
    const timer = defined(windowMock.setTimeout.mock.results[0]).value;
    view.fireWindow('focus');
    expect(sockets, 'the backoff timer is cancelled and a new socket opens now').toHaveLength(2);
    expect(windowMock.clearTimeout).toHaveBeenCalledWith(timer);
    expect(view.viewport.dataset.connection).toBe('connecting');
    // Activity on a socket that is already connecting or open does not open another one.
    view.fire('pointerdown');
    view.fire('focusin');
    expect(sockets).toHaveLength(2);
    view.open();
    view.fireWindow('pageshow');
    view.fireWindow('online');
    expect(sockets).toHaveLength(2);
    // A later drop recovers through the same path from a pointer on the terminal.
    view.close();
    view.fire('pointerdown');
    expect(sockets).toHaveLength(3);
    view.dispose();
  });

  it('keeps keystrokes typed while the socket is closed or reopening and sends them once it opens (HS2-A1R38J)', () => {
    const view = mountDedicated(),
      terminal = allocated.terminals.at(-1)!;
    view.open();
    view.close();
    expect(view.viewport.dataset.connection).toBe('reconnecting');
    // The first keystroke on a closed socket reconnects at once instead of being dropped.
    terminal.dataHandler!('ec');
    expect(sockets).toHaveLength(2);
    expect(view.viewport.dataset.connection).toBe('connecting');
    // Keys typed while the new socket is still connecting queue behind it.
    terminal.dataHandler!('ho hi\r');
    expect(sockets).toHaveLength(2);
    const reopened = sockets.at(-1)! as unknown as { send: (value: string) => void },
      sent: string[] = [];
    reopened.send = (value: string) => sent.push(value);
    view.open();
    expect(sent.filter((value) => !value.startsWith('{'))).toEqual(['echo hi\r']);
    // Once open, input goes straight through and nothing is replayed twice.
    terminal.dataHandler!('ls');
    expect(sent.filter((value) => !value.startsWith('{'))).toEqual(['echo hi\r', 'ls']);
    view.dispose();
  });

  it('cancels an already queued reconnect while a viewport is parked (HS2-3Z0TNH)', () => {
    const view = mountDedicated();
    view.open();
    view.close();
    const retry = scheduledTimeouts.at(-1)!;
    view.fire(TERMINAL_VIEWPORT_PARK_EVENT);
    expect(windowMock.clearTimeout).toHaveBeenCalledWith(scheduledTimeouts.length);
    expect(view.viewport.dataset.connection).toBe('parked');
    view.fireWindow('focus');
    view.fire('pointerdown');
    retry();
    expect(sockets).toHaveLength(1);
    view.fire(TERMINAL_VIEWPORT_RESUME_EVENT);
    expect(sockets).toHaveLength(2);
    view.dispose();
  });

  it('detaches an offscreen dashboard preview and reattaches it only on its owner’s resume (HS2-3Z0TNH)', () => {
    const { viewport, listeners } = element();
    Object.assign(viewport.dataset, { displayMode: 'scaled-preview', gridPolicy: 'dashboard-80x24' });
    const dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'viewer' }),
      fire = (type: string) => {
        for (const [name, handler] of listeners.mock.calls as Array<[string, (event: Event) => void]>)
          if (name === type) handler(new CustomEvent(type, { detail: { focus: false } }));
      },
      fireWindow = (type: string) => {
        for (const [name, handler] of windowMock.addEventListener.mock.calls as Array<[string, () => void]>)
          if (name === type) handler();
      },
      open = () => {
        const socket = sockets.at(-1)!;
        socket.readyState = 1;
        socket.dispatchEvent(new Event('open'));
        return socket;
      };
    open();
    for (let round = 1; round <= 3; round++) {
      const live = sockets.at(-1)!;
      fire(TERMINAL_VIEWPORT_PARK_EVENT);
      expect(live.close).toHaveBeenCalledTimes(1);
      expect(viewport.dataset.connection).toBe('parked');
      // Activity never reattaches a read-only preview, parked or not (HS2-KRQRWH).
      fireWindow('focus');
      fireWindow('online');
      expect(sockets).toHaveLength(round);
      fire(TERMINAL_VIEWPORT_RESUME_EVENT);
      expect(sockets, `round ${String(round)}: one fresh attach`).toHaveLength(round + 1);
      // A duplicate resume while that attach is open opens no second socket.
      open();
      fire(TERMINAL_VIEWPORT_RESUME_EVENT);
      expect(sockets).toHaveLength(round + 1);
    }
    dispose();
  });
});

describe('a terminal that ended stays ended and never reattaches (HS2-QWT94V)', () => {
  function mountDedicated() {
    const { viewport, listeners } = element();
    const dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'viewer' });
    const open = () => {
      const socket = sockets.at(-1)!;
      socket.readyState = 1;
      socket.dispatchEvent(new Event('open'));
    };
    const close = (code?: number) => {
      const socket = sockets.at(-1)!;
      socket.readyState = 3;
      socket.dispatchEvent(Object.assign(new Event('close'), code === undefined ? {} : { code }));
    };
    const fire = (type: string) => {
      for (const [name, handler] of listeners.mock.calls as Array<[string, (event: Event) => void]>)
        if (name === type) handler(new CustomEvent(type));
    };
    const fireWindow = (type: string) => {
      for (const [name, handler] of windowMock.addEventListener.mock.calls as Array<[string, () => void]>)
        if (name === type) handler();
    };
    return { viewport, dispose, open, close, fire, fireWindow };
  }
  const everyReattachTrigger = (view: ReturnType<typeof mountDedicated>) => {
    for (const type of ['focus', 'pageshow', 'online']) view.fireWindow(type);
    view.fire('pointerdown');
    view.fire('focusin');
    allocated.terminals.at(-1)!.dataHandler!('typed after the end');
  };

  it('keeps the output, schedules no reconnect, and ignores every reattach trigger and keystroke', () => {
    const view = mountDedicated();
    view.open();
    const sent: string[] = [];
    (sockets[0] as unknown as { send: (value: string) => void }).send = (value: string) => sent.push(value);
    scheduledTimeouts.length = 0;
    view.close(TERMINAL_ENDED_CLOSE_CODE);
    expect(view.viewport.dataset.connection).toBe('ended');
    expect(scheduledTimeouts, 'no backoff reconnect').toHaveLength(0);
    // Repeated triggers, interleaved, never open a second socket or queue input for one.
    for (let round = 0; round < 3; round += 1) everyReattachTrigger(view);
    for (const timer of scheduledTimeouts.splice(0)) timer();
    expect(sockets).toHaveLength(1);
    expect(view.viewport.dataset.connection).toBe('ended');
    expect(sent.filter((value) => !value.startsWith('{'))).toEqual([]);
    view.dispose();
  });

  it('replays the end of a terminal that exited while parked, then remains ended', () => {
    const view = mountDedicated();
    view.open();
    // A drop without the ended code still reconnects: the server restarted, the network dropped.
    view.close(1006);
    expect(view.viewport.dataset.connection).toBe('reconnecting');
    view.fire('pointerdown');
    expect(sockets).toHaveLength(2);
    view.open();
    // After a hidden terminal exits, the visible reattach learns that the server ended it.
    view.fire(TERMINAL_VIEWPORT_PARK_EVENT);
    expect(view.viewport.dataset.connection).toBe('parked');
    view.fire(TERMINAL_VIEWPORT_RESUME_EVENT);
    expect(sockets).toHaveLength(3);
    view.open();
    view.close(TERMINAL_ENDED_CLOSE_CODE);
    expect(view.viewport.dataset.connection).toBe('ended');
    everyReattachTrigger(view);
    expect(sockets).toHaveLength(3);
    view.dispose();
  });

  it('keeps the backoff for a refused attach, and ends an attach to an already exited terminal', () => {
    // A refused upgrade closes without the code and keeps the ordinary backoff; an exited terminal's
    // attach opens, replays, then closes with the code.
    const view = mountDedicated();
    view.close(1006);
    expect(view.viewport.dataset.connection).toBe('reconnecting');
    expect(scheduledTimeouts.length).toBeGreaterThan(0);
    scheduledTimeouts.at(-1)!();
    expect(sockets).toHaveLength(2);
    view.open();
    view.close(TERMINAL_ENDED_CLOSE_CODE);
    expect(view.viewport.dataset.connection).toBe('ended');
    view.dispose();
  });
});

describe('an early interaction on a magnified terminal takes over PTY sizing (HS2-6179FV)', () => {
  function mountMagnified(proposed: { cols: number; rows: number }) {
    let magnified = true;
    const frames: Array<() => void> = [],
      sent: string[] = [];
    // Both desktop and phone magnified overlays keep the same fixed 80×24 grid.
    windowMock.innerWidth = 1440;
    windowMock.requestAnimationFrame.mockImplementation(((callback: () => void) => {
      frames.push(callback);
      return frames.length;
    }) as never);
    const { viewport, listeners } = element();
    (viewport as unknown as { closest: (selector: string) => unknown }).closest = (selector: string) =>
      magnified && selector.includes('magnified') ? {} : null;
    allocated.proposed = proposed;
    const dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'viewer' }),
      socket = sockets.at(-1) as unknown as EventTarget & { readyState: number; send: (value: string) => void },
      terminal = allocated.terminals.at(-1)!,
      observer = resize.at(-1)!,
      intersection = intersections.at(-1)!;
    socket.send = (value: string) => sent.push(value);
    return {
      viewport,
      socket,
      dispose,
      show: () => {
        intersection.callback([{ isIntersecting: true }]);
      },
      runFrames: () => {
        for (const frame of frames.splice(0)) frame();
      },
      fit: (cols: number, rows: number) => {
        allocated.proposed = { cols, rows };
        (terminal.resize as unknown as (cols: number, rows: number) => void)(cols, rows);
        observer.callback();
      },
      leaveMagnified: (cols: number, rows: number) => {
        magnified = false;
        allocated.proposed = { cols, rows };
        // The FitAddon mock does not resize; model its real fit before the settled pass.
        (terminal.resize as unknown as (cols: number, rows: number) => void)(cols, rows);
        for (const [type, handler] of listeners.mock.calls as Array<[string, (event: Event) => void]>)
          if (type === TERMINAL_VIEWPORT_PRESENTATION_EVENT)
            handler(new CustomEvent(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { detail: { tile: false } }));
      },
      present: (tile: boolean) => {
        magnified = !tile;
        for (const [type, handler] of listeners.mock.calls as Array<[string, (event: Event) => void]>)
          if (type === TERMINAL_VIEWPORT_PRESENTATION_EVENT)
            handler(new CustomEvent(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { detail: { tile } }));
      },
      resumeFocused: () => {
        for (const [type, handler] of listeners.mock.calls as Array<[string, (event: Event) => void]>)
          if (type === TERMINAL_VIEWPORT_RESUME_EVENT)
            handler(new CustomEvent(TERMINAL_VIEWPORT_RESUME_EVENT, { detail: { focus: true } }));
      },
      focusin: () => {
        for (const [type, handler] of listeners.mock.calls as Array<[string, () => void]>)
          if (type === 'focusin') handler();
      },
      /** The program's query reply or a typed key, as xterm reports both through `onData`. */
      data: (value: string) => {
        terminal.dataHandler?.(value);
      },
      /** A datum xterm labels as user input: its user-input signal fires just before `onData`. */
      typed: (value: string) => {
        for (const listener of terminal.userInputListeners) listener();
        terminal.dataHandler?.(value);
      },
      /** A size frame from the server, naming the driver and (when given) the query answerer. */
      size: async (frame: { driven_by?: string | null; answered_by?: string | null }) => {
        socket.dispatchEvent(
          new MessageEvent('message', { data: JSON.stringify({ pty_size: { cols: 80, rows: 24 }, ...frame }) }),
        );
        await Promise.resolve();
        await Promise.resolve();
      },
      /** PTY output as a binary frame: the attach replay first, live output after it. */
      output: (text: string) => {
        socket.dispatchEvent(new MessageEvent('message', { data: new TextEncoder().encode(text).buffer }));
      },
      /** Each `terminal.write` call's parse callback, when the runtime passed one. */
      writeCallbacks: () =>
        (terminal.write.mock.calls as unknown as Array<[Uint8Array, (() => void) | undefined]>).map(([, done]) => done),
      /** Plain terminal input this viewer sent: typed keys and query replies. */
      input: () => sent.filter((value) => !value.startsWith('{')),
      userInputListeners: () => terminal.userInputListeners.length,
      fire: (type: string, event: Event = new Event(type)) => {
        for (const [name, handler] of listeners.mock.calls as Array<[string, (event: Event) => void]>)
          if (name === type) handler(event);
      },
      claims: () =>
        sent
          // Plain terminal input (typed keys, query replies) is not a control frame.
          .filter((value) => value.startsWith('{'))
          .map((value) => (JSON.parse(value) as { resize?: Record<string, unknown> }).resize)
          .filter((value): value is Record<string, unknown> => Boolean(value)),
    };
  }

  it('defers a focus that lands before the socket opens, then sends it from the first settled pass', () => {
    const view = mountMagnified({ cols: 180, rows: 50 });
    expect(view.viewport.dataset.geometryReady).toBe('false');
    // Opening the magnified overlay focuses the terminal immediately, while the socket is connecting.
    view.focusin();
    expect(view.claims()).toHaveLength(0);
    view.socket.readyState = 1;
    view.socket.dispatchEvent(new Event('open'));
    view.fit(180, 50);
    view.runFrames();
    expect(view.viewport.dataset.geometryReady).toBe('false'); // no screen geometry in this socket-only mock
    // Not yet reported visible: an interaction the arbiter would ignore is still held back.
    expect(view.claims().some((claim) => claim.interacting)).toBe(false);
    view.show();
    // Before HS2-6179FV this early interaction was dropped, so the viewport only sent heartbeat
    // claims and never took PTY sizing from the previous (smaller) driver.
    expect(view.claims().filter((claim) => claim.interacting)).toEqual([
      expect.objectContaining({ cols: 80, rows: 24, interacting: true, visible: true }),
    ]);
    // Later layout passes are heartbeat claims at the new fit, not repeated interactions.
    view.fit(120, 30);
    view.runFrames();
    expect(view.claims().at(-1)).toMatchObject({ cols: 80, rows: 24, interacting: false });
    // A settled terminal sends an interaction immediately.
    view.focusin();
    expect(view.claims().at(-1)).toMatchObject({ cols: 80, rows: 24, interacting: true });
    view.dispose();
  });

  it('walks zoom → unzoom → zoom: each fresh magnified viewport claims 80×24', () => {
    for (const size of [
      { cols: 180, rows: 50 },
      { cols: 150, rows: 40 },
    ]) {
      const view = mountMagnified(size);
      view.focusin();
      view.socket.readyState = 1;
      view.socket.dispatchEvent(new Event('open'));
      view.fit(size.cols, size.rows);
      view.runFrames();
      view.show();
      expect(view.claims().filter((claim) => claim.interacting)).toEqual([
        expect.objectContaining({ cols: 80, rows: 24, interacting: true, visible: true }),
      ]);
      // Un-zoom disposes the magnified viewport and closes its socket.
      view.dispose();
      expect(sockets.at(-1)!.close).toHaveBeenCalled();
    }
  });

  it('claims interaction when a live tiled viewport resumes magnified without a new focusin (HS2-Y35W56)', () => {
    const view = mountMagnified({ cols: 180, rows: 50 });
    view.socket.readyState = 1;
    view.socket.dispatchEvent(new Event('open'));
    view.show();
    view.runFrames();
    view.present(true);
    view.present(false);
    view.resumeFocused();
    view.runFrames();
    expect(view.claims().filter((claim) => claim.interacting)).toEqual([
      expect.objectContaining({ cols: 80, rows: 24, focus: true, visible: true, interacting: true }),
    ]);
    view.dispose();
  });

  it('returns a cold magnified viewport to the drawer sizing policy', () => {
    const view = mountMagnified({ cols: 160, rows: 48 });
    view.socket.readyState = 1;
    view.socket.dispatchEvent(new Event('open'));
    view.runFrames();
    expect(view.claims().at(-1)).toMatchObject({ cols: 80, rows: 24 });
    view.leaveMagnified(120, 35);
    view.runFrames();
    expect(view.claims().at(-1)).toMatchObject({ cols: 120, rows: 35 });
    view.dispose();
  });

  it('keeps sending geometry claims while a deferred interaction waits for visibility (HS2-KRQRWH)', () => {
    const view = mountMagnified({ cols: 180, rows: 50 });
    view.focusin();
    view.socket.readyState = 1;
    view.socket.dispatchEvent(new Event('open'));
    view.fit(180, 50);
    view.runFrames();
    // The interaction is still held back, but the settled grid reaches the arbiter anyway; before
    // this fix the deferral swallowed every geometry claim and the PTY kept another viewport's size.
    expect(view.claims().at(-1)).toMatchObject({ cols: 80, rows: 24, interacting: false, visible: false });
    view.fit(120, 30);
    view.runFrames();
    expect(view.claims().at(-1)).toMatchObject({ cols: 80, rows: 24, interacting: false, visible: false });
    expect(view.claims().some((claim) => claim.interacting)).toBe(false);
    view.show();
    expect(view.claims().at(-1)).toMatchObject({ cols: 80, rows: 24, interacting: true, visible: true });
    view.dispose();
  });

  /** A settled, visible magnified viewport on an open socket that has not interacted yet. */
  function settledMagnified() {
    const view = mountMagnified({ cols: 180, rows: 50 });
    view.socket.readyState = 1;
    view.socket.dispatchEvent(new Event('open'));
    view.fit(180, 50);
    view.runFrames();
    view.show();
    return view;
  }
  const interactions = (view: ReturnType<typeof mountMagnified>) =>
    view.claims().filter((claim) => claim.interacting).length;

  // HS2-1YX5VS: every xterm attached to a PTY answers the program's queries (cursor position, device
  // attributes, focus reports) through onData. Counting that as a keystroke made idle viewers on two
  // devices hand PTY sizing back and forth about once a second.
  it('never treats xterm query replies as an interaction, but typing is one (HS2-1YX5VS)', () => {
    const view = settledMagnified();
    expect(interactions(view)).toBe(0);
    for (const reply of ['\u001b[12;1R', '\u001b[?62;22c', '\u001b[I', '\u001b[O']) view.data(reply);
    expect(interactions(view)).toBe(0);
    expect(view.claims().length).toBeGreaterThan(0);
    // A real key press is the human interaction; the following onData input stays plain input.
    view.fire('keydown');
    view.data('a');
    expect(interactions(view)).toBe(1);
    // Steady typing is throttled to one interacting claim per 250 ms (HS2-MYFVBA).
    view.fire('keydown');
    view.fire('input');
    expect(interactions(view)).toBe(1);
    view.dispose();
  });

  it.each(['keydown', 'paste', 'input'])('counts a %s event as an interaction (HS2-1YX5VS)', (type) => {
    const view = settledMagnified();
    view.fire(type);
    expect(view.claims().filter((claim) => claim.interacting)).toEqual([
      expect.objectContaining({ cols: 80, rows: 24, focus: true, visible: true, interacting: true }),
    ]);
    view.dispose();
  });

  it('counts the phone key bar and paste actions as interactions (HS2-1YX5VS)', () => {
    const keyBar = settledMagnified();
    keyBar.fire('hotsheet-terminal-key', new CustomEvent('hotsheet-terminal-key', { detail: { key: 'Escape' } }));
    expect(interactions(keyBar)).toBe(1);
    keyBar.dispose();
    const paste = settledMagnified();
    paste.fire('hotsheet-terminal-paste', new CustomEvent('hotsheet-terminal-paste', { detail: { text: 'ls' } }));
    expect(interactions(paste)).toBe(1);
    paste.dispose();
  });

  it('does not count replaying buffered input or query replies after a reconnect (HS2-1YX5VS)', () => {
    const view = mountMagnified({ cols: 180, rows: 50 });
    // The program's reply arrives while the socket is still opening: it is buffered, not an interaction.
    view.data('\u001b[12;1R');
    view.socket.readyState = 1;
    view.socket.dispatchEvent(new Event('open'));
    view.fit(180, 50);
    view.runFrames();
    view.show();
    expect(view.claims().length).toBeGreaterThan(0);
    expect(interactions(view)).toBe(0);
    view.dispose();
  });

  // HS2-0GZZHV: every attached xterm answers the program's queries, so with two viewers the PTY
  // read two replies. Only the viewer the server names (`answered_by`) forwards them now.
  const CPR = '\u001b[12;1R';
  function answeringMagnified() {
    allocated.userInputSignal = true;
    return settledMagnified();
  }

  it('answers until the server names another viewer, while typed input is unchanged (HS2-0GZZHV)', async () => {
    const view = answeringMagnified();
    expect(view.userInputListeners()).toBe(1);
    // Before any size frame a lone viewer must answer.
    view.data(CPR);
    expect(view.input()).toEqual([CPR]);
    await view.size({ driven_by: 'other', answered_by: 'other' });
    expect(view.viewport.dataset.answersQueries).toBe('false');
    for (const reply of [CPR, '\u001b[?62;22c', '\u001b[I', '\u001b[O']) view.data(reply);
    expect(view.input()).toEqual([CPR]);
    // What the user types on a viewer that does not answer still reaches the PTY.
    view.typed('a');
    expect(view.input()).toEqual([CPR, 'a']);
    view.dispose();
    expect(view.userInputListeners()).toBe(0);
  });

  it('starts answering when it becomes the driver and stops at each handoff (HS2-0GZZHV)', async () => {
    const view = answeringMagnified();
    await view.size({ driven_by: 'other', answered_by: 'other' });
    view.data('1');
    await view.size({ driven_by: 'viewer', answered_by: 'viewer' });
    expect(view.viewport.dataset.answersQueries).toBe('true');
    view.data('2');
    // A repeated frame for the same driver changes nothing.
    await view.size({ driven_by: 'viewer', answered_by: 'viewer' });
    view.data('3');
    await view.size({ driven_by: 'other', answered_by: 'other' });
    view.data('4');
    await view.size({ driven_by: 'viewer', answered_by: 'viewer' });
    view.data('5');
    expect(view.input()).toEqual(['2', '3', '5']);
    view.dispose();
  });

  it('answers an undriven terminal only as the named fallback, or when nobody is named (HS2-0GZZHV)', async () => {
    const view = answeringMagnified();
    await view.size({ driven_by: null, answered_by: 'other' });
    view.data('1');
    // The earlier-attached fallback left: this viewer is named next.
    await view.size({ driven_by: null, answered_by: 'viewer' });
    view.data('2');
    // The server names nobody (no viewer that can answer has claimed): answer rather than stay silent.
    await view.size({ driven_by: null, answered_by: null });
    view.data('3');
    // A server that predates `answered_by`: its driver answers, and an undriven terminal everyone.
    await view.size({ driven_by: 'other' });
    view.data('4');
    await view.size({ driven_by: 'viewer' });
    view.data('5');
    await view.size({ driven_by: null });
    view.data('6');
    expect(view.input()).toEqual(['2', '3', '5', '6']);
    view.dispose();
  });

  it('lets a grid tile answer only when named, and still send no typed input (HS2-0GZZHV, HS2-JQCGQF)', async () => {
    const view = answeringMagnified();
    view.present(true);
    view.runFrames();
    await view.size({ driven_by: 'other', answered_by: 'other' });
    view.data('1');
    view.typed('t');
    await view.size({ driven_by: null, answered_by: 'viewer' });
    view.data('2');
    view.typed('u');
    expect(view.input()).toEqual(['2']);
    view.dispose();
  });

  it('drops a reply while the socket is not open instead of replaying it later (HS2-0GZZHV)', () => {
    allocated.userInputSignal = true;
    const view = mountMagnified({ cols: 180, rows: 50 });
    view.data(CPR);
    expect(view.input()).toEqual([]);
    view.socket.readyState = 1;
    view.socket.dispatchEvent(new Event('open'));
    view.fit(180, 50);
    view.runFrames();
    view.show();
    expect(view.input()).toEqual([]);
    view.dispose();
  });

  it('never answers the past queries in replayed output, only live ones (HS2-0GZZHV)', async () => {
    const view = answeringMagnified();
    await view.size({ driven_by: 'viewer', answered_by: 'viewer' });
    // The attach replay holds a query the program asked long ago; xterm answers it while parsing.
    view.output('SIZE 80x24\r\n\u001b[6n');
    const [replayParsed] = view.writeCallbacks();
    expect(replayParsed).toBeTypeOf('function');
    view.data('stale');
    replayParsed?.();
    // Live output after the replay: its query is answered.
    view.output('\u001b[6n');
    expect(view.writeCallbacks()[1]).toBeUndefined();
    view.data('live');
    // A resume or a replacement after a lag is replayed output too.
    for (const kind of ['resume', 'replace', 'tail']) {
      view.socket.dispatchEvent(
        new MessageEvent('message', {
          data: JSON.stringify({ terminal_frame: { kind, encoding: 'identity', bytes: 3 } }),
        }),
      );
      view.output('\u001b[c');
      view.data(`stale ${kind}`);
      // Typed input while a replay parses is never held back.
      view.typed(kind);
      view.writeCallbacks().at(-1)?.();
    }
    view.data('after');
    expect(view.input()).toEqual(['live', 'resume', 'replace', 'tail', 'after']);
    view.dispose();
  });

  it('treats every datum as typed input when xterm exposes no user-input signal (HS2-0GZZHV)', async () => {
    const view = settledMagnified();
    expect(view.userInputListeners()).toBe(0);
    await view.size({ driven_by: 'other', answered_by: 'other' });
    view.data(CPR);
    expect(view.input()).toEqual([CPR]);
    view.dispose();
  });

  it('sends the first eligible claim as interacting only for a viewport a user gesture opened (HS2-1YX5VS)', () => {
    vi.stubGlobal('navigator', { userAgent: 'Mozilla/5.0 Chrome/150.0', userActivation: { isActive: true } });
    const opened = mountMagnified({ cols: 180, rows: 50 });
    opened.socket.readyState = 1;
    opened.socket.dispatchEvent(new Event('open'));
    opened.fit(180, 50);
    opened.runFrames();
    // Not yet visible: the arbiter would ignore it, so the gesture waits for the first eligible claim.
    expect(interactions(opened)).toBe(0);
    opened.show();
    expect(opened.claims().filter((claim) => claim.interacting)).toEqual([
      expect.objectContaining({ focus: true, visible: true, interacting: true }),
    ]);
    // Later geometry claims are passive again.
    opened.fit(120, 30);
    opened.runFrames();
    expect(interactions(opened)).toBe(1);
    opened.dispose();

    vi.stubGlobal('navigator', { userAgent: 'Mozilla/5.0 Chrome/150.0', userActivation: { isActive: false } });
    const restored = settledMagnified();
    expect(restored.claims().length).toBeGreaterThan(0);
    expect(interactions(restored)).toBe(0);
    restored.dispose();
  });

  it('sends no deferred interaction when nothing interacted before the first settle', () => {
    const view = mountMagnified({ cols: 180, rows: 50 });
    view.socket.readyState = 1;
    view.socket.dispatchEvent(new Event('open'));
    view.fit(180, 50);
    view.runFrames();
    view.show();
    expect(view.claims().length).toBeGreaterThan(0);
    expect(view.claims().every((claim) => claim.interacting === false)).toBe(true);
    view.dispose();
  });
});

describe('a silent OPEN socket is replaced instead of freezing the terminal (HS2-51HQ3S)', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    windowMock.setInterval.mockImplementation(() => 1);
  });

  function mountLive() {
    let now = 1_000_000;
    vi.spyOn(Date, 'now').mockImplementation(() => now);
    const ticks: Array<() => void> = [];
    windowMock.setInterval.mockImplementation(((callback: () => void) => {
      ticks.push(callback);
      return ticks.length;
    }) as never);
    const { viewport } = element();
    const dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'viewer' });
    const sent: string[] = [];
    const open = () => {
      const socket = sockets.at(-1)! as unknown as EventTarget & { readyState: number; send: (v: string) => void };
      socket.send = (value: string) => sent.push(value);
      socket.readyState = 1;
      socket.dispatchEvent(new Event('open'));
      return socket;
    };
    const receive = (data: string) => {
      sockets.at(-1)!.dispatchEvent(Object.assign(new Event('message'), { data }));
    };
    const advance = (ms: number) => {
      now += ms;
    };
    const tick = (ms: number) => {
      advance(ms);
      ticks.at(-1)?.();
    };
    const terminal = () => allocated.terminals.at(-1) as unknown as { dataHandler?: (value: string) => void };
    return { viewport, dispose, open, receive, advance, tick, sent, terminal };
  }

  it('probes a server that announced liveness and keeps a socket that answers', () => {
    const view = mountLive();
    view.open();
    view.receive('{"terminal_liveness":1}');
    view.tick(5_000);
    expect(view.sent).toContain('{"terminal_ping":1}');
    view.receive('{"terminal_pong":1}');
    view.tick(5_000);
    view.receive('{"terminal_pong":2}');
    view.tick(5_000);
    expect(sockets, 'an answering socket is kept').toHaveLength(1);
    expect(view.viewport.dataset.connection).toBe('connected');
    view.dispose();
  });

  it('abandons a socket that stopped answering and attaches a fresh one at once', () => {
    const view = mountLive();
    const first = view.open();
    view.receive('{"terminal_liveness":1}');
    for (let i = 0; i < 3; i += 1) view.tick(5_000);
    view.tick(5_000);
    expect(sockets, 'a new socket replaces the silent one').toHaveLength(2);
    expect((first as unknown as { close: ReturnType<typeof vi.fn> }).close).toHaveBeenCalled();
    expect(view.viewport.dataset.connection).toBe('connecting');
    // A late close from the abandoned socket does not schedule another reconnect.
    (first as unknown as { readyState: number }).readyState = 3;
    first.dispatchEvent(new Event('close'));
    expect(sockets).toHaveLength(2);
    view.open();
    expect(view.viewport.dataset.connection).toBe('connected');
    view.dispose();
  });

  it('never treats a quiet socket on an older server as dead, and never pings it', () => {
    const view = mountLive();
    view.open();
    for (let i = 0; i < 10; i += 1) view.tick(5_000);
    expect(sockets).toHaveLength(1);
    expect(view.sent.some((value) => value.includes('terminal_ping'))).toBe(false);
    view.dispose();
  });

  it('typing on a stale socket reconnects instead of sending into the void', () => {
    const view = mountLive();
    view.open();
    view.receive('{"terminal_liveness":1}');
    // The heartbeat has not fired yet (a throttled background tab), but the silence is long.
    view.advance(60_000);
    view.terminal().dataHandler?.('x');
    expect(sockets).toHaveLength(2);
    expect(view.sent).not.toContain('x');
    view.dispose();
  });
});

describe('one emulator moves between the drawer and a grid tile (HS2-EYD24K)', () => {
  function mountMovable() {
    allocated.openElement = true;
    let magnified = false;
    const frame = { clientWidth: 400, clientHeight: 300 },
      screen = { offsetWidth: 800, offsetHeight: 480 },
      { viewport, listeners } = element();
    Object.assign(viewport, { parentElement: frame, inert: false });
    (viewport as unknown as { closest: (selector: string) => unknown }).closest = (selector) =>
      selector === '[data-fixed-aspect-terminal-card="magnified"]' && magnified ? {} : null;
    (viewport.classList as unknown as { contains: (name: string) => boolean }).contains = (name: string) =>
      name === 'terminal-viewport--dedicated';
    const frames: Array<() => void> = [];
    windowMock.requestAnimationFrame.mockImplementation(((callback: () => void) => {
      frames.push(callback);
      return frames.length;
    }) as never);
    const dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'viewer' }),
      terminal = allocated.terminals.at(-1)! as unknown as (typeof allocated.terminals)[number] & {
        element: { style: Record<string, string>; querySelector: () => unknown };
        blur: ReturnType<typeof vi.fn>;
        cols: number;
        rows: number;
      };
    terminal.element.querySelector = () => screen;
    const socket = sockets.at(-1)! as unknown as EventTarget & { readyState: number; send: (value: string) => void },
      sent: string[] = [];
    socket.send = (value: string) => sent.push(value);
    socket.readyState = 1;
    socket.dispatchEvent(new Event('open'));
    intersections.at(-1)!.callback([{ isIntersecting: true }]);
    const fire = (type: string, detail?: unknown) => {
      for (const [name, handler] of listeners.mock.calls as Array<[string, (event: Event) => void]>)
        if (name === type) handler(new CustomEvent(type, { detail }));
    };
    const flush = () => {
      for (const callback of frames.splice(0)) callback();
    };
    const size = (cols: number, rows: number, drivenBy = 'other') =>
      socket.dispatchEvent(
        new MessageEvent('message', { data: JSON.stringify({ pty_size: { cols, rows }, driven_by: drivenBy }) }),
      );
    const claims = () =>
      sent
        .filter((value) => value.startsWith('{"resize"'))
        .map((value) => (JSON.parse(value) as { resize: { focus: boolean; visible: boolean } }).resize);
    return {
      viewport,
      terminal,
      dispose,
      fire,
      flush,
      size,
      sent,
      claims,
      screen,
      frame,
      setMagnified: (value: boolean) => {
        magnified = value;
      },
    };
  }

  it('HS2-7JS89G re-syncs the viewport after each render and returns an inert tile to the bottom, boundedly', () => {
    const view = mountMovable();
    view.flush();
    const terminal = view.terminal as unknown as {
      _core: { _viewport: { _sync: ReturnType<typeof vi.fn> } };
      buffer: { active: { baseY: number; viewportY: number } };
      scrollToBottom: ReturnType<typeof vi.fn>;
      renderHandler?: () => void;
      scrollHandler?: () => void;
      resizeHandler?: () => void;
    };
    const sync = terminal._core._viewport._sync;
    sync.mockClear();
    terminal.renderHandler!();
    expect(sync).toHaveBeenCalledTimes(1);
    // In the drawer a reader may scroll up: their position stays.
    terminal.scrollToBottom.mockClear();
    Object.assign(terminal.buffer.active, { viewportY: 4, baseY: 7 });
    terminal.scrollHandler!();
    view.flush();
    expect(terminal.scrollToBottom).not.toHaveBeenCalled();
    // An inert tile: a stale scroll above the bottom returns to it on the next frame.
    view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: true });
    view.flush();
    terminal.scrollToBottom.mockClear();
    Object.assign(terminal.buffer.active, { viewportY: 4, baseY: 7 });
    terminal.scrollHandler!();
    expect(terminal.scrollToBottom).not.toHaveBeenCalled();
    view.flush();
    expect(terminal.scrollToBottom).toHaveBeenCalledTimes(1);
    // If the scroll area cannot move yet, renders retry a bounded number of times, never a loop.
    for (let round = 0; round < 10; round += 1) {
      terminal.renderHandler!();
      view.flush();
    }
    expect(terminal.scrollToBottom).toHaveBeenCalledTimes(3);
    // A resize is a fresh chance.
    terminal.resizeHandler!();
    terminal.renderHandler!();
    view.flush();
    expect(terminal.scrollToBottom).toHaveBeenCalledTimes(4);
    // At the bottom nothing is scheduled.
    Object.assign(terminal.buffer.active, { viewportY: 7 });
    terminal.resizeHandler!();
    terminal.renderHandler!();
    view.flush();
    expect(terminal.scrollToBottom).toHaveBeenCalledTimes(4);
    view.dispose();
  });

  it('HS2-RF6YQW never fits a drawer terminal to an element with no layout size', () => {
    const view = mountMovable();
    allocated.proposed = { cols: 11, rows: 7 };
    const fit = allocated.fits.at(-1)!.fit;
    fit.mockImplementation(() => {
      Object.assign(view.terminal, { cols: allocated.proposed.cols, rows: allocated.proposed.rows });
    });
    // Hidden for a moment while its socket reconnects: no layout size at all.
    Object.assign(view.viewport, { clientWidth: 0, clientHeight: 0 });
    const before = [view.terminal.cols, view.terminal.rows],
      claimsBefore = view.claims().length;
    view.flush();
    expect(fit).not.toHaveBeenCalled();
    expect([view.terminal.cols, view.terminal.rows]).toEqual(before);
    expect(view.claims()).toHaveLength(claimsBefore);
    // Laid out again: the next geometry pass fits it normally.
    allocated.proposed = { cols: 50, rows: 60 };
    Object.assign(view.viewport, { clientWidth: 390, clientHeight: 844 });
    view.fire(TERMINAL_VIEWPORT_REPARENT_EVENT);
    view.flush();
    expect(fit).toHaveBeenCalled();
    expect(view.claims().at(-1)).toMatchObject({ cols: 50, rows: 59 });
    view.dispose();
  });

  it('keeps one 80x24 grid when a live tile moves into and out of phone magnification', () => {
    const view = mountMovable();
    view.flush();
    view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: true });
    view.flush();
    const socketCount = sockets.length;
    view.setMagnified(true);
    view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: false });
    view.flush();
    expect([view.terminal.cols, view.terminal.rows]).toEqual([80, 24]);
    expect(view.claims().at(-1)).toMatchObject({ cols: 80, rows: 24, focus: true, visible: true });
    expect(view.terminal.options.disableStdin).toBe(false);
    expect(sockets).toHaveLength(socketCount);
    view.setMagnified(false);
    view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: true });
    view.flush();
    expect(view.viewport.dataset.presentation).toBe('tile');
    // Back in the tile it renders at the dashboard font again (HS2-JQCGQF).
    expect(view.terminal.options.fontSize).toBe(24);
    expect(view.terminal.options.lineHeight).toBe(1.085);
    expect([view.terminal.cols, view.terminal.rows]).toEqual([80, 24]);
    view.dispose();
  });

  it('keeps its socket in a tile and claims a scaled 80x24 grid (HS2-JQCGQF)', async () => {
    const view = mountMovable();
    view.flush();
    view.size(120, 40, 'viewer');
    await Promise.resolve();
    const socketCount = sockets.length;
    view.sent.length = 0;

    view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: true });
    expect(view.viewport.dataset.presentation).toBe('tile');
    expect(view.viewport.inert).toBe(true);
    expect(view.terminal.options.disableStdin).toBe(true);
    expect(view.terminal.blur).toHaveBeenCalled();
    expect(view.terminal.options.fontSize).toBe(24);
    expect(view.terminal.options.lineHeight).toBe(1.085);
    expect(view.viewport.dataset.fontSize).toBe('24');
    view.flush();
    // 80×24 without a containment row: the tile scales the whole grid into the card.
    expect(view.claims().at(-1)).toMatchObject({ focus: true, visible: true, cols: 80, rows: 24 });
    expect(view.terminal.resize).toHaveBeenCalledWith(80, 24);
    // The screen mock has a fixed 800×480 footprint; the browser flow checks real cell geometry.
    expect(view.viewport.dataset.tileScale).toBe('0.5');
    expect(view.viewport.style.transform).toBe('translate(0px, 30px) scale(0.5)');
    expect(view.viewport.style.width).toBe('800px');
    // Another device can still take sizing authority; the tile follows its reported PTY size.
    view.size(100, 30);
    await Promise.resolve();
    expect([view.terminal.cols, view.terminal.rows]).toEqual([100, 30]);
    // Typing into a tile goes nowhere.
    view.sent.length = 0;
    view.terminal.dataHandler!('ls\r');
    expect(view.sent).not.toContain('ls\r');
    expect(view.claims()).toHaveLength(0);

    view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: false });
    expect(view.viewport.dataset.presentation).toBeUndefined();
    // The drawer font returns before the drawer refits its own grid (HS2-JQCGQF).
    expect(view.terminal.options.fontSize).toBe(12);
    expect(view.terminal.options.lineHeight).toBe(1);
    expect(view.viewport.dataset.fontSize).toBeUndefined();
    expect(view.viewport.inert).toBe(false);
    expect(view.viewport.style.transform).toBe('');
    expect(view.viewport.style.width).toBe('');
    expect(view.terminal.options.disableStdin).toBe(false);
    view.flush();
    // Back in the drawer it claims a visible, driving size again, on the same socket.
    expect(view.claims().at(-1)).toMatchObject({ visible: true });
    expect(sockets).toHaveLength(socketCount);
    view.terminal.dataHandler!('pwd\r');
    expect(view.sent).toContain('pwd\r');
    view.dispose();
  });

  it('claims 80x24 even in a tile too small to fit a usable grid (HS2-JQCGQF)', async () => {
    const view = mountMovable();
    view.flush();
    view.size(120, 40, 'viewer');
    await Promise.resolve();
    allocated.proposed = { cols: 20, rows: 10 };
    view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: true });
    view.flush();
    expect(view.claims().at(-1)).toMatchObject({ focus: true, visible: true, cols: 80, rows: 24 });
    expect([view.terminal.cols, view.terminal.rows]).toEqual([80, 24]);
    view.dispose();
  });

  it('lays out a tiny tile at 80x24 before any server size report (HS2-BWSPMJ, HS2-JQCGQF)', () => {
    const view = mountMovable();
    view.flush();
    allocated.proposed = { cols: 20, rows: 10 };
    view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: true });
    view.flush();
    expect(view.viewport.dataset.geometryReady).toBe('true');
    expect(view.viewport.style.transform).toBe('translate(0px, 30px) scale(0.5)');
    expect([view.terminal.cols, view.terminal.rows]).toEqual([80, 24]);
    expect(view.claims().at(-1)).toMatchObject({ focus: true, visible: true, cols: 80, rows: 24 });
    view.dispose();
  });

  it('walks drawer, tile, drawer, tile, magnified, tile, drawer with the right claim at each step (HS2-JQCGQF)', async () => {
    const view = mountMovable();
    allocated.proposed = { cols: 150, rows: 40 };
    // A real FitAddon resizes the emulator to the drawer's proposed cell count.
    allocated.fits.at(-1)!.fit.mockImplementation(() => {
      Object.assign(view.terminal, { cols: allocated.proposed.cols, rows: allocated.proposed.rows });
    });
    view.flush();
    // The drawer claims its fitted grid minus one containment row.
    expect(view.claims().at(-1)).toMatchObject({ cols: 150, rows: 39, focus: true, visible: true });
    view.size(150, 39, 'viewer');
    await Promise.resolve();
    for (let round = 0; round < 2; round += 1) {
      view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: true });
      view.flush();
      expect(view.claims().at(-1)).toMatchObject({ cols: 80, rows: 24, focus: true, visible: true });
      view.size(80, 24, 'viewer');
      await Promise.resolve();
      expect([view.terminal.cols, view.terminal.rows]).toEqual([80, 24]);
      // A repeated presentation event is a no-op that keeps the 80×24 grid.
      view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: true });
      view.flush();
      expect([view.terminal.cols, view.terminal.rows]).toEqual([80, 24]);
      view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: false });
      view.flush();
      // Back in the drawer it refits to the drawer, not the tile's 80×24.
      expect(view.terminal.options.fontSize).toBe(12);
      expect(view.claims().at(-1)).toMatchObject({ cols: 150, rows: 39, focus: true, visible: true });
      view.size(150, 39, 'viewer');
      await Promise.resolve();
    }
    view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: true });
    view.flush();
    view.setMagnified(true);
    view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: false });
    view.flush();
    expect(view.claims().at(-1)).toMatchObject({ cols: 80, rows: 24, focus: true, visible: true });
    view.setMagnified(false);
    view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: true });
    view.flush();
    expect(view.terminal.options.fontSize).toBe(24);
    expect(view.claims().at(-1)).toMatchObject({ cols: 80, rows: 24, focus: true, visible: true });
    view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: false });
    view.flush();
    expect(view.terminal.options.fontSize).toBe(12);
    expect(view.claims().at(-1)).toMatchObject({ cols: 150, rows: 39 });
    view.dispose();
  });

  it('keeps a tile claim passive even when a user gesture mounted the instance (HS2-JQCGQF, HS2-1YX5VS)', () => {
    vi.stubGlobal('navigator', { userAgent: 'Mozilla/5.0 Chrome/150.0', userActivation: { isActive: true } });
    const view = mountMovable();
    // Opening a grid mounts its tiles under the user's click; that click did not open this terminal.
    view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: true });
    view.flush();
    expect(view.claims().at(-1)).toMatchObject({ cols: 80, rows: 24, focus: true, visible: true });
    expect(view.claims().every((claim) => !(claim as { interacting?: boolean }).interacting)).toBe(true);
    // The tile dropped the mount gesture, so the later drawer claim is passive too; the tab click
    // itself reaches the arbiter as a DOM interaction.
    view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: false });
    view.flush();
    expect(view.claims().every((claim) => !(claim as { interacting?: boolean }).interacting)).toBe(true);
    view.dispose();
  });

  it('preserves one emulator and only reconnects across hidden intervals (HS2-3Z0TNH)', () => {
    const view = mountMovable();
    for (let round = 0; round < 3; round += 1) {
      view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: true });
      view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: true });
      view.flush();
      expect(sockets).toHaveLength(round + 1);
      view.fire(TERMINAL_VIEWPORT_PARK_EVENT);
      expect(sockets[round]?.close).toHaveBeenCalledTimes(1);
      view.fire(TERMINAL_VIEWPORT_PRESENTATION_EVENT, { tile: false });
      view.fire(TERMINAL_VIEWPORT_RESUME_EVENT);
      view.flush();
      expect(sockets).toHaveLength(round + 2);
    }
    expect(view.viewport.dataset.presentation).toBeUndefined();
    expect(view.terminal.options.disableStdin).toBe(false);
    view.dispose();
    expect(view.terminal.dispose).toHaveBeenCalledTimes(1);
  });
});

describe('the PTY grid follows the most recently active viewer (HS2-MYFVBA)', () => {
  function mountFitted(viewerId = 'viewer') {
    windowMock.innerWidth = 1440;
    allocated.openElement = true;
    const frames: Array<() => void> = [];
    windowMock.requestAnimationFrame.mockImplementation(((callback: () => void) => {
      frames.push(callback);
      return frames.length;
    }) as never);
    const runFrames = () => {
      for (let pass = 0; pass < 3 && frames.length; pass += 1) for (const frame of frames.splice(0)) frame();
    };
    const { viewport } = element();
    const dispose = mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId });
    const terminal = defined(allocated.terminals[0]),
      sent: string[] = [];
    // The fit addon resizes the emulator to the cells that fit, as xterm's does.
    const emulator = terminal as unknown as { resize: (cols: number, rows: number) => void };
    defined(allocated.fits.at(-1)).fit.mockImplementation(() => {
      emulator.resize(allocated.proposed.cols, allocated.proposed.rows);
    });
    const open = () => {
      const socket = defined(sockets.at(-1)) as unknown as EventTarget & {
        readyState: number;
        send: (value: string) => void;
      };
      socket.send = (value: string) => sent.push(value);
      socket.readyState = 1;
      socket.dispatchEvent(new Event('open'));
      runFrames();
      return socket;
    };
    const size = async (cols: number, rows: number, drivenBy: string | null) => {
      defined(sockets.at(-1)).dispatchEvent(
        new MessageEvent('message', { data: JSON.stringify({ pty_size: { cols, rows }, driven_by: drivenBy }) }),
      );
      await Promise.resolve();
    };
    const style = () => (terminal as unknown as { element: { style: Record<string, string> } }).element.style;
    const lastClaim = () =>
      (
        JSON.parse(defined(sent.filter((value) => value.includes('viewer_id')).at(-1))) as {
          resize: Record<string, unknown>;
        }
      ).resize;
    return { viewport, terminal, dispose, open, size, style, lastClaim, runFrames };
  }

  it('walks single viewer, a second driver, both resizing, a handoff back, a hold, and a reconnect', async () => {
    allocated.proposed = { cols: 125, rows: 49 };
    const view = mountFitted();
    view.open();
    // Single viewer: it drives at its own fit and never mirrors.
    expect(view.terminal.resize).toHaveBeenLastCalledWith(125, 49);
    await view.size(125, 49, 'viewer');
    expect(view.viewport.dataset.mirroring).toBe('false');
    expect(view.viewport.dataset.driving).toBe('true');
    expect(view.viewport.dataset.gridSize).toBe('125x49');
    expect(view.style().transform).toBe('');

    // Another, taller viewer became active: this emulator takes the PTY grid, scaled into its fit.
    await view.size(179, 56, 'other');
    expect(view.terminal.resize).toHaveBeenLastCalledWith(179, 56);
    expect(view.viewport.dataset.mirroring).toBe('true');
    expect(view.viewport.dataset.driving).toBe('false');
    expect(view.viewport.dataset.gridSize).toBe('179x56');
    const scale = Math.min(125 / 179, 49 / 56);
    expect(view.viewport.dataset.scale).toBe(String(scale));
    expect(view.style().transform).toBe(`scale(${scale})`);
    expect(view.style().transformOrigin).toBe('top left');

    // Both resize: this viewport's own fit changes, its emulator stays at the PTY grid, and its
    // claim reports the new fit for when it becomes active again.
    allocated.proposed = { cols: 110, rows: 40 };
    defined(resize[0]).callback();
    view.runFrames();
    expect(view.terminal.cols).toBe(179);
    expect(view.terminal.rows).toBe(56);
    expect(view.lastClaim()).toMatchObject({ cols: 110, rows: 40, interacting: false });
    // The driver's resize is mirrored.
    await view.size(150, 45, 'other');
    expect(view.terminal.resize).toHaveBeenLastCalledWith(150, 45);
    expect(view.viewport.dataset.scale).toBe(String(Math.min(110 / 150, 40 / 45)));

    // A smaller PTY is shown unscaled, never enlarged.
    await view.size(80, 24, 'phone');
    expect(view.terminal.resize).toHaveBeenLastCalledWith(80, 24);
    expect(view.viewport.dataset.scale).toBe('1');
    expect(view.style().transform).toBe('');

    // This viewer becomes active again: it returns to its own latest fit.
    await view.size(110, 40, 'viewer');
    expect(view.terminal.resize).toHaveBeenLastCalledWith(110, 40);
    expect(view.viewport.dataset.mirroring).toBe('false');
    expect(view.viewport.dataset.gridSize).toBe('110x40');

    // A held, undriven size (the active viewer left and nobody is eligible) keeps the own fit.
    await view.size(110, 40, null);
    expect(view.viewport.dataset.mirroring).toBe('false');
    expect(view.terminal.cols).toBe(110);

    // Reconnect: the new attach's size frame names another driver, so the viewer mirrors again.
    defined(sockets.at(-1)).dispatchEvent(new Event('close'));
    defined(scheduledTimeouts.at(-1))();
    view.open();
    await view.size(179, 56, 'other');
    expect(view.viewport.dataset.mirroring).toBe('true');
    expect(view.terminal.resize).toHaveBeenLastCalledWith(179, 56);
    view.dispose();
  });

  it.each([
    ['a viewer another viewer drives', 'other', true],
    ['the active viewer', 'viewer', false],
  ])('%s replays a ConPTY repaint at the PTY grid of its moment: %s', (_label, drivenBy, resizes) => {
    const { viewport } = element();
    mountTerminalViewportRuntime(viewport, { url: 'ws://lan/terminal', viewerId: 'viewer' });
    const terminal = defined(allocated.terminals[0]),
      socket = defined(sockets[0]),
      bytes = (text: string) => new TextEncoder().encode(text).buffer;
    (terminal.buffer.active as Record<string, unknown>).type = 'normal';
    terminal.buffer.active.cursorY = 2;
    socket.readyState = 1;
    socket.dispatchEvent(new Event('open'));
    // A reconnect whose last size frame (before the replay) named this driver.
    socket.dispatchEvent(
      new MessageEvent('message', {
        data: JSON.stringify({ pty_size: { cols: 80, rows: 24 }, driven_by: drivenBy, pty_backend: 'conpty' }),
      }),
    );
    terminal.resize.mockClear();
    socket.dispatchEvent(
      new MessageEvent('message', {
        data: bytes('PROMPT$ \r\n\u001b[8;56;179t\u001b[HPROMPT$ after\u001b[K\r\necho:after\u001b[K\u001b[3;9H'),
      }),
    );
    // Parse the segment before the repaint so the writer reaches it.
    (defined(terminal.write.mock.calls[0])[1] as () => void)();
    if (resizes) expect(terminal.resize).toHaveBeenCalledWith(179, 56);
    else expect(terminal.resize).not.toHaveBeenCalled();
  });

  it('alternates rapidly without leaving the emulator at a stale grid', async () => {
    allocated.proposed = { cols: 100, rows: 30 };
    const view = mountFitted('desk');
    view.open();
    for (let round = 0; round < 6; round += 1) {
      await view.size(80, 40, 'phone');
      expect(view.terminal.cols).toBe(80);
      expect(view.terminal.rows).toBe(40);
      await view.size(100, 30, 'desk');
      expect(view.terminal.cols).toBe(100);
      expect(view.terminal.rows).toBe(30);
    }
    // The phone's frame is the last word: the desk mirrors it.
    await view.size(80, 40, 'phone');
    expect(view.viewport.dataset.mirroring).toBe('true');
    expect(view.lastClaim()).toMatchObject({ cols: 100, rows: 30 });
    view.dispose();
  });
});
