import { createSearchFieldModel } from '@kerfjs/ui/search-field-model';
import { effect, type Signal, signal } from 'kerfjs';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { ConversationState } from '../ai-conversation';
import {
  Api,
  ApiHttpError,
  type CommandDefinition,
  type FullTicket,
  type RepositoryFile,
  type ToolConnection,
} from '../api';
import { setRememberedPermissionPreview } from '../components/permission-request-card';
import { permissionRulesPage, type PermissionRulesSurface } from '../components/permission-rules-menu';
import type { ProjectTabBarMode } from '../components/project-tab-bar';
import type { MobileMagnifiedTerminal, TerminalDashboardGroup } from '../components/terminal-dashboard';
import { createConfirmation } from '../confirmation';
import type { ConversationExportOpenResult } from '../conversation-export';
import type { Project } from '../interactions/types';
import { INACTIVE_MOBILE_TERMINAL_FOCUS } from '../mobile-terminal-focus';
import { type PermissionRule, permissionRuleKey } from '../permission-notifications';
import type { DrawerAIChat } from '../project-drive';
import { serverInFlightCount } from '../server-busy';
import { selectSettingsItem } from '../settings-selection';
import {
  resetSettingsSelections,
  setSettingsSelection,
  settingsPageSelection,
  settingsSelectionOf,
} from '../settings-selection-state';
import { initialTerminalVisibilityState } from '../terminal-visibility';
import { defined } from '../test-defined';
import { DEFAULT_WORKSPACE_PREFERENCES } from '../workspace-preferences';
import { createAiConfigurationController } from './ai-configuration';
import { createCommandsController } from './commands';
import { createConversationArchiveController } from './conversation-archive';
import { createGalleryController } from './gallery';
import { createPermissionsController } from './permissions';
import { createRepositoryController } from './repository';
import { createTerminalPresentation } from './terminal-presentation';

/** The selected answers of a remembered answers surface (HS2-KEMJYW). */
function answerKeys(projectId: string, surface: PermissionRulesSurface = 'dialog'): readonly string[] {
  return settingsSelectionOf(projectId, permissionRulesPage(surface)).ids;
}

/** A click on a remembered answer through the shared settings selection model (HS2-KEMJYW). */
function clickAnswer(
  owner: ReturnType<typeof createPermissionsController>,
  projectId: string,
  key: string,
  modifiers: { toggle: boolean; range: boolean },
  surface: PermissionRulesSurface = 'dialog',
) {
  owner.selectPermissionRules(
    projectId,
    surface,
    selectSettingsItem(
      settingsSelectionOf(projectId, permissionRulesPage(surface)),
      owner.permissionRuleItems(projectId, surface),
      key,
      { metaKey: modifiers.toggle, ctrlKey: false, shiftKey: modifiers.range },
      true,
    ),
  );
}

