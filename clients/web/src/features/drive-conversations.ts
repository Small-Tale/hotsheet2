import type { ReadonlySignal, Signal } from 'kerfjs';
import { effect, signal } from 'kerfjs';

import {
  applyConversationActivity,
  applyConversationEvent,
  beginConversationTurn,
  type ConversationState,
  EMPTY_CONVERSATION,
  reconcileConversationConnection,
} from '../ai-conversation';
import { type ActivityEvent, type AiToolDefaults, Api, type ToolConnection } from '../api';
import { browserRandomId } from '../browser-id';
import type { TerminalDashboardGroup } from '../components/terminal-dashboard';
import type { Confirm } from '../confirmation';
import { syncControlledOpen } from '../controlled-open';
import { conversationComposers } from '../conversation-composers';
import {
  type ConversationHistoryCursor,
  type ConversationHistoryDirection,
  conversationSentHistory,
  stepConversationHistory,
} from '../conversation-history';
import {
  createConversationPersistence,
  loadConversationStates,
  saveConversationStates,
} from '../conversation-persistence';
import { createConversationRenderScheduler } from '../conversation-render-scheduler';
import { pinConversationsAfterSend, syncConversationScroll } from '../conversation-scroll';
import { streamedContentOnly, syncConversationStreams } from '../conversation-stream-render';
import { mergeInterruptReply } from '../drive-interrupt-reply';
import type { Project } from '../interactions/types';
import { createActivityRouter } from '../pending-activities';
import {
  type DrawerAIChat,
  drawerConversationAfterDialogClose,
  prepareProjectConversation,
  projectChatConnectionId,
  projectConnections,
  projectDriveTarget,
  recoverProjectConnections,
  restoreDrawerAIChats,
  runProjectDrive,
  SESSION_DRIVE_PROMPT,
  SIDEBAR_DRIVE_PROMPT,
  sidebarDriveConnectionId,
} from '../project-drive';
import { responseDateMs, type ServerClocks, serverClocks } from '../server-clock';
import { createTurnClock } from '../turn-clock';
import { createTurnClockText } from '../turn-clock-text';
import type { createAiConfigurationController } from './ai-configuration';

type AiConfiguration = Pick<
  ReturnType<typeof createAiConfigurationController>,
  | 'restoreAiConfiguration'
  | 'refreshAiConfiguration'
  | 'effectiveDriveSelection'
  | 'normalizedAiSelection'
  | 'conversationAiSelection'
  | 'aiToolLabel'
>;

/** Live application bindings the drive-conversation owner reads (HS2-K7SYHQ). */
export interface DriveConversationsDependencies {
  projects: Signal<Project[]>;
  project: () => Project | undefined;
  error: Signal<string>;
  terminalDrawerChatsByProject: Signal<Record<string, DrawerAIChat[]>>;
  /** The drawer item the drawer shows: a drawer chat's tab id, a terminal, or the grid. */
  terminalDrawerSelected: ReadonlySignal<string>;
  terminalGroups: Signal<TerminalDashboardGroup[]>;
  createDrawerAIChat: (
    selection: AiToolDefaults,
    options?: { connectionId?: string; drive?: boolean },
  ) => Promise<DrawerAIChat | undefined>;
  selectDrawerItem: (id: string) => void;
  setTerminalDrawerVisible: (visible: boolean) => void;
  showToast: (message: string) => void;
  /** The shared in-app confirmation (HS2-6S1346). */
  confirm: Confirm;
  /** Resolved lazily: the AI configuration owner is created after this one and reads its state. */
  aiConfiguration: () => AiConfiguration;
  /**
   * Server-clock estimate a local turn starts on (HS2-GA5ASE), sampled from each connections
   * snapshot's `Date` header (HS2-FMZSNY); defaults to the shared one.
   */
  serverClocks?: Pick<ServerClocks, 'now' | 'observe'>;
}

/**
 * Owns project drive and sidebar AI conversation state: tool connections per project, the
 * persisted conversation transcripts, drafts, and the start/send/stop/refresh workflows
 * extracted from the application runtime (HS2-K7SYHQ).
 */
