import { signal } from 'kerfjs';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import { LiveCiContextMenu, type LiveCiMenuState } from './live-ci-context-menu';
import { isContextMenuKey, isSecondaryPress, liveCiMenuTargets, wireLiveCiMenu } from './live-ci-menu-interactions';

interface Registration {
  event: string;
  selector: string;
  handle: (event: unknown, target: unknown) => unknown;
  attached: boolean;
}
const registrations = vi.hoisted(() => [] as Registration[]);
vi.mock('kerfjs', async (original) => ({
  ...(await original<typeof import('kerfjs')>()),
  delegate: (_root: unknown, event: string, selector: string, handle: Registration['handle']) => {
    const entry = { event, selector, handle, attached: true };
    registrations.push(entry);
    return () => {
      entry.attached = false;
    };
  },
}));

const handler = (event: string, selector: string) => {
  const found = registrations.find((item) => item.event === event && item.selector === selector);
  expect(found, `${event} ${selector}`).toBeDefined();
  return found!.handle;
};
const contextmenu = () => handler('contextmenu', '[data-component="project-live-section"]');
const keydown = () => handler('keydown', '[data-component="project-live-section"]');
const mousedown = () => handler('mousedown', '[data-component="project-live-section"]');
const clearClick = () => handler('click', COMMANDS_AND_AI_ACTIONS.clearLiveCi.selector);

/** A fake root: records its own listeners so dismissal can be driven. */
function fakeRoot() {
  const listeners = new Map<string, (event: unknown) => void>();
  // The page document, where the shared keyboard menu helper's echo guard listens (HS2-XT3BA1).
  const documentListeners = new Map<string, (event: unknown) => void>();
  return {
    listeners,
    documentListeners,
    addEventListener: (type: string, listener: (event: unknown) => void) => listeners.set(type, listener),
    removeEventListener: (type: string) => listeners.delete(type),
    ownerDocument: {
      addEventListener: (type: string, listener: (event: unknown) => void) => documentListeners.set(type, listener),
      removeEventListener: (type: string) => documentListeners.delete(type),
    },
  } as unknown as HTMLElement & {
    listeners: Map<string, (event: unknown) => void>;
    documentListeners: Map<string, (event: unknown) => void>;
  };
}

/** One element naming a shown run, as a chip or row carries it. */
const runElement = (dataset: Record<string, string>) => ({ dataset, closest: () => null }) as unknown as HTMLElement;
const CI_RUN = {
  ciClearCheckout: 'hotsheet2-56cb',
  ciClearReportedAtMs: '1795693115028',
  ciClearBranch: 'main',
  ciClearWorkflow: 'CI',
  ciClearLabel: 'main CI',
};
const PLATFORMS_RUN = { ...CI_RUN, ciClearWorkflow: 'Platforms', ciClearLabel: 'main Platforms' };
const CI_TARGET = {
  checkout: 'hotsheet2-56cb',
  reportedAtMs: 1_795_693_115_028,
  branch: 'main',
  workflow: 'CI',
  label: 'main CI',
};
const PLATFORMS_TARGET = { ...CI_TARGET, workflow: 'Platforms', label: 'main Platforms' };

/** A fake section holding `runs`; `contains` answers for its own run elements. */
function section(runs: HTMLElement[], rect = { left: 24, bottom: 300 }) {
  return {
    dataset: {},
    closest: () => null,
    getBoundingClientRect: () => rect,
    contains: (node: unknown) => runs.includes(node as HTMLElement) || node === 'focused',
    querySelectorAll: () => runs,
  } as unknown as HTMLElement;
}
/** A press on `on`: a run element's own chip, or a bare spot of the section. */
const event = (clientX: number, clientY: number, on?: HTMLElement) => ({
  clientX,
  clientY,
  target: { closest: () => on ?? null },
  defaultPrevented: false,
  propagationStopped: false,
  preventDefault() {
    this.defaultPrevented = true;
  },
  stopPropagation() {
    this.propagationStopped = true;
  },
});