const project = (id: string): Project => ({
  id,
  name: id,
  root: `/work/${id}`,
  apiPath: `/api/${id}`,
  stores: [],
  compatibility: { kind: 'compatible', revisionMismatch: false, sourceStale: false, canRestartServer: false },
});
const command = (id: string): CommandDefinition => ({ id, title: id, kind: 'shell', command: 'true' });
const json = (value: unknown) => Response.json(value);
function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}
const fetchMock = vi.fn<typeof fetch>();
beforeEach(() => {
  // HS2-KEMJYW: remembered answers keep their selection in the shared settings selection.
  resetSettingsSelections();
  vi.useFakeTimers();
  fetchMock.mockReset();
  vi.stubGlobal('fetch', fetchMock);
  const stored = new Map<string, string>();
  vi.stubGlobal('localStorage', {
    getItem: (key: string) => stored.get(key) ?? null,
    setItem: (key: string, value: string) => stored.set(key, value),
    removeItem: (key: string) => stored.delete(key),
  });
  vi.stubGlobal('document', { querySelector: () => null, querySelectorAll: () => [], dispatchEvent: vi.fn() });
  vi.stubGlobal(
    'requestAnimationFrame',
    vi.fn(() => 1),
  );
  vi.stubGlobal('cancelAnimationFrame', vi.fn());
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe('feature owners retain live state across transitions (HS2-DHYGXJ)', () => {
  it('HS2-QAGSJK migrates a browser choice once and reloads it after site data clears', async () => {
    const choice = { action: 'allow' as const, delayMs: 5_000 },
      key = 'hotsheet.project.a.permission-automation';
    localStorage.setItem(key, JSON.stringify(choice));
    fetchMock
      .mockResolvedValueOnce(json({ configured: false, action: 'off', delayMs: 60_000 }))
      .mockResolvedValueOnce(json({ configured: true, ...choice }))
      .mockResolvedValueOnce(json({ configured: true, ...choice }));
    const owner = createPermissionsController({ projects: signal([project('a')]), selectedProjectId: signal('a') });
    expect(await owner.loadPermissionAutomation(project('a'))).toEqual(choice);
    expect(fetchMock.mock.calls[1]?.[1]?.method).toBe('POST');
    expect(localStorage.getItem(key)).toBeNull();
    // The server remains authoritative when the browser no longer has a key.
    expect(await owner.loadPermissionAutomation(project('a'))).toEqual(choice);
    expect(fetchMock).toHaveBeenCalledTimes(3);
    owner.dispose();
  });

  it('HS2-QAGSJK fails closed and retains a legacy choice when migration cannot save', async () => {
    const key = 'hotsheet.project.a.permission-automation';
    localStorage.setItem(key, JSON.stringify({ action: 'allow', delayMs: 5_000 }));
    fetchMock
      .mockResolvedValueOnce(json({ configured: false, action: 'off', delayMs: 60_000 }))
      .mockRejectedValueOnce(new Error('write failed'));
    const owner = createPermissionsController({ projects: signal([project('a')]), selectedProjectId: signal('a') });
    expect(await owner.loadPermissionAutomation(project('a'))).toEqual({ action: 'off', delayMs: 60_000 });
    expect(localStorage.getItem(key)).not.toBeNull();
    owner.dispose();
  });
  it('HS2-BDW1BN reloads a reset automatic decision, bumps the revision and tells other windows', async () => {
    fetchMock
      .mockResolvedValueOnce(json({ configured: false, action: 'off', delayMs: 60_000 }))
      .mockRejectedValueOnce(new Error('offline'));
    const owner = createPermissionsController({ projects: signal([project('a')]), selectedProjectId: signal('a') });
    owner.permissionAutomationByProject.value = { a: { action: 'allow', delayMs: 5_000 } };
    const revision = owner.permissionRevision.value;
    await owner.reloadPermissionAutomation(project('a'));
    expect(owner.permissionAutomationByProject.value.a).toEqual({ action: 'off', delayMs: 60_000 });
    expect(owner.permissionRevision.value).toBe(revision + 1);
    expect(JSON.parse(localStorage.getItem('hotsheet.permission-automation-revision')!)).toMatchObject({
      projectId: 'a',
    });
    // A failed read keeps the last known choice.
    await owner.reloadPermissionAutomation(project('a'));
    expect(owner.permissionAutomationByProject.value.a).toEqual({ action: 'off', delayMs: 60_000 });
    expect(owner.permissionRevision.value).toBe(revision + 1);
    owner.dispose();
  });
  it('keeps command draft, range selection, validation and delayed autosave isolated by active project', async () => {
    const projects = signal([project('a'), project('b')]),
      selectedProjectId = signal('a');
    const owner = createCommandsController({
      projects,
      selectedProjectId,
      storedWorkspacePreferences: DEFAULT_WORKSPACE_PREFERENCES,
    });
    owner.commandDefinitions.value = [command('one'), command('two'), command('three')];
    owner.setCommandSettingsDraft('a', JSON.stringify(owner.commandDefinitions.value));
    owner.selectCommandRow('a', 'one', {});
    owner.selectCommandRow('a', 'three', { range: true });
    expect(owner.commandSelection('a')).toEqual(['one', 'two', 'three']);
    owner.selectCommandRow('a', 'two', { toggle: true });
    expect(owner.commandSelection('a')).toEqual(['one', 'three']);
    owner.updateCommandSetting('a', 'one', 'kind', 'ai');
    expect(owner.commandSettingsDefinitions('a')[0]).not.toHaveProperty('command');
    await vi.advanceTimersByTimeAsync(600);
    expect(owner.commandSettingsMessage('a')).toBe('one needs an AI prompt.');
    expect(fetchMock).not.toHaveBeenCalled();
    owner.updateCommandSetting('a', 'one', 'prompt', 'Review this project');
    const pending = deferred<Response>();
    fetchMock.mockReturnValueOnce(pending.promise);
    await vi.advanceTimersByTimeAsync(600);
    expect(fetchMock.mock.calls[0]?.[0]).toBe('/api/a/commands');
    selectedProjectId.value = 'b';
    owner.commandDefinitions.value = [command('b-command')];
    owner.setCommandSettingsDraft('b', JSON.stringify([command('b-command')]));
    pending.resolve(json(owner.commandSettingsDefinitions('a')));
    await vi.advanceTimersByTimeAsync(0);
    expect(owner.commandDefinitions.value.map((item) => item.id)).toEqual(['b-command']);
    expect(owner.commandSettingsMessage('a')).toBe('');
    owner.commandSettingsDraftsByProject.value = {};
    expect(owner.commandSettingsDefinitions()).toEqual([command('b-command')]);
    fetchMock.mockImplementation(async (_input, init) => {
      if (typeof init?.body !== 'string') throw new Error('Expected JSON body');
      return json(JSON.parse(init.body));
    });
    owner.updateCommandSetting('b', 'b-command', 'title', 'After replacement');
    await vi.advanceTimersByTimeAsync(600);
    expect(owner.commandDefinitions.value[0]?.title).toBe('After replacement');
    expect(owner.commandSettingsMessage('b')).toBe('');
  });

  it('HS2-8VAEM7 keeps the command selection in the shared settings selection and deletes several at once', () => {
    resetSettingsSelections();
    const owner = createCommandsController({
      projects: signal([project('a'), project('b')]),
      selectedProjectId: signal('a'),
      storedWorkspacePreferences: DEFAULT_WORKSPACE_PREFERENCES,
    });
    owner.commandDefinitions.value = [command('one'), command('two'), command('three'), command('four')];
    owner.setCommandSettingsDraft('a', JSON.stringify(owner.commandDefinitions.value));
    // The shared selection drives the controller, and the controller writes it back.
    setSettingsSelection('a', 'commands', { ids: ['two', 'three'], anchor: 'two' });
    expect(owner.commandSelection('a')).toEqual(['two', 'three']);
    expect(settingsPageSelection('a', 'commands')).toEqual({ noun: 'Commands', count: 2 });
    expect(owner.commandSelection('b')).toEqual([]);
    owner.selectCommandSetting('a', 'one');
    expect(settingsSelectionOf('a', 'commands')).toEqual({ ids: ['one'], anchor: 'one' });

    owner.deleteCommandSettings('a', ['two', 'three']);
    expect(owner.commandSettingsDefinitions('a').map((item) => item.id)).toEqual(['one', 'four']);
    // The command after the first deleted one becomes the selection.
    expect(owner.commandSelection('a')).toEqual(['four']);
    // One id is the single delete; nothing listed changes nothing.
    owner.deleteCommandSettings('a', ['gone', 'also-gone']);
    owner.deleteCommandSettings('a', []);
    expect(owner.commandSettingsDefinitions('a').map((item) => item.id)).toEqual(['one', 'four']);
    owner.deleteCommandSettings('a', ['one']);
    expect(owner.commandSettingsDefinitions('a').map((item) => item.id)).toEqual(['four']);
    resetSettingsSelections();
  });

  it('keeps a pending command save per project and flushes every one on page hide (HS2-25HAK3)', async () => {
    const projects = signal([project('a'), project('b')]),
      selectedProjectId = signal('a');
    const owner = createCommandsController({
      projects,
      selectedProjectId,
      storedWorkspacePreferences: DEFAULT_WORKSPACE_PREFERENCES,
    });
    const saves: Array<{ url: unknown; keepalive: boolean | undefined; ids: string[] }> = [];
    fetchMock.mockImplementation(async (input, init) => {
      if (typeof init?.body !== 'string') throw new Error('Expected JSON body');
      const body = JSON.parse(init.body) as CommandDefinition[];
      saves.push({ url: input, keepalive: init.keepalive, ids: body.map((item) => item.id) });
      return json(body);
    });
    owner.setCommandSettingsDraft('a', JSON.stringify([command('a-one'), command('a-two')]));
    owner.setCommandSettingsDraft('b', JSON.stringify([command('b-one')]));

    // Editing a second project inside the debounce window no longer drops the first one's save.
    owner.deleteCommandSetting('a', 'a-two');
    owner.updateCommandSetting('b', 'b-one', 'title', 'B renamed');
    await vi.advanceTimersByTimeAsync(600);
    expect(saves.map((save) => [save.url, save.keepalive, save.ids])).toEqual([
      ['/api/a/commands', undefined, ['a-one']],
      ['/api/b/commands', undefined, ['b-one']],
    ]);

    // A page hide inside the window saves at once, with keepalive, and nothing fires afterwards.
    saves.length = 0;
    owner.deleteCommandSetting('a', 'a-one');
    owner.flushCommandAutosaves();
    expect(saves).toEqual([{ url: '/api/a/commands', keepalive: true, ids: [] }]);
    await vi.advanceTimersByTimeAsync(600);
    expect(saves).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(0);
    expect(owner.commandSettingsMessage('a')).toBe('');

    // Flushing with nothing pending is a no-op, and later edits debounce normally again.
    owner.flushCommandAutosaves();
    expect(saves).toHaveLength(1);
    owner.updateCommandSetting('b', 'b-one', 'title', 'B again');
    await vi.advanceTimersByTimeAsync(599);
    expect(saves).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(saves.at(-1)).toMatchObject({ url: '/api/b/commands', keepalive: undefined });
  });

  it('persists kept command groups through add, populate, empty, reload, and delete (HS2-EZ5KMC)', async () => {
    const projects = signal([project('a')]),
      selectedProjectId = signal('a');
    const owner = createCommandsController({
      projects,
      selectedProjectId,
      storedWorkspacePreferences: DEFAULT_WORKSPACE_PREFERENCES,
    });
    const groupSaves: unknown[] = [];
    fetchMock.mockImplementation(async (input, init) => {
      if (typeof init?.body !== 'string') throw new Error('Expected JSON body');
      const body: unknown = JSON.parse(init.body);
      if (input === '/api/a/command-groups') groupSaves.push(body);
      return json(body);
    });
    owner.commandDefinitions.value = [command('one')];
    owner.setCommandSettingsDraft('a', JSON.stringify([command('one')]));
    owner.addCommandGroup('a');
    owner.commandGroupDialog.input(' Ideas ');
    owner.commandGroupDialog.submit();
    await vi.advanceTimersByTimeAsync(0);
    expect(owner.commandSettingsExtraGroups('a')).toEqual(['Ideas']);
    expect(groupSaves).toEqual([['Ideas']]);
    // A duplicate name is rejected without another save.
    owner.addCommandGroup('a');
    owner.commandGroupDialog.input(' Ideas ');
    owner.commandGroupDialog.submit();
    expect(owner.commandGroupDialog.state.value?.message).toBe('A group named "Ideas" already exists.');
    expect(groupSaves).toHaveLength(1);
    // Reload: the server's kept groups replace the in-memory list.
    owner.commandSettingsExtraGroupsByProject.value = {};
    owner.loadCommandGroups('a', ['Ideas']);
    expect(owner.commandSettingsExtraGroups('a')).toEqual(['Ideas']);
    // Populating the kept group neither drops nor re-saves it.
    owner.reorderCommandSettings('a', ['one'], { kind: 'group', group: 'Ideas' });
    expect(owner.commandSettingsDefinitions('a')[0]?.group).toBe('Ideas');
    expect(owner.commandSettingsExtraGroups('a')).toEqual(['Ideas']);
    expect(groupSaves).toHaveLength(1);
    // Removing the group's last command keeps the group.
    owner.deleteCommandSetting('a', 'one');
    expect(owner.commandSettingsDefinitions('a')).toEqual([]);
    expect(owner.commandSettingsExtraGroups('a')).toEqual(['Ideas']);
    // An implicitly created group that is emptied is kept and saved too.
    owner.setCommandSettingsDraft('a', JSON.stringify([{ ...command('two'), group: 'Release' }]));
    owner.deleteCommandSetting('a', 'two');
    await vi.advanceTimersByTimeAsync(0);
    expect(owner.commandSettingsExtraGroups('a')).toEqual(['Ideas', 'Release']);
    expect(groupSaves.at(-1)).toEqual(['Ideas', 'Release']);
    // A refresh racing an in-flight group save does not clobber the local edit.
    const pending = deferred<Response>();
    fetchMock.mockReturnValueOnce(pending.promise);
    owner.deleteCommandGroup('a', 'Release');
    owner.loadCommandGroups('a', ['Ideas', 'Release']);
    expect(owner.commandSettingsExtraGroups('a')).toEqual(['Ideas']);
    pending.resolve(json(['Ideas']));
    await vi.advanceTimersByTimeAsync(0);
    owner.loadCommandGroups('a', ['Ideas']);
    expect(owner.commandSettingsExtraGroups('a')).toEqual(['Ideas']);
    // Deleting the last empty group persists an empty list; a failed save reports its error.
    fetchMock.mockRejectedValueOnce(new Error('offline'));
    owner.deleteCommandGroup('a', 'Ideas');
    await vi.advanceTimersByTimeAsync(0);
    expect(owner.commandSettingsExtraGroups('a')).toEqual([]);
    expect(owner.commandSettingsMessage('a')).toBe('offline');
    // A group edit for a project that is no longer open is kept locally without a request.
    const requests = fetchMock.mock.calls.length;
    owner.addCommandGroup('closed');
    owner.commandGroupDialog.input('Later');
    owner.commandGroupDialog.submit();
    await vi.advanceTimersByTimeAsync(0);
    expect(owner.commandSettingsExtraGroups('closed')).toEqual(['Later']);
    expect(fetchMock).toHaveBeenCalledTimes(requests);
  });

  it('HS2-WMZ6Z5 clears only the current group error after retry and preserves unrelated/project messages', async () => {
    const projects = signal([project('a'), project('b')]);
    const owner = createCommandsController({
      projects,
      selectedProjectId: signal('a'),
      storedWorkspacePreferences: DEFAULT_WORKSPACE_PREFERENCES,
    });
    const add = (name: string) => {
      owner.addCommandGroup('a');
      owner.commandGroupDialog.input(name);
      owner.commandGroupDialog.submit();
    };
    fetchMock.mockRejectedValueOnce(new Error('group offline'));
    add('First');
    await vi.advanceTimersByTimeAsync(0);
    expect(owner.commandSettingsMessage('a')).toBe('group offline');
    const held = deferred<Response>();
    fetchMock.mockReturnValueOnce(held.promise);
    add('Second');
    await vi.advanceTimersByTimeAsync(0);
    owner.setCommandSettingsMessage('a', 'newer unrelated error');
    // Even identical text is a newer owner; comparing only strings would wrongly clear it.
    owner.setCommandSettingsMessage('a', 'group offline');
    owner.setCommandSettingsMessage('b', 'other project error');
    held.resolve(json(['First', 'Second']));
    await vi.advanceTimersByTimeAsync(0);
    expect(owner.commandSettingsMessage('a')).toBe('group offline');
    expect(owner.commandSettingsMessage('b')).toBe('other project error');
    fetchMock.mockRejectedValueOnce(new Error('later group failure'));
    add('Third');
    await vi.advanceTimersByTimeAsync(0);
    expect(owner.commandSettingsMessage('a')).toBe('later group failure');
    const earlier = deferred<Response>(),
      latest = deferred<Response>();
    fetchMock.mockReturnValueOnce(earlier.promise).mockReturnValueOnce(latest.promise);
    add('Fourth');
    await vi.advanceTimersByTimeAsync(0);
    add('Fifth');
    earlier.resolve(json(['First', 'Second', 'Third', 'Fourth']));
    await vi.advanceTimersByTimeAsync(0);
    expect(owner.commandSettingsMessage('a')).toBe('later group failure');
    latest.resolve(json(['First', 'Second', 'Third', 'Fourth', 'Fifth']));
    await vi.advanceTimersByTimeAsync(0);
    expect(owner.commandSettingsMessage('a')).toBe('');
    expect(owner.commandSettingsMessage('b')).toBe('other project error');
  });

  it('HS2-WMZ6Z5 does not clear a group error after its project path is replaced', async () => {
    const projects = signal([project('a')]);
    const owner = createCommandsController({
      projects,
      selectedProjectId: signal('a'),
      storedWorkspacePreferences: DEFAULT_WORKSPACE_PREFERENCES,
    });
    const add = (name: string) => {
      owner.addCommandGroup('a');
      owner.commandGroupDialog.input(name);
      owner.commandGroupDialog.submit();
    };
    fetchMock.mockRejectedValueOnce(new Error('owned group failure'));
    add('First');
    await vi.advanceTimersByTimeAsync(0);
    const held = deferred<Response>();
    fetchMock.mockReturnValueOnce(held.promise);
    add('Second');
    await vi.advanceTimersByTimeAsync(0);
    projects.value = [{ ...project('a'), apiPath: '/replacement' }];
    held.resolve(json(['First', 'Second']));
    await vi.advanceTimersByTimeAsync(0);
    expect(owner.commandSettingsMessage('a')).toBe('owned group failure');
  });

  it('HS2-BZKTDC reports loading, then a failed first read, retry, and ready without claiming no commands', () => {
    const owner = createCommandsController({
      projects: signal([project('a'), project('b')]),
      selectedProjectId: signal('a'),
      storedWorkspacePreferences: DEFAULT_WORKSPACE_PREFERENCES,
    });
    expect(owner.commandSettingsLoadState('a')).toBe('loading');
    // A first read that fails is the editor's failed-load state, not a status-line message.
    expect(owner.commandSettingsLoadFailed('a', 'offline')).toBe(true);
    expect(owner.commandSettingsLoadState('a')).toBe('failed');
    expect(owner.commandSettingsLoadError('a')).toBe('offline');
    expect(owner.commandSettingsLoadState('b')).toBe('loading');
    // Retry goes back to loading; a second failure fails again with the newer reason.
    owner.retryCommandSettingsLoad('a');
    expect(owner.commandSettingsLoadState('a')).toBe('loading');
    expect(owner.commandSettingsLoadError('a')).toBeUndefined();
    owner.retryCommandSettingsLoad('a');
    expect(owner.commandSettingsLoadState('a')).toBe('loading');
    expect(owner.commandSettingsLoadFailed('a', 'still offline')).toBe(true);
    expect(owner.commandSettingsLoadError('a')).toBe('still offline');
    // A later read that succeeds (a retry or a change-stream refresh) makes it ready and clears the error.
    owner.loadCommandRevisions('a', 'r1', 'g1');
    expect(owner.commandSettingsLoadState('a')).toBe('ready');
    expect(owner.commandSettingsLoadError('a')).toBeUndefined();
    // After the first load a failure belongs in the status line; the editor stays ready.
    expect(owner.commandSettingsLoadFailed('a', 'refresh failed')).toBe(false);
    expect(owner.commandSettingsLoadState('a')).toBe('ready');
    expect(owner.commandSettingsLoadState('b')).toBe('loading');
  });

  it('rejects stale repository pages after project replacement and permits reset/empty/refill pagination', async () => {
    const active = signal<Project | undefined>(project('a'));
    const owner = createRepositoryController({
      project: () => active.value,
      selectedTicket: signal<FullTicket | null>(null),
      showToast: vi.fn(),
      milestoneListing: () => undefined,
      refreshMilestoneListing: async () => {},
    });
    const pending = deferred<Response>();
    fetchMock.mockReturnValueOnce(pending.promise);
    const first = owner.loadRepositoryDetail('unstaged', true);
    active.value = project('b');
    const file: RepositoryFile = { path: 'b.ts', unstaged: 'modified', untracked: false, conflicted: false };
    fetchMock.mockResolvedValueOnce(json({ items: [file], next_cursor: 1 }));
    await owner.loadRepositoryDetail('unstaged', true);
    pending.resolve(json({ items: [{ ...file, path: 'stale-a.ts' }], next_cursor: null }));
    await first;
    expect(owner.repositoryDetail.value.files.map((item) => item.path)).toEqual(['b.ts']);
    fetchMock.mockResolvedValueOnce(json({ items: [], next_cursor: null }));
    await owner.loadRepositoryDetail('unstaged');
    expect(owner.repositoryDetail.value).toMatchObject({ loaded: true, loading: false, nextCursor: undefined });
    const requests = fetchMock.mock.calls.length;
    await owner.loadRepositoryDetail('unstaged');
    expect(fetchMock).toHaveBeenCalledTimes(requests);
    fetchMock.mockResolvedValueOnce(json({ items: [], next_cursor: null }));
    await owner.loadRepositoryDetail('staged', true);
    expect(owner.repositoryDetail.value.files).toEqual([]);
    fetchMock.mockResolvedValueOnce(json({ items: [file], next_cursor: null }));
    await owner.loadRepositoryDetail('unstaged', true);
    expect(owner.repositoryDetail.value.files).toEqual([file]);
    owner.repositoryFileSelectionAnchor = 'new-anchor';
    expect(owner.repositoryFileSelectionAnchor).toBe('new-anchor');
    active.value = undefined;
    expect(owner.repositoryStatusSurface()).toBeNull();
  });

  it('restores failed optimistic permission decisions and resolves the original project after selection changes', async () => {
    const projects = signal([project('a'), project('b')]),
      selectedProjectId = signal('a');
    const owner = createPermissionsController({ projects, selectedProjectId });
    owner.permissionInbox.reconcile(
      defined(projects.value[0]),
      [{ id: 1, connection: 'c', tool: 'Bash', action: 'npm test' }],
      [],
    );
    const item = defined(owner.pendingPermissions()[0]);
    const pending = deferred<Response>();
    fetchMock.mockReturnValueOnce(pending.promise);
    const first = owner.resolvePermission(item, 'allow', 'once');
    expect(owner.pendingPermissions()).toEqual([]);
    selectedProjectId.value = 'b';
    pending.resolve(Response.json({ error: 'Disconnected' }, { status: 503 }));
    await first;
    expect(owner.pendingPermissions()[0]?.key).toBe('a:1');
    expect(owner.projectPendingPermissions()).toEqual([]);
    expect(String(owner.permissionPopupSurface())).toContain('Disconnected');
    fetchMock.mockResolvedValueOnce(json({ connection: 'c', decision: 'deny', persisted: false }));
    await owner.resolvePermission(item, 'deny', 'once');
    expect(fetchMock.mock.calls.at(-1)?.[0]).toBe('/api/a/permissions/1');
    expect(owner.pendingPermissions()).toEqual([]);
    const history = owner.projectPermissionHistory('a');
    expect(history[0]).toMatchObject({ decision: 'deny' });
    expect(localStorage.getItem('hotsheet.permission-history')).toBe(JSON.stringify(history));
    const reopened = createPermissionsController({ projects, selectedProjectId });
    expect(reopened.projectPermissionHistory('a')).toEqual(history);
    expect(reopened.projectPermissionHistory('b')).toEqual([]);
    reopened.dispose();
    owner.permissionInbox.reconcile(
      defined(projects.value[0]),
      [{ id: 2, connection: 'c', tool: 'Bash', action: 'again' }],
      [],
    );
    expect(owner.permissionCount('a')).toBe(1);
    expect(owner.permissionCount('b')).toBe(0);
  });

  it('resets remembered-answer search and visible rows across project and settings changes (HS2-16XPHH)', () => {
    const projects = signal([project('a'), project('b')]),
      owner = createPermissionsController({ projects, selectedProjectId: signal('a') });
    owner.openPermissionRules('a');
    owner.searchPermissionRules('a', 'Bash');
    expect(owner.permissionRulesDialogFor('a', true)).toEqual({
      projectId: 'a',
      query: 'Bash',
      visibleCount: 100,
      lifetime: 'permanent',
      decision: 'allow',
      confirmingDelete: false,
    });
    expect(answerKeys('a')).toEqual([]);
    expect(owner.permissionRulesDialogFor('b', true)).toBeUndefined();
    expect(owner.permissionRulesDialogFor('a', true)).toBeUndefined();
    owner.openPermissionRules('b');
    expect(owner.permissionRulesDialogFor('b', true)).toEqual({
      projectId: 'b',
      query: '',
      visibleCount: 100,
      lifetime: 'permanent',
      decision: 'allow',
    });
    expect(answerKeys('b')).toEqual([]);
    expect(owner.permissionRulesDialogFor('b', false)).toBeUndefined();
    expect(owner.permissionRulesDialogFor('b', true)).toBeUndefined();
    owner.dispose();
  });

  it('loads 100-row batches and resets visible rows without losing cross-batch selection (HS2-988X4X)', async () => {
    const owner = createPermissionsController({ projects: signal([project('a')]), selectedProjectId: signal('a') });
    const rules = Array.from({ length: 205 }, (_, index) => ({
      project: '/work/a',
      tool: 'Bash',
      action: `hmac-sha256:v2:${'a'.repeat(16)}:${'0'.repeat(56)}${index.toString().padStart(8, '0')}`,
      decision: 'allow',
      scope: 'always',
    }));
    fetchMock.mockResolvedValue(json(rules));
    owner.permissionRules('a');
    for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
    owner.openPermissionRules('a');
    expect(owner.permissionRulesDialogFor('a', true)?.visibleCount).toBe(100);
    owner.loadMorePermissionRules('a');
    expect(owner.permissionRulesDialogFor('a', true)?.visibleCount).toBe(200);
    owner.selectVisiblePermissionRules('a');
    expect(answerKeys('a')).toHaveLength(200);
    owner.searchPermissionRules('a', '00000204');
    expect(owner.permissionRulesDialogFor('a', true)).toMatchObject({ visibleCount: 100 });
    expect(answerKeys('a')).toHaveLength(200);
    owner.searchPermissionRules('a', '');
    owner.loadMorePermissionRules('a');
    owner.loadMorePermissionRules('a');
    expect(owner.permissionRulesDialogFor('a', true)?.visibleCount).toBe(205);
    owner.selectVisiblePermissionRules('a');
    expect(answerKeys('a')).toHaveLength(205);
    owner.dispose();
  });

  function requiredRuleFixtureKey(keys: readonly string[], index: number): string {
    const key = keys.at(index);
    if (key === undefined) throw new Error(`Missing remembered-answer fixture key at index ${index}`);
    return key;
  }

  it('selects loaded rows with plain, additive, and range gestures (HS2-ZVP9CB)', async () => {
    const owner = createPermissionsController({ projects: signal([project('a')]), selectedProjectId: signal('a') });
    const rules = Array.from({ length: 5 }, (_, index) => ({
      project: '/work/a',
      tool: 'Bash',
      action: `hmac-sha256:v2:${'a'.repeat(16)}:${'0'.repeat(56)}${index.toString().padStart(8, '0')}`,
      decision: 'allow',
      scope: 'always',
    }));
    fetchMock.mockResolvedValue(json(rules));
    owner.permissionRules('a');
    for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
    owner.openPermissionRules('a');
    const keys = rules.map(permissionRuleKey).reverse();
    clickAnswer(owner, 'a', requiredRuleFixtureKey(keys, 0), { toggle: false, range: false });
    expect(answerKeys('a')).toEqual([keys[0]]);
    clickAnswer(owner, 'a', requiredRuleFixtureKey(keys, 2), { toggle: true, range: false });
    expect(answerKeys('a')).toEqual([keys[0], keys[2]]);
    // HS2-KEMJYW: the shared model's Shift range runs from the anchor and replaces the selection.
    clickAnswer(owner, 'a', requiredRuleFixtureKey(keys, 4), { toggle: false, range: true });
    expect(answerKeys('a')).toEqual([keys[2], keys[3], keys[4]]);
    clickAnswer(owner, 'a', requiredRuleFixtureKey(keys, 0), { toggle: true, range: false });
    expect(answerKeys('a')).toEqual([keys[0], keys[2], keys[3], keys[4]]);
    clickAnswer(owner, 'a', requiredRuleFixtureKey(keys, 0), { toggle: true, range: false });
    expect(answerKeys('a')).toEqual([keys[2], keys[3], keys[4]]);
    owner.filterPermissionRules('a', { lifetime: 'session' });
    owner.selectVisiblePermissionRules('a');
    expect(settingsSelectionOf('a', permissionRulesPage('dialog'))).toEqual({ ids: [keys[2], keys[3], keys[4]] });
    owner.filterPermissionRules('a', { lifetime: 'permanent' });
    clickAnswer(owner, 'a', requiredRuleFixtureKey(keys, 1), { toggle: false, range: false });
    expect(answerKeys('a')).toEqual([keys[1]]);
    owner.clearPermissionRuleSelection('a');
    expect(answerKeys('a')).toEqual([]);
    owner.dispose();
  });

  it('selects preview rows for one bulk menu and carries them into the dialog (HS2-QFWSEF)', async () => {
    const owner = createPermissionsController({ projects: signal([project('a')]), selectedProjectId: signal('a') });
    const rules = Array.from({ length: 4 }, (_, index) => ({
      project: '/work/a',
      tool: 'Bash',
      action: `hmac-sha256:v2:${'a'.repeat(16)}:${'0'.repeat(56)}${index.toString().padStart(8, '0')}`,
      decision: 'allow',
      scope: 'always',
    }));
    fetchMock.mockResolvedValue(json(rules));
    owner.permissionRules('a');
    for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
    const keys = rules.map(permissionRuleKey).reverse();
    clickAnswer(owner, 'a', requiredRuleFixtureKey(keys, 0), { toggle: false, range: false }, 'preview');
    clickAnswer(owner, 'a', requiredRuleFixtureKey(keys, 2), { toggle: false, range: true }, 'preview');
    expect(answerKeys('a', 'preview')).toEqual(keys.slice(0, 3));
    clickAnswer(owner, 'a', requiredRuleFixtureKey(keys, 0), { toggle: true, range: false }, 'preview');
    expect(answerKeys('a', 'preview')).toEqual(keys.slice(1, 3));
    owner.requestDeleteSelectedPermissionRules('a', true, 'preview');
    expect(owner.permissionRulesPreviewFor('a', true)?.confirmingDelete).toBe(true);
    owner.requestDeleteSelectedPermissionRules('a', false, 'preview');
    owner.openPermissionRules('a');
    expect(answerKeys('a')).toEqual(keys.slice(1, 3));
    expect(owner.permissionRulesPreviewFor('a', true)).toBeUndefined();
    owner.dispose();
  });

  it('copies selected exact actions in newest-first order across preview and dialog (HS2-PMZG5Y)', async () => {
    const owner = createPermissionsController({ projects: signal([project('a')]), selectedProjectId: signal('a') });
    const rules = ['first', 'second', 'third'].map((action) => ({
      project: '/work/a',
      tool: 'Bash',
      action,
      exact_action: action,
      decision: 'allow',
      scope: 'always',
    }));
    fetchMock.mockResolvedValue(json(rules));
    owner.permissionRules('a');
    for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
    const keys = rules.map(permissionRuleKey);
    clickAnswer(owner, 'a', requiredRuleFixtureKey(keys, 0), { toggle: false, range: false }, 'preview');
    clickAnswer(owner, 'a', requiredRuleFixtureKey(keys, 2), { toggle: true, range: false }, 'preview');
    expect(owner.permissionRuleActionsToCopy('a', 'preview')).toBe('third\nfirst');
    expect(owner.permissionRuleActionsToCopy('a', 'preview', requiredRuleFixtureKey(keys, 1))).toBe('second');
    owner.openPermissionRules('a');
    expect(owner.permissionRuleActionsToCopy('a', 'dialog')).toBe('third\nfirst');
    owner.clearPermissionRuleSelection('a');
    expect(owner.permissionRuleActionsToCopy('a', 'dialog')).toBe('');
    owner.dispose();
  });

  it('keeps action expansion independent of selection and resets it across surfaces/projects (HS2-Y8FYVY)', async () => {
    const owner = createPermissionsController({
      projects: signal([project('a'), project('b')]),
      selectedProjectId: signal('a'),
    });
    const rules = ['one', 'two'].map((action) => ({
      project: '/work/a',
      tool: 'Bash',
      action,
      exact_action: action,
      decision: 'allow',
      scope: 'always',
    }));
    fetchMock.mockResolvedValue(json(rules));
    owner.permissionRules('a');
    for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
    const keys = rules.map(permissionRuleKey);
    owner.togglePermissionRuleAction('a', 'missing', 'preview');
    expect(owner.permissionRulesPreviewFor('a', true)).toBeUndefined();
    owner.togglePermissionRuleAction('a', requiredRuleFixtureKey(keys, 0), 'preview');
    expect(owner.permissionRulesPreviewFor('a', true)).toMatchObject({ expandedActions: [keys[0]] });
    expect(answerKeys('a', 'preview')).toEqual([]);
    clickAnswer(owner, 'a', requiredRuleFixtureKey(keys, 1), { toggle: false, range: false }, 'preview');
    expect(owner.permissionRulesPreviewFor('a', true)?.expandedActions).toEqual([keys[0]]);
    owner.togglePermissionRuleAction('a', requiredRuleFixtureKey(keys, 1), 'preview');
    owner.togglePermissionRuleAction('a', requiredRuleFixtureKey(keys, 0), 'preview');
    expect(owner.permissionRulesPreviewFor('a', true)?.expandedActions).toEqual([keys[1]]);
    owner.openPermissionRules('a');
    expect(owner.permissionRulesDialogFor('a', true)).toMatchObject({ expandedActions: [keys[1]] });
    expect(answerKeys('a')).toEqual([keys[1]]);
    owner.searchPermissionRules('a', 'one');
    owner.filterPermissionRules('a', { lifetime: 'session' });
    expect(owner.permissionRulesDialogFor('a', true)?.expandedActions).toEqual([keys[1]]);
    owner.togglePermissionRuleAction('a', requiredRuleFixtureKey(keys, 1));
    expect(owner.permissionRulesDialogFor('a', true)?.expandedActions).toEqual([]);
    owner.closePermissionRules();
    owner.openPermissionRules('a');
    expect(owner.permissionRulesDialogFor('a', true)?.expandedActions).toBeUndefined();
    owner.togglePermissionRuleAction('a', requiredRuleFixtureKey(keys, 0));
    owner.permissionRulesDialogFor('b', true);
    expect(owner.permissionRulesDialogFor('a', true)).toBeUndefined();
    owner.togglePermissionRuleAction('a', requiredRuleFixtureKey(keys, 0), 'preview');
    expect(owner.permissionRulesPreviewFor('a', true)?.expandedActions).toEqual([keys[0]]);
    owner.permissionRulesPreviewFor('a', false);
    expect(owner.permissionRulesPreviewFor('a', true)).toBeUndefined();
    owner.dispose();
  });

  it('keeps a reviewed-match draft across modes and resets cancel/context/removal (HS2-400WZZ)', async () => {
    const owner = createPermissionsController({
      projects: signal([project('a'), project('b')]),
      selectedProjectId: signal('a'),
    });
    const rule: PermissionRule = {
      project: '/work/a',
      tool: 'Bash',
      action: 'opaque-slot',
      exact_action: 'npm test',
      decision: 'allow',
      scope: 'always',
    };
    let rules = [rule];
    fetchMock.mockImplementation(async () => json(rules));
    owner.permissionRules('a');
    for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
    const key = permissionRuleKey(rule);
    owner.openPermissionRuleEditor('a', 'missing');
    expect(owner.permissionRuleEditorFor('a', true)).toBeUndefined();
    owner.openPermissionRuleEditor('a', key);
    expect(owner.permissionRuleEditorFor('a', true)).toMatchObject({
      kind: 'exact',
      expression: 'npm test',
      busy: false,
    });
    owner.changePermissionRuleEditorKind('a', 'template');
    owner.changePermissionRuleEditorExpression('a', 'npm {{token}}');
    owner.changePermissionRuleEditorKind('a', 'exact');
    owner.changePermissionRuleEditorKind('a', 'regex');
    expect(owner.permissionRuleEditorFor('a', true)?.expression).toBe('npm {{token}}');
    owner.changePermissionRuleEditorExpression('a', ' ');
    const calls = fetchMock.mock.calls.length;
    await owner.savePermissionRuleEditor('a');
    expect(fetchMock).toHaveBeenCalledTimes(calls);
    expect(owner.permissionRuleEditorFor('a', true)?.error).toContain('Enter a reviewed pattern');
    owner.changePermissionRuleEditorExpression('a', '^npm test$');
    expect(owner.permissionRuleEditorFor('a', true)?.error).toBeUndefined();
    expect(owner.closePermissionRuleEditor('a')).toBe(true);
    owner.openPermissionRuleEditor('a', key);
    expect(owner.permissionRuleEditorFor('a', true)?.expression).toBe('npm test');
    expect(owner.permissionRuleEditorFor('b', true)).toBeUndefined();
    owner.openPermissionRuleEditor('a', key);
    expect(owner.permissionRuleEditorFor('a', false)).toBeUndefined();
    owner.openPermissionRuleEditor('a', key);
    rules = [];
    owner.permissionRulesChanged('a');
    owner.permissionRules('a');
    for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
    expect(owner.permissionRuleEditorFor('a', true)).toBeUndefined();
    rules = [rule];
    owner.permissionRulesChanged('a');
    owner.permissionRules('a');
    for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
    owner.openPermissionRuleEditor('a', key);
    expect(owner.permissionRuleEditorFor('a', true)?.kind).toBe('exact');
    owner.dispose();
  });

  it('holds a saving match editor, retains rejected drafts, retries, and restores exact matching (HS2-400WZZ)', async () => {
    const owner = createPermissionsController({ projects: signal([project('a')]), selectedProjectId: signal('a') });
    let rules: PermissionRule[] = [
      {
        project: '/work/a',
        tool: 'Bash',
        action: 'opaque-slot',
        exact_action: 'npm test --token=abc',
        decision: 'allow',
        scope: 'always',
      },
    ];
    const pending = deferred<Response>(),
      edits: Array<Record<string, unknown>> = [];
    fetchMock.mockImplementation(async (_url, options) => {
      if (options?.method === 'PATCH') {
        if (typeof options.body !== 'string') throw new Error('Expected a JSON request body');
        const body = JSON.parse(options.body);
        edits.push(body);
        if (edits.length === 1) return pending.promise;
        rules = [
          {
            ...defined(rules[0]),
            action: `hmac-sha256:v2:${'a'.repeat(16)}:${String(edits.length).repeat(64)}`,
            match_type: body.pattern === 'exact' ? 'exact' : body.pattern.kind,
            pattern: body.pattern === 'exact' ? undefined : body.pattern,
          },
        ];
        return new Response(null, { status: 204 });
      }
      return json(rules);
    });
    owner.permissionRules('a');
    for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
    const key = permissionRuleKey(defined(rules[0]));
    owner.openPermissionRuleEditor('a', key);
    owner.changePermissionRuleEditorKind('a', 'regex');
    owner.changePermissionRuleEditorExpression('a', '.*');
    const saving = owner.savePermissionRuleEditor('a');
    expect(owner.permissionRuleEditorFor('a', true)?.busy).toBe(true);
    expect(owner.closePermissionRuleEditor('a')).toBe(false);
    owner.changePermissionRuleEditorKind('a', 'template');
    owner.changePermissionRuleEditorExpression('a', 'ignored');
    owner.openPermissionRuleEditor('a', 'another-slot');
    await owner.savePermissionRuleEditor('a');
    expect(edits).toHaveLength(1);
    expect(owner.permissionRuleEditorFor('a', true)).toMatchObject({ ruleKey: key, kind: 'regex', expression: '.*' });
    pending.resolve(Response.json({ error: 'invalid permission rule change' }, { status: 400 }));
    await saving;
    expect(owner.permissionRuleEditorFor('a', true)).toMatchObject({ expression: '.*', busy: false });
    expect(owner.permissionRuleEditorFor('a', true)?.error).toContain('invalid permission rule change');
    owner.changePermissionRuleEditorExpression('a', '^npm test --token=[A-Za-z]{1,64}$');
    await owner.savePermissionRuleEditor('a');
    expect(owner.permissionRuleEditorFor('a', true)).toBeUndefined();
    expect(edits[1]?.pattern).toEqual({ version: 1, kind: 'regex', expression: '^npm test --token=[A-Za-z]{1,64}$' });
    owner.openPermissionRuleEditor('a', permissionRuleKey(defined(rules[0])));
    expect(owner.permissionRuleEditorFor('a', true)?.kind).toBe('regex');
    owner.changePermissionRuleEditorKind('a', 'exact');
    await owner.savePermissionRuleEditor('a');
    expect(edits[2]?.pattern).toBe('exact');
    expect(owner.permissionRuleEditorFor('a', true)).toBeUndefined();
    owner.dispose();
  });

  it('does not let a late save close another project editor or replace its status (HS2-400WZZ)', async () => {
    const selected = signal('a'),
      owner = createPermissionsController({
        projects: signal([project('a'), project('b')]),
        selectedProjectId: selected,
      });
    const rule = (id: string): PermissionRule => ({
      project: `/work/${id}`,
      tool: 'Bash',
      action: `slot-${id}`,
      exact_action: 'npm test',
      decision: 'allow',
      scope: 'always',
    });
    const pending = deferred<Response>();
    fetchMock.mockImplementation(async (url, options) =>
      options?.method === 'PATCH'
        ? pending.promise
        : json([
            rule(
              (typeof url === 'string' ? url : url instanceof URL ? url.href : url.url).includes('/api/b/') ? 'b' : 'a',
            ),
          ]),
    );
    owner.permissionRules('a');
    owner.permissionRules('b');
    for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
    owner.openPermissionRuleEditor('a', permissionRuleKey(rule('a')));
    const saving = owner.savePermissionRuleEditor('a');
    selected.value = 'b';
    owner.permissionRuleEditorFor('b', true);
    owner.openPermissionRuleEditor('b', permissionRuleKey(rule('b')));
    owner.changePermissionRuleEditorKind('b', 'template');
    owner.changePermissionRuleEditorExpression('b', 'npm {{token}}');
    owner.permissionRulesMessage.value = 'B status';
    pending.resolve(new Response(null, { status: 204 }));
    await saving;
    expect(owner.permissionRuleEditorFor('b', true)).toMatchObject({
      kind: 'template',
      expression: 'npm {{token}}',
      busy: false,
    });
    expect(owner.permissionRulesMessage.value).toBe('B status');
    owner.dispose();
  });

  it('bulk edits mixed remembered answers, retains failures for retry, and confirms deletion (HS2-C057G5)', async () => {
    const owner = createPermissionsController({ projects: signal([project('a')]), selectedProjectId: signal('a') });
    let rules = [
      { project: '/work/a', connection: 'chat', tool: 'Bash', action: 'one', decision: 'allow', scope: 'chat' },
      { project: '/work/a', tool: 'Bash', action: 'two', decision: 'deny', scope: 'session' },
      { project: '/work/a', tool: 'Bash', action: 'three', decision: 'allow', scope: 'always' },
    ];
    let failTwo = true;
    fetchMock.mockImplementation(async (_url, options) => {
      const method = options?.method ?? 'GET';
      if (method === 'GET') return json(rules);
      const body = JSON.parse(options?.body as string) as { action: string; decision?: 'allow' | 'deny' };
      if (body.action === 'two' && failTwo) return Response.json({ error: 'Unavailable' }, { status: 503 });
      if (method === 'DELETE') rules = rules.filter((rule) => rule.action !== body.action);
      if (method === 'PATCH')
        rules = rules.map((rule) => (rule.action === body.action ? { ...rule, decision: body.decision! } : rule));
      return new Response(null, { status: 204 });
    });
    owner.permissionRules('a');
    for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
    owner.openPermissionRules('a');
    owner.selectVisiblePermissionRules('a');
    owner.filterPermissionRules('a', { lifetime: 'session' });
    owner.selectVisiblePermissionRules('a');
    owner.filterPermissionRules('a', { decision: 'deny' });
    owner.selectVisiblePermissionRules('a');
    expect(answerKeys('a')).toHaveLength(3);
    owner.requestDeleteSelectedPermissionRules('a', true);
    expect(owner.permissionRulesDialogFor('a', true)?.confirmingDelete).toBe(true);
    owner.filterPermissionRules('a', { decision: 'deny' });
    expect(answerKeys('a')).toHaveLength(3);
    expect(owner.permissionRulesDialogFor('a', true)).toMatchObject({
      confirmingDelete: false,
      visibleCount: 100,
    });
    await owner.applySelectedPermissionRules('a', 'deny');
    expect(owner.permissionRules('a').map((rule) => [rule.decision, rule.scope])).toEqual([
      ['deny', 'chat'],
      ['deny', 'session'],
      ['deny', 'always'],
    ]);
    expect(answerKeys('a')).toHaveLength(1);
    expect(owner.permissionRulesMessage.value).toContain('1 failed');
    failTwo = false;
    await owner.applySelectedPermissionRules('a', 'allow');
    expect(answerKeys('a')).toEqual([]);
    owner.filterPermissionRules('a', { lifetime: 'permanent', decision: 'deny' });
    owner.selectVisiblePermissionRules('a');
    owner.filterPermissionRules('a', { lifetime: 'session', decision: 'allow' });
    owner.selectVisiblePermissionRules('a');
    owner.filterPermissionRules('a', { decision: 'deny' });
    owner.selectVisiblePermissionRules('a');
    await owner.applySelectedPermissionRules('a', 'delete');
    expect(owner.permissionRules('a')).toHaveLength(3);
    owner.requestDeleteSelectedPermissionRules('a', true);
    await owner.applySelectedPermissionRules('a', 'delete');
    expect(owner.permissionRules('a')).toEqual([]);
    expect(answerKeys('a')).toEqual([]);
    owner.dispose();
  });

  it('changes a project answer between session and always while preserving decision and chat scope (HS2-V95VEB)', async () => {
    const owner = createPermissionsController({ projects: signal([project('a')]), selectedProjectId: signal('a') });
    const session = {
      project: '/work/a',
      tool: 'Bash',
      action: 'one',
      decision: 'deny' as const,
      scope: 'session' as const,
    };
    const chat = {
      project: '/work/a',
      connection: 'chat',
      tool: 'Bash',
      action: 'two',
      decision: 'allow' as const,
      scope: 'chat' as const,
    };
    let rules: PermissionRule[] = [session, chat];
    let fail = false;
    const patches: { action: string; scope: string }[] = [];
    fetchMock.mockImplementation(async (_url, options) => {
      if (options?.method !== 'PATCH') return json(rules);
      const body = JSON.parse(options.body as string) as { action: string; scope: 'session' | 'always' };
      patches.push(body);
      if (fail) return Response.json({ error: 'Unavailable' }, { status: 503 });
      rules = rules.map((rule) => (rule.action === body.action ? { ...rule, scope: body.scope } : rule));
      return new Response(null, { status: 204 });
    });
    owner.permissionRules('a');
    for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
    const key = permissionRuleKey(session);
    await owner.changePermissionRuleScope('a', key, 'always');
    expect(owner.permissionRules('a')[0]).toMatchObject({ decision: 'deny', scope: 'always' });
    await owner.changePermissionRuleScope('a', key, 'session');
    expect(owner.permissionRules('a')[0]).toMatchObject({ decision: 'deny', scope: 'session' });
    await owner.changePermissionRuleScope('a', permissionRuleKey(chat), 'always');
    expect(patches).toHaveLength(2);
    fail = true;
    await owner.changePermissionRuleScope('a', key, 'always');
    expect(owner.permissionRules('a')[0]?.scope).toBe('session');
    expect(owner.permissionRulesMessage.value).toContain('Could not change');
    owner.dispose();
  });

  it('applies row decision and bulk duration menus to eligible selected answers with retry (HS2-X4ES6Z)', async () => {
    const owner = createPermissionsController({ projects: signal([project('a')]), selectedProjectId: signal('a') });
    let rules: PermissionRule[] = [
      { project: '/work/a', tool: 'Bash', action: 'one', decision: 'allow', scope: 'always' },
      { project: '/work/a', tool: 'Bash', action: 'two', decision: 'allow', scope: 'always' },
      { project: '/work/a', connection: 'chat', tool: 'Bash', action: 'three', decision: 'allow', scope: 'chat' },
    ];
    let failTwo = true;
    fetchMock.mockImplementation(async (_url, options) => {
      if (options?.method !== 'PATCH') return json(rules);
      const body = JSON.parse(options.body as string) as {
        action: string;
        scope?: 'session' | 'always';
        decision?: 'allow' | 'deny';
      };
      if (body.action === 'two' && failTwo) return Response.json({ error: 'Unavailable' }, { status: 503 });
      rules = rules.map((rule) => (rule.action === body.action ? { ...rule, ...body } : rule));
      return new Response(null, { status: 204 });
    });
    owner.permissionRules('a');
    for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
    owner.openPermissionRules('a');
    owner.selectVisiblePermissionRules('a');
    owner.filterPermissionRules('a', { lifetime: 'session' });
    owner.selectVisiblePermissionRules('a');
    expect(answerKeys('a')).toHaveLength(3);
    await owner.applySelectedPermissionRules('a', 'session');
    expect(owner.permissionRules('a').map((rule) => rule.scope)).toEqual(['session', 'always', 'chat']);
    expect(answerKeys('a')).toEqual([permissionRuleKey(defined(rules[1]))]);
    expect(owner.permissionRulesMessage.value).toContain('1 failed');
    failTwo = false;
    await owner.applySelectedPermissionRules('a', 'session');
    expect(owner.permissionRules('a').map((rule) => rule.scope)).toEqual(['session', 'session', 'chat']);
    expect(answerKeys('a')).toEqual([]);
    await owner.changePermissionRuleDecision('a', permissionRuleKey(defined(rules[0])), 'deny');
    expect(owner.permissionRules('a')[0]?.decision).toBe('deny');
    owner.dispose();
  });

  it('keeps a surface selection while its bulk change runs, then leaves only failures selected (HS2-KEMJYW)', async () => {
    const owner = createPermissionsController({ projects: signal([project('a')]), selectedProjectId: signal('a') }),
      rules = ['one', 'two'].map((action) => ({
        project: '/work/a',
        tool: 'Bash',
        action,
        exact_action: action,
        decision: 'allow',
        scope: 'session',
      })),
      pending = deferred<Response>();
    fetchMock.mockImplementation(async (_url, options) => {
      if (options?.method === 'PATCH') return pending.promise;
      return json(rules);
    });
    owner.permissionRules('a');
    for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
    const keys = rules.map(permissionRuleKey).reverse();
    expect(owner.permissionRuleItems('a', 'preview')).toEqual(keys);
    expect(owner.permissionRuleItems('a', 'dialog')).toEqual([]);
    // The dialog's selection survives searches and filters, so a refresh prunes it against every answer.
    expect(owner.selectablePermissionRuleKeys('a', 'dialog')).toEqual(keys);
    expect(owner.selectablePermissionRuleKeys('a', 'preview')).toEqual(keys);
    owner.selectVisiblePermissionRules('a', 'preview');
    expect(answerKeys('a', 'preview')).toEqual(keys);
    owner.requestDeleteSelectedPermissionRules('a', true, 'preview');
    // A new selection withdraws the pending delete confirmation.
    clickAnswer(owner, 'a', requiredRuleFixtureKey(keys, 0), { toggle: false, range: false }, 'preview');
    expect(owner.permissionRulesPreviewFor('a', true)?.confirmingDelete).toBe(false);
    owner.selectVisiblePermissionRules('a', 'preview');
    const editing = owner.applySelectedPermissionRules('a', 'deny', 'preview');
    expect(owner.permissionRulesPreviewFor('a', true)?.busy).toBe(true);
    clickAnswer(owner, 'a', requiredRuleFixtureKey(keys, 1), { toggle: false, range: false }, 'preview');
    owner.clearPermissionRuleSelection('a', 'preview');
    expect(answerKeys('a', 'preview')).toEqual(keys);
    pending.resolve(new Response(null, { status: 204 }));
    await editing;
    for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
    expect(answerKeys('a', 'preview')).toEqual([]);
    owner.dispose();
  });

  it('does not restore an old project selection when a bulk edit finishes after switching projects (HS2-C057G5)', async () => {
    const projects = signal([project('a'), project('b')]),
      selectedProjectId = signal('a'),
      owner = createPermissionsController({ projects, selectedProjectId }),
      rule = { project: '/work/a', tool: 'Bash', action: 'one', decision: 'allow', scope: 'session' },
      pending = deferred<Response>();
    fetchMock.mockImplementation(async (_url, options) => {
      if (options?.method === 'PATCH') return pending.promise;
      return json([rule]);
    });
    owner.permissionRules('a');
    for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
    owner.openPermissionRules('a');
    owner.selectVisiblePermissionRules('a');
    const editing = owner.applySelectedPermissionRules('a', 'deny');
    owner.closePermissionRules();
    selectedProjectId.value = 'b';
    owner.openPermissionRules('b');
    pending.resolve(new Response(null, { status: 204 }));
    await editing;
    expect(owner.permissionRulesDialogFor('b', true)).toEqual({
      projectId: 'b',
      query: '',
      visibleCount: 100,
      lifetime: 'permanent',
      decision: 'allow',
    });
    expect(answerKeys('b')).toEqual([]);
    expect(owner.permissionRulesMessage.value).toBe('');
    owner.dispose();
  });

  it('refetches a shown remembered-rule list once per rules change, only for that project (HS2-KYK1S7)', async () => {
    const projects = signal([project('a'), project('b')]),
      owner = createPermissionsController({ projects, selectedProjectId: signal('a') }),
      rule = (action: string) => ({
        project: '/work/a',
        tool: 'Bash',
        action,
        decision: 'allow',
        scope: 'always',
        created_at: '2026-10-16T00:00:00Z',
      }),
      ruleRequests = () => fetchMock.mock.calls.filter(([url]) => url === '/api/a/permissions/rules').length;
    const flush = async () => {
      for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
    };
    // A view showing project a's rules: it re-renders whenever what it read changes.
    let shown: string[] = [];
    fetchMock.mockResolvedValueOnce(json([rule('npm test'), rule('npm run lint')]));
    const stop = effect(() => {
      shown = owner.permissionRules('a').map((value) => value.action);
    });
    await flush();
    expect(ruleRequests()).toBe(1);
    expect(shown).toEqual(['npm test', 'npm run lint']);
    // Fresh: re-reading makes no request.
    owner.permissionRules('a');
    await flush();
    expect(ruleRequests()).toBe(1);
    // Another client revoked one: exactly one refetch, and the view shows the new list.
    fetchMock.mockResolvedValueOnce(json([rule('npm test')]));
    owner.permissionRulesChanged('a');
    await flush();
    expect(ruleRequests()).toBe(1 + 1);
    expect(shown).toEqual(['npm test']);
    // A change in another project makes no request for a.
    owner.permissionRulesChanged('b');
    await flush();
    expect(ruleRequests()).toBe(2);
    // A change that lands while a refetch is in flight refetches again after it settles.
    const slow = deferred<Response>();
    fetchMock.mockReturnValueOnce(slow.promise);
    owner.permissionRulesChanged('a');
    await flush();
    expect(ruleRequests()).toBe(3);
    owner.permissionRulesChanged('a');
    fetchMock.mockResolvedValueOnce(json([]));
    slow.resolve(json([rule('npm test')]));
    await flush();
    expect(ruleRequests()).toBe(4);
    expect(shown).toEqual([]);
    stop();
  });

  it('disposes the countdown interval and storage listener with its owner and restarts cleanly (HS2-30J7W5)', () => {
    const added: unknown[] = [],
      removed: unknown[] = [],
      clearInterval = vi.fn();
    let nextInterval = 0;
    vi.stubGlobal('window', {
      setInterval: vi.fn(() => ++nextInterval),
      clearInterval,
      addEventListener: (type: string, listener: unknown) => {
        if (type === 'storage') added.push(listener);
      },
      removeEventListener: (type: string, listener: unknown) => {
        if (type === 'storage') removed.push(listener);
      },
    });
    fetchMock.mockResolvedValue(json([]));
    const owner = createPermissionsController({ projects: signal([project('a')]), selectedProjectId: signal('a') });
    owner.startPermissionUpdates();
    owner.startPermissionUpdates();
    expect(added).toHaveLength(1);
    owner.dispose();
    expect(clearInterval).toHaveBeenCalledWith(1);
    expect(removed).toEqual(added);
    owner.dispose();
    expect(clearInterval).toHaveBeenCalledTimes(1);
    // Restart after dispose registers a fresh interval and listener, disposed again later.
    owner.startPermissionUpdates();
    expect(added).toHaveLength(2);
    owner.dispose();
    expect(clearInterval).toHaveBeenLastCalledWith(2);
    expect(removed).toEqual(added);
  });

  it('pauses popups in every project, freezes their countdown, and follows other windows (HS2-QYA9SC)', () => {
    const listeners: ((event: { key: string | null; newValue: string | null }) => void)[] = [];
    vi.stubGlobal('window', {
      setInterval: vi.fn(() => 1),
      addEventListener: (type: string, listener: (typeof listeners)[number]) => {
        if (type === 'storage') listeners.push(listener);
      },
    });
    const projects = signal([project('a'), project('b')]),
      owner = createPermissionsController({ projects, selectedProjectId: signal('a') });
    owner.startPermissionUpdates();
    fetchMock.mockResolvedValue(json([]));
    owner.permissionAutomationByProject.value = { a: { action: 'allow', delayMs: 10_000 } };
    owner.permissionInbox.reconcile(
      defined(projects.value[0]),
      [{ id: 1, connection: 'a', tool: 'Bash', action: 'one' }],
      [],
    );
    owner.updatePermissionTimer();
    vi.advanceTimersByTime(4_000);
    owner.updatePermissionTimer();
    expect(owner.permissionCountdown).toMatchObject({ key: 'a:1', remainingMs: 6_000 });
    expect(owner.permissionPopupSurface('top')).toBeDefined();

    // Pausing hides the popup at once and freezes its countdown; the request stays counted.
    owner.setNotificationsPaused(true);
    expect(owner.notificationsPaused.value).toBe(true);
    expect(localStorage.getItem('hotsheet.notifications-paused')).toBe('true');
    expect(owner.permissionPopupSurface('top')).toBeUndefined();
    expect(owner.permissionPopupSurface()).toBeUndefined();
    vi.advanceTimersByTime(30_000);
    owner.updatePermissionTimer();
    expect(owner.permissionCountdown).toBeUndefined();
    // A request from another project while paused is collected, not shown.
    owner.permissionInbox.reconcile(
      defined(projects.value[1]),
      [{ id: 2, connection: 'b', tool: 'Read', action: 'two' }],
      [],
    );
    owner.updatePermissionTimer();
    expect(owner.permissionPopupSurface('top')).toBeUndefined();
    expect(owner.permissionCount()).toBe(2);
    expect(fetchMock.mock.calls.filter(([, init]) => init?.method === 'POST')).toEqual([]);

    // Resuming shows the oldest request again, continuing its countdown from where it froze.
    owner.setNotificationsPaused(false);
    expect(owner.permissionPopupSurface('top')).toBeDefined();
    vi.advanceTimersByTime(1_000);
    owner.updatePermissionTimer();
    expect(owner.permissionCountdown).toMatchObject({ key: 'a:1', remainingMs: 5_000 });

    // Another window pauses and then resumes; this one follows without writing the key itself.
    for (const listener of listeners) listener({ key: 'hotsheet.notifications-paused', newValue: 'true' });
    expect(owner.permissionPopupSurface('top')).toBeUndefined();
    for (const listener of listeners) listener({ key: 'hotsheet.other', newValue: 'x' });
    expect(owner.notificationsPaused.value).toBe(true);
    for (const listener of listeners) listener({ key: 'hotsheet.notifications-paused', newValue: null });
    expect(owner.permissionPopupSurface('top')).toBeDefined();

    // A pause survives a reload: a new controller starts paused.
    owner.setNotificationsPaused(true);
    const reloaded = createPermissionsController({ projects, selectedProjectId: signal('a') });
    expect(reloaded.notificationsPaused.value).toBe(true);
  });

  it('removes stale permission popups when one project disconnects while reconciling another', async () => {
    const projects = signal([project('a'), project('b')]),
      owner = createPermissionsController({ projects, selectedProjectId: signal('a') });
    owner.permissionInbox.reconcile(
      defined(projects.value[0]),
      [{ id: 1, connection: 'a', tool: 'Bash', action: 'old' }],
      [],
    );
    expect(owner.permissionPopupSurface()).toBeDefined();
    fetchMock.mockImplementation(async (input) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      if (url === '/api/a/permissions') return Response.json({ error: 'offline' }, { status: 503 });
      if (url === '/api/b/permissions')
        return json([{ id: 2, connection: 'b', tool: 'Edit', action: 'b.ts', project: '/work/b' }]);
      return json([]);
    });
    await owner.refreshPermissions();
    expect(owner.pendingPermissions().map((item) => item.key)).toEqual(['b:2']);
    expect(owner.permissionPopupSurface()).toBeDefined();
    expect(owner.projectPermissionHistory('a')).toEqual([]);
    fetchMock.mockImplementation(async (input) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      if (url.endsWith('/permissions')) return json([]);
      return json([]);
    });
    await owner.refreshPermissions();
    expect(owner.permissionPopupSurface()).toBeUndefined();
    expect(owner.projectPermissionHistory('b')).toHaveLength(1);
  });

  it('reconciles permissions as invisible background work that never drives the busy indicator (HS2-7G3C19)', async () => {
    const projects = signal([project('a'), project('b')]),
      owner = createPermissionsController({ projects, selectedProjectId: signal('a') });
    const pending: Array<() => void> = [];
    fetchMock.mockImplementation(
      () =>
        new Promise<Response>((resolve) => {
          pending.push(() => {
            resolve(json([]));
          });
        }),
    );
    const refresh = owner.refreshPermissions();
    // Every project's /permissions and /connections reads are in flight, untracked.
    await vi.waitFor(() => {
      expect(pending).toHaveLength(4);
    });
    expect(serverInFlightCount()).toBe(0);
    for (const resolve of pending.splice(0)) resolve();
    await refresh;
    expect(serverInFlightCount()).toBe(0);
  });

  it('refreshes only the changed project and retains another project’s pending request', async () => {
    const projects = signal([project('a'), project('b')]),
      owner = createPermissionsController({ projects, selectedProjectId: signal('a') });
    owner.permissionInbox.reconcile(
      defined(projects.value[1]),
      [{ id: 2, connection: 'b', tool: 'Edit', action: 'b.ts' }],
      [],
    );
    fetchMock.mockImplementation(async () => json([]));

    await owner.refreshPermissions('a');

    expect(fetchMock.mock.calls.map(([url]) => url)).toEqual(['/api/a/permissions', '/api/a/connections']);
    expect(owner.pendingPermissions().map((item) => item.key)).toEqual(['b:2']);
  });

  it('coalesces repeated project refreshes without losing interleaved targets or a full refresh', async () => {
    const owner = createPermissionsController({
        projects: signal([project('a'), project('b')]),
        selectedProjectId: signal('a'),
      }),
      firstA = deferred<Response>();
    let held = true;
    fetchMock.mockImplementation(async (input) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      if (url === '/api/a/permissions' && held) {
        held = false;
        return firstA.promise;
      }
      return json([]);
    });

    const first = owner.refreshPermissions('a');
    await owner.refreshPermissions('b');
    await owner.refreshPermissions('b');
    await owner.refreshPermissions('a');
    firstA.resolve(json([]));
    await first;
    await vi.waitFor(() => {
      expect(fetchMock.mock.calls).toHaveLength(6);
    });
    expect(fetchMock.mock.calls.map(([url]) => url)).toEqual([
      '/api/a/permissions',
      '/api/a/connections',
      '/api/b/permissions',
      '/api/b/connections',
      '/api/a/permissions',
      '/api/a/connections',
    ]);

    const nextA = deferred<Response>();
    held = true;
    fetchMock.mockImplementation(async (input) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      if (url === '/api/a/permissions' && held) {
        held = false;
        return nextA.promise;
      }
      return json([]);
    });
    fetchMock.mockClear();
    const second = owner.refreshPermissions('a');
    await owner.refreshPermissions('b');
    await owner.refreshPermissions();
    nextA.resolve(json([]));
    await second;
    await vi.waitFor(() => {
      expect(fetchMock.mock.calls).toHaveLength(6);
    });
    expect(fetchMock.mock.calls.map(([url]) => url)).toEqual([
      '/api/a/permissions',
      '/api/a/connections',
      '/api/a/permissions',
      '/api/a/connections',
      '/api/b/permissions',
      '/api/b/connections',
    ]);
  });

  it('reconciles once on start and makes no permission requests while idle (HS2-NKCXW4)', async () => {
    vi.stubGlobal('window', { setInterval, addEventListener: vi.fn() });
    const owner = createPermissionsController({ projects: signal([project('a')]), selectedProjectId: signal('a') });
    const pending = [{ id: 1, connection: 'c', tool: 'Bash', action: 'old' }];
    fetchMock.mockImplementation(async (input) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      return json(url.endsWith('/permissions') ? pending : []);
    });
    owner.startPermissionUpdates();
    await vi.advanceTimersByTimeAsync(0);
    expect(owner.pendingPermissions()).toHaveLength(1);
    const afterStart = fetchMock.mock.calls.length;
    expect(afterStart).toBe(2); // GET /permissions + GET /connections, once
    // Ten idle minutes: the 1 s countdown ticks locally but nothing reaches the network.
    await vi.advanceTimersByTimeAsync(600_000);
    expect(fetchMock.mock.calls.length).toBe(afterStart);
    // A second start (another project restoring) does not add a timer either.
    owner.startPermissionUpdates();
    await vi.advanceTimersByTimeAsync(600_000);
    expect(fetchMock.mock.calls.length).toBe(afterStart + 2);
  });

  it('reconciles again when a resolution arrives during an older permission fetch', async () => {
    const owner = createPermissionsController({ projects: signal([project('a')]), selectedProjectId: signal('a') });
    const older = deferred<Response>();
    let requests = 0;
    fetchMock.mockImplementation(async (input) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      if (url.endsWith('/connections')) return json([]);
      requests += 1;
      return requests === 1 ? older.promise : json([]);
    });
    const first = owner.refreshPermissions();
    await owner.refreshPermissions();
    older.resolve(json([{ id: 7, connection: 'c', tool: 'Bash', action: 'stale' }]));
    await first;
    await vi.waitFor(() => {
      expect(requests).toBe(2);
    });
    await vi.waitFor(() => {
      expect(owner.pendingPermissions()).toEqual([]);
    });
  });

  it('never reopens an externally resolved popup from an older in-flight permissions response', async () => {
    const owner = createPermissionsController({ projects: signal([project('a')]), selectedProjectId: signal('a') });
    owner.permissionInbox.reconcile(project('a'), [{ id: 7, connection: 'c', tool: 'Bash', action: 'stale' }], []);
    const older = deferred<Response>();
    let requests = 0;
    fetchMock.mockImplementation(async (input) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      if (url.endsWith('/connections')) return json([]);
      requests += 1;
      return requests === 1 ? older.promise : json([]);
    });
    const first = owner.refreshPermissions();
    owner.serverResolvedPermission('a:7');
    expect(owner.permissionPopupSurface()).toBeUndefined();
    older.resolve(json([{ id: 7, connection: 'c', tool: 'Bash', action: 'stale' }]));
    await first;
    expect(owner.permissionPopupSurface()).toBeUndefined();
    await vi.waitFor(() => {
      expect(requests).toBe(2);
    });
    expect(owner.pendingPermissions()).toEqual([]);
    expect(owner.projectPermissionHistory('a')).toEqual([expect.objectContaining({ decision: 'external' })]);
  });

  it('does not restore a popup when the server says its approval request is gone', async () => {
    const owner = createPermissionsController({ projects: signal([project('a')]), selectedProjectId: signal('a') });
    owner.permissionInbox.reconcile(project('a'), [{ id: 7, connection: 'c', tool: 'Bash', action: 'stale' }], []);
    const response = deferred<Response>();
    fetchMock.mockImplementation(async (input) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      return url.endsWith('/permissions/7') ? response.promise : json([]);
    });
    const item = defined(owner.pendingPermissions()[0]);
    const answer = owner.resolvePermission(item, 'allow', 'once');
    expect(owner.permissionPopupSurface()).toBeUndefined();
    response.resolve(Response.json({ error: 'Request missing' }, { status: 404 }));
    await answer;
    expect(owner.permissionPopupSurface()).toBeUndefined();
    expect(owner.pendingPermissions()).toEqual([]);
    expect(owner.projectPermissionHistory('a')).toEqual([expect.objectContaining({ decision: 'external' })]);
  });

  it('does not restore a permission popup after its project closes during a fetch', async () => {
    const projects = signal([project('a')]),
      owner = createPermissionsController({ projects, selectedProjectId: signal('a') }),
      response = deferred<Response>();
    owner.permissionInbox.reconcile(
      defined(projects.value[0]),
      [{ id: 1, connection: 'c', tool: 'Bash', action: 'old' }],
      [],
    );
    fetchMock.mockImplementation(async (input) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      return url.endsWith('/permissions') ? response.promise : json([]);
    });
    const refresh = owner.refreshPermissions();
    projects.value = [];
    response.resolve(json([{ id: 2, connection: 'c', tool: 'Edit', action: 'new' }]));
    await refresh;
    expect(owner.pendingPermissions()).toEqual([]);
    expect(owner.permissionPopupSurface()).toBeUndefined();
  });

  it('allows once at the timeout while keeping an Always review ahead of the next request (HS2-WZK2QK)', async () => {
    const projects = signal([project('a')]),
      owner = createPermissionsController({ projects, selectedProjectId: signal('a') }),
      firstAnswer = deferred<Response>(),
      rememberResponses = [new Response('vault unavailable', { status: 503 }), new Response(null, { status: 204 })],
      posts: { url: string; body: Record<string, unknown> }[] = [];
    fetchMock.mockImplementation(async (input, init) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      if (init?.method === 'POST') {
        posts.push({ url, body: JSON.parse(init.body as string) as Record<string, unknown> });
        if (url.endsWith('/permissions/1')) return firstAnswer.promise;
        if (url.endsWith('/permissions/1/remember')) return rememberResponses.shift()!;
        return new Response(null, { status: 204 });
      }
      return json([]);
    });
    owner.permissionAutomationByProject.value = { a: { action: 'allow', delayMs: 1_000 } };
    owner.permissionInbox.reconcile(
      defined(projects.value[0]),
      [
        { id: 1, connection: 'chat-a', tool: 'Bash', action: 'npm test' },
        { id: 2, connection: 'chat-b', tool: 'Edit', action: 'next.ts' },
      ],
      [],
    );
    const first = defined(owner.pendingPermissions()[0]);
    setRememberedPermissionPreview(first.key, 'always', first.action);
    owner.updatePermissionTimer();
    vi.advanceTimersByTime(1_000);
    owner.updatePermissionTimer();
    expect(posts).toEqual([
      { url: '/api/a/permissions/1', body: { decision: 'allow', scope: 'once', continue_review: true } },
    ]);
    expect(owner.pendingPermissions().map((item) => item.key)).toEqual(['a:2']);
    expect(owner.reviewAfterAuto.value).toMatchObject({ item: { key: 'a:1' }, settling: true });
    expect(String(owner.permissionPopupSurface())).toContain('Review the rule to remember');
    expect(String(owner.permissionPopupSurface())).not.toContain('next.ts');
    firstAnswer.resolve(json({ connection: 'chat-a', decision: 'allow', persisted: false }));
    await vi.waitFor(() => {
      expect(owner.reviewAfterAuto.value?.settling).toBe(false);
    });
    await owner.rememberPermissionAfterAuto(first);
    expect(posts[1]).toEqual({ url: '/api/a/permissions/1/remember', body: {} });
    expect(owner.reviewAfterAuto.value).toMatchObject({ item: { key: 'a:1' }, settling: false, allowed: true });
    expect(String(owner.permissionPopupSurface())).not.toContain('next.ts');
    await owner.rememberPermissionAfterAuto(first);
    expect(posts[2]).toEqual({ url: '/api/a/permissions/1/remember', body: {} });
    expect(owner.reviewAfterAuto.value).toBeUndefined();
    expect(String(owner.permissionPopupSurface())).toContain('next.ts');
    setRememberedPermissionPreview(first.key);
  });

  it('auto-allows immediately (0 s) without presenting the popup while still recording and sending it (HS2-EBGCGW)', async () => {
    const projects = signal([project('a'), project('b')]),
      owner = createPermissionsController({ projects, selectedProjectId: signal('a') }),
      posts: string[] = [];
    owner.permissionAutomationByProject.value = {
      a: { action: 'allow', delayMs: 0 },
      b: { action: 'deny', delayMs: 15_000 },
    };
    let pendingA = [{ id: 1, project: 'a', connection: 'c', tool: 'Bash', action: 'npm test' }];
    fetchMock.mockImplementation(async (input, init) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      if (init?.method === 'POST') {
        posts.push(url);
        pendingA = [];
        return json({ connection: 'c', decision: 'allow', persisted: false });
      }
      if (url === '/api/a/permissions') return json(pendingA);
      if (url === '/api/b/permissions')
        return json([{ id: 2, project: 'b', connection: 'd', tool: 'Edit', action: 'b.ts' }]);
      return json([]);
    });
    await owner.refreshPermissions();
    // The immediate request never became the visible popup: only the other project's request remains.
    expect(owner.pendingPermissions().map((item) => item.key)).toEqual(['b:2']);
    expect(String(owner.permissionPopupSurface())).toContain('b.ts');
    await vi.waitFor(() => {
      expect(posts).toEqual(['/api/a/permissions/1']);
    });
    expect(owner.projectPermissionHistory('a')).toEqual([
      expect.objectContaining({ key: 'a:1', decision: 'allow', scope: 'once', automatic: true }),
    ]);
    // A later refresh neither reopens nor re-sends the decided request.
    await owner.refreshPermissions();
    expect(posts).toHaveLength(1);
    expect(owner.projectPermissionHistory('a')).toHaveLength(1);
  });

  it('never decides an orchestrator card automatically or sends its Always review (HS2-42WS4Z)', async () => {
    const projects = signal([project('a')]),
      owner = createPermissionsController({ projects, selectedProjectId: signal('a') }),
      posts: { url: string; body: Record<string, unknown> }[] = [];
    fetchMock.mockImplementation(async (input, init) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      if (init?.method === 'POST') {
        posts.push({ url, body: JSON.parse(init.body as string) as Record<string, unknown> });
        return json({ connection: 'c', decision: 'allow', persisted: false });
      }
      return json([]);
    });
    const orchestratorCard = {
      id: 1,
      project: 'checkout:launch-1',
      connection: 'orchestrator:launch-1',
      tool: 'Orchestrator',
      action: 'Create or change tickets in API',
      requester: 'orchestrator' as const,
      orchestrator: {
        request_id: '01ARZ3NDEKTSV4RRFFQ69G5FAV',
        owner_checkout_id: 'launch-1',
        owner_label: 'Launch',
        target_id: '01ARZ3NDEKTSV4RRFFQ69G5FAZ',
        target_label: 'API',
        action: 'tickets_write',
        operation_id: 'op-1',
      },
    };
    owner.permissionInbox.reconcile(defined(projects.value[0]), [orchestratorCard], []);
    const card = defined(owner.pendingPermissions()[0]);
    // Auto-allow after 0 s, Auto-allow after a delay with an Always preview (the review path that
    // would send continue_review), and Auto-deny: none of them touches the orchestrator card.
    setRememberedPermissionPreview(card.key, 'always', card.action);
    for (const automation of [
      { action: 'allow' as const, delayMs: 0 },
      { action: 'allow' as const, delayMs: 1_000 },
      { action: 'deny' as const, delayMs: 5_000 },
    ]) {
      owner.permissionAutomationByProject.value = { a: automation };
      owner.updatePermissionTimer();
      vi.advanceTimersByTime(10_000);
      owner.updatePermissionTimer();
      expect(posts).toEqual([]);
      expect(owner.permissionCountdown).toBeUndefined();
      expect(owner.reviewAfterAuto.value).toBeUndefined();
      expect(owner.pendingPermissions().map((item) => item.key)).toEqual([card.key]);
      expect(String(owner.permissionPopupSurface())).not.toContain('countdown');
    }
    setRememberedPermissionPreview(card.key);
    // An AI tool's request beside it still follows the project's automation.
    owner.permissionAutomationByProject.value = { a: { action: 'allow', delayMs: 0 } };
    owner.permissionInbox.reconcile(
      defined(projects.value[0]),
      [orchestratorCard, { id: 2, connection: 'c', tool: 'Bash', action: 'npm test' }],
      [],
    );
    owner.updatePermissionTimer();
    await vi.waitFor(() => {
      expect(posts).toEqual([{ url: '/api/a/permissions/2', body: { decision: 'allow', scope: 'once' } }]);
    });
    expect(owner.pendingPermissions().map((item) => item.key)).toEqual([card.key]);
    // A person's Allow Once on the card is sent as a plain answer, never as a review.
    await owner.resolvePermission(defined(owner.pendingPermissions()[0]), 'allow', 'once');
    expect(posts[1]).toEqual({ url: '/api/a/permissions/1', body: { decision: 'allow', scope: 'once' } });
  });

  it('leaves ignored requests alone and falls back to the popup without retrying a failed immediate allow', async () => {
    vi.stubGlobal('window', { setInterval, addEventListener: vi.fn() });
    const projects = signal([project('a')]),
      owner = createPermissionsController({ projects, selectedProjectId: signal('a') });
    let posts = 0;
    fetchMock.mockImplementation(async (input, init) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      if (init?.method === 'POST') {
        posts += 1;
        return Response.json({ error: 'Disconnected' }, { status: 503 });
      }
      return json(url.endsWith('/permissions') ? [{ id: 1, connection: 'c', tool: 'Bash', action: 'npm test' }] : []);
    });
    owner.permissionInbox.reconcile(
      defined(projects.value[0]),
      [{ id: 1, connection: 'c', tool: 'Bash', action: 'npm test' }],
      [],
    );
    owner.permissionInbox.ignore('a:1');
    // Off -> Auto-allow 0 s: an ignored request stays parked for a manual decision.
    owner.permissionAutomationByProject.value = { a: { action: 'allow', delayMs: 0 } };
    owner.updatePermissionTimer();
    expect(posts).toBe(0);
    expect(owner.pendingPermissions()).toHaveLength(1);
    // Presenting it again lets the immediate setting decide it; the send fails.
    owner.permissionInbox.present('a:1');
    owner.updatePermissionTimer();
    expect(owner.pendingPermissions()).toEqual([]);
    await vi.waitFor(() => {
      expect(owner.pendingPermissions()).toHaveLength(1);
    });
    expect(posts).toBe(1);
    expect(String(owner.permissionPopupSurface())).toContain('Disconnected');
    // Neither the per-second timer nor a refresh turns the failure into a request loop.
    owner.startPermissionUpdates();
    await vi.advanceTimersByTimeAsync(25_000);
    expect(posts).toBe(1);
    expect(owner.pendingPermissions()).toHaveLength(1);
    expect(owner.permissionCountdown).toBeUndefined();
  });

  it('resets gallery-owned playback, gestures, annotations and menu state before a second image edit', () => {
    const ticket: FullTicket = {
      id: 't',
      slug: 'HS2-T',
      title: 'Proof',
      native_id: 't',
      qualified_id: 'git:t',
      connection_id: 'git',
      up_next: false,
      feedback_needed: false,
      tags: [],
      blocked_by: [],
      claim_count: 0,
      details: '',
      notes: [],
      attachments: [
        {
          id: 'one',
          filename: 'one.png',
          created_at: '',
          annotations: [{ id: 'a', x: 0, y: 0, width: 1, height: 1, text: 'before' }],
        },
        { id: 'two', filename: 'two.png', created_at: '' },
      ],
    };
    const selectedTicket = signal<FullTicket | null>(ticket);
    const owner = createGalleryController({
      selectedTicket,
      project: () => project('a'),
      api: () => new Api('/api/a'),
      attachmentContext: () => ({ checkout: 'a', ticket: 'HS2-T', baseUrl: '/api/a' }),
      showToast: vi.fn(),
      error: signal(''),
    });
    const images = owner.galleryImages();
    owner.resetAttachmentGallery(defined(images[0]).url);
    expect(owner.attachmentGalleryAnnotations.value[0]?.text).toBe('before');
    defined(owner.attachmentGalleryAnnotations.value[0]).text = 'local';
    expect(ticket.attachments[0]?.annotations?.[0]?.text).toBe('before');
    owner.attachmentGalleryDuration.value = 1000;
    owner.updateGalleryPlaybackPresentation(2000);
    expect(owner.attachmentGalleryLivePlayhead).toBe(1000);
    owner.attachmentGalleryLiveVolume = 0.2;
    owner.attachmentGalleryScale.value = 2;
    owner.shiftGallery(1);
    expect(owner.attachmentGalleryUrl.value).toBe(defined(images[1]).url);
    expect(owner.attachmentGalleryLivePlayhead).toBe(0);
    expect(owner.attachmentGalleryLiveVolume).toBe(1);
    expect(owner.attachmentGalleryScale.value).toBeUndefined();
    expect(owner.attachmentGalleryAnnotations.value).toEqual([]);
    owner.resetAttachmentGallery();
    selectedTicket.value = null;
    expect(owner.galleryImages()).toEqual([]);
    selectedTicket.value = ticket;
    owner.resetAttachmentGallery(defined(images[0]).url);
    expect(owner.attachmentGalleryAnnotations.value[0]?.text).toBe('before');
  });
});

