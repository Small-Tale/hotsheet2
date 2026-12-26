import type { Signal } from 'kerfjs';
import { effect, signal } from 'kerfjs';

import { Api, type CommandDefinition, type CommandRun, type TicketRow } from '../api';
import { createCommandGroupDialog } from '../command-group-dialog';
import type { CommandDropTarget } from '../command-order';
import { normalizeCommandGroups } from '../command-order';
import {
  addCommandGroupName,
  commandDefinitionsFromDraft,
  commandGroupsAfterEdit,
  commandSettingsDraftJson,
  CommandSettingsSaves,
  editCommandAiSelection,
  editCommandDefinition,
  nextCommandDefinition,
  reorderCommandSettings as reorderCommandSettingsState,
} from '../command-settings-workflow';
import { CommandDialogSurface } from '../components/command-dialog-surface';
import { CommandGroupDialog } from '../components/command-group-dialog';
import { commandIconNeedsCatalog } from '../components/command-icon';
import { COMMAND_EDITOR_DIALOG_ID, type CommandSettingsLoadState } from '../components/command-settings-editor';
import { COMMAND_SETTINGS_PAGE } from '../components/command-settings-menu';
import type { TicketStatus } from '../components/status-badge';
import type { Control, Project } from '../interactions/types';
import { loadLucideCatalog } from '../lucide-catalog';
import { commandJobKey } from '../project-command-jobs';
import { projectSettingsValue, updateProjectSettingsValue } from '../project-settings-state';
import { EMPTY_SETTINGS_SELECTION, selectSettingsItem } from '../settings-selection';
import { setSettingsSelection, settingsSelectionOf } from '../settings-selection-state';
import type { WorkspacePreferences } from '../workspace-preferences';

export interface CommandsDependencies {
  projects: Signal<Project[]>;
  selectedProjectId: Signal<string>;
  /** The open project's loaded tickets, so AI launch history shows each queued ticket's status (HS2-PWNPM2). */
  tickets?: Signal<readonly TicketRow[]>;
  storedWorkspacePreferences: Pick<WorkspacePreferences, 'commandGroupExpanded' | 'commandGroupsCollapsed'>;
  /** Announces a refused command settings save; the editor keeps the inline record (HS2-M4P3QM). */
  showToast?: (message: string) => void;
}

const COMMAND_WRITE_ORDER_KEY = 'hotsheet.command-write-order.v1';
let fallbackWriteOrder: { session: string; sequence: number } | undefined;

/** Session storage survives reload, so the page-hide write stays ordered against the next page. */
function nextCommandWriteOrder(): { session: string; sequence: number } {
  let current = fallbackWriteOrder;
  try {
    const saved: unknown = JSON.parse(window.sessionStorage.getItem(COMMAND_WRITE_ORDER_KEY) ?? 'null');
    if (
      typeof saved === 'object' &&
      saved !== null &&
      'session' in saved &&
      typeof saved.session === 'string' &&
      'sequence' in saved &&
      typeof saved.sequence === 'number' &&
      Number.isSafeInteger(saved.sequence) &&
      saved.sequence >= 0
    )
      current = { session: saved.session, sequence: saved.sequence };
  } catch {
    // Storage may be disabled; in-memory ordering still protects this page's concurrent writes.
  }
  const next = {
    session: current?.session ?? crypto.randomUUID(),
    sequence: (current?.sequence ?? 0) + 1,
  };
  fallbackWriteOrder = next;
  try {
    window.sessionStorage.setItem(COMMAND_WRITE_ORDER_KEY, JSON.stringify(next));
  } catch {
    // A disabled store limits ordering to this page lifetime.
  }
  return next;
}