beforeEach(() => {
  registrations.length = 0;
  vi.stubGlobal('window', { innerWidth: 1280, innerHeight: 800 });
  vi.stubGlobal('document', { activeElement: null, querySelector: () => null });
  vi.stubGlobal('requestAnimationFrame', () => 0);
});
afterEach(() => vi.unstubAllGlobals());

describe('Live CI context menu (HS2-7PSBHQ, HS2-D3JJ49)', () => {
  it('renders one Clear CI Status item for one run, on the live-ci context surface', () => {
    const markup = String(LiveCiContextMenu({ targets: [CI_TARGET], x: 20, y: 30 }));
    expect(markup).toContain('data-context-menu="live-ci"');
    expect(markup).toContain('Clear CI Status');
    expect(markup).toContain('data-action="clear-live-ci"');
    expect(markup).toContain('data-ci-clear-checkout="hotsheet2-56cb"');
    expect(markup).toContain('data-ci-clear-reported-at-ms="1795693115028"');
    expect(markup).toContain('data-ci-clear-workflow="CI"');
    expect(markup).toContain('data-lucide="eraser"');
  });

  it('names each run when the menu lists several', () => {
    const markup = String(LiveCiContextMenu({ targets: [CI_TARGET, PLATFORMS_TARGET], x: 20, y: 30 }));
    expect(markup).toContain('Clear main CI Status');
    expect(markup).toContain('Clear main Platforms Status');
    expect(markup.match(/data-action="clear-live-ci"/gu)).toHaveLength(2);
  });

  it('offers the run under the pointer, or every shown run once', () => {
    const ci = runElement(CI_RUN),
      platforms = runElement(PLATFORMS_RUN),
      // The compact chip and the expanded row of one run name it twice.
      again = runElement(CI_RUN),
      root = section([ci, platforms, again]);
    expect(liveCiMenuTargets(root, event(0, 0, platforms).target as unknown as EventTarget)).toEqual([
      PLATFORMS_TARGET,
    ]);
    expect(liveCiMenuTargets(root, event(0, 0).target as unknown as EventTarget)).toEqual([
      CI_TARGET,
      PLATFORMS_TARGET,
    ]);
    expect(liveCiMenuTargets(root, null)).toEqual([CI_TARGET, PLATFORMS_TARGET]);
    // A malformed element names nothing; a section without runs offers nothing.
    expect(liveCiMenuTargets(section([runElement({ ciClearCheckout: 'c' })]), null)).toEqual([]);
    expect(liveCiMenuTargets(section([]), null)).toEqual([]);
  });

  it('HS2-3AC8AS keeps a secondary press that opens the menu from selecting text', () => {
    expect(isSecondaryPress({ button: 2, ctrlKey: false })).toBe(true);
    expect(isSecondaryPress({ button: 0, ctrlKey: true })).toBe(true);
    expect(isSecondaryPress({ button: 0, ctrlKey: false })).toBe(false);
    expect(isSecondaryPress({ button: 1, ctrlKey: true })).toBe(false);
    const root = fakeRoot(),
      dispose = wireLiveCiMenu(root, { menu: signal<LiveCiMenuState | undefined>(undefined), clear: vi.fn() });
    const platforms = runElement(PLATFORMS_RUN);
    // WebKit's selection starts after the press, so the press decides whether the next selectstart is cancelled.
    const selects = () => {
      const start = event(0, 0, platforms);
      root.listeners.get('selectstart')!(start);
      return !start.defaultPrevented;
    };
    const press = (button: number, ctrlKey: boolean, runs: HTMLElement[]) => {
      const down = { ...event(120, 340, platforms), button, ctrlKey };
      mousedown()(down, section(runs));
      return down.defaultPrevented;
    };
    // A right-click or Control-click on a run selects nothing; a plain press keeps its default (focus, link).
    expect(press(2, false, [platforms])).toBe(true);
    expect(selects()).toBe(false);
    // The menu opening ends the press: a later drag-select is the user's own.
    contextmenu()(event(120, 340, platforms), section([platforms]));
    expect(selects()).toBe(true);
    expect(press(0, true, [platforms])).toBe(true);
    expect(selects()).toBe(false);
    // Releasing the button ends it too.
    root.listeners.get('mouseup')!({});
    expect(selects()).toBe(true);
    expect(press(0, false, [platforms])).toBe(false);
    expect(selects()).toBe(true);
    // A section without a run keeps the native menu, so the press keeps its default too.
    const bare = { ...event(10, 10), button: 2, ctrlKey: false };
    mousedown()(bare, section([]));
    expect(bare.defaultPrevented).toBe(false);
    expect(selects()).toBe(true);
    dispose();
    expect(root.listeners.has('mouseup')).toBe(false);
    expect(root.listeners.has('selectstart')).toBe(false);
  });

  it('opens at the pointer on a right-click of a run, then clears that run once', async () => {
    const menu = signal<LiveCiMenuState | undefined>(undefined),
      clear = vi.fn(),
      dispose = wireLiveCiMenu(fakeRoot(), { menu, clear });
    const ci = runElement(CI_RUN),
      platforms = runElement(PLATFORMS_RUN);
    const right = event(120, 340, platforms);
    contextmenu()(right, section([ci, platforms]));
    expect(right.defaultPrevented).toBe(true);
    expect(menu.value).toEqual({ targets: [PLATFORMS_TARGET], x: 120, y: 340 });

    const click = event(0, 0);
    clearClick()(click, runElement(PLATFORMS_RUN));
    expect(click.propagationStopped).toBe(true);
    expect(menu.value).toBeUndefined();
    expect(clear).toHaveBeenCalledTimes(1);
    expect(clear).toHaveBeenCalledWith(PLATFORMS_TARGET);

    // A malformed item closes the menu without clearing anything.
    menu.value = { targets: [CI_TARGET], x: 0, y: 0 };
    clearClick()(event(0, 0), runElement({ ciClearCheckout: 'x' }));
    expect(menu.value).toBeUndefined();
    expect(clear).toHaveBeenCalledTimes(1);
    dispose();
    expect(registrations.every((entry) => !entry.attached)).toBe(true);
  });

  it('keeps the native menu on a section without a run, and anchors the keyboard menu below the toggle', () => {
    const menu = signal<LiveCiMenuState | undefined>(undefined);
    wireLiveCiMenu(fakeRoot(), { menu, clear: vi.fn() });
    const plain = event(10, 10);
    contextmenu()(plain, section([]));
    expect(plain.defaultPrevented).toBe(false);
    expect(menu.value).toBeUndefined();

    // The context-menu key reports no pointer position: it lists every shown run.
    const key = event(0, 0);
    contextmenu()(key, section([runElement(CI_RUN), runElement(PLATFORMS_RUN)], { left: 24, bottom: 300 }));
    expect(key.defaultPrevented).toBe(true);
    expect(menu.value).toMatchObject({ x: 24, y: 300 });
    expect(menu.value!.targets).toHaveLength(2);
  });

  it('opens below the focused CI chip on the context-menu key or Shift+F10, in every engine (HS2-VWB4KK)', () => {
    expect(isContextMenuKey({ key: 'ContextMenu', shiftKey: false })).toBe(true);
    expect(isContextMenuKey({ key: 'F10', shiftKey: true })).toBe(true);
    expect(isContextMenuKey({ key: 'F10', shiftKey: false })).toBe(false);
    expect(isContextMenuKey({ key: 'Enter', shiftKey: true })).toBe(false);
    const menu = signal<LiveCiMenuState | undefined>(undefined);
    const root = fakeRoot();
    wireLiveCiMenu(root, { menu, clear: vi.fn() });
    const chip = {
      dataset: PLATFORMS_RUN,
      // The chip names its run; it is no text field and sits in no open menu.
      closest: (selector: string) => (selector === '[data-ci-clear-checkout]' ? chip : null),
      getBoundingClientRect: () => ({ left: 40, bottom: 120 }),
    } as unknown as HTMLElement;
    const live = section([runElement(CI_RUN), chip], { left: 24, bottom: 300 });
    const press = (key: string, shiftKey = false) => ({
      key,
      shiftKey,
      target: chip,
      defaultPrevented: false,
      preventDefault() {
        this.defaultPrevented = true;
      },
    });
    // Another key leaves the menu closed.
    const other = press('Enter');
    keydown()(other, live);
    expect(other.defaultPrevented).toBe(false);
    expect(menu.value).toBeUndefined();
    // Shift+F10 on the focused chip offers its run alone, anchored below the chip.
    const shifted = press('F10', true);
    keydown()(shifted, live);
    expect(shifted.defaultPrevented).toBe(true);
    expect(menu.value).toMatchObject({ x: 40, y: 120 });
    expect(menu.value!.targets).toEqual([PLATFORMS_TARGET]);
    // The engine's own contextmenu for that key (Chromium reports it at the chip) only blocks the native menu:
    // the shared helper's document guard stops it before the section's pointer handler (HS2-XT3BA1).
    menu.value = undefined;
    const echoed = { ...event(60, 110, chip), stopped: false };
    const stopEcho = Object.assign(echoed, {
      stopImmediatePropagation() {
        echoed.stopped = true;
      },
    });
    root.documentListeners.get('contextmenu')!(stopEcho);
    expect(echoed.defaultPrevented).toBe(true);
    expect(echoed.stopped).toBe(true);
    expect(menu.value).toBeUndefined();
    // The next pointer press ends the echo window, so a right-click opens at the pointer again.
    root.documentListeners.get('pointerdown')!({});
    const later = { ...event(70, 115, chip), stopped: false, stopImmediatePropagation: vi.fn() };
    root.documentListeners.get('contextmenu')!(later);
    expect(later.defaultPrevented).toBe(false);
    expect(later.stopImmediatePropagation).not.toHaveBeenCalled();
    const right = event(70, 115, chip);
    contextmenu()(right, live);
    expect(menu.value).toMatchObject({ x: 70, y: 115 });
    // The context-menu key behaves the same.
    menu.value = undefined;
    keydown()(press('ContextMenu'), live);
    expect(menu.value).toMatchObject({ x: 40, y: 120 });
  });

  it('opens at the raw pointer near the right and bottom edges, where Kerf flips the menu (HS2-52JZA3)', () => {
    const menu = signal<LiveCiMenuState | undefined>(undefined);
    wireLiveCiMenu(fakeRoot(), { menu, clear: vi.fn() });
    contextmenu()(event(1275, 795), section([runElement(CI_RUN), runElement(PLATFORMS_RUN)]));
    expect(menu.value).toMatchObject({ x: 1275, y: 795 });
    expect(menu.value!.targets).toHaveLength(2);
  });

  it('closes on an outside press and on Escape, and opens again afterwards', () => {
    const root = fakeRoot(),
      menu = signal<LiveCiMenuState | undefined>(undefined);
    wireLiveCiMenu(root, { menu, clear: vi.fn() });
    const open = () => contextmenu()(event(50, 60), section([runElement(CI_RUN)]));
    open();
    root.listeners.get('pointerdown')!({ target: { closest: () => null }, composedPath: () => [] });
    expect(menu.value).toBeUndefined();
    open();
    expect(menu.value).toBeDefined();
    root.listeners.get('keydown')!({ key: 'Escape' });
    expect(menu.value).toBeUndefined();
    open();
    expect(menu.value).toMatchObject({ x: 50, y: 60 });
  });
});