describe('gallery source for stacked readers (HS2-97E0QR)', () => {
  it('opens, shifts, saves, and closes against the owning reader ticket, then returns to the workspace selection', async () => {
    const attachment = (id: string, text?: string) => ({
      id,
      filename: `${id}.png`,
      created_at: '',
      ...(text ? { annotations: [{ id: `${id}-a`, x: 0, y: 0, width: 1, height: 1, text }] } : {}),
    });
    const ticketFor = (id: string, slug: string, attachments: FullTicket['attachments']): FullTicket => ({
      id,
      slug,
      title: slug,
      native_id: id,
      qualified_id: `git:${id}`,
      connection_id: 'git',
      status: 'started',
      up_next: false,
      feedback_needed: false,
      tags: [],
      blocked_by: [],
      claim_count: 0,
      details: '',
      notes: [],
      attachments,
    });
    const workspace = ticketFor('selected', 'HS2-SEL', [attachment('sel')]),
      linkedTicket = ticketFor('linked', 'HS2-LNK', [attachment('l1', 'linked note'), attachment('l2')]),
      selectedTicket = signal<FullTicket | null>(workspace),
      updates: FullTicket[] = [],
      saved: Array<[string, string, string]> = [],
      api = new Api('/api/a'),
      ownerApi = new Api('/api/b');
    // A stacked reader's markup saves through its own project's API, never the workspace's (HS2-W8VEMP).
    vi.spyOn(api, 'updateCheckoutAttachmentAnnotations').mockRejectedValue(new Error('workspace API used'));
    vi.spyOn(ownerApi, 'updateCheckoutAttachmentAnnotations').mockImplementation(async (checkout, id, attachmentId) => {
      saved.push([checkout, id, attachmentId]);
      return { store: 'git', ticket: { ...linkedTicket, title: 'saved', store: 'git' } };
    });
    const owner = createGalleryController({
      selectedTicket,
      project: () => project('a'),
      api: () => api,
      apiFor: (owning) => (owning.id === 'b' ? ownerApi : api),
      attachmentContext: (ticket, owning) => ({
        checkout: owning?.id ?? 'a',
        ticket: ticket.slug,
        baseUrl: '/api/a',
      }),
      showToast: vi.fn(),
      error: signal(''),
    });
    const source = {
      ticket: linkedTicket,
      project: project('b'),
      update: (ticket: FullTicket) => updates.push(ticket),
    };
    const linkedImages = owner.galleryImages(source.ticket, source.project);
    expect(linkedImages.map((image) => image.name)).toEqual(['l1.png', 'l2.png']);
    expect(linkedImages[0]?.url).toContain('/checkouts/b/tickets/git%3Alinked/attachments/l1');
    // Opened for the linked reader: the gallery's own view and annotations follow that ticket.
    owner.resetAttachmentGallery(defined(linkedImages[0]).url, source);
    expect(owner.galleryImages().map((image) => image.name)).toEqual(['l1.png', 'l2.png']);
    expect(owner.attachmentGalleryAnnotations.value[0]?.text).toBe('linked note');
    // Shifting keeps the source.
    owner.shiftGallery(1);
    expect(owner.attachmentGalleryUrl.value).toBe(defined(linkedImages[1]).url);
    owner.shiftGallery(-1);
    // An annotation edit saves to the owning project and ticket and refreshes that reader, not the selection.
    owner.beginGalleryAnnotationSession();
    owner.attachmentGalleryAnnotations.value = [{ id: 'new', x: 0, y: 0, width: 1, height: 1, text: 'edited' }];
    owner.finishGalleryAnnotationSession();
    await vi.waitFor(() => {
      expect(saved).toEqual([['b', 'git:linked', 'l1']]);
    });
    await vi.waitFor(() => {
      expect(updates.map((ticket) => ticket.title)).toEqual(['saved']);
    });
    expect(selectedTicket.value).toBe(workspace);
    // A read-only source (a linked reader) never starts an annotation session.
    owner.resetAttachmentGallery(defined(linkedImages[0]).url, { ...source, readOnly: true });
    owner.beginGalleryAnnotationSession();
    owner.attachmentGalleryAnnotations.value = [{ id: 'blocked', x: 0, y: 0, width: 1, height: 1, text: 'no' }];
    owner.finishGalleryAnnotationSession();
    for (let flush = 0; flush < 5; flush += 1) await Promise.resolve();
    expect(saved).toHaveLength(1);
    // Closing clears the source; the next open without one belongs to the workspace selection again.
    owner.resetAttachmentGallery();
    expect(owner.galleryImages().map((image) => image.name)).toEqual(['sel.png']);
    owner.resetAttachmentGallery(defined(owner.galleryImages()[0]).url);
    expect(owner.galleryImages().map((image) => image.name)).toEqual(['sel.png']);
  });

  it('offers no annotations or video posters for an append-only provider (HS2-HSA64D)', async () => {
    const ticket = {
        id: '7',
        slug: 'acme/widgets#7',
        title: 'GitHub evidence',
        native_id: '7',
        qualified_id: 'github-acme:7',
        connection_id: 'github-acme',
        up_next: false,
        feedback_needed: false,
        tags: [],
        blocked_by: [],
        claim_count: 0,
        details: '',
        notes: [],
        attachments: [
          { id: 'img', filename: 'shot.png', created_at: '' },
          { id: 'vid', filename: 'clip.mp4', created_at: '' },
        ],
      } as unknown as FullTicket,
      api = new Api('/api/a'),
      saved: string[] = [];
    vi.spyOn(api, 'updateCheckoutAttachmentAnnotations').mockImplementation(async (_checkout, _id, attachmentId) => {
      saved.push(attachmentId);
      return { store: 'github-acme', ticket: { ...ticket, store: 'github-acme' } };
    });
    const owner = createGalleryController({
      selectedTicket: signal<FullTicket | null>(ticket),
      project: () => project('a'),
      api: () => api,
      attachmentContext: () => ({ checkout: 'a', ticket: ticket.slug, baseUrl: '/api/a' }),
      showToast: vi.fn(),
      error: signal(''),
      attachmentsEditable: (owning) => owning.connection_id !== 'github-acme',
    });
    const images = owner.galleryImages();
    expect(images.map((image) => image.thumbnailUrl)).toEqual([undefined, undefined]);
    owner.resetAttachmentGallery(defined(images[0]).url);
    owner.beginGalleryAnnotationSession();
    owner.attachmentGalleryAnnotations.value = [{ id: 'blocked', x: 0, y: 0, width: 1, height: 1, text: 'no' }];
    owner.finishGalleryAnnotationSession();
    for (let flush = 0; flush < 5; flush += 1) await Promise.resolve();
    expect(saved).toEqual([]);
  });
});

