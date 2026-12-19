import { createSearchFieldModel } from '@kerfjs/ui/search-field-model';
import { signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { FullTicket, MediaAnnotation } from '../api';
import { wireHotSheetInteractions } from '../app/wire-interactions';
import { TICKET_TAG_COMBOBOX_COMMIT } from '../components/app-combobox-wiring';
import { type ProjectRestoreFailure, projectRestoreTabId } from '../components/project-restore-error';
import type { AppTabMenuState } from '../components/project-tab-context-menu';
import { TAG_CHIP_REMOVE_ACTION } from '../components/tag-chip';
import type { TerminalVisibilityNamePrompt } from '../components/terminal-visibility-name-dialog';
import { flushDraftInputs } from '../draft-input-coalescing';
import { featureSettings, featureSettingsView, resetFeatureSettings } from '../feature-areas';
import { DETAILS_FEEDBACK_ID } from '../feedback-needed';
import { createFeedbackResponseDrafts } from '../feedback-response-drafts';
import type { GalleryAnnotationTool } from '../gallery-annotation-editor';
import { INSPECTOR_AND_EDITOR_ACTIONS, INSPECTOR_AND_EDITOR_TARGETS } from '../interaction-attrs/inspector-and-editor';
import { NAVIGATION_AND_TABS_ACTIONS } from '../interaction-attrs/navigation-and-tabs';
import { NOTIFICATIONS_AND_LINKS_ACTIONS } from '../interaction-attrs/notifications-and-links';
import { KEYBOARD_SHORTCUT_STORAGE_KEY, type ShortcutChord } from '../keyboard-shortcuts';
import type { TerminalBulkInputState } from '../terminal-bulk-input';
import { initialTerminalVisibilityState } from '../terminal-visibility';
import { defined } from '../test-defined';
import { togglePastWorkersFor } from '../worker-view-model';
import {
  type AttachmentAndGalleryInteractionsDependencies,
  wireAttachmentAndGalleryInteractions,
} from './attachments-and-gallery';
import { type CommandAndAiInteractionsDependencies, wireCommandAndAiInteractions } from './commands-and-ai';
import {
  type InspectorAndEditorInteractionsDependencies,
  wireInspectorAndEditorInteractions,
} from './inspector-and-editor';
import { type NavigationAndTabInteractionsDependencies, wireNavigationAndTabInteractions } from './navigation-and-tabs';
import {
  type NotificationAndLinkInteractionsDependencies,
  wireNotificationAndLinkInteractions,
} from './notifications-and-links';
import { type ProjectLifecycleInteractionsDependencies, wireProjectLifecycleInteractions } from './project-lifecycle';
import { type RepositoryInteractionsDependencies, wireRepositoryInteractions } from './repository';
import { type TerminalInteractionsDependencies, wireTerminalInteractions } from './terminals';
import type { Project } from './types';
import {
  type ViewAndSavedViewInteractionsDependencies,
  wireViewAndSavedViewInteractions,
} from './views-and-saved-views';

interface Registration {
  root: unknown;
  event: string;
  selector: string;
  capture: boolean;
  handle: (event: Event, target: Element) => unknown;
  /** Cleared by the disposer the mocked delegate returns, like Kerf's real listener removal. */
  attached: boolean;
}
const registrations = vi.hoisted(() => [] as Registration[]);
vi.mock('kerfjs', async (original) => {
  const register = (registration: Omit<Registration, 'attached'>) => {
    const entry = { ...registration, attached: true };
    registrations.push(entry);
    return () => {
      entry.attached = false;
    };
  };
  return {
    ...(await original<typeof import('kerfjs')>()),
    delegate: (root: unknown, event: string, selector: string, handle: Registration['handle']) =>
      register({ root, event, selector, handle, capture: false }),
    delegateCapture: (root: unknown, event: string, selector: string, handle: Registration['handle']) =>
      register({ root, event, selector, handle, capture: true }),
  };
});
// Kerf's ContentItem keyboard wiring binds native listeners on its root; the fake document body has
// none, and these transition tests cover the app's own delegated handlers.
vi.mock('@kerfjs/ui/wire-content-items', () => ({ wireContentItems: () => () => undefined }));
// Likewise Kerf's MessageComposer wiring (HS2-T5JVY3) binds native listeners on the delegated root.
vi.mock('@kerfjs/ui/wire-message-composers', () => ({ wireMessageComposers: () => () => undefined }));
// And Kerf's FilePicker wiring, which TicketAttachments routes its Add trigger and drop zone through
// (HS2-VHY325).
vi.mock('@kerfjs/ui/wire-file-pickers', () => ({ wireFilePickers: () => () => undefined }));
// And Kerf's TabBar wiring, which the navigation handlers register beside their delegates (HS2-CB0QBX).
vi.mock('@kerfjs/ui/wire-tab-bars', () => ({ wireTabBars: () => () => undefined }));
// And Kerf's Combobox wiring for provider setup's repository fields (HS2-EN1E76).
vi.mock('@kerfjs/ui/wire-comboboxes', () => ({ wireComboboxes: () => () => undefined }));
/** Deliver an event to every still-attached delegate registered for it, as the delegated root would. */
function dispatchDelegated(event: Event, selector: string, element: Element) {
  for (const registration of registrations)
    if (registration.attached && registration.event === event.type && registration.selector === selector)
      registration.handle(event, element);
}
function handler(event: string, selector: string, capture = false) {
  const found = registrations.find(
    (registration) =>
      registration.event === event && registration.selector === selector && registration.capture === capture,
  );
  expect(found, `${event} ${selector} capture=${String(capture)}`).toBeDefined();
  expect(found!.root).toBe(document.body);
  return found!.handle;
}
const target = (dataset: Record<string, string>) => ({ dataset, getAttribute: () => null }) as unknown as Element;

beforeEach(() => {
  registrations.length = 0;
  vi.stubGlobal('document', {
    body: { addEventListener: vi.fn(), removeEventListener: vi.fn() },
    addEventListener: vi.fn(),
  });
});
afterEach(() => vi.unstubAllGlobals());

describe('extracted handlers retain live application bindings', () => {
  it('reads an externally replaced range anchor and writes its next selection back to the owner', () => {
    let anchor: string | undefined = 'a';
    const selected = signal<string[]>([]),
      menu = signal(undefined);
    // Only the exercised callback's dependencies are supplied; no other callback runs.
    const bindings = {
      repositorySelectedFiles: selected,
      repositoryFileMenu: menu,
      get repositoryFileSelectionAnchor() {
        return anchor;
      },
      set repositoryFileSelectionAnchor(value: string | undefined) {
        anchor = value;
      },
    } as RepositoryInteractionsDependencies;
    wireRepositoryInteractions(bindings);
    const click = handler('click', '[data-action="select-repository-file"]');
    const rows = ['a', 'b', 'c', 'd'].map((itemId) => target({ itemId }));
    const row = (index: number) =>
      Object.assign(defined(rows[index]), { closest: () => ({ querySelectorAll: () => rows }) });
    click(new Event('click'), row(0));
    expect(selected.value).toEqual(['a']);
    expect(anchor).toBe('a');
    anchor = 'b'; // Another owning action changed it after wiring.
    click(Object.assign(new Event('click'), { shiftKey: true }), row(3));
    expect(selected.value).toEqual(['b', 'c', 'd']);
    expect(anchor).toBe('b');
    click(new Event('click'), row(2));
    expect(anchor).toBe('c');
    expect(selected.value).toEqual(['c']);
  });

  it('consumes a shared long-press flag once and preserves a captured Kerf dialog close request', () => {
    let fired = false;
    const run = vi.fn(async () => {}),
      dialog = signal<string | undefined>('command'),
      confirmation = signal(true);
    const bindings: Partial<CommandAndAiInteractionsDependencies> = {
      runCommand: run,
      commandDialogId: dialog,
      commandStopConfirmation: confirmation,
      get commandLongPressFired() {
        return fired;
      },
      set commandLongPressFired(value: boolean) {
        fired = value;
      },
    };
    wireCommandAndAiInteractions(bindings as CommandAndAiInteractionsDependencies);
    const click = handler('click', '[data-action="run-command"]'),
      button = target({ itemId: 'check' });
    fired = true; // The global pointer handler owns the original plain binding.
    const suppressed = new Event('click', { cancelable: true });
    click(suppressed, button);
    expect(suppressed.defaultPrevented).toBe(true);
    expect(fired).toBe(false);
    expect(run).not.toHaveBeenCalled();
    click(new Event('click'), button);
    expect(run).toHaveBeenCalledExactlyOnceWith('check');
    const close = handler(
      'kui-request-close',
      '[data-dialog-component="command-run-dialog"], [data-dialog-component="command-cancellation-dialog"]',
      true,
    );
    close(new Event('kui-request-close'), button);
    expect(dialog.value).toBeUndefined();
    expect(confirmation.value).toBe(false);
    dialog.value = 'reopened';
    confirmation.value = true;
    close(new Event('kui-request-close'), button);
    expect(dialog.value).toBeUndefined();
    expect(confirmation.value).toBe(false);
  });

  it('opens the command editor only for a command the selected project owns (HS2-9ZWR5D)', () => {
    const showPopover = vi.fn(),
      editing = signal<string | undefined>(undefined),
      iconSearch = signal('stale'),
      byProject: Record<string, Array<{ id: string; title: string }>> = {
        demo: [{ id: 'demo-check', title: 'Demo checks' }],
        other: [{ id: 'other-check', title: 'Other checks' }],
      };
    let current: { id: string } | undefined = { id: 'demo' };
    vi.stubGlobal('document', {
      body: { addEventListener: vi.fn(), removeEventListener: vi.fn() },
      addEventListener: vi.fn(),
      querySelector: () => ({ showPopover }),
    });
    wireCommandAndAiInteractions({
      project: () => current,
      commandSettingsDefinitions: (projectId?: string) => byProject[projectId ?? ''] ?? [],
      commandSettingsEditingId: editing,
      commandIconSearch: iconSearch,
    } as unknown as CommandAndAiInteractionsDependencies);
    const edit = handler('click', '[data-action="edit-command-setting"]'),
      row = (commandId: string) => ({ closest: () => ({ dataset: { commandId } }) }) as unknown as Element;
    edit(new Event('click'), row('demo-check'));
    expect(editing.value).toBe('demo-check');
    expect(showPopover).toHaveBeenCalledTimes(1);
    // Switch projects: the previous project's row is still rendered and clicked.
    current = { id: 'other' };
    editing.value = undefined;
    edit(new Event('click'), row('demo-check'));
    expect(editing.value).toBeUndefined();
    expect(showPopover).toHaveBeenCalledTimes(1);
    // The new project's own row opens normally, and no project at all opens nothing.
    edit(new Event('click'), row('other-check'));
    expect(editing.value).toBe('other-check');
    expect(showPopover).toHaveBeenCalledTimes(2);
    current = undefined;
    editing.value = undefined;
    edit(new Event('click'), row('other-check'));
    expect(editing.value).toBeUndefined();
    expect(showPopover).toHaveBeenCalledTimes(2);
  });

  it('opens statistics only while the opener feature is on, without switching tabs otherwise (HS2-CB0QBX)', () => {
    const statsProjectId = signal<string | undefined>('stale'),
      setShellMode = vi.fn(),
      selectProjectTab = vi.fn();
    const dispose = wireNavigationAndTabInteractions({
      project: () => ({ id: 'one' }),
      statsProjectId,
      setShellMode,
      selectProjectTab,
    } as unknown as NavigationAndTabInteractionsDependencies);
    const open = handler('click', NAVIGATION_AND_TABS_ACTIONS.openProjectStats.selector);
    try {
      featureSettings.value = featureSettingsView({ 'project-stats': false, 'cross-project-stats': false });
      for (const projectId of ['two', 'all']) open(new Event('click'), target({ projectId }));
      expect(selectProjectTab).not.toHaveBeenCalled();
      expect(setShellMode).not.toHaveBeenCalled();
      expect(statsProjectId.value).toBe('stale');
      // Project statistics on: another project's opener selects its tab, then opens its statistics.
      featureSettings.value = featureSettingsView({ 'project-stats': true, 'cross-project-stats': false });
      open(new Event('click'), target({ projectId: 'two' }));
      expect(selectProjectTab).toHaveBeenCalledWith('two');
      expect(statsProjectId.value).toBe('two');
      open(new Event('click'), target({ projectId: 'all' }));
      expect(setShellMode).toHaveBeenCalledTimes(1);
      // Cross-project stats on: All projects opens it; the current project's opener does not.
      featureSettings.value = featureSettingsView({ 'project-stats': false, 'cross-project-stats': true });
      open(new Event('click'), target({ projectId: 'all' }));
      expect(statsProjectId.value).toBeUndefined();
      expect(setShellMode).toHaveBeenCalledTimes(2);
      open(new Event('click'), target({}));
      expect(setShellMode).toHaveBeenCalledTimes(2);
      expect(selectProjectTab).toHaveBeenCalledTimes(1);
    } finally {
      resetFeatureSettings();
      dispose();
    }
  });

  it('synchronizes repeated Kerf project dialog close requests through the original signals', () => {
    const opened = signal(true),
      recovery = signal<ProjectLifecycleInteractionsDependencies['unhealthyServerRecovery']['value']>({
        store: '/store',
        expected: { pid: 7, url: 'http://localhost', started_at: '' },
      });
    wireProjectLifecycleInteractions({
      projectDialogOpen: opened,
      unhealthyServerRecovery: recovery,
    } as ProjectLifecycleInteractionsDependencies);
    const hide = handler('kui-request-close', '[data-project-dialog]');
    hide(new Event('kui-request-close'), target({}));
    expect(opened.value).toBe(false);
    expect(recovery.value).toBeUndefined();
    opened.value = true;
    recovery.value = { store: '/new-store', expected: { pid: 8, url: 'http://localhost', started_at: '' } };
    hide(new Event('kui-request-close'), target({}));
    expect(opened.value).toBe(false);
    expect(recovery.value).toBeUndefined();
  });
  it('reloads into a newer client only through the flush path, and dismisses by build pair (HS2-KPJWBK)', async () => {
    const { clientUpdateNoticeDismissed, hostClientBuild } = await import('../client-update-notice');
    const reloadForClientUpdate = vi.fn(() => Promise.resolve());
    wireProjectLifecycleInteractions({ reloadForClientUpdate } as unknown as ProjectLifecycleInteractionsDependencies);
    const reload = handler('click', '[data-action="reload-for-client-update"]');
    reload(new Event('click'), target({}));
    reload(new Event('click'), target({}));
    expect(reloadForClientUpdate).toHaveBeenCalledTimes(2);
    // Dismissal records the loaded/served pair of this page and never reloads.
    const page = document as unknown as { querySelector?: unknown };
    page.querySelector = () => ({ getAttribute: () => 'bundle-loaded' });
    try {
      hostClientBuild.value = 'bundle-served';
      handler('click', '[data-action="dismiss-client-update-notice"]')(new Event('click'), target({}));
      expect(clientUpdateNoticeDismissed.value).toBe('bundle-loaded|bundle-served');
      expect(reloadForClientUpdate).toHaveBeenCalledTimes(2);
    } finally {
      delete page.querySelector;
      hostClientBuild.value = undefined;
      clientUpdateNoticeDismissed.value = undefined;
    }
  });
  it('keeps the saved-view name input separate through a Kerf close request, busy protection, and reset', () => {
    const opened = signal(true),
      busy = signal(false),
      name = signal(''),
      error = signal('Old error');
    const close = vi.fn(() => {
      if (!busy.value) opened.value = false;
    });
    wireViewAndSavedViewInteractions({
      savedViewName: name,
      savedViewError: error,
      savedViewBusy: busy,
      closeSavedViewDialog: close,
    } as unknown as ViewAndSavedViewInteractionsDependencies);
    // The query editor itself is Kerf's model-managed field (HS2-5JXBQY): no app input handler exists for it.
    expect(
      registrations.some(
        (registration) => registration.event === 'input' && registration.selector.includes('saved-view-query'),
      ),
    ).toBe(false);
    const inputName = handler('input', '[name="saved-view-name"]');
    const hide = handler('kui-request-close', '[data-dialog-component="saved-view-dialog"]');
    inputName(new Event('input'), Object.assign(target({}), { value: 'Named later' }));
    // The stale error clears at once; the name publishes on the typing pause or blur (HS2-9CWDSB).
    expect(error.value).toBe('');
    expect(name.value).toBe('');
    handler('focusout', '[name="saved-view-name"]')(new Event('focusout'), target({}));
    expect(name.value).toBe('Named later');
    busy.value = true;
    const prevented = new Event('kui-request-close', { cancelable: true });
    hide(prevented, target({}));
    expect(prevented.defaultPrevented).toBe(true);
    expect(close).not.toHaveBeenCalled();
    expect(opened.value).toBe(true);
    busy.value = false;
    hide(new Event('kui-request-close'), target({}));
    expect(opened.value).toBe(false);
    opened.value = true;
    name.value = '';
    handler('click', '[data-action="cancel-saved-view"]')(new Event('click'), target({}));
    expect(opened.value).toBe(false);
    expect(close).toHaveBeenCalledTimes(2);
  });
  it('HS2-CPBSG9 flips the Workers past-workers choice on each toggle press, and back again', () => {
    const shown = signal<string | undefined>(undefined),
      selectedTicket = signal<unknown>({ qualified_id: 'git:one' }),
      selectedTicketKeys = signal(['git:one']);
    wireViewAndSavedViewInteractions({
      selectedTicket,
      selectedTicketKeys,
      selectedCorruptKey: signal(undefined),
      togglePastWorkers: () => {
        shown.value = togglePastWorkersFor(shown.value, 'project-a');
      },
    } as unknown as ViewAndSavedViewInteractionsDependencies);
    // The toggle sits inside the Workers selection root; pressing it keeps the selected ticket.
    const inside = (selector: string) => ({ closest: (query: string) => (query === selector ? {} : null) });
    const rootClick = new Event('click');
    Object.defineProperty(rootClick, 'target', { value: inside('[data-action="toggle-past-workers"]') });
    handler('click', '[data-ticket-selection-root="true"]')(rootClick, target({}));
    expect(selectedTicket.value).toEqual({ qualified_id: 'git:one' });
    expect(selectedTicketKeys.value).toEqual(['git:one']);
    // Any other click in the root still clears it, as before.
    const elsewhere = new Event('click');
    Object.defineProperty(elsewhere, 'target', { value: inside('[data-other]') });
    handler('click', '[data-ticket-selection-root="true"]')(elsewhere, target({}));
    expect(selectedTicket.value).toBeNull();
    const press = handler('click', '[data-action="toggle-past-workers"]');
    press(new Event('click'), target({}));
    expect(shown.value).toBe('project-a');
    press(new Event('click'), target({}));
    expect(shown.value).toBeUndefined();
    press(new Event('click'), target({}));
    expect(shown.value).toBe('project-a');
  });
});

describe('shortcut capture ownership transitions (HS2-835BZD)', () => {
  function setup(apple: boolean) {
    const capturingShortcutId = signal<string | undefined>(undefined);
    const guidanceRecommendationsOpen = signal(false);
    const guidanceUpdatesOpen = signal(false);
    const keyboardShortcutOverrides = signal<Record<string, ShortcutChord>>({});
    const storage = new Map<string, string>();
    const frames: FrameRequestCallback[] = [];
    const focus = vi.fn();
    vi.stubGlobal('localStorage', {
      setItem: (key: string, value: string) => storage.set(key, value),
      removeItem: (key: string) => storage.delete(key),
    });
    vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => frames.push(callback));
    vi.stubGlobal('CSS', { escape: (value: string) => value });
    Object.assign(document, { querySelector: vi.fn(() => ({ focus })) });
    wireCommandAndAiInteractions({
      capturingShortcutId,
      guidanceRecommendationsOpen,
      guidanceUpdatesOpen,
      keyboardShortcutOverrides,
      appleShortcutPlatform: apple,
      project: () => ({ id: 'project' }),
      setSettingsCategory: vi.fn(),
    } as unknown as CommandAndAiInteractionsDependencies);
    const click = (action: string, dataset: Record<string, string> = {}) =>
      handler('click', `[data-action="${action}"]`)(new Event('click'), target(dataset));
    const press = (id: string, key: string, flags: Partial<KeyboardEvent> = {}) => {
      const event = Object.assign(
        new Event('keydown', { cancelable: true }),
        { key, ctrlKey: false, metaKey: false, altKey: false, shiftKey: false },
        flags,
      );
      handler('keydown', '[data-shortcut-capture]')(event, target({ shortcutCapture: id }));
      return event;
    };
    return {
      capturingShortcutId,
      guidanceRecommendationsOpen,
      guidanceUpdatesOpen,
      keyboardShortcutOverrides,
      storage,
      frames,
      focus,
      click,
      press,
    };
  }

  for (const apple of [true, false]) {
    it(`waits for a real key, commits once, cancels, resets and refills on ${apple ? 'Apple' : 'non-Apple'}`, () => {
      const state = setup(apple),
        { click, press } = state;
      click('edit-shortcut', { shortcutId: 'open-search' });
      expect(press('open-search', 'Control', { ctrlKey: true }).defaultPrevented).toBe(true);
      expect(state.capturingShortcutId.value).toBe('open-search');
      expect(state.storage.size).toBe(0);
      press('open-search', 'k', { ctrlKey: true });
      const committed = { key: 'k', mod: !apple, shift: false, alt: false, ...(apple ? { ctrl: true } : {}) };
      expect(state.keyboardShortcutOverrides.value).toEqual({ 'open-search': committed });
      expect(state.capturingShortcutId.value).toBeUndefined();
      expect(JSON.parse(state.storage.get(KEYBOARD_SHORTCUT_STORAGE_KEY)!)).toEqual({ 'open-search': committed });
      // A stale key repeat cannot overwrite the committed binding after recording ended.
      expect(press('open-search', 'x', { repeat: true }).defaultPrevented).toBe(false);
      click('edit-shortcut', { shortcutId: 'open-search' });
      press('open-search', 'Escape', { ctrlKey: true });
      expect(state.keyboardShortcutOverrides.value).toEqual({ 'open-search': committed });
      click('edit-shortcut', { shortcutId: 'undo' });
      click('cancel-shortcut-capture');
      expect(press('undo', 'z', { ctrlKey: true }).defaultPrevented).toBe(false);
      click('edit-shortcut', { shortcutId: 'undo' });
      press('undo', 'j', { ctrlKey: true, metaKey: true, shiftKey: true, altKey: true });
      expect(Object.keys(state.keyboardShortcutOverrides.value)).toEqual(['open-search', 'undo']);
      click('reset-shortcut', { shortcutId: 'undo' });
      expect(state.keyboardShortcutOverrides.value).toEqual({ 'open-search': committed });
      click('edit-shortcut', { shortcutId: 'open-search' });
      click('reset-all-shortcuts');
      expect(state.capturingShortcutId.value).toBeUndefined();
      expect(state.storage.size).toBe(0);
      expect(state.keyboardShortcutOverrides.value).toEqual({});
      click('edit-shortcut', { shortcutId: 'open-search' });
      press('open-search', 'q', { ctrlKey: true });
      expect(state.keyboardShortcutOverrides.value['open-search']?.key).toBe('q');
    });
  }

  it('rejects superseded, cancelled and non-editable capture owners', () => {
    const state = setup(true),
      { click, press } = state;
    click('edit-shortcut', { shortcutId: 'open-search' });
    click('edit-shortcut', { shortcutId: 'undo' });
    expect(press('open-search', 'k', { ctrlKey: true }).defaultPrevented).toBe(false);
    expect(state.capturingShortcutId.value).toBe('undo');
    click('select-settings-category', { itemId: 'keyboard' });
    expect(state.capturingShortcutId.value).toBe('undo');
    state.guidanceRecommendationsOpen.value = true;
    state.guidanceUpdatesOpen.value = true;
    click('select-settings-category', { itemId: 'appearance' });
    expect(state.guidanceRecommendationsOpen.value).toBe(false);
    expect(state.guidanceUpdatesOpen.value).toBe(false);
    expect(press('undo', 'k', { ctrlKey: true }).defaultPrevented).toBe(false);
    click('edit-shortcut', { shortcutId: 'activate' });
    click('edit-shortcut', { shortcutId: 'unknown' });
    expect(state.capturingShortcutId.value).toBeUndefined();
    expect(state.storage.size).toBe(0);
  });
});

