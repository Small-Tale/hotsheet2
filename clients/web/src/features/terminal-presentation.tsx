import { type SearchFieldModel } from '@kerfjs/ui/search-field-model';
import type { ReadonlySignal, Signal } from 'kerfjs';
import type { SafeHtml } from 'kerfjs/jsx-runtime';

import {
  conversationError,
  type ConversationMessage,
  type ConversationState,
  type ConversationTurnProgress,
  conversationTurnProgress,
  conversationTurnSummary,
  conversationUsage,
  EMPTY_CONVERSATION,
} from '../ai-conversation';
import type { DriveContextUsage, ToolConnection } from '../api';
import {
  AIConversation,
  type AIConversationProps,
  type ConversationTurnProgressText,
} from '../components/ai-conversation';
import { AIConversationSurface } from '../components/ai-conversation-surface';
import { AIConversationToolbar } from '../components/ai-conversation-toolbar';
import type { ConfidenceCalibrationState } from '../components/confidence-calibration';
import { type GlobalWorkspaceSurfaceProps } from '../components/global-workspace-surface';
import type { PhaseReportState } from '../components/phase-report';
import { type ProjectTabBarMode } from '../components/project-tab-bar';
import type { CompactionPreviewState, RepositorySizeState } from '../components/repository-size';
import type { StatsDashboardState } from '../components/stats-dashboard';
import { type MobileMagnifiedTerminal, type TerminalDashboardGroup } from '../components/terminal-dashboard';
import { type TerminalDrawerChatTab, type TerminalDrawerProps } from '../components/terminal-drawer';
import type { ChatContinueView } from '../continue-offer';
import type { PendingDrawerTab } from '../drawer-tab-order';
import { CONTEXT_TEXT_MIN_DRAWER_WIDTH, contextReadingView } from '../drive-context-reading';
import type { Project } from '../interactions/types';
import type { MobileTerminalFocusState } from '../mobile-terminal-focus';
import { type DrawerAIChat } from '../project-drive';
import type { DrawerAccessNotice } from '../remote-session-access';
import { type ServerClocks, serverClocks } from '../server-clock';
import { terminalDrawerSearch, type TerminalSearchResults } from '../terminal-search';
import { TERMINAL_DASHBOARD_VISIBILITY_SCOPE, type TerminalVisibilityType } from '../terminal-visibility';
import type { TurnClockText } from '../turn-clock-text';
import type { createAiConfigurationController } from './ai-configuration';
import type { createPermissionsController } from './permissions';
import type { StatsGlanceController } from './stats-glance';