describe('gallery save failure recovery (HS2-VXCSMZ)', () => {
  const ticket = (): FullTicket => ({
    id: 'one',
    slug: 'HS2-ONE',
    title: 'Gallery draft',
    native_id: 'one',
    qualified_id: 'git:one',
    connection_id: 'git',
    status: 'started',
    up_next: false,
    feedback_needed: false,
    tags: [],
    blocked_by: [],
    claim_count: 0,
    details: '',
    notes: [],
    attachments: [{ id: 'image', filename: 'image.png', created_at: '', annotations: [] }],
  });
  const controller = (api: Api, selectedTicket: Signal<FullTicket | null>) =>
    createGalleryController({
      selectedTicket,
      project: () => project('a'),
      api: () => api,
      attachmentContext: () => ({ checkout: 'a', ticket: 'HS2-ONE', baseUrl: '/api/a' }),
      showToast: vi.fn(),
      error: signal(''),
    });

  it('keeps a failed annotation draft and pending close, then retries once', async () => {
    const initial = ticket(),
      selectedTicket = signal<FullTicket | null>(initial),
      api = new Api('/api/a');
    let rejectFirst: (error: Error) => void = () => undefined;
    const save = vi.spyOn(api, 'updateCheckoutAttachmentAnnotations');
    save.mockImplementationOnce(
      () =>
        new Promise((_, reject: (error: Error) => void) => {
          rejectFirst = reject;
        }),
    );
    save.mockImplementationOnce(async (_checkout, _ticket, _attachment, annotations) => ({
      store: 'git',
      ticket: { ...initial, store: 'git', attachments: [{ ...defined(initial.attachments[0]), annotations }] },
    }));
    const owner = controller(api, selectedTicket),
      url = defined(owner.galleryImages()[0]).url,
      draft = [{ id: 'mark', x: 1, y: 2, width: 3, height: 4, text: 'draft' }];
    owner.resetAttachmentGallery(url);
    owner.beginGalleryAnnotationSession();
    owner.attachmentGalleryAnnotations.value = draft;
    owner.resetAttachmentGallery();
    expect(owner.attachmentGalleryUrl.value).toBe(url);
    expect(owner.attachmentGallerySaveState.value).toBe('saving');
    owner.finishGalleryAnnotationSession();
    expect(save).toHaveBeenCalledTimes(1);
    rejectFirst(new Error('network offline'));
    await vi.waitFor(() => {
      expect(owner.attachmentGallerySaveState.value).toBe('failed');
    });
    expect(owner.attachmentGalleryAnnotations.value).toEqual(draft);
    expect(owner.attachmentGalleryUrl.value).toBe(url);
    expect(selectedTicket.value).toBe(initial);
    owner.finishGalleryAnnotationSession();
    await vi.waitFor(() => {
      expect(owner.attachmentGallerySaveState.value).toBe('idle');
    });
    expect(save).toHaveBeenCalledTimes(2);
    expect(selectedTicket.value?.attachments[0]?.annotations).toEqual(draft);
    expect(owner.attachmentGalleryUrl.value).toBeUndefined();
  });

  it('retains the stale draft and reloads the authoritative revision before discarding (HS2-MPVP8H)', async () => {
    const initial = ticket(),
      image = defined(initial.attachments[0]),
      draft = [{ id: 'draft', x: 1, y: 2, width: 3, height: 4, text: '' }],
      serverMarks = [{ id: 'server', x: 5, y: 6, width: 7, height: 8, text: '' }];
    image.revision = 'old';
    const authoritative = {
        ...initial,
        store: 'git',
        attachments: [{ ...image, revision: 'new', annotations: serverMarks }],
      },
      selectedTicket = signal<FullTicket | null>(initial),
      api = new Api('/api/a'),
      save = vi.spyOn(api, 'updateCheckoutAttachmentMarkup'),
      firstRead = deferred<Awaited<ReturnType<Api['checkoutTicket']>>>(),
      load = vi.spyOn(api, 'checkoutTicket');
    save.mockRejectedValueOnce(new ApiHttpError('attachment changed', 409));
    save.mockRejectedValueOnce(new ApiHttpError('offline', 503));
    save.mockResolvedValueOnce({ store: 'git', ticket: authoritative });
    load.mockReturnValueOnce(firstRead.promise).mockResolvedValueOnce({ store: 'git', ticket: authoritative });
    const owner = controller(api, selectedTicket),
      url = defined(owner.galleryImages()[0]).url;
    owner.resetAttachmentGallery(url);
    owner.beginGalleryAnnotationSession();
    owner.attachmentGalleryAnnotations.value = draft;
    owner.finishGalleryAnnotationSession();
    await vi.waitFor(() => {
      expect(owner.attachmentGallerySaveState.value).toBe('failed');
    });
    expect(String(owner.gallerySurface())).toContain('The attachment changed since you opened it.');
    expect(owner.attachmentGalleryAnnotations.value).toEqual(draft);
    owner.finishGalleryAnnotationSession();
    await vi.waitFor(() => {
      expect(owner.attachmentGallerySaveState.value).toBe('failed');
    });
    expect(save.mock.calls.map((call) => call[5])).toEqual(['old', 'old']);
    expect(String(owner.gallerySurface())).toContain('The attachment changed since you opened it.');
    owner.discardGalleryAnnotationSession();
    expect(owner.attachmentGallerySaveState.value).toBe('refreshing');
    expect(String(owner.gallerySurface())).toContain('Loading the current attachment…');
    expect(owner.attachmentGalleryAnnotations.value).toEqual(draft);
    owner.discardGalleryAnnotationSession();
    owner.finishGalleryAnnotationSession();
    expect(load).toHaveBeenCalledTimes(1);
    expect(save).toHaveBeenCalledTimes(2);
    firstRead.reject(new ApiHttpError('offline', 503));
    await vi.waitFor(() => {
      expect(owner.attachmentGallerySaveState.value).toBe('failed');
    });
    expect(String(owner.gallerySurface())).toContain('Could not load the changed attachment.');
    expect(owner.attachmentGalleryAnnotations.value).toEqual(draft);
    expect(selectedTicket.value).toBe(initial);
    owner.discardGalleryAnnotationSession();
    await vi.waitFor(() => {
      expect(owner.attachmentGallerySaveState.value).toBe('idle');
    });
    expect(load.mock.calls).toEqual([
      ['a', 'git:one'],
      ['a', 'git:one'],
    ]);
    expect(selectedTicket.value).toEqual(authoritative);
    expect(owner.attachmentGalleryAnnotations.value).toEqual(serverMarks);
    expect(owner.attachmentGalleryUrl.value).toBe(url);
    expect(save).toHaveBeenCalledTimes(2);
    owner.beginGalleryAnnotationSession();
    owner.attachmentGalleryAnnotations.value = draft;
    owner.finishGalleryAnnotationSession();
    await vi.waitFor(() => {
      expect(owner.attachmentGallerySaveState.value).toBe('idle');
    });
    expect(save.mock.calls.map((call) => call[5])).toEqual(['old', 'old', 'new']);
  });

  it('reloads a linked reader through its owning project and resumes the pending close (HS2-MPVP8H)', async () => {
    const workspace = ticket(),
      linked = { ...ticket(), qualified_id: 'external:one', connection_id: 'external' },
      image = defined(linked.attachments[0]);
    image.revision = 'old';
    const authoritative = { ...linked, store: 'external', attachments: [{ ...image, revision: 'new' }] },
      selectedTicket = signal<FullTicket | null>(workspace),
      api = new Api('/api/a'),
      linkedApi = new Api('/api/b'),
      workspaceRead = vi.spyOn(api, 'checkoutTicket'),
      update = vi.fn(),
      read = deferred<Awaited<ReturnType<Api['checkoutTicket']>>>();
    const linkedRead = vi.spyOn(linkedApi, 'checkoutTicket').mockReturnValue(read.promise),
      save = vi.spyOn(linkedApi, 'updateCheckoutAttachmentMarkup').mockRejectedValue(new ApiHttpError('changed', 409));
    const owner = createGalleryController({
      selectedTicket,
      project: () => project('a'),
      api: () => api,
      apiFor: () => linkedApi,
      attachmentContext: (ticket, owning) => ({ checkout: owning?.id ?? 'a', ticket: ticket.slug, baseUrl: '/api/a' }),
      showToast: vi.fn(),
      error: signal(''),
    });
    const source = { ticket: linked, project: project('b'), update },
      url = defined(owner.galleryImages(linked, source.project)[0]).url;
    owner.resetAttachmentGallery(url, source);
    owner.beginGalleryAnnotationSession();
    owner.attachmentGalleryAnnotations.value = [{ id: 'draft', x: 1, y: 2, width: 3, height: 4, text: '' }];
    owner.finishGalleryAnnotationSession();
    await vi.waitFor(() => {
      expect(owner.attachmentGallerySaveState.value).toBe('failed');
    });
    owner.discardGalleryAnnotationSession();
    owner.resetAttachmentGallery();
    expect(owner.attachmentGalleryUrl.value).toBe(url);
    expect(linkedRead).toHaveBeenCalledExactlyOnceWith('b', 'external:one');
    expect(workspaceRead).not.toHaveBeenCalled();
    read.resolve({ store: 'external', ticket: authoritative });
    await vi.waitFor(() => {
      expect(owner.attachmentGallerySaveState.value).toBe('idle');
    });
    expect(update).toHaveBeenCalledExactlyOnceWith(authoritative);
    expect(selectedTicket.value).toBe(workspace);
    expect(owner.attachmentGalleryUrl.value).toBeUndefined();
    expect(save).toHaveBeenCalledTimes(1);
  });

  it('closes the gallery after discarding a revision conflict whose attachment was removed (HS2-MPVP8H)', async () => {
    const initial = ticket();
    defined(initial.attachments[0]).revision = 'old';
    const selectedTicket = signal<FullTicket | null>(initial),
      api = new Api('/api/a'),
      save = vi.spyOn(api, 'updateCheckoutAttachmentMarkup').mockRejectedValue(new ApiHttpError('changed', 409));
    vi.spyOn(api, 'checkoutTicket').mockResolvedValue({
      store: 'git',
      ticket: { ...initial, store: 'git', attachments: [] },
    });
    const owner = controller(api, selectedTicket);
    owner.resetAttachmentGallery(defined(owner.galleryImages()[0]).url);
    owner.beginGalleryAnnotationSession();
    owner.attachmentGalleryAnnotations.value = [{ id: 'draft', x: 1, y: 2, width: 3, height: 4, text: '' }];
    owner.finishGalleryAnnotationSession();
    await vi.waitFor(() => {
      expect(owner.attachmentGallerySaveState.value).toBe('failed');
    });
    owner.discardGalleryAnnotationSession();
    await vi.waitFor(() => {
      expect(owner.attachmentGallerySaveState.value).toBe('idle');
    });
    expect(owner.attachmentGalleryUrl.value).toBeUndefined();
    expect(selectedTicket.value?.attachments).toEqual([]);
    expect(save).toHaveBeenCalledTimes(1);
  });

  it('discards a failed crop draft and restores persisted metadata', async () => {
    const initial = ticket(),
      selectedTicket = signal<FullTicket | null>(initial),
      api = new Api('/api/a');
    vi.spyOn(api, 'updateCheckoutAttachmentMarkup').mockRejectedValue(new Error('server rejected crop'));
    const owner = controller(api, selectedTicket),
      url = defined(owner.galleryImages()[0]).url;
    owner.resetAttachmentGallery(url);
    owner.beginGalleryAnnotationSession();
    owner.attachmentGalleryCrop.value = { x: 2, y: 3, width: 10, height: 12 };
    owner.finishGalleryAnnotationSession();
    await vi.waitFor(() => {
      expect(owner.attachmentGallerySaveState.value).toBe('failed');
    });
    expect(owner.attachmentGalleryMarkup.value).toBe(true);
    owner.discardGalleryAnnotationSession();
    expect(owner.attachmentGallerySaveState.value).toBe('idle');
    expect(owner.attachmentGalleryCrop.value).toBeUndefined();
    expect(owner.attachmentGalleryUrl.value).toBe(url);
    expect(selectedTicket.value).toBe(initial);
  });
});