it('closes a project from Project Settings through the same entry point as its tab (HS2-C7GMQN)', () => {
  vi.stubGlobal(
    'MutationObserver',
    class {
      observe() {}
      disconnect() {}
    },
  );
  vi.stubGlobal('customElements', { whenDefined: () => Promise.resolve() });
  Object.assign(document.body, { querySelectorAll: () => [], addEventListener() {}, removeEventListener() {} });
  const requested: string[][] = [];
  let current: Pick<Project, 'id'> | undefined = { id: 'b' };
  wireTerminalInteractions({
    terminalSearchModel: createSearchFieldModel(),
    terminalSearchOpen: signal(false),
    terminalSearchResults: signal(undefined),
    terminalDrawerSelected: signal('grid'),
    terminalBulkInput: signal<TerminalBulkInputState | undefined>(undefined),
    requestProjectClose: (ids: readonly string[]) => {
      requested.push([...ids]);
    },
    project: () => current as Project | undefined,
  } as unknown as TerminalInteractionsDependencies);
  const fromTab = handler('click', '[data-action="close-project-tab"]'),
    fromSettings = handler('click', '[data-action="close-project-from-settings"]');
  fromTab(new Event('click'), {
    closest: () => target({ projectId: 'b' }),
  } as unknown as Element);
  fromSettings(new Event('click'), target({}));
  // Both routes hand the same project to the one close flow (its confirmation, teardown, and queue).
  expect(requested).toEqual([['b'], ['b']]);
  // Repeated, after a project switch, and with no project open.
  current = { id: 'a' };
  fromSettings(new Event('click'), target({}));
  fromSettings(new Event('click'), target({}));
  current = undefined;
  fromSettings(new Event('click'), target({}));
  expect(requested).toEqual([['b'], ['b'], ['a'], ['a']]);
});