/** Own project command drafts, selection, autosave and run-dialog projection. */
export function createCommandsController({
  projects,
  selectedProjectId,
  storedWorkspacePreferences,
  tickets,
  showToast,
}: CommandsDependencies) {
  const commandDefinitions = signal<CommandDefinition[]>([]),
    commandRuns = signal<CommandRun[]>([]),
    commandGroupExpanded = signal(storedWorkspacePreferences.commandGroupExpanded),
    commandGroupsCollapsed = signal(storedWorkspacePreferences.commandGroupsCollapsed),
    commandDialogId = signal<string | undefined>(undefined),
    commandStopConfirmation = signal(false),
    commandSettingsEditingId = signal<string | undefined>(undefined),
    commandSettingsDraftsByProject = signal<Record<string, string>>({}),
    commandSettingsMessagesByProject = signal<Record<string, string>>({}),
    commandSettingsExtraGroupsByProject = signal<Record<string, string[]>>({}),
    /** Projects whose command settings have loaded the revisions a write must name (HS2-A6K8D5). */
    commandSettingsReadyByProject = signal<Partial<Record<string, true>>>({}),
    /** Why a project's first command settings read failed, until a retry or a later read succeeds (HS2-BZKTDC). */
    commandSettingsLoadErrorsByProject = signal<Partial<Record<string, string>>>({}),
    commandIconSearch = signal('');
  const messageRevisions = new Map<string, number>();
  const groupFailureRevisions = new Map<string, number>();
  // Lazily load the full Lucide catalog once a project's commands reference an icon outside the
  // bundled popular set, so the sidebar can render those custom icons without a picker being opened.
  effect(() => {
    if (commandDefinitions.value.some((command) => commandIconNeedsCatalog(command.icon))) void loadLucideCatalog();
  });
  // A host can upgrade while its old program dialog is open. The refreshed definition moves that
  // command to Jobs; do not keep the legacy dialog selected (HS2-YT619Z).
  effect(() => {
    const selected = commandDefinitions.value.find((command) => command.id === commandDialogId.value);
    if (selected && commandJobKey(selected) !== undefined) {
      commandDialogId.value = undefined;
      commandStopConfirmation.value = false;
    }
  });
  const commandSettingsDraft = (projectId = selectedProjectId.value) =>
    projectSettingsValue(
      commandSettingsDraftsByProject.value,
      projectId,
      commandSettingsDraftJson(commandDefinitions.value),
    );
  const commandSettingsMessage = (projectId = selectedProjectId.value) =>
    projectSettingsValue(commandSettingsMessagesByProject.value, projectId, '');
  function setCommandSettingsDraft(projectId: string, draft: string) {
    commandSettingsDraftsByProject.value = updateProjectSettingsValue(
      commandSettingsDraftsByProject.value,
      projectId,
      draft,
    );
  }
  function setCommandSettingsMessage(projectId: string, message: string) {
    messageRevisions.set(projectId, (messageRevisions.get(projectId) ?? 0) + 1);
    commandSettingsMessagesByProject.value = updateProjectSettingsValue(
      commandSettingsMessagesByProject.value,
      projectId,
      message,
    );
  }
  function commandSettingsDefinitions(projectId = selectedProjectId.value): CommandDefinition[] {
    return commandDefinitionsFromDraft(commandSettingsDraft(projectId), commandDefinitions.value);
  }
  function setCommandSettingsDefinitions(projectId: string, definitions: CommandDefinition[]) {
    setCommandSettingsDraft(projectId, commandSettingsDraftJson(definitions));
    setCommandSettingsMessage(projectId, '');
  }
  /**
   * The selected commands (HS2-8VAEM7): the shared settings selection of the project's `commands` page,
   * which `wireSettingsSelection` changes on click, Cmd/Ctrl-click and Shift-click like every settings list.
   */
  function commandSelection(projectId = selectedProjectId.value): string[] {
    return [...settingsSelectionOf(projectId, COMMAND_SETTINGS_PAGE).ids];
  }
  /** Select just `id` (or nothing), as adding, deleting or a single-row drag does. */
  function selectCommandSetting(projectId: string, id: string | undefined) {
    setSettingsSelection(projectId, COMMAND_SETTINGS_PAGE, id ? { ids: [id], anchor: id } : EMPTY_SETTINGS_SELECTION);
  }
  /** Apply a click with Cmd/Ctrl (toggle) or Shift (range) intent, through the shared selection model. */
  function selectCommandRow(projectId: string, id: string, intent: { toggle?: boolean; range?: boolean }) {
    setSettingsSelection(
      projectId,
      COMMAND_SETTINGS_PAGE,
      selectSettingsItem(
        settingsSelectionOf(projectId, COMMAND_SETTINGS_PAGE),
        commandSettingsDefinitions(projectId).map((command) => command.id),
        id,
        { metaKey: Boolean(intent.toggle), ctrlKey: false, shiftKey: Boolean(intent.range) },
        true,
      ),
    );
  }
  function updateCommandSetting(projectId: string, id: string, field: string, value: string) {
    setCommandSettingsDefinitions(
      projectId,
      editCommandDefinition(commandSettingsDefinitions(projectId), id, field, value),
    );
    if (field === 'id') {
      selectCommandSetting(projectId, value);
      if (commandSettingsEditingId.value === id) commandSettingsEditingId.value = value;
    }
    scheduleCommandAutosave(projectId);
  }
  function updateCommandAiSelection(
    projectId: string,
    id: string,
    selection: Partial<Pick<CommandDefinition, 'tool' | 'model' | 'effort'>>,
  ) {
    setCommandSettingsDefinitions(
      projectId,
      editCommandAiSelection(commandSettingsDefinitions(projectId), id, selection),
    );
    scheduleCommandAutosave(projectId);
  }
  function addCommandSetting(projectId: string) {
    const definitions = commandSettingsDefinitions(projectId),
      next = nextCommandDefinition(definitions),
      id = next.id;
    setCommandSettingsDefinitions(projectId, [...definitions, next]);
    selectCommandSetting(projectId, id);
    scheduleCommandAutosave(projectId);
    return id;
  }
  /**
   * Delete the selected commands (HS2-8VAEM7) in one definitions write and one autosave; one id is the
   * single `deleteCommandSetting`. The next remaining command after the first deleted becomes the selection.
   */
  function deleteCommandSettings(projectId: string, ids: readonly string[]) {
    const [only] = ids;
    if (only === undefined) return;
    if (ids.length === 1) {
      deleteCommandSetting(projectId, only);
      return;
    }
    const removed = new Set(ids),
      definitions = commandSettingsDefinitions(projectId),
      index = definitions.findIndex((command) => removed.has(command.id)),
      next = definitions.filter((command) => !removed.has(command.id));
    if (next.length === definitions.length) return;
    setCommandSettingsDefinitions(projectId, next);
    keepEmptiedCommandGroups(projectId, definitions, next);
    selectCommandSetting(projectId, next[Math.min(Math.max(index, 0), next.length - 1)]?.id);
    scheduleCommandAutosave(projectId);
    const editing = commandSettingsEditingId.value;
    if (editing && removed.has(editing)) {
      commandSettingsEditingId.value = undefined;
      // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- Defensive runtime boundary intentionally exceeds its total static type. (HS2-W3RDCB)
      (document.querySelector(`#${COMMAND_EDITOR_DIALOG_ID}`) as Control).hidePopover?.();
    }
  }
  function deleteCommandSetting(projectId: string, id: string) {
    const definitions = commandSettingsDefinitions(projectId),
      index = definitions.findIndex((command) => command.id === id),
      next = definitions.filter((command) => command.id !== id);
    setCommandSettingsDefinitions(projectId, next);
    keepEmptiedCommandGroups(projectId, definitions, next);
    selectCommandSetting(projectId, next[Math.min(Math.max(index, 0), next.length - 1)]?.id);
    scheduleCommandAutosave(projectId);
    if (commandSettingsEditingId.value === id) {
      commandSettingsEditingId.value = undefined;
      // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- Defensive runtime boundary intentionally exceeds its total static type. (HS2-W3RDCB)
      (document.querySelector(`#${COMMAND_EDITOR_DIALOG_ID}`) as Control).hidePopover?.();
    }
  }
  function commandSettingsExtraGroups(projectId = selectedProjectId.value) {
    return commandSettingsExtraGroupsByProject.value[projectId] ?? [];
  }
  function setCommandSettingsExtraGroups(projectId: string, groups: readonly string[]) {
    commandSettingsExtraGroupsByProject.value = {
      ...commandSettingsExtraGroupsByProject.value,
      [projectId]: normalizeCommandGroups(groups),
    };
  }
  const commandSettingsSaves = new CommandSettingsSaves({
    projectPath: (projectId) => projects.value.find((item) => item.id === projectId)?.apiPath,
    definitions: commandSettingsDefinitions,
    groups: commandSettingsExtraGroups,
    setMessage: setCommandSettingsMessage,
    saveFailed: (_projectId, message) => {
      showToast?.(`Could not save command settings. ${message}`);
    },
    commandSaved: (projectId, definitions) => {
      if (selectedProjectId.value === projectId) commandDefinitions.value = definitions;
    },
    groupsLoaded: setCommandSettingsExtraGroups,
    groupsFailed: (projectId) => {
      groupFailureRevisions.set(projectId, messageRevisions.get(projectId) ?? 0);
    },
    groupsSaved: (projectId) => {
      const failedRevision = groupFailureRevisions.get(projectId);
      if (failedRevision !== undefined && messageRevisions.get(projectId) === failedRevision)
        setCommandSettingsMessage(projectId, '');
      groupFailureRevisions.delete(projectId);
    },
    nextWriteOrder: nextCommandWriteOrder,
    saveCommands: (path, definitions, options) => new Api(path).saveCommandsWithRevision(definitions, options),
    saveGroups: (path, groups, expectedRevision) =>
      new Api(path).saveCommandGroupsWithRevision(groups, expectedRevision),
  });
  function changeCommandGroups(projectId: string, groups: readonly string[]) {
    const before = commandSettingsExtraGroups(projectId);
    setCommandSettingsExtraGroups(projectId, groups);
    if (JSON.stringify(before) !== JSON.stringify(commandSettingsExtraGroups(projectId)))
      void commandSettingsSaves.saveGroups(projectId);
  }
  /** Keep any group a command edit emptied, so emptying a group never silently deletes it. */
  function keepEmptiedCommandGroups(
    projectId: string,
    before: readonly CommandDefinition[],
    after: readonly CommandDefinition[],
  ) {
    changeCommandGroups(projectId, commandGroupsAfterEdit(before, after, commandSettingsExtraGroups(projectId)));
  }
  /** Adopt the server's kept command groups unless a local group save is still in flight. */
  function loadCommandGroups(projectId: string, groups: readonly string[], since?: string) {
    commandSettingsSaves.loadGroups(projectId, groups, since);
  }
  function loadCommandRevisions(projectId: string, commands: string, groups: string, since?: string) {
    commandSettingsSaves.loadRevisions(projectId, commands, groups, since);
    if (commandSettingsSaves.hasRevisions(projectId) && !commandSettingsReadyByProject.value[projectId]) {
      commandSettingsReadyByProject.value = { ...commandSettingsReadyByProject.value, [projectId]: true };
      clearCommandSettingsLoadError(projectId);
    }
  }
  function clearCommandSettingsLoadError(projectId: string) {
    if (commandSettingsLoadErrorsByProject.value[projectId] === undefined) return;
    commandSettingsLoadErrorsByProject.value = Object.fromEntries(
      Object.entries(commandSettingsLoadErrorsByProject.value).filter(([id]) => id !== projectId),
    );
  }
  /**
   * Record that a command settings read failed. Before the project's first load succeeds the editor
   * shows this as its failed-load state with a Retry action, and returns true; afterwards the caller
   * reports the failure in the editor's status line instead (HS2-BZKTDC).
   */
  function commandSettingsLoadFailed(projectId: string, message: string) {
    if (commandSettingsReady(projectId)) return false;
    commandSettingsLoadErrorsByProject.value = { ...commandSettingsLoadErrorsByProject.value, [projectId]: message };
    return true;
  }
  /** Retry a failed first load: the editor shows its loading state again until the read answers (HS2-BZKTDC). */
  function retryCommandSettingsLoad(projectId: string) {
    clearCommandSettingsLoadError(projectId);
  }
  /**
   * The editor's load state: `loading` until the first read supplies the revisions, `failed` when that
   * read failed and no retry is under way, then `ready` (HS2-BZKTDC). Never "no commands" while loading.
   */
  function commandSettingsLoadState(projectId: string): CommandSettingsLoadState {
    if (commandSettingsReady(projectId)) return 'ready';
    return commandSettingsLoadErrorsByProject.value[projectId] === undefined ? 'loading' : 'failed';
  }
  function commandSettingsLoadError(projectId: string) {
    return commandSettingsLoadErrorsByProject.value[projectId];
  }
  /**
   * Before its first load a project's editor shows no commands or groups, and a write would name no
   * revision, so the server rejects it as a conflict that only a reload clears (HS2-A6K8D5).
   */
  function commandSettingsReady(projectId: string) {
    return commandSettingsReadyByProject.value[projectId] === true;
  }
  /** Capture before a refresh reads the server, then pass to the loads (HS2-A6K8D5). */
  function commandSettingsWriteVersion(projectId: string) {
    return commandSettingsSaves.writeVersion(projectId);
  }
  function hasCommandSettingsConflict(projectId: string) {
    return commandSettingsSaves.hasConflict(projectId);
  }
  function reorderCommandSettings(projectId: string, sourceIds: readonly string[], target: CommandDropTarget) {
    const next = reorderCommandSettingsState(
      commandSettingsDefinitions(projectId),
      commandSettingsExtraGroups(projectId),
      sourceIds,
      target,
    );
    setCommandSettingsDefinitions(projectId, next.definitions);
    changeCommandGroups(projectId, next.groups);
    scheduleCommandAutosave(projectId);
  }
  const commandGroupDialog = createCommandGroupDialog((projectId, name) => {
    const result = addCommandGroupName(
      name,
      commandSettingsDefinitions(projectId),
      commandSettingsExtraGroups(projectId),
    );
    if (result.groups) changeCommandGroups(projectId, result.groups);
    return result.message;
  });
  const addCommandGroup = (projectId: string) => {
    commandGroupDialog.open(projectId);
  };
  function deleteCommandGroup(projectId: string, group: string) {
    changeCommandGroups(
      projectId,
      commandSettingsExtraGroups(projectId).filter((item) => item !== group),
    );
  }
  function scheduleCommandAutosave(projectId: string) {
    commandSettingsSaves.schedule(projectId);
  }
  /**
   * Save every pending command edit now (HS2-25HAK3). Called when the page hides, so a reload or
   * closed tab inside the debounce window keeps the edit; `keepalive` lets the write outlive the page.
   */
  function flushCommandAutosaves() {
    commandSettingsSaves.flush();
  }

  function commandRunFor(commandId: string) {
    return commandRuns.value.find((run) => run.command_id === commandId);
  }

  function commandIcon(command: CommandDefinition): string {
    return (
      command.icon ??
      (command.kind === 'ai' ||
      command.program?.includes('hotsheet') ||
      command.args?.some((value) => value.includes('trigger'))
        ? 'send'
        : command.id.includes('test') || command.title.toLowerCase().includes('test')
          ? 'test'
          : 'build')
    );
  }

  function commandDialogSurface() {
    const id = commandDialogId.value,
      command = commandDefinitions.value.find((item) => item.id === id),
      run = id ? commandRunFor(id) : undefined,
      launches = commandRuns.value.filter((item) => item.command_id === id && item.launch),
      queued = new Set(launches.flatMap((item) => (item.launch?.ticket_slug ? [item.launch.ticket_slug] : []))),
      launchTickets = Object.fromEntries(
        (tickets?.value ?? []).flatMap((ticket) =>
          queued.has(ticket.slug) && ticket.status
            ? [[ticket.slug, { title: ticket.title, status: ticket.status as TicketStatus }] as const]
            : [],
        ),
      );
    return (
      <>
        <CommandDialogSurface
          command={command}
          run={run}
          confirmStop={commandStopConfirmation.value}
          launches={launches}
          launchTickets={launchTickets}
        />
        <CommandGroupDialog state={commandGroupDialog.state.value} />
      </>
    );
  }

  return {
    commandDefinitions,
    commandRuns,
    commandGroupExpanded,
    commandGroupsCollapsed,
    commandDialogId,
    commandStopConfirmation,
    commandSettingsEditingId,
    commandSettingsDraftsByProject,
    commandSettingsMessagesByProject,
    commandSettingsExtraGroupsByProject,
    commandIconSearch,
    commandSettingsMessage,
    setCommandSettingsDraft,
    setCommandSettingsMessage,
    commandSettingsDefinitions,
    commandSelection,
    selectCommandSetting,
    selectCommandRow,
    updateCommandSetting,
    updateCommandAiSelection,
    addCommandSetting,
    deleteCommandSetting,
    deleteCommandSettings,
    commandSettingsExtraGroups,
    loadCommandGroups,
    loadCommandRevisions,
    commandSettingsWriteVersion,
    commandSettingsReady,
    commandSettingsLoadState,
    commandSettingsLoadError,
    commandSettingsLoadFailed,
    retryCommandSettingsLoad,
    hasCommandSettingsConflict,
    reorderCommandSettings,
    addCommandGroup,
    commandGroupDialog,
    deleteCommandGroup,
    flushCommandAutosaves,
    commandRunFor,
    commandIcon,
    commandDialogSurface,
  };
}
