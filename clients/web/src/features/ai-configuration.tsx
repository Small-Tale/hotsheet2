import { closePopupMenu, isPopupMenuOpen } from '@kerfjs/ui/popup-menu';
import type { ListReorderTarget } from '@kerfjs/ui/wire-list-reorder';
import type { Signal } from 'kerfjs';
import { signal } from 'kerfjs';

import { type ConversationState, EMPTY_CONVERSATION } from '../ai-conversation';
import { createAiLaunchDialog } from '../ai-launch-dialog';
import {
  compatiblePermissionMode,
  providerSelection,
  usesDefaultDrive,
  withBackupOrder,
  withProviderSelection,
  withToolOrder,
} from '../ai-provider-defaults';
import {
  type AiLaunchSelection,
  type AiPermissionMode,
  type AiToolDefaults,
  type AiToolDescriptor,
  Api,
  type CommandDefinition,
  type ToolConnection,
} from '../api';
import { type AiBackupDialogState } from '../components/ai-tool-settings';
import { COMMAND_EDITOR_DIALOG_ID } from '../components/command-settings-editor';
import { type ManualModelDialogState } from '../components/manual-model-dialog';
import type { Confirm } from '../confirmation';
import { syncControlledOpen } from '../controlled-open';
import { conversationTranscriptMarkdown } from '../conversation-export';
import { pinConversationsAfterSend } from '../conversation-scroll';
import type { Control, Project } from '../interactions/types';
import { errorText } from '../json-value';
import { compatibleAiEffort, type DrawerAIChat, keptEffort } from '../project-drive';

export interface AiConfigurationDependencies {
  /** The shared in-app confirmation for warned permission modes (HS2-6S1346). */
  confirm: Confirm;
  selectedProjectId: Signal<string>;
  project: () => Project | undefined;
  conversationConnectionId: Signal<string | undefined>;
  conversationSelections: Signal<Record<string, { model?: string; effort?: string; permission_mode?: string }>>;
  terminalDrawerChatsByProject: Signal<Record<string, DrawerAIChat[]>>;
  driveConnectionsByProject: Signal<Record<string, ToolConnection[]>>;
  conversationStates: Signal<Record<string, ConversationState>>;
  conversationOpen: Signal<boolean>;
  createDrawerAIChat: (selection: AiToolDefaults) => Promise<{ connectionId: string } | undefined>;
  showToast: (message: string) => void;
  beginConversation: (connectionId: string, content: string) => { turnId: string; finish: () => void } | undefined;
  updateConversation: (connectionId: string, update: (state: ConversationState) => ConversationState) => void;
  error: Signal<string>;
  commandSettingsDefinitions: (projectId?: string) => CommandDefinition[];
  commandSettingsEditingId: Signal<string | undefined>;
}