it('right-click Close Tab closes an unavailable project among opened ones (HS2-125F0X)', () => {
  vi.stubGlobal(
    'MutationObserver',
    class {
      observe() {}
      disconnect() {}
    },
  );
  vi.stubGlobal('customElements', { whenDefined: () => Promise.resolve() });
  vi.stubGlobal('window', { innerWidth: 1280, innerHeight: 844 });
  Object.assign(document.body, { querySelectorAll: () => [], addEventListener() {}, removeEventListener() {} });
  const requested: string[][] = [],
    menu = signal<AppTabMenuState | undefined>(undefined),
    failures = signal<ProjectRestoreFailure[]>([
      { root: '/work/missing', name: 'missing', error: 'ENOENT' },
      { root: '/work/denied', name: 'denied', error: 'EACCES' },
    ]),
    missing = projectRestoreTabId('/work/missing'),
    denied = projectRestoreTabId('/work/denied');
  wireTerminalInteractions({
    terminalSearchModel: createSearchFieldModel(),
    terminalSearchOpen: signal(false),
    terminalSearchResults: signal(undefined),
    terminalDrawerSelected: signal('grid'),
    terminalBulkInput: signal<TerminalBulkInputState | undefined>(undefined),
    terminalGroups: signal([]),
    appTabContextMenu: menu,
    projects: signal([{ id: 'opened' }]),
    minimizedProjectIds: signal([]),
    projectRestoreFailures: failures,
    requestProjectClose: (ids: readonly string[]) => {
      requested.push([...ids]);
    },
    project: () => ({ id: 'opened' }) as Project,
  } as unknown as TerminalInteractionsDependencies);
  const open = handler('contextmenu', '[data-tab-kind]'),
    act = handler('click', '[data-action="project-tab-context-action"], [data-action="terminal-tab-context-action"]'),
    rightClick = (projectId: string, restoreFailure: boolean) => {
      const event = { type: 'contextmenu', clientX: 40, clientY: 20, altKey: false, preventDefault: vi.fn() };
      open(
        event as unknown as Event,
        target({ tabKind: 'project', projectId, restoreFailure: String(restoreFailure) }),
      );
      expect(event.preventDefault).toHaveBeenCalled();
    };
  // An unavailable tab after an opened one: the menu opens for it, flagged as a failed restore.
  rightClick(denied, true);
  expect(menu.value).toMatchObject({ kind: 'project', id: denied, restoreFailure: true });
  act(new Event('click'), target({ tabAction: 'close' }));
  expect(requested).toEqual([[denied]]);
  expect(menu.value).toBeUndefined();
  // Repeated on the other unavailable tab, then on an opened tab, which keeps its full menu.
  rightClick(missing, true);
  act(new Event('click'), target({ tabAction: 'close' }));
  rightClick('opened', false);
  expect(menu.value).toMatchObject({ id: 'opened', restoreFailure: false });
  act(new Event('click'), target({ tabAction: 'close-all' }));
  expect(requested).toEqual([[denied], [missing], ['opened', missing, denied]]);
  // Once every failure is gone, a stale failure id resolves to nothing but the menu still closes.
  failures.value = [];
  rightClick(denied, true);
  act(new Event('click'), target({ tabAction: 'close' }));
  expect(requested.at(-1)).toEqual([]);
  expect(menu.value).toBeUndefined();
});