export function createDriveConversationsController(dependencies: DriveConversationsDependencies) {
  const {
    projects,
    project,
    error,
    terminalDrawerChatsByProject,
    terminalDrawerSelected,
    terminalGroups,
    createDrawerAIChat,
    selectDrawerItem,
    setTerminalDrawerVisible,
    showToast,
  } = dependencies;
  const effectiveDriveSelection: AiConfiguration['effectiveDriveSelection'] = (...args) =>
      dependencies.aiConfiguration().effectiveDriveSelection(...args),
    normalizedAiSelection: AiConfiguration['normalizedAiSelection'] = (...args) =>
      dependencies.aiConfiguration().normalizedAiSelection(...args),
    conversationAiSelection: AiConfiguration['conversationAiSelection'] = (...args) =>
      dependencies.aiConfiguration().conversationAiSelection(...args),
    aiToolLabel: AiConfiguration['aiToolLabel'] = (...args) => dependencies.aiConfiguration().aiToolLabel(...args);
  const driveConnectionsByProject = signal<Record<string, ToolConnection[]>>({}),
    drivePendingByProject = signal<Record<string, boolean>>({});

  let conversationStartGeneration = 0;
  const pendingConversationStarts = new Set<string>();
  /** Holds activities whose session's connection was not read yet (HS2-SX3DDS). */
  const activityRouter = createActivityRouter<ActivityEvent>((projectId, activity) => {
    const current = projects.peek().find((item) => item.id === projectId);
    const connection = current && conversationForActivity(current, activity.tool, activity.session);
    if (!connection) return false;
    updateConversation(connection.id, (state) => applyConversationActivity(state, activity), true);
    return true;
  });
  const conversationStates = signal<Record<string, ConversationState>>(loadConversationStates(localStorage)),
    conversationDrafts = signal<Record<string, string>>({}),
    conversationSelections = signal<Record<string, { model?: string; effort?: string; permission_mode?: string }>>({}),
    conversationConnectionId = signal<string | undefined>(undefined),
    conversationOpen = signal(false);
  const conversationRenderRevision = signal(0);
  /** Per-conversation composer history positions; typing or sending returns to the draft. */
  const conversationHistoryCursors = new Map<string, ConversationHistoryCursor>();
  const conversationRenderScheduler = createConversationRenderScheduler(() => {
    conversationRenderRevision.value += 1;
  });
  // Running turns advance their elapsed and last-activity times once a second (HS2-XV1VCR). The tick
  // updates the bound time text in place and renders the app only when a plain value it showed, such
  // as the stuck state, changed (HS2-AP0W1V).
  const turnClockText = createTurnClockText();
  const turnClock = createTurnClock(
    () => Object.values(driveConnectionsByProject.peek()).some((list) => list.some((item) => item.busy)),
    () => {
      if (turnClockText.advance()) conversationRenderScheduler.schedule();
    },
  );
  effect(() => {
    void driveConnectionsByProject.value;
    turnClock.sync();
  });
  const conversationPersistence = createConversationPersistence(() => {
    try {
      saveConversationStates(localStorage, conversationStates.peek());
    } catch {
      /* storage quota/privacy mode must not interrupt a live turn */
    }
  });

  async function refreshDriveConnections(current = project(), restoreDrawerTabs = false, quiet = false) {
    if (!current) return;
    if (project()?.id === current.id && !dependencies.aiConfiguration().restoreAiConfiguration(current))
      void dependencies.aiConfiguration().refreshAiConfiguration(current);
    try {
      const startGeneration = conversationStartGeneration,
        pendingAtRequest = new Set(pendingConversationStarts),
        client = new Api(current.apiPath, '', { trackBusy: !quiet }),
        // The snapshot's own response samples the server clock, so a turn that stays silent after a
        // reload is timed on the server's clock rather than a skewed device's (HS2-FMZSNY).
        [active, sessions] = await Promise.all([
          client.activeToolConnections((response) => {
            (dependencies.serverClocks ?? serverClocks).observe(current.id, responseDateMs(response));
          }),
          client.toolSessions().catch(() => []),
        ]),
        own = projectConnections(active, current),
        activeIds = new Set(own.map((connection) => connection.id)),
        connections = await recoverProjectConnections(client, own, sessions, current.id, current.root);
      if (startGeneration === conversationStartGeneration && projects.value.some((item) => item.id === current.id)) {
        for (const connection of connections)
          if (
            // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- Persisted per-connection state may be missing at this runtime boundary. (HS2-AZVE3P)
            conversationStates.peek()[connection.id]?.activeAssistantId &&
            !pendingAtRequest.has(connection.id) &&
            !pendingConversationStarts.has(connection.id)
          )
            updateConversation(connection.id, (state) =>
              !state.activeAssistantId
                ? state
                : !activeIds.has(connection.id)
                  ? applyConversationEvent(state, { type: 'done', reason: 'interrupted' })
                  : reconcileConversationConnection(state, connection),
            );
        driveConnectionsByProject.value = { ...driveConnectionsByProject.value, [current.id]: connections };
        // An activity that arrived before this read named its session can land now (HS2-SX3DDS).
        activityRouter.connectionsRead(current.id);
        if (restoreDrawerTabs)
          terminalDrawerChatsByProject.value = {
            ...terminalDrawerChatsByProject.value,
            [current.id]: restoreDrawerAIChats(
              connections,
              current.id,
              terminalDrawerChatsByProject.value[current.id],
              aiToolLabel,
            ),
          };
      }
    } catch {
      /* retain the last event-projected state while a project server reconnects */
    }
  }
  function replaceConversationStates(states: Record<string, ConversationState>, streamed = false) {
    conversationStates.value = states;
    conversationPersistence.schedule();
    if (streamed) conversationRenderScheduler.schedule();
    else conversationRenderScheduler.immediate();
  }
  let streamSyncQueued = false;
  /**
   * Write streamed text into its live bubbles and keep following transcripts at their end, once per
   * task however many chunks a stream response carried (HS2-G2AN7J).
   */
  function queueConversationStreamSync() {
    if (streamSyncQueued) return;
    streamSyncQueued = true;
    queueMicrotask(() => {
      streamSyncQueued = false;
      if (syncConversationStreams(document, conversationStates.peek())) syncConversationScroll(document);
    });
  }
  function updateConversation(
    connectionId: string,
    update: (state: ConversationState) => ConversationState,
    streamed = false,
  ) {
    const conversations = conversationStates.peek(),
      previous = Object.hasOwn(conversations, connectionId) ? conversations[connectionId] : undefined,
      next = update(previous ?? EMPTY_CONVERSATION),
      states = { ...conversations, [connectionId]: next };
    // A chunk that only adds text to the streaming message updates that bubble, not the app. The state
    // and its persistence still take every event in order (HS2-G2AN7J). The last-activity text and the
    // chat tile summaries are value holes over this state, so they follow it without an app render
    // (HS2-AP0W1V).
    if (streamed && streamedContentOnly(previous, next) !== undefined) {
      conversationStates.value = states;
      conversationPersistence.schedule();
      queueConversationStreamSync();
      return;
    }
    replaceConversationStates(states, streamed);
  }
  function conversationForActivity(current: Project, tool: string, session?: string) {
    const conversations = conversationStates.peek(),
      connections = (driveConnectionsByProject.value[current.id] ?? []).filter(
        // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- Defensive runtime boundary intentionally exceeds its total static type. (HS2-W3RDCB)
        (item) => item.tool.toLowerCase() === tool.toLowerCase() && conversations[item.id],
      );
    return (
      connections.find((item) => session && (item.session_id === session || item.id === session)) ??
      (connections.length === 1 ? connections[0] : undefined)
    );
  }
  /**
   * Add a streamed activity to its conversation. One whose connection is not known yet waits for
   * the next connection read, whichever order the two arrive in (HS2-SX3DDS).
   */
  function deliverConversationActivity(current: Project, activity: ActivityEvent) {
    activityRouter.deliver(current.id, activity);
  }
  /** Begin a local turn; returns its correlation id (sent with the request) and a finisher. */
  function beginConversation(connectionId: string, content: string) {
    conversationStartGeneration += 1;
    pendingConversationStarts.add(connectionId);
    const turnId = browserRandomId(),
      // The turn starts on the server's clock, so a skewed remote client times it correctly (HS2-GA5ASE).
      projectId = Object.entries(driveConnectionsByProject.peek()).find(([, connections]) =>
        connections.some((item) => item.id === connectionId),
      )?.[0],
      now = projectId === undefined ? Date.now() : (dependencies.serverClocks ?? serverClocks).now(projectId);
    updateConversation(connectionId, (state) => beginConversationTurn(state, turnId, content, now));
    return {
      turnId,
      finish: () => {
        pendingConversationStarts.delete(connectionId);
      },
    };
  }
  async function toggleSidebarDrive() {
    const current = project();
    if (!current || drivePendingByProject.value[current.id]) return;
    const selection = effectiveDriveSelection(current.id),
      tool = selection.tool,
      connectionId = sidebarDriveConnectionId(current.id, tool),
      connections = projectConnections(driveConnectionsByProject.value[current.id] ?? [], current),
      target = projectDriveTarget(connections, current.id, tool),
      existing = (driveConnectionsByProject.value[current.id] ?? []).find((item) => item.id === connectionId);
    if (target.kind === 'session') {
      drivePendingByProject.value = { ...drivePendingByProject.value, [current.id]: true };
      try {
        await new Api(current.apiPath).messageToolConnection(target.connection.id, SESSION_DRIVE_PROMPT);
        if (project()?.id !== current.id) return;
        const terminal = terminalGroups.value
          .find((group) => group.projectId === current.id)
          ?.sessions.find((session) => session.id === target.connection.id);
        if (terminal) {
          selectDrawerItem(terminal.id);
          setTerminalDrawerVisible(true);
        }
        showToast(`Sent the Hot Sheet instruction to ${aiToolLabel(tool)} session.`);
      } catch (reason) {
        if (project()?.id === current.id) error.value = reason instanceof Error ? reason.message : String(reason);
      } finally {
        drivePendingByProject.value = { ...drivePendingByProject.value, [current.id]: false };
      }
      return;
    }
    if (existing?.busy) return;
    let tab = (terminalDrawerChatsByProject.value[current.id] ?? []).find((item) => item.connectionId === connectionId);
    if (!tab) tab = await createDrawerAIChat(selection, { connectionId, drive: true });
    if (!tab || project()?.id !== current.id) return;
    const currentConnections = driveConnectionsByProject.value[current.id] ?? [];
    selectDrawerItem(tab.id);
    setTerminalDrawerVisible(true);
    drivePendingByProject.value = { ...drivePendingByProject.value, [current.id]: true };
    conversationConnectionId.value = connectionId;
    const start = beginConversation(connectionId, SIDEBAR_DRIVE_PROMPT);
    try {
      const updated = await runProjectDrive(
        new Api(current.apiPath),
        currentConnections,
        current.id,
        tool,
        { model: selection.model, effort: selection.effort },
        start.turnId,
      );
      if (project()?.id === current.id)
        driveConnectionsByProject.value = {
          ...driveConnectionsByProject.value,
          [current.id]: currentConnections.filter((item) => item.id !== updated.id).concat(updated),
        };
    } catch (reason) {
      const message = reason instanceof Error ? reason.message : String(reason);
      updateConversation(connectionId, (value) => ({
        ...value,
        activeAssistantId: undefined,
        progress: undefined,
        error: message,
        messages: value.messages.map((item) =>
          item.id === value.activeAssistantId
            ? { ...item, status: 'failed', content: item.content || 'The workflow turn could not be started.' }
            : item,
        ),
      }));
      if (project()?.id === current.id) error.value = message;
    } finally {
      start.finish();
      drivePendingByProject.value = { ...drivePendingByProject.value, [current.id]: false };
    }
  }
  async function openSidebarConversation() {
    const current = project();
    if (!current || drivePendingByProject.value[current.id]) return;
    const selection = normalizedAiSelection(),
      tool = selection.tool,
      connections = driveConnectionsByProject.value[current.id] ?? [],
      connectionId = projectChatConnectionId(current.id, tool);
    drivePendingByProject.value = { ...drivePendingByProject.value, [current.id]: true };
    try {
      const prepared = await prepareProjectConversation(new Api(current.apiPath), connections, current.id, tool, {
        connectionId,
        model: selection.model,
        effort: selection.effort,
      });
      if (project()?.id !== current.id) return;
      driveConnectionsByProject.value = {
        ...driveConnectionsByProject.value,
        [current.id]: connections.filter((item) => item.id !== prepared.id).concat(prepared),
      };
      conversationConnectionId.value = prepared.id;
      conversationOpen.value = true;
      queueMicrotask(() => {
        // Open a dialog-presented conversation now so its draft can take focus.
        syncControlledOpen(document);
        syncConversationScroll(document, true);
        conversationComposers(document, prepared.id)[0]?.focus();
      });
    } catch (reason) {
      if (project()?.id === current.id) error.value = reason instanceof Error ? reason.message : String(reason);
    } finally {
      drivePendingByProject.value = { ...drivePendingByProject.value, [current.id]: false };
    }
  }
  /**
   * Close the dialog chat and hand the active conversation back to the drawer chat the drawer has
   * selected, so the drawer chat's toolbar (Stop, model, effort) addresses it again (HS2-TZ88ZS).
   */
  function closeSidebarConversation() {
    conversationOpen.value = false;
    const current = project();
    if (!current) return;
    const drawerConversation = drawerConversationAfterDialogClose(
      terminalDrawerChatsByProject.peek()[current.id] ?? [],
      terminalDrawerSelected.peek(),
    );
    if (drawerConversation) conversationConnectionId.value = drawerConversation;
  }
  /**
   * Record what the person typed in a conversation's composer (HS2-AJQKK0): the one it names, which
   * a coalesced draft carries from its keystroke (HS2-VX4PW6), else the active conversation.
   */
  function setConversationDraft(value: string, connectionId = conversationConnectionId.value) {
    if (!connectionId) return;
    conversationHistoryCursors.delete(connectionId);
    conversationDrafts.value = { ...conversationDrafts.value, [connectionId]: value };
  }
  /**
   * Whether a conversation's recorded draft is blank, which decides Send. The composer publishes a key
   * that changes it at once (HS2-VX4PW6), so Send follows the text even after a send cleared the
   * field directly or the composer switched conversations.
   */
  function conversationDraftIsBlank(connectionId = conversationConnectionId.peek()) {
    return !connectionId || !(conversationDrafts.peek()[connectionId] ?? '').trim();
  }
  /**
   * Step a composer through its own conversation's sent messages (HS2-AJQKK0): the one it names, else
   * the active conversation (HS2-TZ88ZS).
   */
  function recallConversationHistory(
    direction: ConversationHistoryDirection,
    currentValue: string,
    connectionId = conversationConnectionId.value,
  ) {
    if (!connectionId) return;
    const step = stepConversationHistory(
      // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- Persisted per-connection state may be missing at this runtime boundary. (HS2-AZVE3P)
      conversationSentHistory(conversationStates.peek()[connectionId]?.messages ?? []),
      conversationHistoryCursors.get(connectionId),
      direction,
      currentValue,
    );
    if (!step) return;
    if (step.cursor) conversationHistoryCursors.set(connectionId, step.cursor);
    else conversationHistoryCursors.delete(connectionId);
    conversationDrafts.value = { ...conversationDrafts.value, [connectionId]: step.value };
    return step.value;
  }
  /**
   * Send a conversation's draft: the one whose composer submitted, else the active conversation (note
   * repair sends the dialog chat it just opened). The active conversation can be a closed dialog
   * chat, so a composer always names its own (HS2-TZ88ZS).
   */
  async function sendConversationTurn(connectionId = conversationConnectionId.value) {
    const current = project(),
      // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- Defensive runtime boundary intentionally exceeds its total static type. (HS2-W3RDCB)
      draft = connectionId ? conversationDrafts.value[connectionId]?.trim() : '';
    if (!current || !connectionId || !draft) return;
    const connection = (driveConnectionsByProject.value[current.id] ?? []).find((item) => item.id === connectionId),
      selection = conversationAiSelection(connectionId),
      turnSelection = {
        ...(selection.descriptor?.actions?.includes('change_model') && selection.model
          ? { model: selection.model }
          : {}),
        ...(selection.descriptor?.actions?.includes('change_effort') && selection.effort
          ? { effort: selection.effort }
          : {}),
        // The chat's permission mode rides each turn; the server keeps it for later turns (HS2-NHRDMW).
        ...(selection.descriptor?.actions?.includes('change_permission_mode') &&
        selection.permissionMode &&
        selection.permissionMode !== connection?.permission_mode
          ? { permission_mode: selection.permissionMode }
          : {}),
      };
    if (!connection?.actions?.includes('send_turn') || connection.busy) return;
    const start = beginConversation(connectionId, draft);
    conversationHistoryCursors.delete(connectionId);
    conversationDrafts.value = { ...conversationDrafts.value, [connectionId]: '' };
    // Kerf keeps a focused field's live value through a render, so clear the field directly. Only this
    // conversation's composers: the drawer chat can stay mounted beside the dialog (HS2-YNCQ36).
    for (const composer of conversationComposers(document, connectionId)) composer.value = '';
    // Follow the new turn at the next frame unless the reader scrolls back first (HS2-M3QF19).
    pinConversationsAfterSend(document);
    try {
      const updated = await new Api(current.apiPath).sendToolTurn(
        connectionId,
        draft,
        connection.session_id,
        turnSelection,
        start.turnId,
      );
      if (project()?.id === current.id)
        driveConnectionsByProject.value = {
          ...driveConnectionsByProject.value,
          [current.id]: (driveConnectionsByProject.value[current.id] ?? [])
            .filter((item) => item.id !== updated.id)
            .concat(updated),
        };
    } catch (reason) {
      const message = reason instanceof Error ? reason.message : String(reason);
      updateConversation(connectionId, (state) => ({
        ...state,
        activeAssistantId: undefined,
        progress: undefined,
        error: message,
        messages: state.messages.map((item) =>
          item.id === state.activeAssistantId
            ? { ...item, status: 'failed', content: item.content || 'The message could not be sent.' }
            : item,
        ),
      }));
    } finally {
      start.finish();
    }
  }
  async function stopConversation() {
    const current = project(),
      connectionId = conversationConnectionId.value;
    if (!current || !connectionId) return;
    const connection = (driveConnectionsByProject.value[current.id] ?? []).find((item) => item.id === connectionId),
      tool = connection?.tool === 'claude' ? 'Claude' : 'Codex';
    if (!connection?.busy || !connection.actions?.includes('interrupt')) return;
    // Interrupting discards the in-flight turn and cannot be resumed, so it is confirmed in app (HS2-6S1346).
    const stop = await dependencies.confirm({
      title: `Stop the active ${tool} turn?`,
      message: `${tool} stops working on this turn now. Its unfinished work is not resumed.`,
      confirmLabel: 'Stop Turn',
      cancelLabel: 'Keep Running',
      tone: 'danger',
    });
    if (!stop) return;
    try {
      const updated = await new Api(current.apiPath).interruptToolTurn(connectionId);
      // The reply is the accepted (still busy) snapshot; a turn end applied meanwhile is newer (HS2-80HD7K).
      if (project()?.id === current.id)
        driveConnectionsByProject.value = {
          ...driveConnectionsByProject.value,
          [current.id]: mergeInterruptReply(driveConnectionsByProject.value[current.id] ?? [], updated),
        };
    } catch (reason) {
      updateConversation(connectionId, (state) => ({
        ...state,
        error: reason instanceof Error ? reason.message : String(reason),
      }));
    }
  }
  return {
    driveConnectionsByProject,
    drivePendingByProject,
    conversationStates,
    conversationDrafts,
    conversationSelections,
    conversationConnectionId,
    conversationOpen,
    conversationRenderRevision,
    conversationPersistence,
    replaceConversationStates,
    updateConversation,
    /** The running-turn clock's bound time text (HS2-AP0W1V). */
    turnClockText,
    /** Bring streaming bubbles under `root` up to date after an app render (HS2-G2AN7J). */
    syncConversationStreams: (root: ParentNode) => syncConversationStreams(root, conversationStates.peek()),
    conversationForActivity,
    deliverConversationActivity,
    beginConversation,
    refreshDriveConnections,
    toggleSidebarDrive,
    openSidebarConversation,
    closeSidebarConversation,
    setConversationDraft,
    conversationDraftIsBlank,
    recallConversationHistory,
    sendConversationTurn,
    stopConversation,
  };
}