function chatOwners() {
  const active = signal<Project | undefined>(project('a'));
  const selectedProjectId = signal('a');
  const conversationConnectionId = signal<string | undefined>('chat-a');
  const conversationStates = signal<Record<string, ConversationState>>({
    'chat-a': {
      messages: [
        { id: 'one', role: 'user', content: 'First' },
        { id: 'two', role: 'assistant', content: 'Second' },
      ],
    },
  });
  const driveConnectionsByProject = signal<Record<string, ToolConnection[]>>({
    a: [
      {
        id: 'chat-a',
        tool: 'codex',
        project: '/work/a',
        role: 'main',
        busy: false,
        actions: ['send_turn'],
        model: 'slow',
      },
    ],
  });
  const terminalDrawerChatsByProject = signal<Record<string, DrawerAIChat[]>>({
    a: [{ id: 'ai-chat:chat-a', connectionId: 'chat-a', name: 'Chat', tool: 'codex', model: 'slow' }],
  });
  const conversationSelections = signal<Record<string, { model?: string; effort?: string }>>({});
  const common = {
    conversationConnectionId,
    conversationStates,
    driveConnectionsByProject,
    terminalDrawerChatsByProject,
    project: () => active.value,
    showToast: vi.fn(),
    error: signal(''),
  };
  const confirmation = createConfirmation({ focused: () => undefined });
  const ai = createAiConfigurationController({
    ...common,
    confirm: confirmation.request,
    selectedProjectId,
    conversationSelections,
    conversationOpen: signal(false),
    createDrawerAIChat: vi.fn(async () => undefined),
    beginConversation: vi.fn(),
    updateConversation: vi.fn(),
    commandSettingsDefinitions: () => [],
    commandSettingsEditingId: signal<string | undefined>(undefined),
  });
  ai.aiTools.value = [
    {
      id: 'codex',
      display_name: 'Codex',
      default_model: 'slow',
      actions: ['change_model', 'change_effort'],
      models: [
        { id: 'slow', label: 'Slow', effort_levels: ['high'] },
        { id: 'fast', label: 'Fast', effort_levels: ['low', 'medium'] },
      ],
    },
  ];
  const archive = createConversationArchiveController({
    ...common,
    aiToolLabel: ai.aiToolLabel,
    conversationAiSelection: ai.conversationAiSelection,
    terminalVisibility: signal(initialTerminalVisibilityState()),
    persistTerminalVisibility: vi.fn(),
    replaceConversationStates: (next) => {
      conversationStates.value = next;
    },
    selectDrawerItem: vi.fn(),
    setTerminalDrawerVisible: vi.fn(),
  });
  return { ...common, active, selectedProjectId, conversationSelections, ai, archive, confirmation };
}

describe('AI default save feedback (HS2-EK5W6H)', () => {
  it('keeps the refused save local to Settings through a reread and clears it on a successful retry', async () => {
    const state = chatOwners();
    const saved = { tool: 'codex', model: 'slow' };
    const proposed = { tool: 'codex', model: 'fast' };
    const tools = state.ai.aiTools.value;
    state.ai.aiDefaults.value = saved;
    let refuse = true;
    vi.stubGlobal(
      'fetch',
      vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
        const url = input instanceof Request ? input.url : input.toString();
        if (url.includes('/ai-tools')) return Promise.resolve(Response.json(tools));
        if (init?.method !== 'PUT') return Promise.resolve(Response.json(saved));
        return Promise.resolve(
          refuse ? Response.json({ error: 'The AI defaults are locked.' }, { status: 409 }) : Response.json(proposed),
        );
      }),
    );

    await state.ai.saveAiDefaults(proposed);
    expect(state.ai.aiDefaults.value).toEqual(saved);
    expect(state.ai.aiSettingsSaveError('a')).toBe('The AI defaults are locked.');
    expect(state.ai.aiSettingsSaveError('b')).toBe('');
    expect(state.ai.aiSettingsMessage.value).toBe('');
    expect(state.showToast).toHaveBeenCalledExactlyOnceWith('Could not save AI defaults. The AI defaults are locked.');

    await state.ai.refreshAiConfiguration(undefined, true);
    expect(state.ai.aiSettingsSaveError('a')).toBe('The AI defaults are locked.');
    refuse = false;
    await state.ai.saveAiDefaults(proposed);
    expect(state.ai.aiDefaults.value).toEqual(proposed);
    expect(state.ai.aiSettingsSaveError('a')).toBe('');
    expect(state.showToast).toHaveBeenCalledTimes(1);
  });
});