it('keeps LAN visibility identities stable on rename and distinct after delete/refill (HS2-76ZR5P)', () => {
  vi.stubGlobal('crypto', { getRandomValues: crypto.getRandomValues.bind(crypto) });
  vi.stubGlobal(
    'MutationObserver',
    class {
      observe() {}
      disconnect() {}
    },
  );
  vi.stubGlobal('customElements', { whenDefined: () => Promise.resolve() });
  Object.assign(document.body, { querySelectorAll: () => [], addEventListener() {}, removeEventListener() {} });
  const state = signal(initialTerminalVisibilityState()),
    prompt = signal<TerminalVisibilityNamePrompt | undefined>({ mode: 'add', value: '' }),
    menu = signal<{ id: string; x: number; y: number } | undefined>(undefined);
  wireTerminalInteractions({
    terminalSearchModel: createSearchFieldModel(),
    terminalSearchOpen: signal(false),
    terminalSearchResults: signal(undefined),
    terminalDrawerSelected: signal('grid'),
    terminalBulkInput: signal<TerminalBulkInputState | undefined>(undefined),
    terminalVisibility: state,
    terminalVisibilityNamePrompt: prompt,
    terminalVisibilityContextMenu: menu,
    terminalVisibilityDialogScope: signal('workspace'),
    persistTerminalVisibility: (next) => {
      state.value = next;
    },
  } as TerminalInteractionsDependencies);
  const submit = handler('submit', '[data-action="submit-terminal-visibility-name"]'),
    form = (value: string) => ({ querySelector: () => ({ value }) }) as unknown as Element;
  submit(new Event('submit'), form('First'));
  const id = state.value.groups.at(-1)!.id;
  prompt.value = { mode: 'rename', groupId: id, value: 'First' };
  submit(new Event('submit'), form('Renamed'));
  expect(state.value.groups.at(-1)).toMatchObject({ id, name: 'Renamed' });
  menu.value = { id, x: 0, y: 0 };
  handler('click', '[data-action="remove-terminal-visibility-group"]')(new Event('click'), target({}));
  expect(state.value.groups.some((group) => group.id === id)).toBe(false);
  prompt.value = { mode: 'add', value: '' };
  submit(new Event('submit'), form('Replacement'));
  expect(state.value.groups.at(-1)!.id).not.toBe(id);
  expect(prompt.value).toBeUndefined();
});

it('keeps LAN annotation IDs distinct across repeated drawing and empty/refill (HS2-76ZR5P)', () => {
  vi.stubGlobal('crypto', { getRandomValues: crypto.getRandomValues.bind(crypto) });
  const annotations = signal<MediaAnnotation[]>([]),
    selected = signal<string | undefined>(undefined),
    markup = signal(true),
    draw = signal(true),
    tool = signal<GalleryAnnotationTool>('rect');
  const bindings = {
    attachmentGalleryMarkup: markup,
    attachmentGalleryVolumeOpen: signal(false),
    attachmentGalleryDrawMode: draw,
    attachmentGalleryTool: tool,
    attachmentGalleryAnnotations: annotations,
    attachmentGallerySelectedAnnotation: selected,
    attachmentGalleryDuration: signal(0),
  } as AttachmentAndGalleryInteractionsDependencies;
  wireAttachmentAndGalleryInteractions(bindings);
  const down = handler('pointerdown', '[data-gallery-annotation-surface="true"]', true),
    surface = {
      dataset: {},
      closest: () => null,
      getBoundingClientRect: () => ({ x: 0, y: 0, left: 0, top: 0, width: 100, height: 100 }),
    } as unknown as Element;
  const pointer = () => Object.assign(new Event('pointerdown'), { clientX: 10, clientY: 20, pointerId: 1 });
  const paint = () => {
    const event = pointer();
    Object.defineProperty(event, 'target', { value: surface });
    down(event, surface);
  };
  paint();
  const first = selected.value;
  paint();
  expect(annotations.value).toHaveLength(2);
  expect(selected.value).not.toBe(first);
  const previous = annotations.value.map((item) => item.id);
  annotations.value = [];
  draw.value = false;
  tool.value = 'select';
  paint();
  expect(annotations.value).toEqual([]);
  draw.value = true;
  tool.value = 'rect';
  paint();
  expect(previous).not.toContain(selected.value);
  expect(bindings.attachmentAnnotationGesture?.annotation.id).toBe(selected.value);
  expect(annotations.value[0]).toMatchObject({ x: 1000, y: 2000, width: 1, height: 1 });
});