export interface TerminalPresentationDependencies {
  projects: Signal<Project[]>;
  project: () => Project | undefined;
  shellMode: Signal<ProjectTabBarMode>;
  statsProjectId: Signal<string | undefined>;
  /** Calibration report state per project for the stats view (HS2-Q1WCCY). */
  confidenceReportByProject: Signal<Record<string, ConfidenceCalibrationState>>;
  phaseReportByProject: Signal<Record<string, PhaseReportState>>;
  analyticsByProject: Signal<Record<string, StatsDashboardState>>;
  /** Repository size state per project for the stats view (HS2-QF44T7). */
  repositorySizeByProject: Signal<Record<string, RepositorySizeState>>;
  compactionByProject: Signal<Record<string, CompactionPreviewState>>;
  /** Live glance surfaces of the Stats page (HS2-ERTNJ7). */
  statsGlance?: Pick<StatsGlanceController, 'rightNow' | 'thisMac' | 'overnight'>;
  canGiveFeedback: () => boolean;
  /** Why a remote project's terminals can neither start nor attach, from its session's access (HS2-NHB2XF). */
  drawerAccessNotice?: (projectId: string) => DrawerAccessNotice | undefined;
  /** HS2-RH6AJ3: a driven chat's latest context reading. */
  driveContextReading?: (projectId: string, connectionId: string) => DriveContextUsage | undefined;
  /**
   * HS2-NAR3Y0: what a chat shows for its failure: hidden once a limit failure's provider reads
   * Available again, and the provider "Continue with" names while it still reads Limited.
   */
  chatContinue?: (projectId: string, connectionId: string, tool: string, error: string | undefined) => ChatContinueView;
  terminals: {
    terminalGroups: Signal<TerminalDashboardGroup[]>;
    terminalGridFullscreen: Signal<boolean>;
    drawerTabOrder: (projectId: string) => string[];
    terminalDashboardSize: Signal<{ width: number; height: number }>;
    terminalFitAcross: Signal<number>;
    terminalFitHigh: Signal<number>;
    terminalFitPhone: Signal<number>;
    magnifiedTerminalKey: Signal<string | undefined>;
    terminalHiddenKeys: (scope: string) => string[];
    terminalVisibleTypes: (scope: string) => readonly TerminalVisibilityType[];
    /** The projects a scope's workspace shows: minimized ones only when it says so (HS2-W1XEH7). */
    terminalScopeGroups?: (scope: string) => TerminalDashboardGroup[];
    terminalDashboardLoading: Signal<boolean>;
    terminalDashboardMessage: Signal<string>;
    terminalContextMenu: Signal<{ key: string; x: number; y: number } | undefined>;
    terminalDrawerBounds: Signal<{ width: number; height: number }>;
    terminalDrawerFitAcross: Signal<number>;
    terminalDrawerFitHigh: Signal<number>;
    terminalDrawerSelected: Signal<string>;
    /** Requested drawer items still being created, rendered as pending tabs (HS2-AQ40G7). */
    terminalDrawerPendingByProject: Signal<Record<string, PendingDrawerTab[]>>;
    /** Terminal tabs whose close is in flight, rendered busy (HS2-FGE5TH). */
    terminalDrawerClosingByProject: Signal<Record<string, readonly string[]>>;
    terminalDrawerMaximized: Signal<boolean>;
    mobileTerminalFocus: Signal<MobileTerminalFocusState>;
    /** Phone-only magnified-terminal chrome inputs; undefined on wider viewports (HS2-WMN626). */
    mobileMagnifiedTerminal: () => MobileMagnifiedTerminal | undefined;
    /** The app's phone layout, which the drawer's dedicated terminals present for (HS2-DR549A). */
    viewportMobile: Signal<boolean>;
    /** Whether the primary pointer is coarse (touch-first device), for desktop-width Copy/Paste (HS2-5DHHPV). */
    coarsePointer: Signal<boolean>;
    /** The drawer's collapsible terminal search (HS2-TWZSZF). */
    terminalSearch: {
      model: SearchFieldModel;
      open: Signal<boolean>;
      /** The searched terminal's match count (HS2-M5QPED). */
      results: Signal<TerminalSearchResults | undefined>;
      /** The rail has no room for the count control (HS2-HPDX81), measured by `wireTerminalSearchCountFit`. */
      countCompact: Signal<boolean>;
    };
  };
  conversations: {
    conversationStates: Signal<Record<string, ConversationState>>;
    driveConnectionsByProject: Signal<Record<string, ToolConnection[]>>;
    terminalDrawerChatsByProject: Signal<Record<string, DrawerAIChat[]>>;
    conversationDrafts: Signal<Record<string, string>>;
    conversationOpen: Signal<boolean>;
    conversationConnectionId: Signal<string | undefined>;
    conversationSelectedMessages: (
      connectionId: string,
      messages: readonly ConversationMessage[],
    ) => ConversationMessage[];
    /** Running-turn time text bound to the turn clock; without it the text is fixed at render (HS2-AP0W1V). */
    turnClockText?: Pick<TurnClockText, 'live' | 'fixed'>;
  };
  ai: Pick<
    ReturnType<typeof createAiConfigurationController>,
    'aiToolLabel' | 'conversationAiSelection' | 'aiToolOptions' | 'aiTools' | 'effectiveDriveSelection'
  >;
  permissions: Pick<ReturnType<typeof createPermissionsController>, 'pendingPermissions' | 'permissionPopupSurface'>;
  /** The note repair question the dialog chat asks after the AI proposes changes (HS2-YP9WXV). */
  noteRepairPrompt?: () => SafeHtml | undefined;
  /** Server-clock estimate for remote clients' turn timing (HS2-GA5ASE); defaults to the shared one. */
  serverClocks?: Pick<ServerClocks, 'now'>;
}
/** Project terminal/chat surfaces from live feature owners during the root render. */
export function createTerminalPresentation(dependencies: TerminalPresentationDependencies) {
  /** A chat's shown failure and Continue offer (HS2-NAR3Y0); without the dependency, today's failure. */
  function chatFailure(projectId: string, connectionId: string, tool: string, error: string | undefined) {
    const view = dependencies.chatContinue
      ? dependencies.chatContinue(projectId, connectionId, tool, error)
      : { ...(error ? { error } : {}) };
    return {
      error: view.error,
      continueWith: view.continueWith
        ? { tool: view.continueWith, label: dependencies.ai.aiToolLabel(view.continueWith) }
        : undefined,
    };
  }
  const {
    projects,
    project,
    shellMode,
    statsProjectId,
    confidenceReportByProject,
    phaseReportByProject,
    analyticsByProject,
    repositorySizeByProject,
    compactionByProject,
    statsGlance,
    canGiveFeedback,
  } = dependencies;
  const {
    terminalGroups,
    terminalGridFullscreen,
    drawerTabOrder,
    terminalDashboardSize,
    terminalFitAcross,
    terminalFitHigh,
    terminalFitPhone,
    magnifiedTerminalKey,
    terminalHiddenKeys,
    terminalVisibleTypes,
    terminalScopeGroups,
    terminalDashboardLoading,
    terminalDashboardMessage,
    terminalContextMenu,
    terminalDrawerBounds,
    terminalDrawerFitAcross,
    terminalDrawerFitHigh,
    terminalDrawerSelected,
    terminalDrawerPendingByProject,
    terminalDrawerClosingByProject,
    terminalDrawerMaximized,
    mobileTerminalFocus,
    mobileMagnifiedTerminal,
    viewportMobile,
    coarsePointer,
    terminalSearch,
  } = dependencies.terminals;
  // Phones already carry Copy/Paste in their own chrome; a touch-first desktop layout adds them (HS2-5DHHPV).
  const touchClipboard = () => coarsePointer.value && !viewportMobile.value;
  const {
    conversationStates,
    driveConnectionsByProject,
    terminalDrawerChatsByProject,
    conversationDrafts,
    conversationOpen,
    conversationConnectionId,
    conversationSelectedMessages,
    turnClockText,
  } = dependencies.conversations;
  const { aiToolLabel, conversationAiSelection, aiToolOptions, aiTools, effectiveDriveSelection } = dependencies.ai;
  const { pendingPermissions, permissionPopupSurface } = dependencies.permissions;
  const clocks = dependencies.serverClocks ?? serverClocks;

  /**
   * A chat's running-turn progress (HS2-XV1VCR) at the local render clock's `now`; an open
   * permission request means the turn waits on a person, not that it is stuck.
   */
  function chatTurnProgress(
    projectId: string,
    connectionId: string,
    state: ConversationState,
    connection: ToolConnection | undefined,
  ) {
    // The server's clock, not this device's, measures server-stamped turn times (HS2-GA5ASE).
    return conversationTurnProgress(state, connection, clocks.now(projectId), {
      waitingForPermission: pendingPermissions().some(
        (item) => item.projectId === projectId && item.connection === connectionId,
      ),
    });
  }

  /** A chat tab or tile summary: a running turn's short progress, else its latest text. */
  function chatSummary(state: ConversationState, progress: ConversationTurnProgress | undefined) {
    return (
      conversationTurnSummary(progress) ??
      state.progress ??
      state.messages.at(-1)?.content ??
      state.activity?.at(-1)?.summary
    );
  }

  /**
   * A chat's progress from the current conversation state and connection. `read` peeks for a value
   * checked at a clock tick, or reads `.value` inside a value hole's computed so it follows the state.
   */
  function currentChatTurn(projectId: string, connectionId: string, read: <T>(source: ReadonlySignal<T>) => T) {
    const connection = (read(driveConnectionsByProject)[projectId] ?? []).find((item) => item.id === connectionId),
      state = read(conversationStates)[connectionId] ?? EMPTY_CONVERSATION;
    return { state, progress: chatTurnProgress(projectId, connectionId, state, connection) };
  }
  const peek = <T,>(source: ReadonlySignal<T>) => source.peek(),
    tracked = <T,>(source: ReadonlySignal<T>) => source.value;

  /**
   * What a progress line shows apart from its time text: a change here needs the app render. The
   * stuck banner's title and detail and the dialog header's description are value holes (HS2-STQPAD);
   * only whether the banner has a detail line is structure.
   */
  function turnProgressStructure(progress: ConversationTurnProgress | undefined) {
    if (!progress) return '';
    return `${progress.state}|${String(progress.timed)}|${String(progress.detail !== undefined)}`;
  }

  /**
   * A running chat's time text for one render (HS2-AP0W1V): the progress line's label, the stuck
   * banner's title and detail, the dialog header's short progress (HS2-STQPAD) and the tab or tile
   * summary are value holes the turn clock advances in place; the progress state is recorded so the
   * clock renders the app when it changes, for example when a silent turn becomes stuck.
   */
  function chatTurnText(
    projectId: string,
    connectionId: string,
    state: ConversationState,
    progress: ConversationTurnProgress | undefined,
  ): { text?: ConversationTurnProgressText; summary: string | ReadonlySignal<string> | undefined } {
    const summary = chatSummary(state, progress);
    if (!turnClockText) return { summary };
    if (!progress) {
      // A plain summary: a turn event that changes it renders the app (HS2-BWXC69).
      turnClockText.fixed(() => {
        const current = currentChatTurn(projectId, connectionId, peek);
        return chatSummary(current.state, current.progress);
      });
      return { summary };
    }
    turnClockText.fixed(() => turnProgressStructure(currentChatTurn(projectId, connectionId, peek).progress));
    const live = (read: (current: ConversationTurnProgress) => string | undefined, fallback: string) =>
      turnClockText.live(() => {
        const current = currentChatTurn(projectId, connectionId, tracked).progress;
        return (current && read(current)) ?? fallback;
      });
    return {
      text: {
        label: live((current) => current.label, progress.label),
        short: live((current) => current.short, progress.short),
        detail: live((current) => current.detail, progress.detail ?? ''),
      },
      summary: turnClockText.live(() => {
        const current = currentChatTurn(projectId, connectionId, tracked);
        return chatSummary(current.state, current.progress) ?? '';
      }),
    };
  }

  /**
   * The provider's progress text a chat shows beside its composer: only while busy without a timed
   * turn line. It is a plain prop, so it is recorded and a turn event that changes it renders the
   * app (HS2-BWXC69).
   */
  function shownProgress(projectId: string, connectionId: string) {
    const read = () => {
      const busy = (driveConnectionsByProject.peek()[projectId] ?? []).some(
          (item) => item.id === connectionId && item.busy,
        ),
        current = currentChatTurn(projectId, connectionId, peek);
      return busy && !current.progress ? current.state.progress : undefined;
    };
    return turnClockText ? turnClockText.fixed(read) : read();
  }

  function workspaceTerminalGroups(): TerminalDashboardGroup[] {
    const conversations = conversationStates.peek();
    return terminalGroups.value.map((group) => {
      const connections = driveConnectionsByProject.value[group.projectId] ?? [],
        chats = (terminalDrawerChatsByProject.value[group.projectId] ?? []).map((chat) => {
          const connection = connections.find((item) => item.id === chat.connectionId),
            state = conversations[chat.connectionId] ?? EMPTY_CONVERSATION;
          return {
            id: chat.id,
            projectId: group.projectId,
            projectName: group.projectName,
            name: chat.name,
            tool: aiToolLabel(chat.tool),
            busy: connection?.busy ?? false,
            error: chatFailure(group.projectId, chat.connectionId, chat.tool, conversationError(state, connection))
              .error,
            summary: chatTurnText(
              group.projectId,
              chat.connectionId,
              state,
              chatTurnProgress(group.projectId, chat.connectionId, state, connection),
            ).summary,
          };
        });
      return { ...group, chats, itemOrder: drawerTabOrder(group.projectId) };
    });
  }

  function globalWorkspaceSurfaceProps(): GlobalWorkspaceSurfaceProps {
    if (shellMode.value === 'terminals') {
      const groups = terminalScopeGroups?.(TERMINAL_DASHBOARD_VISIBILITY_SCOPE) ?? workspaceTerminalGroups();
      return {
        kind: 'terminals',
        dashboard: {
          groups,
          fullscreen: terminalGridFullscreen.value,
          width: terminalDashboardSize.value.width,
          height: terminalDashboardSize.value.height,
          fitAcross: terminalFitAcross.value,
          fitHigh: terminalFitHigh.value,
          fitPhone: terminalFitPhone.value,
          phoneViewport: typeof window !== 'undefined' && window.innerWidth <= 600,
          grouping: 'flow',
          magnifiedKey: magnifiedTerminalKey.value,
          mobileMagnified: magnifiedTerminalKey.value ? mobileMagnifiedTerminal() : undefined,
          touchClipboard: touchClipboard(),
          hiddenKeys: terminalHiddenKeys(TERMINAL_DASHBOARD_VISIBILITY_SCOPE),
          visibleTypes: terminalVisibleTypes(TERMINAL_DASHBOARD_VISIBILITY_SCOPE),
          loading: terminalDashboardLoading.value,
          message: terminalDashboardMessage.value,
          contextMenu: terminalContextMenu.value,
        },
      };
    }
    const statsProject = projects.value.find((item) => item.id === statsProjectId.value);
    return {
      kind: 'stats',
      projectName: statsProject?.name,
      rightNow: statsGlance?.rightNow(),
      thisMac: statsGlance?.thisMac(),
      overnight: statsGlance?.overnight(),
      analytics: statsProject
        ? [
            {
              id: statsProject.id,
              name: statsProject.name,
              state: analyticsByProject.value[statsProject.id] ?? { status: 'loading' },
            },
          ]
        : projects.value.map((item) => ({
            id: item.id,
            name: item.name,
            state: analyticsByProject.value[item.id] ?? { status: 'loading' },
          })),
      calibration: statsProject ? confidenceReportByProject.value[statsProject.id] : undefined,
      phaseReport: statsProject ? phaseReportByProject.value[statsProject.id] : undefined,
      repositorySize: statsProject ? repositorySizeByProject.value[statsProject.id] : undefined,
      compaction: statsProject ? compactionByProject.value[statsProject.id] : undefined,
    };
  }

  function projectTerminalDrawerProps(): TerminalDrawerProps | undefined {
    const current = project();
    if (!current) return;
    const conversations = conversationStates.peek(),
      group = terminalGroups.value.find((item) => item.projectId === current.id),
      messageable = new Set(
        (driveConnectionsByProject.value[current.id] ?? [])
          .filter((connection) => connection.actions?.includes('message'))
          .map((connection) => connection.id),
      ),
      chatTabs: TerminalDrawerChatTab[] = (terminalDrawerChatsByProject.value[current.id] ?? []).map((chat) => {
        const connection = (driveConnectionsByProject.value[current.id] ?? []).find(
            (item) => item.id === chat.connectionId,
          ),
          state = conversations[chat.connectionId] ?? EMPTY_CONVERSATION,
          selection = conversationAiSelection(chat.connectionId),
          descriptor = selection.descriptor,
          tool = aiToolLabel(chat.tool),
          selectedMessageIds = conversationSelectedMessages(chat.connectionId, state.messages).map(
            (message) => message.id,
          ),
          turnProgress = chatTurnProgress(current.id, chat.connectionId, state, connection),
          turnText = chatTurnText(current.id, chat.connectionId, state, turnProgress),
          failure = chatFailure(current.id, chat.connectionId, chat.tool, conversationError(state, connection)),
          conversation: AIConversationProps = {
            open: true,
            presentation: 'embedded',
            // The drawer content the chat fills sizes its floating form (HS2-SZZGC6).
            availableHeight: terminalDrawerBounds.value.height,
            tool,
            sessionId: connection?.session_id ?? chat.sourceSessionId,
            selectionId: chat.connectionId,
            selectedMessageIds,
            messages: state.messages,
            skippedBefore: state.skippedBefore,
            draft: conversationDrafts.value[chat.connectionId] ?? '',
            busy: connection?.busy ?? false,
            progress: shownProgress(current.id, chat.connectionId),
            turnProgress,
            turnProgressText: turnText.text,
            interruptible: Boolean(connection?.actions?.includes('interrupt')),
            permissions: pendingPermissions().filter(
              (item) => item.projectId === current.id && item.connection === chat.connectionId,
            ),
            activity: state.activity,
            totalUsage: conversationUsage(state),
            error: failure.error,
            continueWith: failure.continueWith,
            providerId: chat.tool,
            providers: aiToolOptions(),
            canChangeProvider: !chat.readOnly && aiTools.value.length > 1,
            model: selection.model,
            effort: selection.effort,
            models: descriptor?.models,
            efforts: selection.efforts,
            canChangeModel: descriptor?.actions?.includes('change_model'),
            canChangeEffort: descriptor?.actions?.includes('change_effort'),
            permissionMode: selection.permissionMode,
            permissionModes: selection.permissionModes,
            canChangePermissionMode: descriptor?.actions?.includes('change_permission_mode'),
            readOnly: chat.readOnly,
            savedSource: chat.savedSource,
            contextReading: chat.readOnly
              ? undefined
              : contextReadingView(dependencies.driveContextReading?.(current.id, chat.connectionId)),
            // Narrow drawers keep the ring and drop the text, so the toolbar is no wider than before.
            contextCompact: terminalDrawerBounds.value.width < CONTEXT_TEXT_MIN_DRAWER_WIDTH,
          };
        return {
          id: chat.id,
          name: chat.name,
          tool,
          busy: connection?.busy ?? false,
          error: failure.error,
          summary: turnText.summary,
          permissionMode: activePermissionMode(selection.permissionModes, selection.permissionMode),
          content: <AIConversation {...conversation} />,
          toolbar: <AIConversationToolbar {...conversation} />,
        };
      });
    const focused = mobileTerminalFocus.value,
      focusMode = focused.active && focused.terminalId === terminalDrawerSelected.value;
    return {
      projectId: current.id,
      projectName: current.name,
      sessions: (group?.sessions ?? []).map((session) => ({ ...session, canMessage: messageable.has(session.id) })),
      chatTabs,
      tabOrder: drawerTabOrder(current.id),
      pendingTabs: terminalDrawerPendingByProject.value[current.id] ?? [],
      closingIds: terminalDrawerClosingByProject.value[current.id] ?? [],
      width: terminalDrawerBounds.value.width,
      height: terminalDrawerBounds.value.height,
      fitAcross: terminalDrawerFitAcross.value,
      fitHigh: terminalDrawerFitHigh.value,
      selectedId: terminalDrawerSelected.value,
      magnifiedKey: magnifiedTerminalKey.value,
      mobileMagnified: magnifiedTerminalKey.value ? mobileMagnifiedTerminal() : undefined,
      loading: terminalDashboardLoading.value,
      message: terminalDashboardMessage.value,
      maximized: terminalDrawerMaximized.value,
      focusMode,
      // The full-screen terminal's search bar (HS2-7HPXCY).
      focusSearch: focusMode && focused.search === true,
      focusViewport: focused.viewport,
      // The phone focus-mode text-size control uses the same mobile geometry + columns as the
      // magnified terminal; undefined off phones so the control never renders there (HS2-ZSFAHF).
      focusTextSize: focusMode ? mobileMagnifiedTerminal() : undefined,
      // The drawer grid's tiles carry the same More actions button as the dashboard (HS2-V2CCN6).
      contextMenu: terminalContextMenu.value,
      aiProviders: aiToolOptions().map((tool) => ({ id: tool.id, name: tool.label })),
      defaultAiProvider: effectiveDriveSelection(current.id).tool,
      accessNotice: dependencies.drawerAccessNotice?.(current.id),
      mobile: viewportMobile.value,
      touchClipboard: touchClipboard(),
      search: terminalDrawerSearch(
        terminalSearch.model,
        terminalSearch.open.value,
        terminalSearch.results.value,
        terminalSearch.countCompact.value,
      ),
    };
  }

  function aiConversationSurface() {
    if (!conversationOpen.value) return null;
    const current = project(),
      connectionId = conversationConnectionId.value;
    if (!current || !connectionId) return null;
    const connection = (driveConnectionsByProject.value[current.id] ?? []).find((item) => item.id === connectionId);
    if (!connection) return null;
    const state = conversationStates.peek()[connectionId] ?? EMPTY_CONVERSATION,
      turnProgress = chatTurnProgress(current.id, connectionId, state, connection),
      turnText = chatTurnText(current.id, connectionId, state, turnProgress),
      selection = conversationAiSelection(connectionId),
      descriptor = selection.descriptor,
      // The conversation sheet's Kerf companion places and frames the card (HS2-AP142N).
      permissionSidecar = permissionPopupSurface('docked');
    return (
      <AIConversationSurface
        conversation={{
          open: true,
          tool: aiToolLabel(connection.tool),
          sessionId: connection.session_id,
          selectionId: connectionId,
          selectedMessageIds: conversationSelectedMessages(connectionId, state.messages).map((message) => message.id),
          messages: state.messages,
          skippedBefore: state.skippedBefore,
          draft: conversationDrafts.value[connectionId] ?? '',
          busy: connection.busy,
          progress: shownProgress(current.id, connectionId),
          turnProgress,
          turnProgressText: turnText.text,
          interruptible: Boolean(connection.actions?.includes('interrupt')),
          permissions: pendingPermissions().filter(
            (item) => item.projectId === current.id && item.connection === connectionId,
          ),
          activity: state.activity,
          totalUsage: conversationUsage(state),
          ...chatFailure(current.id, connectionId, connection.tool, conversationError(state, connection)),
          feedbackAvailable: canGiveFeedback(),
          sidecar: permissionSidecar,
          prompt: dependencies.noteRepairPrompt?.(),
          providerId: connection.tool,
          providers: aiToolOptions(),
          canChangeProvider: aiTools.value.length > 1,
          model: selection.model,
          effort: selection.effort,
          models: descriptor?.models,
          efforts: selection.efforts,
          canChangeModel: descriptor?.actions?.includes('change_model'),
          canChangeEffort: descriptor?.actions?.includes('change_effort'),
          permissionMode: selection.permissionMode,
          permissionModes: selection.permissionModes,
          canChangePermissionMode: descriptor?.actions?.includes('change_permission_mode'),
        }}
      />
    );
  }

  return { workspaceTerminalGroups, globalWorkspaceSurfaceProps, projectTerminalDrawerProps, aiConversationSurface };
}

/** The chat tab's permission indicator: the active declared mode (HS2-NHRDMW). */
function activePermissionMode(
  modes: readonly { id: string; label: string; warning?: string }[],
  current: string | undefined,
): { label: string; warning?: string } | undefined {
  const mode = modes.find((item) => item.id === current);
  return mode ? { label: mode.label, ...(mode.warning ? { warning: mode.warning } : {}) } : undefined;
}