describe('conversation feature transitions (HS2-DHYGXJ)', () => {
  it('HS2-6S1346 applies a warned chat permission mode only after the in-app confirmation', async () => {
    const state = chatOwners();
    state.ai.aiTools.value = [
      {
        ...defined(state.ai.aiTools.value[0]),
        permission_modes: [
          { id: 'ask', label: 'Ask' },
          { id: 'bypass', label: 'Bypass permissions', warning: 'Codex can run any command without asking.' },
        ],
      },
    ];
    await state.ai.selectConversationPermissionMode('ask');
    expect(state.confirmation.current.value).toBeUndefined();
    expect(state.conversationSelections.value['chat-a']).toMatchObject({ permission_mode: 'ask' });
    const declined = state.ai.selectConversationPermissionMode('bypass');
    expect(state.confirmation.current.value).toMatchObject({
      title: 'Use Bypass permissions?',
      message: 'Codex can run any command without asking.',
      confirmLabel: 'Use Bypass permissions',
      tone: 'danger',
    });
    state.confirmation.cancel();
    await declined;
    expect(state.conversationSelections.value['chat-a']).toMatchObject({ permission_mode: 'ask' });
    const accepted = state.ai.selectConversationPermissionMode('bypass');
    state.confirmation.confirm();
    await accepted;
    expect(state.conversationSelections.value['chat-a']).toMatchObject({ permission_mode: 'bypass' });
    expect(state.confirmation.current.value).toBeUndefined();
  });

  it('HS2-WMZ6Z5 cancels a whole launch, normalizes provider defaults, and refuses a retargeted project', async () => {
    const state = chatOwners();
    const plain = await state.ai.aiLaunchConfiguration('ai-shell', false);
    expect(plain?.tool).toBe('codex');
    // HS2-1D2JED: no provider picked may start a backup; a provider row or a Drive choice may not.
    expect(plain?.fallback).toBe(true);
    expect((await state.ai.aiLaunchConfiguration('ai-chat', false, 'codex'))?.fallback).toBeUndefined();
    state.ai.driveOverridesByProject.value = { [state.active.value!.id]: { tool: 'codex' } };
    expect((await state.ai.aiLaunchConfiguration('ai-chat', false))?.fallback).toBeUndefined();
    state.ai.driveOverridesByProject.value = { [state.active.value!.id]: {} };
    expect((await state.ai.aiLaunchConfiguration('ai-chat', false))?.fallback).toBe(true);
    state.ai.driveOverridesByProject.value = {};
    const cancelled = state.ai.aiLaunchConfiguration('ai-chat', true);
    state.ai.aiLaunchDialog.cancel();
    expect(await cancelled).toBeUndefined();
    const launch = state.ai.aiLaunchConfiguration('ai-shell', true);
    state.ai.aiLaunchDialog.input('model', 'fast');
    state.ai.aiLaunchDialog.input('effort', 'unsupported');
    state.ai.aiLaunchDialog.submit();
    expect(await launch).toMatchObject({ tool: 'codex', model: 'fast', effort: 'low' });
    const stale = state.ai.aiLaunchConfiguration('ai-shell', true);
    state.active.value = project('b');
    state.ai.aiLaunchDialog.submit();
    expect(await stale).toBeUndefined();
    expect(state.ai.aiLaunchDialog.state.value).toBeUndefined();
  });

  it('projects replacement model/effort state into selections, drawer chats and live connections', () => {
    const state = chatOwners();
    expect(state.ai.conversationAiSelection('chat-a')).toMatchObject({ model: 'slow', effort: 'high' });
    state.ai.selectConversationModel('fast');
    expect(state.ai.conversationAiSelection('chat-a')).toMatchObject({ model: 'fast', effort: 'low' });
    expect(defined(state.terminalDrawerChatsByProject.value.a)[0]).toMatchObject({ model: 'fast', effort: 'low' });
    expect(defined(state.driveConnectionsByProject.value.a)[0]).toMatchObject({ model: 'fast', effort: 'low' });
    state.ai.selectConversationEffort('medium');
    expect(state.ai.conversationAiSelection('chat-a')).toMatchObject({ model: 'fast', effort: 'medium' });
    state.conversationSelections.value = {};
    state.terminalDrawerChatsByProject.value = {};
    state.driveConnectionsByProject.value = {};
    expect(state.ai.conversationAiSelection('chat-a')).toMatchObject({ model: 'slow', effort: 'high' });
    state.ai.selectConversationModel('fast');
    expect(state.ai.conversationAiSelection('chat-a')).toMatchObject({ model: 'fast', effort: 'low' });
    state.ai.selectDriveModel('fast');
    state.active.value = project('b');
    state.selectedProjectId.value = 'b';
    expect(state.ai.effectiveDriveSelection()).toMatchObject({ model: 'slow' });
    expect(state.ai.effectiveDriveSelection('a')).toMatchObject({ model: 'fast' });
  });

  it('ignores late AI configuration from a replaced project', async () => {
    const state = chatOwners(),
      late = deferred<Response>();
    fetchMock.mockImplementation(async (url) => {
      if (typeof url !== 'string') throw new Error('Expected string URL');
      if (url === '/api/a/ai-tools') return late.promise;
      if (url.includes('ai-tools')) return json([{ id: 'b-tool', display_name: 'B tool', models: [] }]);
      return json({ tool: url.includes('/api/b/') ? 'b-tool' : 'a-tool' });
    });
    const first = state.ai.refreshAiConfiguration();
    state.active.value = project('b');
    state.selectedProjectId.value = 'b';
    await state.ai.refreshAiConfiguration();
    expect(state.ai.aiDefaults.value.tool).toBe('b-tool');
    late.resolve(json([{ id: 'a-tool', display_name: 'A tool', models: [] }]));
    await first;
    expect(state.ai.aiDefaults.value.tool).toBe('b-tool');
    expect(state.ai.aiToolOptions()).toEqual([{ id: 'b-tool', label: 'B tool' }]);
    expect(state.ai.aiConfigurationProjectId).toBe('b');
  });

  it('requests AI tools and settings in parallel and applies them together (HS2-QV8B7R)', async () => {
    const state = chatOwners(),
      tools = deferred<Response>(),
      settings = deferred<Response>();
    fetchMock.mockImplementation(async (url) => {
      if (typeof url !== 'string') throw new Error('Expected string URL');
      if (url.startsWith('/api/a/ai-tools')) return tools.promise;
      if (url === '/api/a/ai-settings') return settings.promise;
      throw new Error(`Unexpected ${url}`);
    });
    const loading = state.ai.refreshAiConfiguration();
    await vi.advanceTimersByTimeAsync(0);
    // Both requests are in flight before either answers.
    expect(fetchMock.mock.calls.map(([url]) => url)).toEqual(['/api/a/ai-tools', '/api/a/ai-settings']);
    expect(state.ai.aiSettingsLoading.value).toBe(true);
    // Settings answering first applies nothing until the tools arrive too.
    settings.resolve(json({ tool: 'a-tool' }));
    await vi.advanceTimersByTimeAsync(0);
    expect(state.ai.aiSettingsLoading.value).toBe(true);
    expect(state.ai.aiConfigurationProjectId).not.toBe('a');
    tools.resolve(json([{ id: 'a-tool', display_name: 'A tool', models: [] }]));
    await loading;
    expect(state.ai.aiSettingsLoading.value).toBe(false);
    expect(state.ai.aiDefaults.value.tool).toBe('a-tool');
    expect(state.ai.aiToolOptions()).toEqual([{ id: 'a-tool', label: 'A tool' }]);
    expect(state.ai.aiConfigurationProjectId).toBe('a');
    expect(state.ai.aiSettingsMessage.value).toBe('');

    // A failing settings read fails the whole refresh without applying the tools.
    fetchMock.mockReset();
    fetchMock.mockImplementation(async (url) => {
      if (typeof url !== 'string') throw new Error('Expected string URL');
      if (url.startsWith('/api/a/ai-tools')) return json([{ id: 'other', display_name: 'Other', models: [] }]);
      return new Response(JSON.stringify({ error: 'settings unavailable' }), { status: 500 });
    });
    await state.ai.refreshAiConfiguration();
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(state.ai.aiSettingsMessage.value).toContain('settings unavailable');
    expect(state.ai.aiSettingsLoading.value).toBe(false);
    expect(state.ai.aiConfigurationProjectId).toBe('');
    expect(state.ai.aiToolOptions()).toEqual([{ id: 'a-tool', label: 'A tool' }]);
  });

  it('keeps an explicit AI-tool refresh ordered before the settings read (HS2-QV8B7R)', async () => {
    const state = chatOwners(),
      tools = deferred<Response>();
    fetchMock.mockImplementation(async (url) => {
      if (typeof url !== 'string') throw new Error('Expected string URL');
      if (url === '/api/a/ai-tools?refresh=true') return tools.promise;
      if (url === '/api/a/ai-settings') return json({ tool: 'a-tool' });
      throw new Error(`Unexpected ${url}`);
    });
    const loading = state.ai.refreshAiConfiguration(undefined, true);
    await vi.advanceTimersByTimeAsync(0);
    // The settings must be validated against the rescanned tools, so they wait for the refresh.
    expect(fetchMock.mock.calls.map(([url]) => url)).toEqual(['/api/a/ai-tools?refresh=true']);
    tools.resolve(json([{ id: 'a-tool', display_name: 'A tool', models: [] }]));
    await loading;
    expect(fetchMock.mock.calls.map(([url]) => url)).toEqual(['/api/a/ai-tools?refresh=true', '/api/a/ai-settings']);
    expect(state.ai.aiDefaults.value.tool).toBe('a-tool');
    expect(state.ai.aiSettingsLoading.value).toBe(false);
  });

  it('restores cached per-project AI configuration on A→B→A without refetching (HS2-AZZ9TF)', async () => {
    const state = chatOwners();
    fetchMock.mockImplementation(async (url) => {
      if (typeof url !== 'string') throw new Error('Expected string URL');
      const owner = url.includes('/api/b/') ? 'b' : 'a';
      if (url.includes('ai-tools')) return json([{ id: `${owner}-tool`, display_name: `${owner} tool`, models: [] }]);
      return json({ tool: `${owner}-tool` });
    });
    const activate = (id: string) => {
      state.active.value = project(id);
      state.selectedProjectId.value = id;
    };
    activate('a');
    expect(state.ai.restoreAiConfiguration(project('a'))).toBe(false);
    await state.ai.refreshAiConfiguration();
    activate('b');
    expect(state.ai.restoreAiConfiguration(project('b'))).toBe(false);
    await state.ai.refreshAiConfiguration();
    const calls = fetchMock.mock.calls.length;

    activate('a');
    expect(state.ai.restoreAiConfiguration(project('a'))).toBe(true);
    expect(state.ai.aiDefaults.value.tool).toBe('a-tool');
    expect(state.ai.aiToolOptions()).toEqual([{ id: 'a-tool', label: 'a tool' }]);
    expect(state.ai.aiConfigurationProjectId).toBe('a');
    // Restoring the already-current project is a no-op that still reports current.
    expect(state.ai.restoreAiConfiguration(project('a'))).toBe(true);
    activate('b');
    expect(state.ai.restoreAiConfiguration(project('b'))).toBe(true);
    expect(state.ai.aiDefaults.value.tool).toBe('b-tool');
    expect(fetchMock.mock.calls.length).toBe(calls);

    // Eviction forgets the cache: the next activation must load again.
    state.ai.forgetAiConfiguration('a');
    activate('a');
    expect(state.ai.restoreAiConfiguration(project('a'))).toBe(false);
    await state.ai.refreshAiConfiguration();
    expect(state.ai.aiDefaults.value.tool).toBe('a-tool');
    expect(fetchMock.mock.calls.length).toBeGreaterThan(calls);
  });

  it("joins a project's pending AI read on A→B→A instead of issuing another pair (HS2-XZ3TTH)", async () => {
    const state = chatOwners(),
      heldTools = deferred<Response>();
    let failSettings = false;
    fetchMock.mockImplementation(async (url) => {
      if (typeof url !== 'string') throw new Error('Expected string URL');
      if (url === '/api/a/ai-tools' && fetchMock.mock.calls.filter(([item]) => item === url).length === 1)
        return heldTools.promise;
      const owner = url.includes('/api/b/') ? 'b' : 'a';
      if (url.includes('ai-tools')) return json([{ id: `${owner}-tool`, display_name: `${owner} tool`, models: [] }]);
      if (failSettings) return new Response(JSON.stringify({ error: 'settings unavailable' }), { status: 500 });
      return json({ tool: `${owner}-tool` });
    });
    const activate = (id: string) => {
      state.active.value = project(id);
      state.selectedProjectId.value = id;
    };
    const aiCalls = (id: string) =>
      fetchMock.mock.calls.filter(([url]) => typeof url === 'string' && url.startsWith(`/api/${id}/ai-`)).length;

    const first = state.ai.refreshAiConfiguration();
    activate('b');
    expect(state.ai.restoreAiConfiguration(project('b'))).toBe(false);
    await state.ai.refreshAiConfiguration();
    expect(state.ai.aiSettingsLoading.value).toBe(false);
    activate('a');
    expect(state.ai.restoreAiConfiguration(project('a'))).toBe(false);
    // Returning to A, and a repeated call, join A's held read: still one tools/settings pair.
    const returned = state.ai.refreshAiConfiguration();
    const repeated = state.ai.refreshAiConfiguration();
    expect(aiCalls('a')).toBe(2);
    expect(state.ai.aiSettingsLoading.value).toBe(true);
    heldTools.resolve(json([{ id: 'a-tool', display_name: 'a tool', models: [] }]));
    await Promise.all([first, returned, repeated]);
    expect(state.ai.aiDefaults.value.tool).toBe('a-tool');
    expect(state.ai.aiConfigurationProjectId).toBe('a');
    expect(state.ai.aiSettingsLoading.value).toBe(false);

    // Settled reads are not reused: the next ordinary read asks again.
    await state.ai.refreshAiConfiguration();
    expect(aiCalls('a')).toBe(4);
    // An explicit refresh never joins an ordinary read in flight.
    const ordinary = state.ai.refreshAiConfiguration();
    const explicit = state.ai.refreshAiConfiguration(undefined, true);
    await Promise.all([ordinary, explicit]);
    expect(fetchMock.mock.calls.some(([url]) => url === '/api/a/ai-tools?refresh=true')).toBe(true);
    expect(aiCalls('a')).toBe(8);

    // Forgetting a project drops its pending read: a later read is a new pair, and a failure
    // in a joined read reports through the ordinary error path, then the next read refills.
    const forgotten = state.ai.refreshAiConfiguration();
    state.ai.forgetAiConfiguration('a');
    failSettings = true;
    const fresh = state.ai.refreshAiConfiguration();
    const joined = state.ai.refreshAiConfiguration();
    await Promise.all([forgotten, fresh, joined]);
    expect(aiCalls('a')).toBe(12);
    expect(state.ai.aiSettingsMessage.value).toContain('settings unavailable');
    expect(state.ai.aiSettingsLoading.value).toBe(false);
    failSettings = false;
    await state.ai.refreshAiConfiguration();
    expect(aiCalls('a')).toBe(14);
    expect(state.ai.aiSettingsMessage.value).toBe('');
    expect(state.ai.aiConfigurationProjectId).toBe('a');
  });

  it('keeps a late answer warm for its own project but drops it after the project is forgotten', async () => {
    const state = chatOwners(),
      lateA = deferred<Response>(),
      lateC = deferred<Response>();
    fetchMock.mockImplementation(async (url) => {
      if (typeof url !== 'string') throw new Error('Expected string URL');
      if (url === '/api/a/ai-tools') return lateA.promise;
      if (url === '/api/c/ai-tools') return lateC.promise;
      const owner = url.match(/\/api\/(\w)\//)?.[1] ?? 'x';
      if (url.includes('ai-tools')) return json([{ id: `${owner}-tool`, display_name: `${owner} tool`, models: [] }]);
      return json({ tool: `${owner}-tool` });
    });
    const first = state.ai.refreshAiConfiguration(project('a'));
    const third = state.ai.refreshAiConfiguration(project('c'));
    state.active.value = project('b');
    state.selectedProjectId.value = 'b';
    await state.ai.refreshAiConfiguration();
    lateA.resolve(json([{ id: 'a-tool', display_name: 'a tool', models: [] }]));
    await first;
    state.ai.forgetAiConfiguration('c');
    lateC.resolve(json([{ id: 'c-tool', display_name: 'c tool', models: [] }]));
    await third;
    expect(state.ai.aiDefaults.value.tool).toBe('b-tool');
    state.active.value = project('a');
    state.selectedProjectId.value = 'a';
    expect(state.ai.restoreAiConfiguration(project('a'))).toBe(true);
    expect(state.ai.aiDefaults.value.tool).toBe('a-tool');
    expect(state.ai.restoreAiConfiguration(project('c'))).toBe(false);
  });

  it('selects ranges, cancels a pending export destination, then opens a fresh replacement conversation', async () => {
    const state = chatOwners(),
      { archive } = state;
    archive.pickConversationMessage('chat-a', 'two');
    archive.pickConversationMessage('chat-a', 'one', { toggle: false, extend: true });
    expect(
      archive.conversationSelectedMessages('chat-a', defined(state.conversationStates.value['chat-a']).messages),
    ).toHaveLength(2);
    archive.openConversationExport();
    expect(archive.conversationExportDialog.value).toMatchObject({
      step: 1,
      source: { projectId: 'a', conversationId: 'chat-a' },
    });
    archive.updateConversationExportDraft((draft) => ({ ...draft, scope: { kind: 'all' } }));
    const late = deferred<Response>();
    fetchMock.mockReturnValueOnce(late.promise);
    const choosing = archive.finishConversationExport();
    archive.conversationExportDialog.value = undefined;
    late.resolve(json({ destination: { selectionToken: 'chosen', displayPath: '/exports/chat', kind: 'directory' } }));
    await choosing;
    expect(archive.conversationExportDialog.value).toBeUndefined();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    archive.clearConversationSelection('chat-a');
    expect(
      archive.conversationSelectedMessages('chat-a', defined(state.conversationStates.value['chat-a']).messages),
    ).toEqual([]);
    state.active.value = project('b');
    state.conversationConnectionId.value = 'chat-b';
    state.conversationStates.value = { 'chat-b': { messages: [{ id: 'new', role: 'user', content: 'Fresh' }] } };
    archive.openConversationExport();
    expect(archive.conversationExportDialog.value).toMatchObject({
      step: 2,
      source: { projectId: 'b', conversationId: 'chat-b' },
    });
    expect(archive.conversationExportDialog.peek()?.messages.map((item) => item.id)).toEqual(['new']);
    archive.pickConversationMessage('chat-b', 'new');
    expect(
      archive.conversationSelectedMessages('chat-b', defined(state.conversationStates.value['chat-b']).messages),
    ).toHaveLength(1);
  });
});

describe('conversation export lifecycle across cancel and reopen (HS2-1S33A9)', () => {
  const destination = { selectionToken: 'chosen', displayPath: '/exports/chat', kind: 'directory' };
  const savedManifest = {
    format: 'hotsheet-conversation-export',
    manifestVersion: 1,
    exportId: 'export-1',
    revision: 4,
    exportedAt: '2026-10-28T00:00:00Z',
    source: { conversationId: 'chat-a', tool: 'codex' },
    selectedMessageIds: ['one', 'two'],
    bundle: { includeAttachments: false, includeMedia: false, includeSummary: false },
    reopen: {
      conversationId: 'chat-a',
      tool: 'codex',
      firstMessageId: 'one',
      lastMessageId: 'two',
      resumesOriginalSession: false,
    },
    entries: [],
    assets: [],
  };
  const path = (url: Parameters<typeof fetch>[0]) =>
    typeof url === 'string' ? url : url instanceof URL ? url.href : url.url;

  /** Open export A, start its chooser, cancel it, and open replacement export B. */
  async function replaceDuringChooser(settle: (late: ReturnType<typeof deferred<Response>>) => void) {
    const state = chatOwners(),
      { archive } = state,
      late = deferred<Response>();
    fetchMock.mockReturnValueOnce(late.promise);
    archive.openConversationExport();
    const choosing = archive.finishConversationExport();
    expect(archive.conversationExportDialog.value?.busy).toBe(true);
    archive.conversationExportDialog.value = undefined;
    archive.openConversationExport();
    archive.updateConversationExportDraft((draft) => ({ ...draft, scope: { kind: 'all' } }));
    const replacement = archive.conversationExportDialog.value;
    settle(late);
    await choosing;
    return { state, archive, replacement };
  }

  it('keeps a replacement export when the cancelled chooser later succeeds', async () => {
    const { archive, replacement } = await replaceDuringChooser((late) => {
      late.resolve(json({ destination }));
    });
    expect(archive.conversationExportDialog.value).toBe(replacement);
    expect(archive.conversationExportDialog.value?.draft.destination).toBeUndefined();
    expect(archive.conversationExportDialog.value?.busy).toBeFalsy();
    // The cancelled export never continues to a write.
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it('keeps a replacement export when the cancelled chooser later fails', async () => {
    const { archive, replacement } = await replaceDuringChooser((late) => {
      late.reject(new Error('chooser crashed'));
    });
    expect(archive.conversationExportDialog.value).toBe(replacement);
    expect(archive.conversationExportDialog.value?.error).toBe('');
  });

  it('applies a chooser result to its own export and keeps edits made while it was open', async () => {
    const state = chatOwners(),
      { archive } = state,
      late = deferred<Response>();
    fetchMock.mockReturnValueOnce(late.promise);
    archive.openConversationExport();
    const choosing = archive.finishConversationExport();
    // A second finish while the chooser is open is refused rather than opening another chooser.
    await archive.finishConversationExport();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    archive.updateConversationExportDraft((draft) => ({ ...draft, bundle: { ...draft.bundle, includeMedia: false } }));
    late.resolve(json({ destination: null }));
    await choosing;
    // A native cancel leaves the export open without a destination, and a later choice fills it.
    expect(archive.conversationExportDialog.value).toMatchObject({
      busy: false,
      draft: { bundle: { includeMedia: false } },
    });
    expect(archive.conversationExportDialog.value?.draft.destination).toBeUndefined();
    fetchMock.mockImplementation(async (url) => {
      if (path(url).endsWith('/destination')) return json({ destination });
      return json({ displayPath: '/exports/chat', manifest: savedManifest });
    });
    await archive.finishConversationExport();
    expect(archive.conversationExportDialog.value).toBeUndefined();
    expect(state.showToast).toHaveBeenCalledWith('Saved conversation revision 4.');
  });

  for (const outcome of ['succeeds', 'fails'] as const)
    it(`keeps a replacement export when the replaced export's write later ${outcome}`, async () => {
      const state = chatOwners(),
        { archive } = state,
        write = deferred<Response>();
      fetchMock.mockImplementation(async (url) => {
        if (path(url).endsWith('/destination')) return json({ destination });
        return write.promise;
      });
      archive.openConversationExport();
      const saving = archive.finishConversationExport();
      await vi.waitFor(() => {
        expect(fetchMock.mock.calls.some(([url]) => path(url).endsWith('/write'))).toBe(true);
      });
      archive.conversationExportDialog.value = undefined;
      archive.openConversationExport();
      const replacement = archive.conversationExportDialog.value;
      if (outcome === 'succeeds') write.resolve(json({ displayPath: '/exports/chat', manifest: savedManifest }));
      else write.reject(new Error('disk full'));
      await saving;
      expect(archive.conversationExportDialog.value).toBe(replacement);
      // The earlier export really did save, so its confirmation still appears.
      if (outcome === 'succeeds') expect(state.showToast).toHaveBeenCalledWith('Saved conversation revision 4.');
      else expect(state.showToast).not.toHaveBeenCalled();
    });

  it('reports a write failure on its own export and allows a further attempt', async () => {
    const state = chatOwners(),
      { archive } = state;
    let fail = true;
    fetchMock.mockImplementation(async (url) => {
      if (path(url).endsWith('/destination')) return json({ destination });
      if (fail) throw new Error('disk full');
      return json({ displayPath: '/exports/chat', manifest: savedManifest });
    });
    archive.openConversationExport();
    await archive.finishConversationExport();
    expect(archive.conversationExportDialog.value).toMatchObject({ busy: false, error: 'disk full' });
    fail = false;
    await archive.finishConversationExport();
    expect(archive.conversationExportDialog.value).toBeUndefined();
  });
});

describe('conversation message selection (HS2-WV88W3)', () => {
  afterEach(() => vi.unstubAllGlobals());

  it('copies and scopes downloads to a right-clicked message without replacing another selection (HS2-YR405B)', async () => {
    const state = chatOwners(),
      { archive } = state,
      writeText = vi.fn(() => Promise.resolve());
    vi.stubGlobal('navigator', { userAgent: navigator.userAgent, clipboard: { writeText } });
    state.conversationStates.value = {
      'chat-a': {
        messages: ['one', 'two', 'three'].map((id) => ({ id, role: 'user' as const, content: `Message ${id}` })),
      },
    };
    archive.pickConversationMessage('chat-a', 'one');
    archive.pickConversationMessage('chat-a', 'three', { toggle: true, extend: false });
    expect(archive.contextMessageIds('chat-a', 'one')).toEqual(['one', 'three']);
    expect(archive.contextMessageIds('chat-a', 'two')).toEqual(['two']);
    await archive.copyConversationMessages('chat-a', ['two']);
    const copied = (writeText.mock.calls[0] as unknown as [string])[0];
    expect(copied).toContain('Message two');
    expect(copied).not.toContain('Message one');
    expect(copied).not.toContain('Message three');
    archive.downloadConversationMessages('chat-a', ['two']);
    expect(archive.conversationExportDialog.value).toMatchObject({
      selectedScope: { kind: 'messages', messageIds: ['two'] },
      draft: { scope: { kind: 'messages', messageIds: ['two'] } },
    });
    archive.downloadConversationSelection('chat-a');
    expect(archive.conversationExportDialog.value).toMatchObject({
      selectedScope: { kind: 'messages', messageIds: ['one', 'three'] },
    });
    expect(archive.contextMessageIds('chat-a', 'one')).toEqual(['one', 'three']);
  });

  it('copies a non-contiguous selection with skipped-message markers and offers it as the export scope', async () => {
    const state = chatOwners(),
      { archive } = state,
      writeText = vi.fn(() => Promise.resolve());
    vi.stubGlobal('navigator', { userAgent: navigator.userAgent, clipboard: { writeText } });
    state.conversationStates.value = {
      'chat-a': {
        messages: ['one', 'two', 'three', 'four', 'five'].map((id, index) => ({
          id,
          role: index % 2 ? ('assistant' as const) : ('user' as const),
          content: `Message ${id}`,
        })),
      },
    };
    const selected = () =>
      archive
        .conversationSelectedMessages('chat-a', defined(state.conversationStates.value['chat-a']).messages)
        .map((message) => message.id);
    archive.pickConversationMessage('chat-a', 'one');
    archive.pickConversationMessage('chat-a', 'four', { toggle: true, extend: false });
    archive.pickConversationMessage('chat-a', 'five', { toggle: true, extend: false });
    expect(selected()).toEqual(['one', 'four', 'five']);
    await archive.copyConversationSelection('chat-a');
    const copied = (writeText.mock.calls[0] as unknown as [string])[0];
    expect(copied).toContain('Message one');
    expect(copied).toContain('_2 messages skipped_');
    expect(copied).not.toContain('Message two');
    expect(copied.indexOf('_2 messages skipped_')).toBeLessThan(copied.indexOf('Message four'));
    expect(copied.match(/skipped/g)).toHaveLength(1);
    expect(state.showToast).toHaveBeenCalledWith('3 selected messages copied to clipboard.');
    archive.openConversationExport();
    expect(archive.conversationExportDialog.value).toMatchObject({
      step: 1,
      selectedScope: { kind: 'messages', messageIds: ['one', 'four', 'five'] },
      draft: { scope: { kind: 'messages', messageIds: ['one', 'four', 'five'] } },
    });
    // Toggling the last pick off and empty-then-refill both leave a consistent selection.
    archive.pickConversationMessage('chat-a', 'five', { toggle: true, extend: false });
    expect(selected()).toEqual(['one', 'four']);
    archive.clearConversationSelection('chat-a');
    await archive.copyConversationSelection('chat-a');
    expect(writeText).toHaveBeenCalledTimes(1);
    archive.pickConversationMessage('chat-a', 'two', { toggle: false, extend: true });
    archive.pickConversationMessage('chat-a', 'four', { toggle: false, extend: true });
    expect(selected()).toEqual(['two', 'three', 'four']);
  });

  it('saves skip counts for a non-contiguous selection and keeps them through reopen, copy, and re-save (HS2-BZB93V)', async () => {
    const state = chatOwners(),
      { archive } = state,
      writeText = vi.fn(() => Promise.resolve()),
      writes: Array<{ request: { selectedMessageIds: string[]; skippedBefore?: Record<string, number> } }> = [];
    vi.stubGlobal('navigator', { userAgent: navigator.userAgent, clipboard: { writeText } });
    const transcript = ['one', 'two', 'three', 'four', 'five'].map((id, index) => ({
      id,
      role: index % 2 ? ('assistant' as const) : ('user' as const),
      content: `Message ${id}`,
    }));
    state.conversationStates.value = { 'chat-a': { messages: transcript } };
    const manifest = (skippedBefore?: Record<string, number>) => ({
      format: 'hotsheet-conversation-export',
      manifestVersion: 1,
      exportId: 'export-1',
      revision: 1,
      exportedAt: '2026-10-16T00:00:00Z',
      source: { conversationId: 'chat-a', tool: 'codex' },
      selectedMessageIds: ['one', 'four', 'five'],
      ...(skippedBefore ? { skippedBefore } : {}),
      bundle: { includeAttachments: false, includeMedia: false, includeSummary: false },
      reopen: {
        conversationId: 'chat-a',
        tool: 'codex',
        firstMessageId: 'one',
        lastMessageId: 'five',
        resumesOriginalSession: false,
      },
      entries: [],
      assets: [],
    });
    fetchMock.mockImplementation(async (url, init) => {
      const path = typeof url === 'string' ? url : url instanceof URL ? url.href : url.url;
      if (path.endsWith('/destination'))
        return json({ destination: { selectionToken: 'chosen', displayPath: '/exports/chat', kind: 'directory' } });
      if (path.endsWith('/write')) {
        const payload = JSON.parse(init?.body as string) as (typeof writes)[number];
        writes.push(payload);
        return json({ displayPath: '/exports/chat', manifest: manifest(payload.request.skippedBefore) });
      }
      return json({
        conversation: {
          displayPath: '/exports/chat',
          manifest: manifest({ four: 2 }),
          messages: transcript.filter((message) => ['one', 'four', 'five'].includes(message.id)),
          activity: [],
        },
      });
    });
    archive.pickConversationMessage('chat-a', 'one');
    archive.pickConversationMessage('chat-a', 'four', { toggle: true, extend: false });
    archive.pickConversationMessage('chat-a', 'five', { toggle: true, extend: false });
    archive.openConversationExport();
    await archive.finishConversationExport();
    expect(writes[0]?.request).toMatchObject({
      selectedMessageIds: ['one', 'four', 'five'],
      skippedBefore: { four: 2 },
    });
    // Reopening keeps the counts on the conversation state, so the transcript can mark the gap.
    await archive.openSavedConversation();
    const reopenedId = Object.keys(state.conversationStates.value).find((id) => id !== 'chat-a')!;
    expect(state.conversationStates.value[reopenedId]).toMatchObject({ skippedBefore: { four: 2 } });
    // Copying the whole reopened transcript still marks the two messages the bundle left out.
    archive.pickConversationMessage(reopenedId, 'one');
    archive.pickConversationMessage(reopenedId, 'five', { toggle: false, extend: true });
    await archive.copyConversationSelection(reopenedId);
    expect((writeText.mock.calls[0] as unknown as [string])[0]).toContain('_2 messages skipped_');
    // Re-saving a sub-selection adds the reopened gap to the newly skipped message.
    archive.pickConversationMessage(reopenedId, 'one');
    archive.pickConversationMessage(reopenedId, 'five', { toggle: true, extend: false });
    state.conversationConnectionId.value = reopenedId;
    archive.openConversationExport();
    await archive.finishConversationExport();
    expect(writes[1]?.request).toMatchObject({ selectedMessageIds: ['one', 'five'], skippedBefore: { five: 3 } });
  });
});

it('projects terminal/chat replacement, project switches and empty/refill without retaining render snapshots', () => {
  const state = chatOwners();
  const projects = signal([project('a'), project('b')]);
  const shellMode = signal<ProjectTabBarMode>('terminals');
  const groups = signal<TerminalDashboardGroup[]>([{ projectId: 'a', projectName: 'A', sessions: [] }]);
  const dimensions = signal({ width: 1000, height: 500 });
  const permissions = createPermissionsController({ projects, selectedProjectId: state.selectedProjectId });
  const magnified = signal<string | undefined>(undefined),
    mobileMagnified = signal<MobileMagnifiedTerminal | undefined>(undefined),
    viewportMobile = signal(false),
    coarsePointer = signal(false);
  const presentation = createTerminalPresentation({
    projects,
    project: state.project,
    shellMode,
    statsProjectId: signal<string | undefined>('b'),
    confidenceReportByProject: signal({}),
    phaseReportByProject: signal({}),
    analyticsByProject: signal({}),
    repositorySizeByProject: signal({}),
    compactionByProject: signal({}),
    canGiveFeedback: () => false,
    // HS2-NHB2XF: only project b has restricted access.
    drawerAccessNotice: (projectId) => (projectId === 'b' ? { title: 'Read-Only Access', detail: 'Why.' } : undefined),
    ai: state.ai,
    permissions,
    terminals: {
      terminalSearch: {
        model: createSearchFieldModel(),
        open: signal(false),
        results: signal(undefined),
        countCompact: signal(false),
      },
      terminalGroups: groups,
      terminalGridFullscreen: signal(false),
      terminalDrawerPendingByProject: signal({}),
      terminalDrawerClosingByProject: signal({}),
      drawerTabOrder: () => ['ai-chat:chat-a'],
      terminalDashboardSize: dimensions,
      terminalFitAcross: signal(2),
      terminalFitHigh: signal(1),
      terminalFitPhone: signal(1),
      magnifiedTerminalKey: magnified,
      terminalHiddenKeys: () => ['hidden'],
      terminalVisibleTypes: () => ['shell', 'ai', 'chat'],
      terminalDashboardLoading: signal(false),
      terminalDashboardMessage: signal(''),
      terminalContextMenu: signal<{ key: string; x: number; y: number } | undefined>(undefined),
      terminalDrawerBounds: dimensions,
      terminalDrawerFitAcross: signal(2),
      terminalDrawerFitHigh: signal(1),
      terminalDrawerSelected: signal('ai-chat:chat-a'),
      terminalDrawerMaximized: signal(false),
      mobileTerminalFocus: signal(INACTIVE_MOBILE_TERMINAL_FOCUS),
      mobileMagnifiedTerminal: () => mobileMagnified.value,
      viewportMobile,
      coarsePointer,
    },
    conversations: {
      conversationStates: state.conversationStates,
      driveConnectionsByProject: state.driveConnectionsByProject,
      terminalDrawerChatsByProject: state.terminalDrawerChatsByProject,
      conversationDrafts: signal<Record<string, string>>({}),
      conversationOpen: signal(true),
      conversationConnectionId: state.conversationConnectionId,
      conversationSelectedMessages: state.archive.conversationSelectedMessages,
    },
  });
  expect(presentation.workspaceTerminalGroups()[0]?.chats?.[0]).toMatchObject({
    tool: 'Codex',
    summary: 'Second',
    busy: false,
  });
  expect(presentation.projectTerminalDrawerProps()?.chatTabs).toHaveLength(1);
  expect(presentation.projectTerminalDrawerProps()?.accessNotice).toBeUndefined();
  expect(presentation.aiConversationSurface()).not.toBeNull();
  state.conversationStates.value = { 'chat-a': { messages: [], progress: 'Replacement' } };
  state.driveConnectionsByProject.value = {
    a: [{ ...defined(defined(state.driveConnectionsByProject.value.a)[0]), busy: true }],
  };
  expect(presentation.workspaceTerminalGroups()[0]?.chats?.[0]).toMatchObject({ summary: 'Replacement', busy: true });
  state.active.value = project('b');
  expect(presentation.projectTerminalDrawerProps()).toMatchObject({
    projectId: 'b',
    chatTabs: [],
    accessNotice: { title: 'Read-Only Access', detail: 'Why.' },
  });
  expect(presentation.aiConversationSurface()).toBeNull();
  groups.value = [];
  expect(presentation.workspaceTerminalGroups()).toEqual([]);
  shellMode.value = 'stats';
  expect(presentation.globalWorkspaceSurfaceProps()).toMatchObject({
    kind: 'stats',
    projectName: 'b',
    analytics: [{ id: 'b', state: { status: 'loading' } }],
  });
  state.active.value = undefined;
  expect(presentation.projectTerminalDrawerProps()).toBeUndefined();
  state.active.value = project('a');
  groups.value = [{ projectId: 'a', projectName: 'Refilled', sessions: [] }];
  dimensions.value = { width: 390, height: 300 };
  shellMode.value = 'terminals';
  expect(presentation.globalWorkspaceSurfaceProps()).toMatchObject({
    kind: 'terminals',
    dashboard: { width: 390, height: 300, hiddenKeys: ['hidden'], mobileMagnified: undefined },
  });
  // HS2-WMN626: phone chrome is projected only while a terminal is magnified on a phone viewport.
  const phone = { viewport: { left: 0, top: 0, width: 390, height: 500 }, keyboardVisible: true, columns: 60 };
  mobileMagnified.value = phone;
  expect(presentation.globalWorkspaceSurfaceProps()).toMatchObject({ dashboard: { mobileMagnified: undefined } });
  magnified.value = 'a:t1';
  expect(presentation.globalWorkspaceSurfaceProps()).toMatchObject({
    dashboard: { magnifiedKey: 'a:t1', mobileMagnified: phone },
  });
  expect(presentation.projectTerminalDrawerProps()).toMatchObject({ magnifiedKey: 'a:t1', mobileMagnified: phone });
  mobileMagnified.value = undefined;
  expect(presentation.projectTerminalDrawerProps()?.mobileMagnified).toBeUndefined();
  // HS2-DR549A: the drawer's phone presentation follows the app's mobile layout both ways.
  expect(presentation.projectTerminalDrawerProps()?.mobile).toBe(false);
  viewportMobile.value = true;
  expect(presentation.projectTerminalDrawerProps()?.mobile).toBe(true);
  viewportMobile.value = false;
  expect(presentation.projectTerminalDrawerProps()?.mobile).toBe(false);
  // HS2-5DHHPV: a coarse primary pointer adds desktop Copy/Paste; phones keep their own chrome; both ways.
  expect(presentation.projectTerminalDrawerProps()?.touchClipboard).toBe(false);
  coarsePointer.value = true;
  expect(presentation.projectTerminalDrawerProps()?.touchClipboard).toBe(true);
  viewportMobile.value = true;
  expect(presentation.projectTerminalDrawerProps()?.touchClipboard).toBe(false);
  viewportMobile.value = false;
  shellMode.value = 'terminals';
  expect(presentation.globalWorkspaceSurfaceProps()).toMatchObject({ dashboard: { touchClipboard: true } });
  coarsePointer.value = false;
  expect(presentation.globalWorkspaceSurfaceProps()).toMatchObject({ dashboard: { touchClipboard: false } });
  expect(presentation.projectTerminalDrawerProps()?.touchClipboard).toBe(false);
  expect(presentation.workspaceTerminalGroups()[0]?.chats?.[0]?.summary).toBe('Replacement');
});

it('isolates repeated LAN archive opens through read-only, failed resume and successful resume (HS2-76ZR5P)', async () => {
  vi.stubGlobal('crypto', { getRandomValues: crypto.getRandomValues.bind(crypto) });
  const state = chatOwners();
  let resume = false,
    fail = true;
  const ids: string[] = [];
  fetchMock.mockImplementation(async (url, init) => {
    if (url === '/__hotsheet/conversation-exports/open')
      return json({
        conversation: {
          displayPath: '/exports/saved',
          manifest: {
            format: 'hotsheet-conversation-export',
            manifestVersion: 1,
            exportId: 'saved-export',
            revision: 1,
            exportedAt: '2026-09-23T00:00:00Z',
            selectedMessageIds: ['saved-message'],
            bundle: { includeAttachments: false, includeMedia: false, includeSummary: false },
            entries: [],
            assets: [],
            source: { tool: 'codex', projectId: 'a', conversationId: 'original' },
            reopen: {
              conversationId: 'original',
              tool: 'codex',
              firstMessageId: 'saved-message',
              lastMessageId: 'saved-message',
              resumesOriginalSession: resume,
              sessionId: 'session',
            },
          },
          messages: [{ id: 'saved-message', role: 'assistant', content: 'Saved result' }],
          activity: [],
        } satisfies ConversationExportOpenResult,
      });
    const body = JSON.parse(init!.body as string);
    ids.push(body.connection_id);
    if (fail) return Response.json({ error: 'Resume unavailable' }, { status: 503 });
    return json({
      id: body.connection_id,
      tool: 'codex',
      project: '/work/a',
      role: 'main',
      busy: false,
      actions: ['send_turn'],
    } satisfies ToolConnection);
  });
  await state.archive.openSavedConversation();
  resume = true;
  await state.archive.openSavedConversation();
  fail = false;
  await state.archive.openSavedConversation();
  const tabs = defined(state.terminalDrawerChatsByProject.value.a).slice(1);
  expect(new Set(tabs.map((tab) => tab.connectionId)).size).toBe(3);
  expect(tabs.map((tab) => [tab.readOnly, tab.localOnly])).toEqual([
    [true, true],
    [true, true],
    [false, false],
  ]);
  expect(ids).toEqual(tabs.slice(1).map((tab) => tab.connectionId));
  for (const tab of tabs)
    expect(state.conversationStates.value[tab.connectionId]?.messages[0]?.content).toBe('Saved result');
  expect(state.showToast).toHaveBeenCalledWith('Opened read-only; resume failed: Resume unavailable');
  expect(state.error.value).toBe('');
});

describe('remembered-rule refresh after a saved reviewed match (HS2-9YVX6Q)', () => {
  const rule = (action: string, pattern?: { version: 1; kind: 'template' | 'regex'; expression: string }) => ({
    project: '/work/a',
    tool: 'Bash',
    action,
    exact_action: action,
    decision: 'allow',
    scope: 'always',
    created_at: '2026-10-16T00:00:00Z',
    ...(pattern ? { match_type: pattern.kind, pattern } : { match_type: 'exact' }),
  });
  const regex = { version: 1, kind: 'regex', expression: '^npm test$' } as const;
  const flush = async () => {
    for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
  };
  const failure = (status: number) => Response.json({ error: `status ${status}` }, { status });
  const calls = (method: 'GET' | 'PATCH') =>
    fetchMock.mock.calls.filter(
      ([url, options]) => url === '/api/a/permissions/rules' && (options?.method ?? 'GET') === method,
    ).length;
  async function loaded(initial: unknown[]) {
    const showToast = vi.fn();
    const owner = createPermissionsController({
      projects: signal([project('a')]),
      selectedProjectId: signal('a'),
      showToast,
    });
    fetchMock.mockResolvedValueOnce(json(initial));
    let shown: string[] = [];
    const stop = effect(() => {
      shown = owner.permissionRules('a').map((value) => value.action);
    });
    await flush();
    return { owner, stop, shown: () => shown, showToast };
  }

  it('distinguishes loading, a failed first read and an empty reply (HS2-7PW7R2)', async () => {
    const showToast = vi.fn();
    const owner = createPermissionsController({
      projects: signal([project('a')]),
      selectedProjectId: signal('a'),
      showToast,
    });
    const first = deferred<Response>();
    fetchMock.mockReturnValueOnce(first.promise);
    expect(owner.permissionRules('a')).toEqual([]);
    expect(owner.permissionRulesLoading('a')).toBe(true);
    first.resolve(failure(500));
    await flush();
    expect(owner.permissionRulesLoading('a')).toBe(false);
    expect(owner.permissionRulesMessage.value).toBe('Could not load remembered answers. status 500');
    expect(owner.unrefreshedPermissionRules.value.has('a')).toBe(true);

    const retry = deferred<Response>();
    fetchMock.mockReturnValueOnce(retry.promise);
    const retried = owner.retryPermissionRules('a');
    expect(owner.permissionRulesLoading('a')).toBe(true);
    retry.resolve(json([]));
    await retried;
    expect(owner.permissionRulesLoading('a')).toBe(false);
    expect(owner.permissionRules('a')).toEqual([]);
    expect(owner.permissionRulesMessage.value).toBe('');
    expect(showToast).not.toHaveBeenCalled();
    expect(calls('GET')).toBe(2);
    owner.dispose();
  });

  it('toasts active mutations once and suppresses a late result from another project (HS2-7PW7R2)', async () => {
    const showToast = vi.fn();
    const selectedProjectId = signal('a');
    const owner = createPermissionsController({
      projects: signal([project('a'), project('b')]),
      selectedProjectId,
      showToast,
    });
    fetchMock.mockResolvedValueOnce(json([rule('npm test')]));
    owner.permissionRules('a');
    await flush();
    const key = permissionRuleKey(rule('npm test'));
    fetchMock.mockResolvedValueOnce(new Response(null, { status: 204 }));
    await owner.changePermissionRuleDecision('a', key, 'deny');
    expect(showToast).toHaveBeenCalledExactlyOnceWith('Answer set to Disallow.');
    expect(owner.permissionRulesMessage.value).toBe('');

    const reject = deferred<Response>();
    fetchMock.mockReturnValueOnce(reject.promise);
    const changing = owner.changePermissionRuleScope('a', key, 'session');
    selectedProjectId.value = 'b';
    reject.resolve(failure(400));
    await changing;
    expect(showToast).toHaveBeenCalledTimes(1);
    expect(owner.permissionRulesMessage.value).toBe('');
    owner.dispose();
  });

  it('reports the saved match separately when the refresh GET fails, keeps the list, and recovers on retry', async () => {
    const { owner, stop, shown, showToast } = await loaded([rule('npm test')]);
    const key = permissionRuleKey(rule('npm test'));
    owner.openPermissionRuleEditor('a', key);
    fetchMock.mockResolvedValueOnce(new Response(null, { status: 204 })).mockResolvedValueOnce(failure(500));
    await owner.changePermissionRulePattern('a', key, regex);
    await flush();
    expect(owner.permissionRulesMessage.value).toBe('The list could not be refreshed. status 500');
    expect(showToast).toHaveBeenLastCalledWith('Reviewed match updated.');
    expect(shown()).toEqual(['npm test']);
    expect(owner.unrefreshedPermissionRules.value.has('a')).toBe(true);
    expect(owner.lockedPermissionRules.value.has('a')).toBe(false);
    expect(owner.permissionRuleEditorFor('a', true)).toBeUndefined();
    // No automatic retry loop while the failure stands.
    await flush();
    expect(calls('GET')).toBe(2);
    // Retry reloads the list only; the PATCH is never resubmitted.
    fetchMock.mockResolvedValueOnce(json([rule('npm test (regex)', regex)]));
    await owner.retryPermissionRules('a');
    await flush();
    expect(calls('PATCH')).toBe(1);
    expect(calls('GET')).toBe(3);
    expect(shown()).toEqual(['npm test (regex)']);
    expect(owner.unrefreshedPermissionRules.value.has('a')).toBe(false);
    expect(owner.permissionRulesMessage.value).toBe('');
    stop();
    owner.dispose();
  });

  it('a retry that fails again stays truthful, and a later rules-change refetch recovers', async () => {
    const { owner, stop, shown, showToast } = await loaded([rule('npm test')]);
    const key = permissionRuleKey(rule('npm test'));
    fetchMock.mockResolvedValueOnce(new Response(null, { status: 204 })).mockResolvedValueOnce(failure(500));
    await owner.changePermissionRulePattern('a', key, regex);
    fetchMock.mockResolvedValueOnce(failure(502));
    await owner.retryPermissionRules('a');
    expect(owner.permissionRulesMessage.value).toBe('The list could not be refreshed. status 502');
    expect(showToast).toHaveBeenCalledTimes(1);
    expect(shown()).toEqual(['npm test']);
    expect(owner.unrefreshedPermissionRules.value.has('a')).toBe(true);
    fetchMock.mockResolvedValueOnce(json([rule('npm test (regex)', regex)]));
    owner.permissionRulesChanged('a');
    await flush();
    expect(shown()).toEqual(['npm test (regex)']);
    expect(owner.unrefreshedPermissionRules.value.has('a')).toBe(false);
    expect(calls('PATCH')).toBe(1);
    stop();
    owner.dispose();
  });

  it('reports a lock found by the refresh without calling the saved match a failure', async () => {
    const { owner, stop, shown, showToast } = await loaded([rule('npm test')]);
    const key = permissionRuleKey(rule('npm test'));
    fetchMock.mockResolvedValueOnce(new Response(null, { status: 204 })).mockResolvedValueOnce(failure(503));
    await owner.changePermissionRulePattern('a', key, regex);
    expect(owner.permissionRulesMessage.value).toMatch(/^Remembered answers are locked\./);
    expect(showToast).toHaveBeenCalledExactlyOnceWith('Reviewed match updated.');
    expect(owner.lockedPermissionRules.value.has('a')).toBe(true);
    expect(owner.unrefreshedPermissionRules.value.has('a')).toBe(false);
    expect(shown()).toEqual([]);
    stop();
    owner.dispose();
  });

  it('keeps orchestrator answers listed and revocable while the vault is locked (HS2-4K43DK)', async () => {
    const orchestratorRule = {
      ...rule('Create or change tickets in API'),
      project: 'checkout:a',
      tool: 'Orchestrator',
      action: 'orchestrator:01ARZ3NDEKTSV4RRFFQ69G5FB0',
      orchestrator: {
        rule_id: '01ARZ3NDEKTSV4RRFFQ69G5FB0',
        owner_checkout_id: 'a',
        owner_label: 'A',
        target_id: '01ARZ3NDEKTSV4RRFFQ69G5FAZ',
        target_label: 'API',
        action: 'tickets_write',
      },
    };
    const urls: string[] = [];
    let listed: unknown[] = [orchestratorRule];
    fetchMock.mockImplementation(async (input, init) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      urls.push(`${init?.method ?? 'GET'} ${url}`);
      if (url === '/api/a/permissions/rules' && init?.method === 'DELETE') {
        listed = [];
        return new Response(null, { status: 204 });
      }
      if (url === '/api/a/permissions/rules') return failure(503);
      if (url === '/api/a/permissions/rules?source=orchestrator') return json(listed);
      return json([]);
    });
    const owner = createPermissionsController({ projects: signal([project('a')]), selectedProjectId: signal('a') });
    let shown: string[] = [];
    const stop = effect(() => {
      shown = owner.permissionRules('a').map((value) => value.action);
    });
    await flush();
    expect(owner.lockedPermissionRules.value.has('a')).toBe(true);
    expect(shown).toEqual([orchestratorRule.action]);
    expect(owner.permissionRulesMessage.value).toMatch(/^Remembered answers are locked\./);
    // Revoking it reloads the locked list without calling the refresh a failure.
    clickAnswer(owner, 'a', permissionRuleKey(orchestratorRule), { toggle: false, range: false }, 'preview');
    owner.requestDeleteSelectedPermissionRules('a', true, 'preview');
    await owner.applySelectedPermissionRules('a', 'delete', 'preview');
    await flush();
    expect(urls).toContain('DELETE /api/a/permissions/rules');
    expect(shown).toEqual([]);
    expect(owner.lockedPermissionRules.value.has('a')).toBe(true);
    expect(owner.unrefreshedPermissionRules.value.has('a')).toBe(false);
    expect(owner.permissionRulesMessage.value).not.toContain('Could not refresh');
    // A failed subset read is the plain locked state, never a request loop.
    fetchMock.mockImplementation(async (input) => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      return url === '/api/a/permissions/rules' ? failure(503) : failure(500);
    });
    owner.permissionRulesChanged('a');
    await flush();
    expect(shown).toEqual([]);
    expect(owner.lockedPermissionRules.value.has('a')).toBe(true);
    const before = fetchMock.mock.calls.length;
    await flush();
    expect(fetchMock.mock.calls.length).toBe(before);
    stop();
    owner.dispose();
  });

  it('waits for a load that started after the save instead of an overlapping older one', async () => {
    const { owner, stop, shown, showToast } = await loaded([rule('npm test')]);
    const key = permissionRuleKey(rule('npm test'));
    // A rules-change event starts a load, and the save lands while that load is still in flight.
    const overlapping = deferred<Response>(),
      newer = deferred<Response>();
    fetchMock
      .mockReturnValueOnce(overlapping.promise)
      .mockResolvedValueOnce(new Response(null, { status: 204 }))
      .mockReturnValueOnce(newer.promise);
    owner.permissionRulesChanged('a');
    await flush();
    expect(calls('GET')).toBe(2);
    let settled = false;
    const saving = owner.changePermissionRulePattern('a', key, regex).then(() => {
      settled = true;
    });
    await flush();
    expect(calls('PATCH')).toBe(1);
    // The pre-save load settles with pre-save rows: the save must not report from it.
    overlapping.resolve(json([rule('npm test')]));
    await flush();
    expect(settled).toBe(false);
    expect(calls('GET')).toBe(3);
    newer.resolve(json([rule('npm test (regex)', regex)]));
    await saving;
    expect(owner.permissionRulesMessage.value).toBe('');
    expect(showToast).toHaveBeenLastCalledWith('Reviewed match updated.');
    expect(shown()).toEqual(['npm test (regex)']);
    stop();
    owner.dispose();
  });

  it('reports each of repeated saves truthfully across failed and successful refreshes', async () => {
    const { owner, stop, shown, showToast } = await loaded([rule('one'), rule('two')]);
    fetchMock.mockResolvedValueOnce(new Response(null, { status: 204 })).mockResolvedValueOnce(failure(500));
    await owner.changePermissionRulePattern('a', permissionRuleKey(rule('one')), regex);
    expect(owner.permissionRulesMessage.value).toBe('The list could not be refreshed. status 500');
    expect(showToast).toHaveBeenLastCalledWith('Reviewed match updated.');
    expect(shown()).toEqual(['one', 'two']);
    fetchMock
      .mockResolvedValueOnce(new Response(null, { status: 204 }))
      .mockResolvedValueOnce(json([rule('one (regex)', regex), rule('two (regex)', regex)]));
    await owner.changePermissionRulePattern('a', permissionRuleKey(rule('two')), regex);
    expect(owner.permissionRulesMessage.value).toBe('');
    expect(showToast).toHaveBeenLastCalledWith('Reviewed match updated.');
    expect(owner.unrefreshedPermissionRules.value.has('a')).toBe(false);
    expect(shown()).toEqual(['one (regex)', 'two (regex)']);
    // A rejected save after a recovered list reports the save failure, not a refresh.
    fetchMock.mockResolvedValueOnce(failure(400));
    await owner.changePermissionRulePattern('a', permissionRuleKey(rule('one (regex)', regex)), 'exact');
    expect(owner.permissionRulesMessage.value).toBe('Could not update the match. status 400');
    expect(showToast.mock.calls).toEqual([
      ['Reviewed match updated.'],
      ['Reviewed match updated.'],
      ['Could not update the match. status 400'],
    ]);
    fetchMock.mockResolvedValueOnce(json([rule('one (regex)', regex), rule('two (regex)', regex)]));
    await owner.retryPermissionRules('a');
    expect(owner.permissionRulesMessage.value).toBe('Could not update the match. status 400');
    expect(showToast).toHaveBeenCalledTimes(3);
    expect(calls('PATCH')).toBe(3);
    expect(calls('GET')).toBe(4);
    stop();
    owner.dispose();
  });
});

describe('bulk remembered-answer summary across list refreshes (HS2-HBAEMM)', () => {
  const rule = (action: string, decision: 'allow' | 'deny' = 'allow') => ({
    project: '/work/a',
    tool: 'Bash',
    action,
    exact_action: action,
    decision,
    scope: 'always',
    created_at: '2026-10-16T00:00:00Z',
    match_type: 'exact',
  });
  const flush = async () => {
    for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
  };
  const noContent = () => new Response(null, { status: 204 });
  const failure = (status: number) => Response.json({ error: `status ${status}` }, { status });
  const calls = (method: 'GET' | 'PATCH') =>
    fetchMock.mock.calls.filter(
      ([url, options]) => url === '/api/a/permissions/rules' && (options?.method ?? 'GET') === method,
    ).length;
  // A Settings → Permissions view: it re-renders, and so queues any stale load, when what it read changes.
  async function shown(initial: unknown[]) {
    const showToast = vi.fn();
    const owner = createPermissionsController({
      projects: signal([project('a')]),
      selectedProjectId: signal('a'),
      showToast,
    });
    fetchMock.mockResolvedValueOnce(json(initial));
    let rows: string[] = [];
    const stop = effect(() => {
      rows = owner.permissionRules('a').map((value) => `${value.action}:${value.decision}`);
    });
    await flush();
    owner.openPermissionRules('a');
    owner.selectVisiblePermissionRules('a');
    return { owner, stop, rows: () => rows, showToast };
  }

  it('keeps the bulk summary through a failed refresh, retries the list only, and keeps it after recovery', async () => {
    const { owner, stop, rows, showToast } = await shown([rule('one'), rule('two')]);
    fetchMock
      .mockResolvedValueOnce(noContent())
      .mockResolvedValueOnce(failure(503))
      .mockResolvedValueOnce(failure(500));
    await owner.applySelectedPermissionRules('a', 'deny');
    await flush();
    // The shown view's automatic refetch must neither clear nor replace the bulk result.
    expect(owner.permissionRulesMessage.value).toBe(
      'Updated 1 of 2 answers. 1 failed and remain selected for retry. The list could not be refreshed. status 500',
    );
    expect(owner.unrefreshedPermissionRules.value.has('a')).toBe(true);
    expect(answerKeys('a')).toEqual([permissionRuleKey(rule('two'))]);
    expect(rows()).toEqual(['one:deny', 'two:allow']);
    expect(calls('GET')).toBe(2);
    // Retry re-reads the list only; it never resubmits a PATCH, and the bulk counts stay.
    fetchMock.mockResolvedValueOnce(failure(502));
    await owner.retryPermissionRules('a');
    await flush();
    expect(owner.permissionRulesMessage.value).toBe(
      'Updated 1 of 2 answers. 1 failed and remain selected for retry. The list could not be refreshed. status 502',
    );
    fetchMock.mockResolvedValueOnce(json([rule('one', 'deny'), rule('two')]));
    await owner.retryPermissionRules('a');
    await flush();
    expect(calls('PATCH')).toBe(2);
    expect(calls('GET')).toBe(4);
    expect(owner.unrefreshedPermissionRules.value.has('a')).toBe(false);
    expect(owner.permissionRulesMessage.value).toBe('Updated 1 of 2 answers. 1 failed and remain selected for retry.');
    expect(showToast).toHaveBeenCalledExactlyOnceWith('Updated 1 of 2 answers. 1 failed.');
    expect(rows()).toEqual(['one:deny', 'two:allow']);
    stop();
    owner.dispose();
  });

  it('reports a lock found by the refresh after the bulk result', async () => {
    const { owner, stop, rows } = await shown([rule('one')]);
    fetchMock.mockResolvedValueOnce(noContent()).mockResolvedValueOnce(failure(503));
    await owner.applySelectedPermissionRules('a', 'deny');
    await flush();
    expect(owner.permissionRulesMessage.value).toMatch(/^Updated 1 of 1 answers\. Remembered answers are locked\./);
    expect(owner.lockedPermissionRules.value.has('a')).toBe(true);
    expect(owner.unrefreshedPermissionRules.value.has('a')).toBe(false);
    expect(rows()).toEqual([]);
    stop();
    owner.dispose();
  });

  it('waits out a load that started before the bulk edit and reports from a newer one', async () => {
    const { owner, stop, rows } = await shown([rule('one')]);
    const overlapping = deferred<Response>(),
      newer = deferred<Response>();
    fetchMock
      .mockReturnValueOnce(overlapping.promise)
      .mockResolvedValueOnce(noContent())
      .mockReturnValueOnce(newer.promise);
    owner.permissionRulesChanged('a');
    await flush();
    expect(calls('GET')).toBe(2);
    let settled = false;
    const editing = owner.applySelectedPermissionRules('a', 'deny').then(() => {
      settled = true;
    });
    await flush();
    expect(calls('PATCH')).toBe(1);
    // No second GET races the older load, whose late pre-edit rows could otherwise win.
    expect(calls('GET')).toBe(2);
    // The pre-edit load settles with pre-edit rows; the bulk edit must not report from it.
    overlapping.resolve(json([rule('one')]));
    await flush();
    expect(settled).toBe(false);
    expect(calls('GET')).toBe(3);
    newer.resolve(json([rule('one', 'deny')]));
    await editing;
    await flush();
    expect(owner.permissionRulesMessage.value).toBe('Updated 1 of 1 answers.');
    expect(rows()).toEqual(['one:deny']);
    expect(calls('GET')).toBe(3);
    stop();
    owner.dispose();
  });

  it('keeps the summary through a later rules-change refetch, and each repeated bulk edit replaces the last', async () => {
    const { owner, stop, rows } = await shown([rule('one'), rule('two')]);
    fetchMock
      .mockResolvedValueOnce(noContent())
      .mockResolvedValueOnce(noContent())
      .mockResolvedValueOnce(json([rule('one', 'deny'), rule('two', 'deny')]));
    await owner.applySelectedPermissionRules('a', 'deny');
    expect(owner.permissionRulesMessage.value).toBe('Updated 2 of 2 answers.');
    // This client's own change echoes back as a rules-change event; its refetch keeps the result.
    fetchMock.mockResolvedValueOnce(json([rule('one', 'deny'), rule('two', 'deny')]));
    owner.permissionRulesChanged('a');
    await flush();
    expect(owner.permissionRulesMessage.value).toBe('Updated 2 of 2 answers.');
    fetchMock.mockResolvedValueOnce(failure(500));
    owner.permissionRulesChanged('a');
    await flush();
    expect(owner.permissionRulesMessage.value).toBe(
      'Updated 2 of 2 answers. The list could not be refreshed. status 500',
    );
    // A second bulk edit reports only itself.
    owner.filterPermissionRules('a', { decision: 'deny' });
    owner.selectVisiblePermissionRules('a');
    fetchMock
      .mockResolvedValueOnce(failure(400))
      .mockResolvedValueOnce(noContent())
      .mockResolvedValueOnce(json([rule('one', 'deny'), rule('two')]));
    await owner.applySelectedPermissionRules('a', 'allow');
    await flush();
    expect(owner.permissionRulesMessage.value).toBe('Updated 1 of 2 answers. 1 failed and remain selected for retry.');
    expect(owner.unrefreshedPermissionRules.value.has('a')).toBe(false);
    expect(rows()).toEqual(['one:deny', 'two:allow']);
    // Another status replaces the bulk result, and a later refetch does not bring it back.
    fetchMock.mockResolvedValueOnce(noContent());
    await owner.changePermissionRuleDecision('a', permissionRuleKey(rule('two')), 'deny');
    expect(owner.permissionRulesMessage.value).toBe('');
    fetchMock.mockResolvedValueOnce(json([rule('one', 'deny'), rule('two', 'deny')]));
    owner.permissionRulesChanged('a');
    await flush();
    expect(owner.permissionRulesMessage.value).not.toContain('Updated');
    stop();
    owner.dispose();
  });
});

describe('legacy-answer discard confirmation across list refreshes (HS2-JRBFSN)', () => {
  const rule = (action: string) => ({
    project: '/work/a',
    tool: 'Bash',
    action,
    exact_action: action,
    decision: 'allow',
    scope: 'always',
    created_at: '2026-10-16T00:00:00Z',
    match_type: 'exact',
  });
  const flush = async () => {
    for (let turn = 0; turn < 20; turn += 1) await vi.advanceTimersByTimeAsync(1);
  };
  const failure = (status: number) => Response.json({ error: `status ${status}` }, { status });
  const calls = (path: string, method: 'GET' | 'DELETE') =>
    fetchMock.mock.calls.filter(
      ([url, options]) => typeof url === 'string' && url.startsWith(path) && (options?.method ?? 'GET') === method,
    ).length;
  const rulesGets = () => calls('/api/a/permissions/rules', 'GET');
  const discards = () => calls('/api/a/checkouts/a/permissions/legacy', 'DELETE');
  const confirmed = '2 legacy answers discarded. Future requests need fresh approval.';
  // A shown Settings → Permissions list with the legacy discard review opened and confirmed.
  async function discarded(afterDiscard: Response[]) {
    const owner = createPermissionsController({ projects: signal([project('a')]), selectedProjectId: signal('a') });
    fetchMock.mockResolvedValueOnce(json([rule('one')]));
    let rows: string[] = [];
    const stop = effect(() => {
      rows = owner.permissionRules('a').map((value) => value.action);
    });
    await flush();
    fetchMock.mockResolvedValueOnce(json({ checkout: 'a', project_name: 'a', source: 'legacy-source', count: 2 }));
    await owner.openLegacyPermissionDiscard('a', 'legacy-source');
    fetchMock.mockResolvedValueOnce(json({ discarded: 2 }));
    for (const response of afterDiscard) fetchMock.mockResolvedValueOnce(response);
    await owner.applyLegacyPermissionDiscard();
    await flush();
    return { owner, stop, rows: () => rows };
  }

  it('keeps the confirmation after a successful refresh and its rules-change echo', async () => {
    const { owner, stop, rows } = await discarded([json([rule('one')])]);
    expect(owner.legacyDiscardFor('a')).toBeUndefined();
    // The shown view's automatic refetch must not clear the confirmation.
    expect(owner.permissionRulesMessage.value).toBe(confirmed);
    expect(rulesGets()).toBe(2);
    expect(rows()).toEqual(['one']);
    // The discard echoes back as a rules-change event; its refetch keeps the confirmation too.
    fetchMock.mockResolvedValueOnce(json([rule('one')]));
    owner.permissionRulesChanged('a');
    await flush();
    expect(rulesGets()).toBe(3);
    expect(owner.permissionRulesMessage.value).toBe(confirmed);
    fetchMock.mockResolvedValueOnce(failure(500));
    owner.permissionRulesChanged('a');
    await flush();
    expect(owner.permissionRulesMessage.value).toBe(`${confirmed} The list could not be refreshed. status 500`);
    expect(discards()).toBe(1);
    stop();
    owner.dispose();
  });

  it('reports a failed refresh after the confirmation, retries the list only, and keeps it after recovery', async () => {
    const { owner, stop, rows } = await discarded([failure(500)]);
    expect(owner.permissionRulesMessage.value).toBe(`${confirmed} The list could not be refreshed. status 500`);
    expect(owner.unrefreshedPermissionRules.value.has('a')).toBe(true);
    expect(rows()).toEqual(['one']);
    // No automatic refetch replaced the result: one GET for the view, one refresh after the discard.
    expect(rulesGets()).toBe(2);
    fetchMock.mockResolvedValueOnce(failure(502));
    await owner.retryPermissionRules('a');
    await flush();
    expect(owner.permissionRulesMessage.value).toBe(`${confirmed} The list could not be refreshed. status 502`);
    fetchMock.mockResolvedValueOnce(json([]));
    await owner.retryPermissionRules('a');
    await flush();
    expect(owner.unrefreshedPermissionRules.value.has('a')).toBe(false);
    expect(owner.permissionRulesMessage.value).toBe(confirmed);
    expect(rows()).toEqual([]);
    // Retry re-read the list only; it never resubmitted the discard.
    expect(rulesGets()).toBe(4);
    expect(discards()).toBe(1);
    stop();
    owner.dispose();
  });

  it('reports a lock found by the refresh after the confirmation', async () => {
    const { owner, stop, rows } = await discarded([failure(503)]);
    expect(owner.permissionRulesMessage.value).toMatch(
      /^2 legacy answers discarded\. Future requests need fresh approval\. Remembered answers are locked\./,
    );
    expect(owner.lockedPermissionRules.value.has('a')).toBe(true);
    expect(rows()).toEqual([]);
    stop();
    owner.dispose();
  });
});

describe('HS2-ZXPBRX Backup AI Providers batch removal', () => {
  it('removes several selected backups in one save and explains when nothing is left to add', async () => {
    const { ai } = chatOwners();
    const descriptor = defined(ai.aiTools.value[0]);
    ai.aiTools.value = ['codex', 'claude', 'gemini', 'qwen'].map((id) => ({ ...descriptor, id, display_name: id }));
    ai.aiDefaults.value = { tool: 'codex', fallback_tools: ['claude', 'gemini', 'qwen'] };
    expect(ai.backupProviderAddDisabledReason()).toBe(
      'Every installed AI provider is already the default or a backup.',
    );
    fetchMock.mockImplementation((_input, init) =>
      Promise.resolve(json(JSON.parse(typeof init?.body === 'string' ? init.body : '{}'))),
    );
    ai.removeBackupProviders(['claude', 'qwen', 'unknown']);
    await vi.waitFor(() => {
      expect(ai.aiDefaults.value.fallback_tools).toEqual(['gemini']);
    });
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(ai.backupProviderAddDisabledReason()).toBeUndefined();
    // Nothing listed changes nothing.
    ai.removeBackupProviders(['unknown']);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    ai.aiTools.value = [];
    expect(ai.backupProviderAddDisabledReason()).toBe('No AI tools are installed.');
  });
});