it('coalesces annotation-note keystrokes into one model update per pause or blur (HS2-WNMFCY)', () => {
  vi.useFakeTimers();
  try {
    const annotations = signal<MediaAnnotation[]>([
        { id: 'a', x: 0, y: 0, width: 10, height: 10, text: '' },
        { id: 'b', x: 0, y: 0, width: 10, height: 10, text: 'kept' },
      ]),
      selected = signal<string | undefined>('a');
    let writes = 0;
    annotations.subscribe(() => {
      writes += 1;
    });
    writes = 0;
    wireAttachmentAndGalleryInteractions({
      attachmentGalleryMarkup: signal(true),
      attachmentGalleryVolumeOpen: signal(false),
      attachmentGalleryAnnotations: annotations,
      attachmentGallerySelectedAnnotation: selected,
      attachmentGalleryCrop: signal(undefined),
      attachmentGalleryCropMode: signal(false),
    } as unknown as AttachmentAndGalleryInteractionsDependencies);
    const selector = '[data-action="edit-gallery-note"]',
      input = handler('input', selector),
      blur = handler('focusout', selector),
      field = { value: '' } as HTMLTextAreaElement,
      type = (value: string) => {
        field.value = value;
        const event = new Event('input');
        Object.defineProperty(event, 'target', { value: field });
        input(event, field);
      };
    // Rapid typing: ten keystrokes inside the debounce window publish nothing yet.
    for (const text of ['H', 'He', 'Hel', 'Hell', 'Hello', 'Hello ', 'Hello w', 'Hello wo', 'Hello wor', 'Hello world'])
      type(text);
    expect(writes).toBe(0);
    vi.advanceTimersByTime(149);
    expect(writes).toBe(0);
    vi.advanceTimersByTime(1);
    expect(writes).toBe(1);
    expect(annotations.value.map((item) => item.text)).toEqual(['Hello world', 'kept']);
    // Blur mid-debounce publishes the latest draft immediately, exactly once.
    type('Hello world!');
    blur(new Event('focusout'), field);
    expect(writes).toBe(2);
    expect(annotations.value[0]?.text).toBe('Hello world!');
    vi.advanceTimersByTime(500);
    expect(writes).toBe(2);
    // A repeated blur with nothing pending, and an edit with no selection, change nothing.
    blur(new Event('focusout'), field);
    selected.value = undefined;
    type('ignored');
    vi.advanceTimersByTime(500);
    expect(writes).toBe(2);
    // Empty-then-refill: clearing and retyping after a commit settles on the final value.
    selected.value = 'a';
    type('');
    vi.advanceTimersByTime(150);
    type('Again');
    vi.advanceTimersByTime(150);
    expect(writes).toBe(4);
    expect(annotations.value[0]?.text).toBe('Again');
    // Interleaved: a pending draft for one annotation lands before typing targets another.
    type('Again!');
    selected.value = 'b';
    type('kept?');
    expect(annotations.value.map((item) => item.text)).toEqual(['Again!', 'kept']);
    vi.advanceTimersByTime(150);
    expect(annotations.value.map((item) => item.text)).toEqual(['Again!', 'kept?']);
  } finally {
    vi.useRealTimers();
  }
});