export function createAiConfigurationController(dependencies: AiConfigurationDependencies) {
  const {
    selectedProjectId,
    project,
    conversationConnectionId,
    conversationSelections,
    terminalDrawerChatsByProject,
    driveConnectionsByProject,
    conversationStates,
    conversationOpen,
    createDrawerAIChat,
    showToast,
    beginConversation,
    updateConversation,
    commandSettingsDefinitions,
    commandSettingsEditingId,
    confirm,
  } = dependencies;
  /** A mode that removes a safety net runs only after this explicit, in-app opt-in (HS2-6S1346). */
  function confirmPermissionMode(mode: AiPermissionMode) {
    return confirm({
      title: `Use ${mode.label}?`,
      message: mode.warning,
      confirmLabel: `Use ${mode.label}`,
      tone: 'danger',
    });
  }
  const aiTools = signal<AiToolDescriptor[]>([]),
    aiDefaults = signal<AiToolDefaults>({ tool: 'codex' }),
    aiSettingsLoading = signal(false),
    aiSettingsMessage = signal(''),
    aiSettingsSaveErrors = signal(new Map<string, string>()),
    driveOptionsOpen = signal(false),
    driveOptionsAnchor = signal<{ x: number; y: number } | undefined>(undefined),
    driveOverridesByProject = signal<Record<string, Partial<AiToolDefaults>>>({}),
    manualModelDialog = signal<ManualModelDialogState | undefined>(undefined),
    // Project Settings › AI tools › Add Backup Provider (HS2-CKEHAW).
    addBackupDialog = signal<AiBackupDialogState | undefined>(undefined);
  let aiConfigurationProjectId = '';
  // Per-project AI tool inventory + defaults so a warm project tab switch restores them without a
  // blocking refetch (HS2-AZZ9TF). The runtime drops entries when a project closes or is LRU-evicted.
  const aiConfigurationByProject = new Map<string, { tools: AiToolDescriptor[]; defaults: AiToolDefaults }>();
  // Bumped by forgetAiConfiguration so a request that was in flight when its project closed or was
  // evicted cannot re-populate the cache afterwards.
  const aiConfigurationEpochs = new Map<string, number>();
  // The ordinary (non-refresh) read still in flight for each project. Returning to a project whose read
  // has not answered joins it instead of issuing another pair: a slow AI-tool discovery otherwise leaves
  // A→B→A holding six requests, the browser's whole per-origin connection pool (HS2-XZ3TTH).
  const aiConfigurationReads = new Map<string, Promise<void>>();

  const aiSettingsSaveError = (projectId: string) => aiSettingsSaveErrors.value.get(projectId) ?? '';

  function setAiSettingsSaveError(projectId: string, message: string) {
    if (aiSettingsSaveError(projectId) === message) return;
    const errors = new Map(aiSettingsSaveErrors.value);
    if (message) errors.set(projectId, message);
    else errors.delete(projectId);
    aiSettingsSaveErrors.value = errors;
  }

  function aiToolLabel(tool: string) {
    return (
      aiTools.value.find((item) => item.id === tool)?.display_name ??
      `${tool.slice(0, 1).toUpperCase()}${tool.slice(1)}`
    );
  }

  /**
   * A complete selection for a request: the requested tool (else the project's default provider)
   * with the requested model and effort, else that provider's own saved defaults (HS2-EK24KF), else
   * its manifest defaults; the effort is kept only when the model supports it.
   */
  function normalizedAiSelection(value: Partial<AiToolDefaults> = {}): AiToolDefaults {
    const tool = value.tool ?? (aiDefaults.value.tool || aiTools.value[0]?.id || 'codex'),
      base = providerSelection(aiDefaults.value, aiTools.value, tool),
      descriptor = aiTools.value.find((item) => item.id === tool),
      model = value.model ?? base.model,
      efforts = descriptor?.models.find((item) => item.id === model)?.effort_levels ?? [],
      requestedEffort = value.effort ?? (model === base.model ? base.effort : undefined) ?? descriptor?.default_effort,
      effort = requestedEffort && efforts.includes(requestedEffort) ? requestedEffort : efforts.at(0),
      permissionMode = compatiblePermissionMode(descriptor, value.permission_mode, base.permission_mode);
    return {
      tool,
      ...(model ? { model } : {}),
      ...(effort ? { effort } : {}),
      ...(permissionMode ? { permission_mode: permissionMode } : {}),
    };
  }

  function effectiveCommandAiSelection(command: CommandDefinition): AiToolDefaults {
    return normalizedAiSelection({
      tool: command.tool ?? aiDefaults.value.tool,
      model: command.model ?? (!command.tool ? aiDefaults.value.model : undefined),
      effort: command.effort ?? (!command.tool && !command.model ? aiDefaults.value.effort : undefined),
    });
  }

  function effectiveDriveSelection(projectId = selectedProjectId.value) {
    return normalizedAiSelection(driveOverridesByProject.value[projectId]);
  }

  function selectDriveModel(model: string) {
    const current = project();
    if (!current || !model) return;
    const active = effectiveDriveSelection(current.id),
      descriptor = aiTools.value.find((item) => item.id === active.tool),
      effort = keptEffort(descriptor?.models.find((item) => item.id === model)?.effort_levels, active.effort);
    driveOverridesByProject.value = {
      ...driveOverridesByProject.value,
      [current.id]: { tool: active.tool, model, ...(effort ? { effort } : {}) },
    };
  }

  /**
   * Save one provider's default model for this project (HS2-EK24KF), keeping its previous effort when
   * the new model supports it, else the model's first supported effort (HS2-M0HWPH).
   */
  function selectDefaultModel(model: string, tool = aiDefaults.value.tool) {
    if (!model) return;
    const descriptor = aiTools.value.find((item) => item.id === tool),
      previous = providerSelection(aiDefaults.value, aiTools.value, tool).effort,
      effort = keptEffort(descriptor?.models.find((item) => item.id === model)?.effort_levels, previous);
    void saveAiDefaults(withProviderSelection(aiDefaults.value, tool, { model, ...(effort ? { effort } : {}) }));
  }

  /** Save one provider's default effort, keeping its model. */
  function selectDefaultEffort(effort: string, tool = aiDefaults.value.tool) {
    const current = providerSelection(aiDefaults.value, aiTools.value, tool);
    void saveAiDefaults(withProviderSelection(aiDefaults.value, tool, { model: current.model, effort }));
  }

  /**
   * Save one provider's default permission mode for this project (HS2-NHRDMW). A mode that removes a
   * safety net (its descriptor carries a `warning`) is an explicit opt-in: the user confirms it first in
   * the in-app confirmation (HS2-6S1346). Resolves whether the mode was saved.
   */
  async function selectDefaultPermissionMode(mode: string, tool = aiDefaults.value.tool) {
    const descriptor = aiTools.value.find((item) => item.id === tool),
      declared = descriptor?.permission_modes?.find((item) => item.id === mode);
    if (!declared) return false;
    if (declared.warning && !(await confirmPermissionMode(declared))) return false;
    const current = providerSelection(aiDefaults.value, aiTools.value, tool);
    void saveAiDefaults(
      withProviderSelection(aiDefaults.value, tool, {
        model: current.model,
        effort: current.effort,
        permission_mode: mode,
      }),
    );
    return true;
  }

  /** Make `tool` the project's default provider, carrying its own saved model and effort. */
  function selectDefaultProvider(tool: string) {
    const order = [tool, aiDefaults.value.tool, ...(aiDefaults.value.fallback_tools ?? [])].filter(
      (id, index, ids) => ids.indexOf(id) === index,
    );
    void saveAiDefaults(withToolOrder(aiDefaults.value, aiTools.value, order));
  }

  function addBackupProvider(tool: string) {
    const order = [aiDefaults.value.tool, ...(aiDefaults.value.fallback_tools ?? [])];
    if (!tool || order.includes(tool) || !aiTools.value.some((candidate) => candidate.id === tool)) return;
    void saveAiDefaults(withToolOrder(aiDefaults.value, aiTools.value, [...order, tool]));
  }

  /** A dragged or Alt+Shift+Arrow-moved Backup AI Provider row lands beside another (HS2-83KTJF). */
  function placeBackupProvider(sourceIds: readonly string[], target: ListReorderTarget) {
    const next = withBackupOrder(aiDefaults.value, aiTools.value, sourceIds, target);
    if (next !== aiDefaults.value) void saveAiDefaults(next);
  }

  /** The providers the Add Backup Provider dialog offers: installed, neither default nor backup. */
  const unusedBackupProviders = () => {
    const order = [aiDefaults.value.tool, ...(aiDefaults.value.fallback_tools ?? [])];
    return aiTools.value.filter((tool) => !order.includes(tool.id));
  };
  /** Open Add Backup Provider with the first unused provider chosen (HS2-CKEHAW). */
  function openAddBackupDialog() {
    const first = unusedBackupProviders().at(0);
    if (!first) return;
    addBackupDialog.value = { choice: first.id };
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        syncControlledOpen(document);
      }),
    );
  }
  function chooseAddBackup(tool: string) {
    if (addBackupDialog.value && unusedBackupProviders().some((candidate) => candidate.id === tool))
      addBackupDialog.value = { choice: tool };
  }
  function closeAddBackupDialog() {
    addBackupDialog.value = undefined;
  }
  function confirmAddBackup(tool: string) {
    closeAddBackupDialog();
    addBackupProvider(tool);
  }

  function removeBackupProvider(tool: string) {
    if (!aiDefaults.value.fallback_tools?.includes(tool)) return;
    void saveAiDefaults(
      withToolOrder(aiDefaults.value, aiTools.value, [
        aiDefaults.value.tool,
        ...aiDefaults.value.fallback_tools.filter((id) => id !== tool),
      ]),
    );
  }

  /** HS2-ZXPBRX: drop several selected backups in one save; one tool is `removeBackupProvider`. */
  function removeBackupProviders(tools: readonly string[]) {
    const current = aiDefaults.value.fallback_tools ?? [],
      removed = new Set(tools.filter((tool) => current.includes(tool)));
    if (removed.size === 0) return;
    void saveAiDefaults(
      withToolOrder(aiDefaults.value, aiTools.value, [
        aiDefaults.value.tool,
        ...current.filter((id) => !removed.has(id)),
      ]),
    );
  }

  /** HS2-ZXPBRX: why the toolbar's Add Backup Provider… pill is disabled, or undefined while a provider is left. */
  function backupProviderAddDisabledReason(): string | undefined {
    if (!aiTools.value.length) return 'No AI tools are installed.';
    return unusedBackupProviders().length === 0
      ? 'Every installed AI provider is already the default or a backup.'
      : undefined;
  }

  function selectConversationModel(model: string) {
    const current = project(),
      connectionId = conversationConnectionId.value;
    if (!current || !connectionId || !model) return;
    const selection = conversationAiSelection(connectionId),
      effort = keptEffort(
        selection.descriptor?.models.find((item) => item.id === model)?.effort_levels,
        selection.effort,
      );
    conversationSelections.value = {
      ...conversationSelections.value,
      [connectionId]: { model, ...(effort ? { effort } : {}) },
    };
    terminalDrawerChatsByProject.value = {
      ...terminalDrawerChatsByProject.value,
      [current.id]: (terminalDrawerChatsByProject.value[current.id] ?? []).map((item) =>
        item.connectionId === connectionId ? { ...item, model, effort } : item,
      ),
    };
    driveConnectionsByProject.value = {
      ...driveConnectionsByProject.value,
      [current.id]: (driveConnectionsByProject.value[current.id] ?? []).map((item) =>
        item.id === connectionId ? { ...item, model, effort } : item,
      ),
    };
  }

  function selectConversationEffort(effort: string) {
    const current = project(),
      connectionId = conversationConnectionId.value;
    if (!current || !connectionId || !effort) return;
    conversationSelections.value = {
      ...conversationSelections.value,
      [connectionId]: {
        ...conversationSelections.value[connectionId],
        model: conversationAiSelection(connectionId).model,
        effort,
      },
    };
    terminalDrawerChatsByProject.value = {
      ...terminalDrawerChatsByProject.value,
      [current.id]: (terminalDrawerChatsByProject.value[current.id] ?? []).map((item) =>
        item.connectionId === connectionId ? { ...item, effort } : item,
      ),
    };
    driveConnectionsByProject.value = {
      ...driveConnectionsByProject.value,
      [current.id]: (driveConnectionsByProject.value[current.id] ?? []).map((item) =>
        item.id === connectionId ? { ...item, effort } : item,
      ),
    };
  }

  /**
   * Switch the active chat's permission mode (HS2-NHRDMW). It applies from the chat's next turn on and
   * stays with that chat; a warned mode needs an explicit confirmation.
   */
  async function selectConversationPermissionMode(mode: string) {
    const current = project(),
      connectionId = conversationConnectionId.value;
    if (!current || !connectionId || !mode) return;
    const declared = conversationAiSelection(connectionId).permissionModes.find((item) => item.id === mode);
    if (!declared) return;
    if (declared.warning && !(await confirmPermissionMode(declared))) return;
    conversationSelections.value = {
      ...conversationSelections.value,
      [connectionId]: { ...conversationSelections.value[connectionId], permission_mode: mode },
    };
    terminalDrawerChatsByProject.value = {
      ...terminalDrawerChatsByProject.value,
      [current.id]: (terminalDrawerChatsByProject.value[current.id] ?? []).map((item) =>
        item.connectionId === connectionId ? { ...item, permissionMode: mode } : item,
      ),
    };
  }

  function aiToolOptions() {
    return aiTools.value.map((descriptor) => ({ id: descriptor.id, label: descriptor.display_name }));
  }

  /**
   * Change the provider (tool) of the active chat and re-seed the new provider's session with the prior
   * transcript as one read-only context turn, then continue live (HS2-PRBGRB). No earlier turn is
   * re-executed: the transcript is handed over as context text framed so the new provider does not act
   * on it. Providers keep separate sessions, so this opens a fresh chat for the target provider.
   */
  async function selectConversationProvider(providerId: string) {
    const connectionId = conversationConnectionId.value;
    if (connectionId) await moveConversationToProvider(connectionId, providerId, 'switch');
  }

  /**
   * HS2-NAR3Y0: "Continue with" the next available provider on a chat at its limit. It is the
   * provider switch above for that chat: a new chat on the named provider (an explicit pick, so it
   * never falls back), seeded with the transcript. The original chat stays as it is.
   */
  async function continueConversation(connectionId: string, providerId: string) {
    await moveConversationToProvider(connectionId, providerId, 'continue');
  }

  async function moveConversationToProvider(connectionId: string, providerId: string, mode: 'switch' | 'continue') {
    const current = project();
    if (!current || !connectionId || !providerId) return;
    const from = conversationAiSelection(connectionId);
    if (providerId === from.tool) return;
    const descriptor = aiTools.value.find((item) => item.id === providerId);
    if (!descriptor) return;
    const state = conversationStates.peek()[connectionId] ?? EMPTY_CONVERSATION,
      hasHistory = state.messages.length > 0;
    const transcript = hasHistory
      ? conversationTranscriptMarkdown(
          { conversationId: connectionId, tool: aiToolLabel(from.tool) },
          state.messages,
          state.activity,
        )
      : '';
    const selection = normalizedAiSelection({ tool: providerId });
    conversationOpen.value = false;
    const tab = await createDrawerAIChat(selection);
    if (!tab || project()?.id !== current.id) return;
    const newConnectionId = tab.connectionId;
    if (!hasHistory) {
      showToast(
        mode === 'continue'
          ? `Opened a ${aiToolLabel(providerId)} chat.`
          : `Switched this chat to ${aiToolLabel(providerId)}.`,
      );
      return;
    }
    const connection = (driveConnectionsByProject.value[current.id] ?? []).find((item) => item.id === newConnectionId);
    if (!connection?.actions?.includes('send_turn')) {
      showToast(`Switched to ${aiToolLabel(providerId)}; it could not accept the transcript.`);
      return;
    }
    const seed = `Here is a transcript of my earlier conversation with ${aiToolLabel(from.tool)}, provided for context only. Please read it so you have the full history, but do not take any actions based on it yet — wait for my next message.\n\n${transcript}`;
    const turnSelection = {
      ...(descriptor.actions?.includes('change_model') && selection.model ? { model: selection.model } : {}),
      ...(descriptor.actions?.includes('change_effort') && selection.effort ? { effort: selection.effort } : {}),
    };
    const start = beginConversation(newConnectionId, seed);
    // Follow the seeded turn at the next frame unless the reader scrolls back first (HS2-M3QF19).
    pinConversationsAfterSend(document);
    try {
      const updated = await new Api(current.apiPath).sendToolTurn(
        newConnectionId,
        seed,
        connection.session_id,
        turnSelection,
        start?.turnId,
      );
      if (project()?.id === current.id)
        driveConnectionsByProject.value = {
          ...driveConnectionsByProject.value,
          [current.id]: (driveConnectionsByProject.value[current.id] ?? [])
            .filter((item) => item.id !== updated.id)
            .concat(updated),
        };
      showToast(
        mode === 'continue'
          ? `Continued on ${aiToolLabel(providerId)} with the ${aiToolLabel(from.tool)} transcript.`
          : `Re-seeded ${aiToolLabel(providerId)} with the ${aiToolLabel(from.tool)} transcript.`,
      );
    } catch (reason) {
      const message = errorText(reason);
      updateConversation(newConnectionId, (value) => ({
        ...value,
        activeAssistantId: undefined,
        progress: undefined,
        error: message,
        messages: value.messages.map((item) =>
          item.id === value.activeAssistantId
            ? {
                ...item,
                status: 'failed',
                content: item.content || 'The transcript could not be sent to the new provider.',
              }
            : item,
        ),
      }));
    } finally {
      start?.finish();
    }
  }

  function openManualModel(
    target: 'settings' | 'drive' | 'conversation' | 'command',
    commandId?: string,
    providerId?: string,
  ) {
    const connectionId = conversationConnectionId.value;
    const command = commandId ? commandSettingsDefinitions().find((item) => item.id === commandId) : undefined,
      selection =
        target === 'drive'
          ? effectiveDriveSelection()
          : target === 'conversation' && connectionId
            ? conversationAiSelection(connectionId)
            : target === 'command' && command
              ? effectiveCommandAiSelection(command)
              : providerSelection(aiDefaults.value, aiTools.value, providerId ?? aiDefaults.value.tool),
      descriptor = aiTools.value.find((item) => item.id === selection.tool),
      custom =
        selection.model && !descriptor?.models.some((model) => model.id === selection.model) ? selection.model : '';
    // A model PopupMenu keeps its own open state (no signal); close an open one so it does not stay
    // open behind — and after — the modal manual-model dialog (HS2-0W8QD9).
    if (target === 'conversation' || target === 'command')
      for (const menu of document.querySelectorAll<HTMLElement>('[data-component="popup-menu"]'))
        if (isPopupMenuOpen(menu)) closePopupMenu(menu);
    manualModelDialog.value = {
      target,
      // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- Defensive runtime boundary intentionally exceeds its total static type. (HS2-W3RDCB)
      providerName: descriptor?.display_name ?? selection.tool ?? 'this provider',
      // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- Defensive runtime boundary intentionally exceeds its total static type. (HS2-W3RDCB)
      value: custom ?? '',
      ...(commandId ? { commandId } : {}),
      ...(target === 'settings' && providerId ? { providerId } : {}),
    };
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        // Open the rendered Kerf dialog now (not on the next render) so the field can take focus.
        syncControlledOpen(document);
        const dialog = document.querySelector<Control>('[data-dialog-component="manual-model-dialog"]');
        dialog?.querySelector<Control>('[name="manual-model"]')?.focus();
      }),
    );
  }

  function restoreCommandEditorAfterManualModel(state: ManualModelDialogState | undefined) {
    if (state?.target !== 'command' || !state.commandId) return;
    commandSettingsEditingId.value = state.commandId;
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- Defensive runtime boundary intentionally exceeds its total static type. (HS2-W3RDCB)
        (document.querySelector(`#${COMMAND_EDITOR_DIALOG_ID}`) as Control)?.showPopover?.();
      }),
    );
  }

  /**
   * The AI selection for a new drawer AI shell or chat: the named provider with its own saved model
   * and effort (HS2-3HT4PA), else the project default (with this session's Drive choice); Option-click
   * customizes it. Only when the person picked no provider (no provider row, no Option-click, no
   * Drive provider choice) may the server start a backup instead (HS2-1D2JED CHOICE 1).
   */
  const aiLaunchDialog = createAiLaunchDialog({ tools: () => aiTools.value, normalize: normalizedAiSelection });
  async function aiLaunchConfiguration(
    kind: 'ai-shell' | 'ai-chat',
    customize: boolean,
    provider?: string,
  ): Promise<AiLaunchSelection | undefined> {
    const current = project(),
      base = provider ? normalizedAiSelection({ tool: provider }) : effectiveDriveSelection(current?.id);
    if (!current) return base;
    if (!customize)
      return !provider && usesDefaultDrive(driveOverridesByProject.value[current.id])
        ? { ...base, fallback: true }
        : base;
    const selection = await aiLaunchDialog.request(current.id, kind, base);
    // A modal cannot authorize a command for a project selected after the dialog opened.
    if (!selection || project()?.id !== current.id) return;
    const detail = {
      projectId: current.id,
      kind,
      provider: selection.tool,
      model: selection.model,
      effort: selection.effort,
    };
    document.dispatchEvent(new CustomEvent('hotsheet-ai-launch-configuration', { detail }));
    return selection;
  }

  function refreshAiConfiguration(current = project(), refresh = false): Promise<void> {
    if (!current) return Promise.resolve();
    if (refresh) return loadAiConfiguration(current, true);
    const pending = aiConfigurationReads.get(current.id);
    if (pending) {
      aiSettingsLoading.value = true;
      return pending;
    }
    const read = loadAiConfiguration(current, false).finally(() => {
      if (aiConfigurationReads.get(current.id) === read) aiConfigurationReads.delete(current.id);
    });
    aiConfigurationReads.set(current.id, read);
    return read;
  }

  async function loadAiConfiguration(current: Project, refresh: boolean) {
    aiSettingsLoading.value = true;
    const epoch = aiConfigurationEpochs.get(current.id) ?? 0;
    try {
      const client = new Api(current.apiPath);
      // Ordinary reads are independent: issue both at once so project activation waits for the
      // slower one, not their sum; the server shares one AI-tool discovery between them. An explicit
      // refresh stays ordered so the settings are validated against the freshly rescanned tools
      // rather than the server's pre-refresh memo (HS2-QV8B7R).
      const [tools, defaults] = refresh
        ? [await client.aiTools(true), await client.aiSettings()]
        : await Promise.all([client.aiTools(false), client.aiSettings()]);
      // A late answer for a project the user already left is still that project's configuration:
      // keep it warm for the next switch back, but never apply it to the active project.
      if ((aiConfigurationEpochs.get(current.id) ?? 0) === epoch)
        aiConfigurationByProject.set(current.id, { tools, defaults });
      if (project()?.id !== current.id) return;
      aiTools.value = tools;
      aiDefaults.value = defaults;
      aiConfigurationProjectId = current.id;
      aiSettingsMessage.value = '';
    } catch (reason) {
      aiConfigurationProjectId = '';
      if (project()?.id === current.id) aiSettingsMessage.value = errorText(reason);
    } finally {
      if (project()?.id === current.id) aiSettingsLoading.value = false;
    }
  }

  /**
   * Apply a project's cached AI tool inventory and defaults, if any, without a network request.
   * Returns whether the project's configuration is now current (HS2-AZZ9TF).
   */
  function restoreAiConfiguration(current: Project): boolean {
    if (aiConfigurationProjectId === current.id) return true;
    const cached = aiConfigurationByProject.get(current.id);
    if (!cached) return false;
    aiTools.value = cached.tools;
    aiDefaults.value = cached.defaults;
    aiConfigurationProjectId = current.id;
    aiSettingsMessage.value = '';
    aiSettingsLoading.value = false;
    return true;
  }

  /** Drop a project's cached AI configuration (closed or evicted from the warm-project LRU). */
  function forgetAiConfiguration(projectId: string) {
    aiConfigurationByProject.delete(projectId);
    aiConfigurationReads.delete(projectId);
    aiConfigurationEpochs.set(projectId, (aiConfigurationEpochs.get(projectId) ?? 0) + 1);
    setAiSettingsSaveError(projectId, '');
  }

  async function saveAiDefaults(value: AiToolDefaults) {
    const current = project();
    if (!current) return;
    const epoch = aiConfigurationEpochs.get(current.id) ?? 0;
    const currentEpoch = () => (aiConfigurationEpochs.get(current.id) ?? 0) === epoch;
    aiSettingsLoading.value = true;
    setAiSettingsSaveError(current.id, '');
    try {
      const saved = await new Api(current.apiPath).saveAiSettings(value);
      if (!currentEpoch()) return;
      const cachedConfiguration = aiConfigurationByProject.get(current.id);
      if (cachedConfiguration) aiConfigurationByProject.set(current.id, { ...cachedConfiguration, defaults: saved });
      if (project()?.id !== current.id) return;
      aiDefaults.value = saved;
    } catch (reason) {
      if (!currentEpoch()) return;
      const message = errorText(reason);
      setAiSettingsSaveError(current.id, message);
      showToast(`Could not save AI defaults. ${message}`);
    } finally {
      if (currentEpoch() && project()?.id === current.id) aiSettingsLoading.value = false;
    }
  }

  function conversationAiSelection(connectionId: string) {
    const current = project(),
      connection = current
        ? (driveConnectionsByProject.value[current.id] ?? []).find((item) => item.id === connectionId)
        : undefined,
      chat = current
        ? (terminalDrawerChatsByProject.value[current.id] ?? []).find((item) => item.connectionId === connectionId)
        : undefined,
      override = conversationSelections.value[connectionId],
      tool = chat?.tool ?? connection?.tool ?? aiDefaults.value.tool,
      descriptor = aiTools.value.find((item) => item.id === tool),
      model = override?.model ?? chat?.model ?? connection?.model ?? descriptor?.default_model,
      modelDescriptor = descriptor?.models.find((item) => item.id === model),
      efforts = modelDescriptor?.effort_levels ?? [],
      effort = compatibleAiEffort(
        efforts,

        override?.effort,
        chat?.effort,
        connection?.effort,
        descriptor?.default_effort,
      ),
      // Precedence (HS2-NHRDMW): this chat's pick, then its stored or server-reported mode, then the
      // provider's project default.
      permissionModes = descriptor?.permission_modes ?? [],
      permissionMode = compatiblePermissionMode(
        descriptor,

        override?.permission_mode,
        chat?.permissionMode,
        connection?.permission_mode,
        providerSelection(aiDefaults.value, aiTools.value, tool).permission_mode,
      );
    return { tool, descriptor, model, effort, efforts, permissionMode, permissionModes };
  }

  return {
    aiTools,
    aiDefaults,
    aiSettingsLoading,
    aiSettingsMessage,
    aiSettingsSaveError,
    driveOptionsOpen,
    driveOptionsAnchor,
    driveOverridesByProject,
    manualModelDialog,
    aiToolLabel,
    normalizedAiSelection,
    effectiveCommandAiSelection,
    effectiveDriveSelection,
    selectDriveModel,
    selectDefaultModel,
    selectDefaultEffort,
    selectDefaultPermissionMode,
    selectDefaultProvider,
    addBackupProvider,
    placeBackupProvider,
    removeBackupProvider,
    removeBackupProviders,
    backupProviderAddDisabledReason,
    addBackupDialog,
    openAddBackupDialog,
    chooseAddBackup,
    closeAddBackupDialog,
    confirmAddBackup,
    selectConversationModel,
    selectConversationEffort,
    selectConversationPermissionMode,
    aiToolOptions,
    selectConversationProvider,
    continueConversation,
    openManualModel,
    restoreCommandEditorAfterManualModel,
    aiLaunchConfiguration,
    aiLaunchDialog,
    refreshAiConfiguration,
    restoreAiConfiguration,
    forgetAiConfiguration,
    saveAiDefaults,
    conversationAiSelection,
    get aiConfigurationProjectId() {
      return aiConfigurationProjectId;
    },
    set aiConfigurationProjectId(value: typeof aiConfigurationProjectId) {
      aiConfigurationProjectId = value;
    },
  };
}