describe('keystroke coalescing for re-rendering fields (HS2-9CWDSB)', () => {
  const type = (input: ReturnType<typeof handler>, value: string) => {
    input(new Event('input'), Object.assign(target({}), { value }));
  };
  it('publishes the saved-view name once per pause, flushes on blur and submit, and drops it on cancel', () => {
    vi.useFakeTimers();
    try {
      const name = signal(''),
        error = signal(''),
        save = vi.fn();
      let writes = 0;
      name.subscribe(() => {
        writes += 1;
      });
      writes = 0;
      wireViewAndSavedViewInteractions({
        savedViewName: name,
        savedViewError: error,
        savedViewBusy: signal(false),
        closeSavedViewDialog: vi.fn(),
        saveSavedView: save,
      } as unknown as ViewAndSavedViewInteractionsDependencies);
      const input = handler('input', '[name="saved-view-name"]');
      for (const text of ['R', 'Re', 'Rev', 'Revi', 'Review']) type(input, text);
      vi.advanceTimersByTime(149);
      expect(writes).toBe(0);
      vi.advanceTimersByTime(1);
      expect([writes, name.value]).toEqual([1, 'Review']);
      // Submit mid-debounce publishes the latest name before saving.
      type(input, 'Review queue');
      const submit = new Event('submit', { cancelable: true });
      handler('submit', '[data-action="save-saved-view"]')(submit, target({}));
      expect([writes, name.value]).toEqual([2, 'Review queue']);
      expect(save).toHaveBeenCalledTimes(1);
      vi.advanceTimersByTime(500);
      expect(writes).toBe(2);
      // Cancel discards a pending draft; a later blur has nothing to publish.
      type(input, 'Discarded');
      handler('click', '[data-action="cancel-saved-view"]')(new Event('click'), target({}));
      handler('focusout', '[name="saved-view-name"]')(new Event('focusout'), target({}));
      vi.advanceTimersByTime(500);
      expect([writes, name.value]).toEqual([2, 'Review queue']);
      // Empty-then-refill settles on the final value.
      type(input, '');
      vi.advanceTimersByTime(150);
      type(input, 'Again');
      vi.advanceTimersByTime(150);
      expect([writes, name.value]).toEqual([4, 'Again']);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe('interaction group teardown (HS2-NZT3MT)', () => {
  it('removes every delegated and native listener the wired groups registered, once, newest group first', () => {
    const body = new EventTarget(),
      native = Object.assign(new EventTarget(), { body }),
      add = vi.spyOn(native, 'addEventListener'),
      bodyAdd = vi.spyOn(body, 'addEventListener');
    vi.stubGlobal('document', native);
    const opened = signal(true),
      order: string[] = [],
      spy = (name: string) => () => () => {
        order.push(name);
      };
    const teardown = wireHotSheetInteractions({
      projectLifecycle: () =>
        wireProjectLifecycleInteractions({
          projectDialogOpen: opened,
          unhealthyServerRecovery: signal(undefined),
        } as unknown as ProjectLifecycleInteractionsDependencies),
      repository: () => wireRepositoryInteractions({} as RepositoryInteractionsDependencies),
      navigationAndTabs: spy('navigationAndTabs'),
      terminals: spy('terminals'),
      ticketSelection: spy('ticketSelection'),
      viewsAndSavedViews: () => wireViewAndSavedViewInteractions({} as ViewAndSavedViewInteractionsDependencies),
      commandsAndAi: spy('commandsAndAi'),
      notificationsAndLinks: spy('notificationsAndLinks'),
      searchAndComposer: spy('searchAndComposer'),
      attachmentsAndGallery: () =>
        wireAttachmentAndGalleryInteractions({
          attachmentGalleryVolumeOpen: signal(false),
        } as unknown as AttachmentAndGalleryInteractionsDependencies),
      inspectorAndEditor: spy('inspectorAndEditor'),
      shellAndGlobal: spy('shellAndGlobal'),
    });
    expect(registrations.length).toBeGreaterThan(50);
    expect(registrations.every((registration) => registration.attached)).toBe(true);
    // The gallery's native document listeners all carry the group's lifetime signal.
    // HS2-HTRFDS: the volume popup's outside-click listener moved into Kerf AnchoredSurface dismissal.
    const signals = add.mock.calls.map(([, , options]) => (options as AddEventListenerOptions).signal);
    const bodySignals = bodyAdd.mock.calls.map(([, , options]) => (options as AddEventListenerOptions).signal);
    // HS2-58BJ0P: the drag modifier keydown/keyup pair joins the gallery's native listeners.
    expect(signals.length).toBe(14);
    expect(bodySignals.length).toBe(7);
    expect(signals.every((item) => item && !item.aborted)).toBe(true);
    expect(bodySignals.every((item) => item && !item.aborted)).toBe(true);

    // Before teardown the delegated project-dialog dismissal reaches its handler.
    dispatchDelegated(new Event('kui-request-close'), '[data-project-dialog]', target({}));
    expect(opened.value).toBe(false);

    teardown();
    expect(registrations.some((registration) => registration.attached)).toBe(false);
    expect(signals.every((item) => item!.aborted)).toBe(true);
    expect(bodySignals.every((item) => item!.aborted)).toBe(true);
    expect(order).toEqual([
      'shellAndGlobal',
      'inspectorAndEditor',
      'searchAndComposer',
      'notificationsAndLinks',
      'commandsAndAi',
      'ticketSelection',
      'terminals',
      'navigationAndTabs',
    ]);
    // An event dispatched after teardown no longer reaches the handler.
    opened.value = true;
    dispatchDelegated(new Event('kui-request-close'), '[data-project-dialog]', target({}));
    expect(opened.value).toBe(true);

    // Repeating the teardown is a no-op rather than a second removal pass.
    teardown();
    expect(order).toHaveLength(8);
  });

  it('aborts native listeners so events dispatched after disposal no longer reach them', () => {
    const lifetime = createScope(),
      root = new EventTarget(),
      handle = vi.fn(),
      dispose = vi.fn();
    const signal = lifetime.signal;
    root.addEventListener('pointerup', handle, { signal });
    expect(lifetime.add(dispose)).toBe(dispose);
    root.dispatchEvent(new Event('pointerup'));
    expect(handle).toHaveBeenCalledTimes(1);
    // Groups return the bound `dispose` itself as their teardown.
    // Kerf implements dispose as a closure but types it as a method (KF-9AH3G8).

    const teardown = lifetime.dispose;
    teardown();
    root.dispatchEvent(new Event('pointerup'));
    expect(handle).toHaveBeenCalledTimes(1);
    expect(dispose).toHaveBeenCalledTimes(1);
    expect(signal.aborted).toBe(true);
    teardown();
    expect(dispose).toHaveBeenCalledTimes(1);
  });
});

describe('HS2-H0YBEE tag chips save as discrete edits', () => {
  it('saves a removed or added tag at once, with the pre-change tags left for undo, and nothing to flush', () => {
    const ticket = { qualified_id: 'local:01T', slug: 'HS-1', tags: ['client', 'bug'] } as unknown as FullTicket;
    const selectedTicket = signal<FullTicket | null>(ticket);
    const updateSelectedTracked = vi.fn(() => Promise.resolve(true));
    const dispose = wireInspectorAndEditorInteractions({
      selectedTicket,
      linkedReaderStack: signal([]),
      canUpdateSelected: () => true,
      updateSelectedTracked,
      scheduleProjectSessionPersistence: vi.fn(),
      ticketBlockers: { search() {}, close() {}, open: () => false, dispose() {} },
    } as unknown as InspectorAndEditorInteractionsDependencies);
    try {
      handler('click', `[data-action="${TAG_CHIP_REMOVE_ACTION}"]`)(new Event('click'), {
        closest: () => ({ dataset: { itemId: 'client' } }),
      } as unknown as Element);
      // Saved synchronously, not scheduled: a selection change right after cannot cancel it.
      expect(updateSelectedTracked).toHaveBeenCalledTimes(1);
      expect(updateSelectedTracked).toHaveBeenLastCalledWith({ tags: ['bug'] });
      // The save applies the optimistic value; the ticket still holds the tags undo records.
      expect(selectedTicket.value?.tags).toEqual(['client', 'bug']);
      handler(TICKET_TAG_COMBOBOX_COMMIT, INSPECTOR_AND_EDITOR_TARGETS.ticketTagInputField.selector)(
        new CustomEvent(TICKET_TAG_COMBOBOX_COMMIT, { detail: 'urgent' }),
        {} as Element,
      );
      expect(updateSelectedTracked).toHaveBeenCalledTimes(2);
      expect(updateSelectedTracked).toHaveBeenLastCalledWith({ tags: ['client', 'bug', 'urgent'] });
      // Blur with an empty field has nothing left to flush or save.
      handler('focusout', INSPECTOR_AND_EDITOR_TARGETS.ticketTagInputField.selector)(new Event('focusout'), {
        value: '',
      } as unknown as Element);
      expect(updateSelectedTracked).toHaveBeenCalledTimes(2);
    } finally {
      dispose();
    }
  });
});

describe('HS2-NQ1W4Q Timeline tab ownership', () => {
  it('refreshes the selected ticket in the inspector and workspace reader while retaining linked tabs', () => {
    const inspectorTab = signal('info');
    const readerTab = signal('info');
    const linkedReaderStack = signal([{ id: 'linked-reader', activeTab: 'info' }]);
    const refreshTicketUsage = vi.fn();
    const refreshLinkedCodeReview = vi.fn();
    const dispose = wireInspectorAndEditorInteractions({
      inspectorTab,
      readerTab,
      linkedReaderStack,
      refreshTicketUsage,
      refreshLinkedCodeReview,
      scheduleProjectSessionPersistence: vi.fn(),
      ticketBlockers: { search() {}, close() {}, open: () => false, dispose() {} },
    } as unknown as InspectorAndEditorInteractionsDependencies);
    const select = (tabId: string, isReader = false, frameId?: string) =>
      handler('click', INSPECTOR_AND_EDITOR_ACTIONS.setInspectorTab.selector)(new Event('click'), {
        dataset: { tabId },
        closest: (selector: string) => {
          if (selector === '[data-reader-frame-id]') return frameId ? { dataset: { readerFrameId: frameId } } : null;
          return isReader ? {} : null;
        },
      } as unknown as Element);
    try {
      select('timeline');
      expect(inspectorTab.value).toBe('timeline');
      select('info', true);
      select('timeline', true);
      expect(readerTab.value).toBe('timeline');
      select('info', true, 'workspace-reader');
      select('timeline', true, 'workspace-reader');
      expect(readerTab.value).toBe('timeline');
      expect(refreshTicketUsage).toHaveBeenCalledTimes(3);
      select('timeline', true, 'linked-reader');
      expect(linkedReaderStack.value[0]?.activeTab).toBe('timeline');
      expect(refreshTicketUsage).toHaveBeenCalledTimes(3);
      select('code-review', true, 'linked-reader');
      expect(linkedReaderStack.value[0]?.activeTab).toBe('code-review');
      expect(refreshLinkedCodeReview).toHaveBeenCalledWith('linked-reader');
    } finally {
      dispose();
    }
  });
});

describe('HS2-VBFSZJ response input lifecycle', () => {
  it('clears only the successful dismissal owner and fences later input or another project', async () => {
    const request = {
        id: 'request',
        kind: 'feedback_needed',
        text: 'Synthetic request',
        created_at: '',
        edited_at: '',
      } as const,
      scope = { projectId: 'alpha', qualifiedId: 'source:ticket', surface: 'workspace-reader' },
      drafts = createFeedbackResponseDrafts(),
      readerDraft = signal('Local response'),
      editing = signal<string | undefined>(request.id),
      selected = signal({ qualified_id: scope.qualifiedId, notes: [request] } as FullTicket);
    let projectId = 'alpha',
      finish: (ok: boolean) => void = () => {};
    const dismissFeedbackRequest = vi.fn(
      () =>
        new Promise<boolean>((resolve) => {
          finish = resolve;
        }),
    );
    const dispose = wireInspectorAndEditorInteractions({
      project: () => ({ id: projectId }),
      selectedTicket: selected,
      linkedReaderFrame: () => undefined,
      linkedReaderStack: signal([]),
      readerOpen: signal(true),
      feedbackResponseDrafts: drafts,
      // HS2-CHH28E: the wiring disposes the blocker dialog controller with its lifetime.
      ticketBlockers: { search() {}, close() {}, open: () => false, dispose() {} },
      readerEditingNoteId: editing,
      readerNoteDraft: readerDraft,
      noteDraft: signal(''),
      readerInlineFeedbackReplies: signal({}),
      readerFeedbackChoiceSelections: signal({}),
      readerFeedbackChoiceAnchors: new Map(),
      dismissFeedbackRequest,
    } as unknown as InspectorAndEditorInteractionsDependencies);
    const click = () =>
      handler('click', INSPECTOR_AND_EDITOR_ACTIONS.dismissFeedback.selector)(
        new Event('click'),
        target({ noteId: request.id }),
      );
    try {
      const owner = drafts.begin(scope, request, readerDraft.value);
      click();
      finish(false);
      await Promise.resolve();
      expect(drafts.get(scope)).toBe(owner);
      expect(readerDraft.value).toBe('Local response');
      click();
      finish(true);
      await Promise.resolve();
      expect(drafts.get(scope)).toBeUndefined();
      expect(editing.value).toBeUndefined();
      expect(readerDraft.value).toBe('');
      // No owner at click time must not grant permission to clear one created while waiting.
      click();
      const newer = drafts.begin(scope, request, 'New response');
      editing.value = request.id;
      readerDraft.value = 'New response';
      finish(true);
      await Promise.resolve();
      expect(drafts.get(scope)).toBe(newer);
      expect(readerDraft.value).toBe('New response');
      click();
      const edited = drafts.touch(newer, 'Further input');
      readerDraft.value = 'Further input';
      finish(true);
      await Promise.resolve();
      expect(drafts.get(scope)).toBe(edited);
      expect(readerDraft.value).toBe('Further input');
      drafts.retain([]);
      editing.value = undefined;
      click();
      projectId = 'beta';
      selected.value = { ...selected.value, qualified_id: 'other:ticket' };
      editing.value = request.id;
      readerDraft.value = 'Another project draft';
      finish(true);
      await Promise.resolve();
      expect(editing.value).toBe(request.id);
      expect(readerDraft.value).toBe('Another project draft');
    } finally {
      dispose();
    }
  });
  it('coalesces note metadata typing into its dialog draft, landing it before save and dropping it on close (HS2-VX4PW6)', () => {
    vi.useFakeTimers();
    const calls: string[] = [],
      changeNoteMetadataDraft = vi.fn((mode: string, value: string) => calls.push(`${mode}:${value}`)),
      saveNoteMetadata = vi.fn(() => {
        calls.push('save');
        return Promise.resolve();
      }),
      dismissNoteMetadata = vi.fn(() => calls.push('dismiss'));
    const dispose = wireInspectorAndEditorInteractions({
      linkedReaderStack: signal([]),
      ticketBlockers: { search() {}, close() {}, open: () => false, dispose() {} },
      changeNoteMetadataDraft,
      saveNoteMetadata,
      dismissNoteMetadata,
    } as unknown as InspectorAndEditorInteractionsDependencies);
    const field = (value: string) => ({ value }) as unknown as Element,
      summary = handler('input', '[name="note-metadata-summary"]'),
      confidence = handler('input', '[name="note-metadata-confidence"]'),
      leave = registrations.find(
        (item) => item.event === 'focusout' && item.selector.includes('note-metadata-summary'),
      )!.handle;
    try {
      for (const value of ['S', 'Sh', 'Short']) summary(new Event('input'), field(value));
      vi.advanceTimersByTime(149);
      expect(calls).toEqual([]);
      vi.advanceTimersByTime(1);
      expect(calls).toEqual(['summary:Short']);
      // Save lands the typed text first; focus loss lands it too.
      summary(new Event('input'), field('Short summary'));
      handler('submit', '[data-action="save-note-metadata"]')({ preventDefault() {} } as Event, target({}));
      confidence(new Event('input'), field('8'));
      leave(new Event('focusout'), target({}));
      // Cancel and the dialog's own close request drop a pending draft.
      confidence(new Event('input'), field('85'));
      handler('click', '[data-action="cancel-note-metadata"]')(new Event('click'), target({}));
      confidence(new Event('input'), field('86'));
      const dialog = target({});
      handler('kui-request-close', '[data-dialog-component="note-metadata-dialog"]')(
        { composedPath: () => [dialog] } as unknown as Event,
        dialog,
      );
      vi.advanceTimersByTime(500);
      flushDraftInputs();
      expect(calls).toEqual(['summary:Short', 'summary:Short summary', 'save', 'confidence:8', 'dismiss', 'dismiss']);
    } finally {
      dispose();
      vi.useRealTimers();
    }
  });
  it('coalesces the desktop remote draft until focus loss or submit, and drops it on cancel (HS2-VX4PW6)', () => {
    vi.useFakeTimers();
    const calls: string[] = [],
      form = { id: 'remote-form' } as unknown as HTMLFormElement,
      deps = {
        updateDesktopRemoteDraft: vi.fn(() => calls.push('draft')),
        beginDesktopRemotePair: vi.fn(() => {
          calls.push('pair');
          return Promise.resolve();
        }),
        cancelDesktopRemoteForm: vi.fn(() => calls.push('cancel')),
        closeDesktopRemoteDialog: vi.fn(() => calls.push('close')),
      };
    wireProjectLifecycleInteractions(deps as unknown as ProjectLifecycleInteractionsDependencies);
    const field = { closest: () => form } as unknown as Element,
      input = handler('input', '[data-desktop-remote-draft-field="true"]');
    for (let key = 0; key < 4; key += 1) input(new Event('input'), field);
    expect(calls).toEqual([]);
    vi.advanceTimersByTime(150);
    expect(calls).toEqual(['draft']);
    input(new Event('input'), field);
    handler('focusout', '[data-desktop-remote-draft-field="true"]')(new Event('focusout'), field);
    input(new Event('input'), field);
    handler('submit', '[data-action="begin-desktop-remote-pair"]')({ preventDefault() {} } as Event, form);
    input(new Event('input'), field);
    handler('click', '[data-action="cancel-desktop-remote-form"]')(new Event('click'), target({}));
    input(new Event('input'), field);
    handler('kui-request-close', '[data-desktop-remote-dialog]')(new Event('kui-request-close'), target({}));
    vi.advanceTimersByTime(500);
    flushDraftInputs();
    expect(calls).toEqual(['draft', 'draft', 'draft', 'pair', 'cancel', 'close']);
    expect(deps.updateDesktopRemoteDraft).toHaveBeenCalledWith(form);
    vi.useRealTimers();
  });
  it('publishes queued general text after inline metadata changes but refuses a closed/reopened owner', () => {
    vi.useFakeTimers();
    const request = { id: 'request', kind: 'feedback_needed', text: 'Synthetic request' } as const,
      scope = { projectId: 'alpha', qualifiedId: 'source:ticket', surface: 'workspace-reader' },
      drafts = createFeedbackResponseDrafts(),
      readerDraft = signal(''),
      editing = signal<string | undefined>(undefined);
    const dispose = wireInspectorAndEditorInteractions({
      project: () => ({ id: 'alpha' }),
      selectedTicket: signal({ qualified_id: scope.qualifiedId, notes: [request] } as FullTicket),
      linkedReaderFrame: () => undefined,
      linkedReaderStack: signal([]),
      feedbackResponseDrafts: drafts,
      // HS2-CHH28E: the wiring disposes the blocker dialog controller with its lifetime.
      ticketBlockers: { search() {}, close() {}, open: () => false, dispose() {} },
      readerEditingNoteId: editing,
      readerNoteDraft: readerDraft,
      noteDraft: signal(''),
      readerInlineFeedbackReplies: signal({ request: [{ offset: 0, text: '' }] }),
      scheduleProjectSessionPersistence: vi.fn(),
    } as unknown as InspectorAndEditorInteractionsDependencies);
    const field = (value: string, inline = false) =>
      ({
        isConnected: true,
        value,
        dataset: { noteId: request.id, noteResponse: 'true', ...(inline ? { offset: '0' } : {}) },
        closest: (selector: string) => (selector.split(', ').includes('[data-component="ticket-reader"]') ? {} : null),
      }) as unknown as HTMLTextAreaElement;
    const generalInput = handler('input', '[name="note-body"]'),
      inlineInput = handler('input', '[name="inline-feedback-response"]');
    try {
      generalInput(new Event('input'), field('Pending general response'));
      const queued = drafts.get(scope)!;
      inlineInput(new Event('input'), field('An inline response', true));
      expect(drafts.get(scope)).not.toBe(queued);
      expect(readerDraft.value).toBe('');
      vi.advanceTimersByTime(150);
      expect(readerDraft.value).toBe('Pending general response');
      // A new lifecycle with the same project/ticket/request must not accept a prior input callback.
      generalInput(new Event('input'), field('Obsolete pending text'));
      drafts.retain([]);
      const reopened = drafts.begin(scope, { ...request, created_at: '', edited_at: '' }, 'New owner response');
      readerDraft.value = 'New owner response';
      flushDraftInputs();
      expect(readerDraft.value).toBe('New owner response');
      expect(drafts.get(scope)).toBe(reopened);
    } finally {
      flushDraftInputs();
      dispose();
      vi.useRealTimers();
    }
  });
  it('keeps the existing description response as a regular append without note response authority', async () => {
    vi.useFakeTimers();
    const request = {
        id: 'request',
        kind: 'feedback_needed',
        text: 'Synthetic request',
        created_at: '',
        edited_at: '',
      } as const,
      scope = { projectId: 'alpha', qualifiedId: 'source:ticket', surface: 'workspace-reader' },
      drafts = createFeedbackResponseDrafts(),
      readerDraft = signal(''),
      updateSelected = vi.fn(async () => true);
    const dispose = wireInspectorAndEditorInteractions({
      project: () => ({ id: 'alpha' }),
      selectedTicket: signal({
        qualified_id: scope.qualifiedId,
        details: 'FEEDBACK NEEDED: synthetic description.',
        notes: [request],
      } as FullTicket),
      linkedReaderFrame: () => undefined,
      linkedReaderStack: signal([]),
      feedbackResponseDrafts: drafts,
      // HS2-CHH28E: the wiring disposes the blocker dialog controller with its lifetime.
      ticketBlockers: { search() {}, close() {}, open: () => false, dispose() {} },
      readerEditingNoteId: signal<string | undefined>(undefined),
      readerNoteDraft: readerDraft,
      noteDraft: signal(''),
      readerInlineFeedbackReplies: signal({}),
      readerNoteAutosave: { flush: vi.fn(async () => true) },
      readerFeedbackChoiceSelections: signal({}),
      readerFeedbackChoiceAnchors: new Map(),
      updateSelected,
      scheduleProjectSessionPersistence: vi.fn(),
    } as unknown as InspectorAndEditorInteractionsDependencies);
    const field = (id: string, value: string) =>
      ({
        isConnected: true,
        value,
        dataset: { noteId: id, noteResponse: 'true' },
        closest: (selector: string) => (selector.split(', ').includes('[data-component="ticket-reader"]') ? {} : null),
      }) as unknown as HTMLTextAreaElement;
    try {
      const input = handler('input', '[name="note-body"]');
      input(new Event('input'), field(request.id, 'Earlier note response'));
      flushDraftInputs();
      expect(drafts.get(scope)?.request.id).toBe(request.id);
      input(new Event('input'), field(DETAILS_FEEDBACK_ID, 'A description response'));
      vi.advanceTimersByTime(150);
      expect(readerDraft.value).toBe('A description response');
      expect(drafts.get(scope)).toBeUndefined();
      handler('focusout', '[name="note-body"]')(
        new Event('focusout'),
        field(DETAILS_FEEDBACK_ID, 'A description response'),
      );
      await Promise.resolve();
      expect(readerDraft.value).toBe('A description response');
      handler('click', INSPECTOR_AND_EDITOR_ACTIONS.saveNoteEdit.selector)(
        new Event('click'),
        field(DETAILS_FEEDBACK_ID, 'A description response'),
      );
      expect(updateSelected).toHaveBeenCalledWith({ note: 'A description response', note_kind: 'regular' });
      await Promise.resolve();
    } finally {
      flushDraftInputs();
      dispose();
      vi.useRealTimers();
    }
  });
});

describe('HS2-K7CZR2 group-owned page listeners', () => {
  it('disconnects overlay wiring and clears the open terminal editor on teardown (HS2-HT9ESB)', () => {
    const observers: Array<{ observing: boolean }> = [];
    vi.stubGlobal(
      'MutationObserver',
      class {
        readonly state = { observing: false };
        constructor() {
          observers.push(this.state);
        }
        observe() {
          this.state.observing = true;
        }
        disconnect() {
          this.state.observing = false;
        }
      },
    );
    vi.stubGlobal('customElements', { whenDefined: () => Promise.resolve() });
    const attached = new Map<string, number>(),
      key = (type: string, capture?: boolean | AddEventListenerOptions) =>
        `${type}:${String(typeof capture === 'object' ? Boolean(capture.capture) : Boolean(capture))}`;
    Object.assign(document.body, {
      querySelectorAll: () => [],
      addEventListener: (type: string, _listener: unknown, capture?: boolean) => {
        attached.set(key(type, capture), (attached.get(key(type, capture)) ?? 0) + 1);
      },
      removeEventListener: (type: string, _listener: unknown, capture?: boolean) => {
        attached.set(key(type, capture), (attached.get(key(type, capture)) ?? 0) - 1);
      },
    });
    const terminalBulkInput = signal<TerminalBulkInputState | undefined>(undefined);
    const dependencies = {
      terminalSearchModel: createSearchFieldModel(),
      terminalSearchOpen: signal(false),
      terminalSearchResults: signal(undefined),
      terminalDrawerSelected: signal('grid'),
      terminalBulkInput,
    } as unknown as TerminalInteractionsDependencies;
    // Wire, tear down, and wire again: each generation owns exactly one observer and listener set.
    for (let generation = 1; generation <= 2; generation += 1) {
      terminalBulkInput.value = { open: true, title: 'Synthetic terminal', text: 'synthetic text', savedText: '' };
      const dispose = wireTerminalInteractions(dependencies);
      expect(observers).toHaveLength(generation);
      expect(observers.at(-1)!.observing).toBe(true);
      for (const type of ['keydown:true', 'cancel:true', 'close:true', 'focusout:true', 'wa-show:false'])
        expect(attached.get(type), type).toBe(1);
      dispose();
      expect(terminalBulkInput.value).toBeUndefined();
      expect(observers.every((observer) => !observer.observing)).toBe(true);
      expect([...attached.values()].every((count) => count === 0)).toBe(true);
    }
  });

  it('routes advisory and note-delivery actions through their specs and detaches them on teardown', () => {
    const calls: unknown[][] = [],
      dependencies = {
        selectedProjectId: signal('a'),
        handleAdvisoryAction: (action: string) => {
          calls.push(['advisory', action]);
          return Promise.resolve();
        },
        chooseFeedbackSession: (ticketId: string, connectionId: string) => {
          calls.push(['choose', ticketId, connectionId]);
          return Promise.resolve();
        },
        dismissFeedbackDelivery: () => calls.push(['dismiss']),
        startFeedbackSession: () => calls.push(['start']),
      } as unknown as NotificationAndLinkInteractionsDependencies;
    const click = (spec: { selector: string }, dataset: Record<string, string> = {}) => {
      dispatchDelegated(new Event('click'), spec.selector, target(dataset));
    };
    const dispose = wireNotificationAndLinkInteractions(dependencies);
    const actions = NOTIFICATIONS_AND_LINKS_ACTIONS;
    click(actions.advisoryClaim);
    click(actions.advisoryRenew);
    click(actions.advisoryRelease);
    click(actions.advisoryRefresh);
    click(actions.chooseFeedbackSession, { ticketId: 't1', connectionId: 'c1' });
    // A choice without its connection is ignored rather than sent half-addressed.
    click(actions.chooseFeedbackSession, { ticketId: 't1' });
    click(actions.dismissFeedbackDelivery);
    click(actions.startFeedbackSession);
    expect(calls).toEqual([
      ['advisory', 'advisory-claim'],
      ['advisory', 'advisory-renew'],
      ['advisory', 'advisory-release'],
      ['advisory', 'advisory-refresh'],
      ['choose', 't1', 'c1'],
      ['dismiss'],
      ['start'],
    ]);
    for (const spec of [actions.advisoryClaim, actions.chooseFeedbackSession, actions.startFeedbackSession])
      expect(handler('click', spec.selector)).toBeTypeOf('function');
    dispose();
    calls.length = 0;
    click(actions.advisoryClaim);
    click(actions.chooseFeedbackSession, { ticketId: 't1', connectionId: 'c1' });
    click(actions.dismissFeedbackDelivery);
    click(actions.startFeedbackSession);
    expect(calls).toEqual([]);
  });
});
