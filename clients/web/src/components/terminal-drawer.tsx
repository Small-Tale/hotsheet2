import '@awesome.me/webawesome/dist/styles/utilities/visually-hidden.css';
import './terminal-drawer.css';

import { Button } from '@kerfjs/ui/button';
import { foregroundColorVar, uiColor } from '@kerfjs/ui/css-values';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { FloatingToolbar } from '@kerfjs/ui/floating-toolbar';
import { LoadingSpinner } from '@kerfjs/ui/loading-spinner';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuItem } from '@kerfjs/ui/popup-menu';
import { Row } from '@kerfjs/ui/row';
import { SearchField } from '@kerfjs/ui/search-field';
import { type SearchFieldModel } from '@kerfjs/ui/search-field-model';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { TabBar } from '@kerfjs/ui/tab-bar';
import { TabBarItem } from '@kerfjs/ui/tab-bar-item';
import { Toolbar } from '@kerfjs/ui/toolbar';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import type { ReadonlySignal } from 'kerfjs';
import type { SafeHtml } from 'kerfjs/jsx-runtime';
import {
  ALargeSmall,
  Bot,
  Circle,
  ClipboardPaste,
  Copy,
  Eraser,
  FolderOpen,
  LayoutGrid,
  Lock,
  MessageSquare,
  Minimize2,
  PanelBottomClose,
  Plus,
  Search,
  ShieldAlert,
  ShieldCheck,
  SquarePen,
  SquareTerminal,
  TriangleAlert,
  X,
} from 'lucide';

import {
  drawerSelectionView,
  orderedDrawerTabIds,
  type PendingDrawerTab,
  visiblePendingDrawerTabs,
} from '../drawer-tab-order';
import { featureOn } from '../feature-areas';
import { liveWordColor } from '../grid-sidebar-live';
import { hostActionsAvailableHere, hostOnlyDisabledReason } from '../host-only-actions';
import { TERMINALS_ACTIONS } from '../interaction-attrs/terminals';
import { LIVE_STATE_ICONS } from '../live-state-icons';
import type { MobileTerminalViewport } from '../mobile-terminal-focus';
import type { DrawerAccessNotice } from '../remote-session-access';
import {
  aiConnectionIcon,
  aiConnectionLabel,
  aiPrimaryIcon,
  TOOL_WAITING_LABEL,
  toolWaiting,
} from '../terminal-ai-connection';
import { TERMINAL_GRID_PHONE_BREAKPOINT, terminalGridContentSize } from '../terminal-grid-layout';
import { TERMINAL_SEARCH_FIELD_ID } from '../terminal-search';
import {
  type MobileMagnifiedTerminal,
  type TerminalContextMenuAction,
  TerminalDashboard,
  type TerminalDashboardSession,
} from './terminal-dashboard';
import { TerminalFocusSearch } from './terminal-focus-search';
import { TerminalKeyBar } from './terminal-key-bar';
import { TerminalSession } from './terminal-session';

export interface TerminalDrawerChatTab {
  id: string;
  name: string;
  tool: string;
  content: SafeHtml;
  /**
   * The selected chat's own controls (model selector, Save, Stop), shown in the tab toolbar
   * beside the drawer's actions instead of a title bar inside the chat (HS2-59F7WK).
   */
  toolbar?: SafeHtml;
  busy?: boolean;
  /** The grid tile's summary; a running turn's is a value hole the turn clock advances (HS2-AP0W1V). */
  summary?: string | ReadonlySignal<string>;
  error?: string;
  /** The chat's active permission mode (HS2-NHRDMW), shown as a shield on its tab. */
  permissionMode?: { label: string; warning?: string };
}
/** An AI provider the drawer can open an AI shell with (HS2-3HT4PA). */
export interface TerminalDrawerAiProvider {
  id: string;
  name: string;
}
export interface TerminalDrawerProps {
  projectId: string;
  projectName: string;
  sessions: TerminalDashboardSession[];
  chatTabs?: TerminalDrawerChatTab[];
  tabOrder?: string[];
  /**
   * Requested items still being created (HS2-AQ40G7): each shows as a pending tab, and a selected one
   * fills the drawer with a busy placeholder instead of the Project grid until its instance arrives.
   */
  pendingTabs?: readonly PendingDrawerTab[];
  /**
   * Terminal tabs whose close is in flight (HS2-FGE5TH): each stays in place, busy (Kerf `pending`) with
   * close disabled, until the server confirms and it leaves the drawer.
   */
  closingIds?: readonly string[];
  width: number;
  height: number;
  fitAcross: number;
  fitHigh: number;
  selectedId: string;
  magnifiedKey?: string;
  mobileMagnified?: MobileMagnifiedTerminal;
  loading?: boolean;
  message?: string;
  maximized?: boolean;
  focusMode?: boolean;
  /**
   * The full-screen terminal shows its search bar in place of its floating controls (HS2-7HPXCY);
   * meaningful only with `focusMode` and `search`.
   */
  focusSearch?: boolean;
  focusViewport?: MobileTerminalViewport;
  /** Phone focus-mode text-size control state (columns + keyboard visibility); undefined off phones (HS2-ZSFAHF). */
  focusTextSize?: MobileMagnifiedTerminal;
  /** The open tile More actions menu, rendered by the drawer grid when it targets one of its tiles (HS2-V2CCN6). */
  contextMenu?: { key: string; x: number; y: number };
  /** Installed AI providers, in catalog order, for the New drawer item menu's AI shell entry (HS2-3HT4PA). */
  aiProviders?: readonly TerminalDrawerAiProvider[];
  /** The provider an AI shell uses when none is picked: the project default or this session's Drive choice. */
  defaultAiProvider?: string;
  /** Phone presentation (the app's mobile layout): dedicated terminals clip their scaled xterm. */
  mobile?: boolean;
  /**
   * Touch-first device at a desktop width (coarse primary pointer, HS2-5DHHPV): the rail offers Copy and
   * Paste for the selected terminal, and a magnified grid tile's toolbar carries them too.
   */
  touchClipboard?: boolean;
  /** False on a remote client: host-only controls render disabled with an explanation (HS2-TYS5SS). */
  hostActionsAvailable?: boolean;
  /**
   * Why this remote project's terminals can neither start nor attach (read-only or ended access,
   * HS2-NHB2XF): the New items that start one are disabled with its detail, and the content area shows
   * it instead of terminal viewports that the server would refuse.
   */
  accessNotice?: DrawerAccessNotice;
  /**
   * The rail's collapsible terminal search (HS2-TWZSZF): a borderless search icon beside Hide until it
   * is activated, then a field that searches the selected terminal. Omitted where search is unavailable.
   */
  search?: TerminalDrawerSearch;
}
/** The Kerf-managed model and open state of the drawer's terminal search field. */
export interface TerminalDrawerSearch {
  model: SearchFieldModel;
  open: boolean;
  /** The searched terminal's match count ("3 of 12", "No matches"; HS2-M5QPED); omitted while nothing is searched. */
  count?: string;
  /** Whether the search has a match to step to; the count control is disabled without one. */
  hasMatches?: boolean;
  /**
   * The rail has no room for the count control (HS2-HPDX81): the count leaves the rail and stays
   * available as a visually hidden polite status. `wireTerminalSearchCountFit` measures it.
   */
  countCompact?: boolean;
  /** The open search has a query: the phone search bar shows its results line, and the phone rail's Search is pressed (HS2-7HPXCY). */
  hasQuery?: boolean;
}
export const TERMINAL_DRAWER_TAB_BAR_ID = 'terminal-drawer';
// Terminal visibility is scoped to the workspace dashboard, so the drawer grid never offers Hide.
const DRAWER_CONTEXT_MENU_ACTIONS: readonly TerminalContextMenuAction[] = ['open', 'clear-halt', 'feedback-primary'];

/**
 * The New drawer item menu's AI shell entry (HS2-3HT4PA): with one provider it is named for that
 * provider; with several it opens a submenu of the default, then every provider by name, each using
 * that provider's own default model and effort.
 */
export function aiShellMenuItem(
  providers: readonly TerminalDrawerAiProvider[],
  defaultProvider?: string,
): PopupMenuItem {
  const icon = <LucideIcon icon={Bot} name="bot" />,
    shell = (label: string, provider?: string): PopupMenuItem => ({
      label,
      action: 'create-terminal-drawer-item',
      icon,
      attributes: { 'data-item-id': 'ai-shell', ...(provider ? { 'data-provider': provider } : {}) },
    });
  const fallback = providers.find((provider) => provider.id === defaultProvider) ?? providers[0];
  if (providers.length < 2 || !fallback) {
    const only = providers.at(0);
    // The only provider is normally the default; name it explicitly when a stale default points elsewhere.
    return only ? shell(`${only.name} shell`, only.id === defaultProvider ? undefined : only.id) : shell('AI shell');
  }
  return {
    label: 'AI shell',
    icon,
    attributes: { 'data-item-id': 'ai-shell-providers' },
    submenu: [
      shell(`Default (${fallback.name})`),
      { kind: 'divider' },
      ...providers.map((provider) => shell(provider.name, provider.id)),
    ],
  };
}

/** A busy terminal's small solid success dot, labeled for assistive technology. */
function BusyDot() {
  return (
    <LucideIcon
      className="terminal-drawer__busy-dot"
      appearance="solid"
      icon={Circle}
      name="circle"
      size={7.2}
      label="Busy"
      color={foregroundColorVar('--wa-color-success-fill-loud')}
    />
  );
}

export function TerminalDrawer({
  projectId,
  projectName,
  sessions,
  chatTabs = [],
  tabOrder = [],
  pendingTabs = [],
  closingIds = [],
  width,
  height,
  fitAcross,
  fitHigh,
  selectedId,
  magnifiedKey,
  mobileMagnified,
  loading = false,
  message = '',
  maximized = false,
  focusMode = false,
  focusSearch = false,
  focusViewport,
  focusTextSize,
  contextMenu,
  aiProviders = [],
  defaultAiProvider,
  mobile = false,
  touchClipboard = false,
  hostActionsAvailable = hostActionsAvailableHere(),
  accessNotice,
  search,
}: TerminalDrawerProps) {
  /** Disable a New item that starts a process on the remote server while access forbids it. */
  const startable = (entry: PopupMenuItem): PopupMenuItem =>
    accessNotice ? { ...entry, disabled: true, disabledReason: accessNotice.detail } : entry;
  const liveIds = new Set([...sessions.map((session) => session.id), ...chatTabs.map((chat) => chat.id)]),
    view = drawerSelectionView(selectedId, liveIds, pendingTabs),
    selected = view.kind === 'live' ? view.id : view.kind === 'pending' ? view.tab.id : 'grid',
    selectedPending = view.kind === 'pending' ? view.tab : undefined,
    shownPendingTabs = visiblePendingDrawerTabs(pendingTabs, liveIds),
    selectedSession = sessions.find((session) => session.id === selected),
    selectedChat = chatTabs.find((chat) => chat.id === selected),
    // HS2-5DHHPV: a touch-first desktop gets rail Copy/Paste for the selected terminal (phones use focus mode).
    railClipboard = touchClipboard && Boolean(selectedSession) && !focusMode,
    // HS2-7HPXCY: a phone rail has no room for the field (HS2-HPDX81), so its Search opens the terminal
    // full screen with the search bar instead; tablets and desktops keep the field in the rail.
    phoneSearch = mobile && width <= TERMINAL_GRID_PHONE_BREAKPOINT,
    // Let the expanded search field, Clear, and Hide keep their room in a compact rail (HS2-HT9ESB).
    showRailPrepareText = selectedSession?.alive && !mobile && !(search?.open && search.countCompact),
    searchBar = focusMode && focusSearch && Boolean(search) && Boolean(selectedSession),
    // HS2-RDF0YF: as with a terminal, a mobile AI chat takes text only full screen. Its composer's focus
    // enters the same focus mode; outside it the rail drops the chat's own controls (read-only drawer).
    chatFocus = focusMode && Boolean(selectedChat),
    terminalFocus = focusMode && !selectedChat,
    gridSize = terminalGridContentSize(width, height),
    sessionsById = new Map(sessions.map((session) => [session.id, session])),
    chatsById = new Map(chatTabs.map((chat) => [chat.id, chat])),
    orderedIds = orderedDrawerTabIds(
      sessions.map((session) => session.id),
      chatTabs.map((chat) => chat.id),
      tabOrder,
    ),
    gridChats = chatTabs.map((chat) => ({
      id: chat.id,
      name: chat.name,
      tool: chat.tool,
      busy: chat.busy,
      summary: chat.summary,
      projectId,
      projectName,
    })),
    tabs = [
      ...orderedIds.map((id) => {
        const session = sessionsById.get(id);
        if (session) {
          const name = session.title ?? session.id,
            closing = closingIds.includes(session.id);
          return (
            <TabBarItem
              id={session.id}
              name={name}
              // Drawer tabs never ellipsize: each keeps the width its name and icons need and the strip
              // scrolls instead (HS2-MDJCV9). An orchestrator session's full name, run suffix included,
              // always shows, so the drawer tab no longer middle-truncates (HS2-8KZF59, HS2-4BY5TT).
              nameOverflow="visible"
              selected={selected === session.id}
              pending={closing}
              draggable
              className="terminal-tab"
              size="compact"
              selectAction="select-drawer-item"
              // HS2-X8E1M2: the server would refuse to end a read-only remote terminal, so its close
              // stays in place but unavailable, with the drawer's reason (Kerf KF-M6YVD5, HS2-JQASYR).
              closeDisabledReason={accessNotice?.detail}
              closeAction="close-terminal-tab"
              closeIcon={<LucideIcon icon={X} name="x" />}
              rootAttributes={{
                'data-tab-kind': 'terminal',
                'data-terminal-id': session.id,
                'data-closing': closing ? 'true' : undefined,
                'data-ai-connection': session.halt ? undefined : session.aiConnection,
                'data-ai-primary': session.halt || session.feedback_primary !== true ? undefined : 'true',
              }}
              leading={<LucideIcon icon={SquareTerminal} name="square-terminal" />}
              trailing={
                closing ? (
                  // Closing outranks every other state: the tab is leaving (HS2-FGE5TH).
                  <LoadingSpinner size="s" />
                ) : session.halt ? (
                  // A halted AI session (HS2-HJ4D1H) outranks busy: it is waiting for the user.
                  <LucideIcon
                    className="terminal-drawer__halt"
                    size="s"
                    icon={TriangleAlert}
                    name="triangle-alert"
                    color={uiColor('danger-on-quiet')}
                    label={`Stopped: ${session.halt.message}`}
                    title={`Stopped: ${session.halt.message}`}
                  />
                ) : session.kind === 'ai' && !session.alive && session.exit_code !== undefined ? (
                  <LucideIcon
                    size="s"
                    icon={TriangleAlert}
                    name="triangle-alert"
                    color={uiColor('danger-on-quiet')}
                    label={`Exited with status ${session.exit_code}`}
                    title={`Exited with status ${session.exit_code}`}
                  />
                ) : toolWaiting(session) ? (
                  // HS2-G2X7RT: an orchestrator's session whose tool may be on a first-run question
                  // waits on a person, with the glance surfaces' waiting-on-you glyph.
                  <LucideIcon
                    className="terminal-drawer__tool-waiting"
                    size="s"
                    icon={LIVE_STATE_ICONS.waiting_on_you.icon}
                    name={LIVE_STATE_ICONS.waiting_on_you.name}
                    color={liveWordColor('waiting_on_you')}
                    label={TOOL_WAITING_LABEL}
                    title={TOOL_WAITING_LABEL}
                  />
                ) : session.aiConnection ? (
                  <Row vAlign="middle" gap="2xs">
                    {/* Whether the tab's AI session reaches Hot Sheet (HS2-EV1XK3), and whether it is the
                        project's primary for proactive feedback delivery (HS2-YHQM67). */}
                    <LucideIcon
                      className="terminal-drawer__ai-connection"
                      size="s"
                      icon={aiConnectionIcon(session.aiConnection).icon}
                      name={aiConnectionIcon(session.aiConnection).name}
                      color={uiColor(aiConnectionIcon(session.aiConnection).tone)}
                      label={aiConnectionLabel(
                        session.aiConnection,
                        session.ai_connection?.agent,
                        session.tool,
                        session.last_hook_report ?? session.ai_connection,
                        session.mcp_connected,
                        session.feedback_primary,
                      )}
                      title={aiConnectionLabel(
                        session.aiConnection,
                        session.ai_connection?.agent,
                        session.tool,
                        session.last_hook_report ?? session.ai_connection,
                        session.mcp_connected,
                        session.feedback_primary,
                      )}
                    />
                    {(() => {
                      // The primary role is its own indicator beside the plug (HS2-1WFGX1); the plug's
                      // label already names the role, so the heart is decorative.
                      const primary = aiPrimaryIcon(session.aiConnection, session.feedback_primary);
                      return primary ? (
                        <LucideIcon
                          className="terminal-drawer__ai-primary"
                          size="s"
                          icon={primary.icon}
                          name={primary.name}
                          color={uiColor(primary.tone)}
                        />
                      ) : undefined;
                    })()}
                    {session.busy ? <BusyDot /> : undefined}
                  </Row>
                ) : session.busy ? (
                  <BusyDot />
                ) : undefined
              }
            />
          );
        }
        const chat = chatsById.get(id)!;
        return (
          <TabBarItem
            id={chat.id}
            name={chat.name}
            selected={selected === chat.id}
            draggable
            className="ai-chat-tab"
            size="compact"
            // The full name and its halted or permission indicator; the strip scrolls instead (HS2-MDJCV9).
            nameOverflow="visible"
            selectAction="select-drawer-item"
            closeAction="close-ai-chat-tab"
            closeIcon={<LucideIcon icon={X} name="x" />}
            rootAttributes={{
              'data-tab-kind': 'ai-chat',
              'data-chat-id': chat.id,
              'data-permission-warning':
                chat.permissionMode && !chat.error ? String(Boolean(chat.permissionMode.warning)) : undefined,
            }}
            leading={<LucideIcon icon={MessageSquare} name="message-square" />}
            trailing={
              chat.error ? (
                <LucideIcon
                  className="terminal-drawer__halt"
                  size="s"
                  icon={TriangleAlert}
                  name="triangle-alert"
                  color={uiColor('danger-on-quiet')}
                  label={`Stopped: ${chat.error}`}
                  title={`Stopped: ${chat.error}`}
                />
              ) : chat.permissionMode ? (
                <LucideIcon
                  className="terminal-drawer__permission-mode"
                  size="s"
                  icon={chat.permissionMode.warning ? ShieldAlert : ShieldCheck}
                  name={chat.permissionMode.warning ? 'shield-alert' : 'shield-check'}
                  color={uiColor(chat.permissionMode.warning ? 'danger-on-quiet' : 'neutral-on-quiet')}
                  label={`Permissions: ${chat.permissionMode.label}`}
                  title={
                    chat.permissionMode.warning
                      ? `Permissions: ${chat.permissionMode.label}. ${chat.permissionMode.warning}`
                      : `Permissions: ${chat.permissionMode.label}`
                  }
                />
              ) : undefined
            }
          />
        );
      }),
      ...shownPendingTabs.map((tab) => (
        // Named and still opening (Kerf `pending`): selectable, but not closable or draggable.
        <TabBarItem
          id={tab.id}
          name={tab.name}
          selected={selected === tab.id}
          pending={!tab.failure}
          closable={false}
          draggable={false}
          size="compact"
          nameOverflow="visible"
          selectAction="select-drawer-item"
          rootAttributes={{ 'data-pending-tab-id': tab.id }}
          leading={
            tab.kind === 'ai-chat' ? (
              <LucideIcon icon={MessageSquare} name="message-square" />
            ) : (
              <LucideIcon icon={SquareTerminal} name="square-terminal" />
            )
          }
          trailing={
            tab.failure ? (
              <LucideIcon icon={TriangleAlert} name="triangle-alert" label="Failed" />
            ) : (
              <LoadingSpinner size="s" />
            )
          }
        />
      )),
    ];
  return (
    <section
      class="terminal-drawer"
      data-component="terminal-drawer"
      data-project-id={projectId}
      data-mode={
        selectedChat
          ? 'ai-chat'
          : selectedPending?.failure
            ? 'failed'
            : selectedPending
              ? 'pending'
              : selected === 'grid'
                ? 'grid'
                : 'dedicated'
      }
      data-maximized={String(maximized)}
      data-focus-mode={String(focusMode)}
      data-terminal-drawer-measure="true"
      aria-label={`${projectName} Terminal Drawer`}
      style={
        focusMode && focusViewport
          ? `--terminal-focus-left:${focusViewport.left}px;--terminal-focus-top:${focusViewport.top}px;--terminal-focus-width:${focusViewport.width}px;--terminal-focus-height:${focusViewport.height}px`
          : undefined
      }
    >
      {!focusMode && (
        <header
          class="terminal-drawer__rail"
          {...TERMINALS_ACTIONS.toggleTerminalDrawerMaximize.attrs}
          title={`Double-click to ${maximized ? 'restore' : 'maximize'} terminal drawer`}
        >
          <div class="terminal-drawer__views">
            <TabBar
              id={TERMINAL_DRAWER_TAB_BAR_ID}
              label="Terminal Drawer Views"
              // Terminal selection replaces the controlled tab nodes and changes a live work surface.
              // Keep arrow-key navigation focus-only; Enter/Space performs the explicit activation.
              activation="manual"
              // Free scrolling, without `snapTabs`, as on the project strip (maintainer, HS2-6CY096).
              // Every tab keeps its natural width (icon, full name, status, close) even when it is wider
              // than the whole strip; the strip reveals the selected tab's start and pans through it.
              // Intrinsic allocation fit such a tab to the strip, so a phone chat tab lost its name
              // (HS2-RDF0YF, Kerf KF-NC70QT; supersedes HS2-MDJCV9's interim strip-width cut).
              allocation="content"
              // Kerf beta.123 removed pinned tabs (KF-K6GKN3): the fixed Project grid control lives in the
              // leading zone outside the scrolling tablist, pressed while the grid view shows (HS2-T8SPNP).
              leading={
                // `push` paints the pressed state for a single toggle, so the grid view stays visibly selected.
                <ToolbarControlGroup size="compact" appearance="borderless" buttonAppearance="push" single>
                  <button
                    type="button"
                    {...TERMINALS_ACTIONS.selectDrawerItem.attrs}
                    data-item-id="grid"
                    aria-label="Project Grid"
                    aria-pressed={selected === 'grid' ? 'true' : 'false'}
                    title="Project Grid"
                  >
                    <LucideIcon icon={LayoutGrid} name="layout-grid" />
                  </button>
                </ToolbarControlGroup>
              }
              trailingPlacement="adjacent"
              trailing={
                <ToolbarControlGroup size="compact" appearance="borderless" single nestedDropdown>
                  <PopupMenu
                    label="New Drawer Item"
                    icon={<LucideIcon icon={Plus} name="plus" />}
                    caret={false}
                    placement="top-start"
                    rootAttributes={{ 'data-terminal-drawer-create': 'true' }}
                    items={[
                      startable({
                        label: 'Terminal',
                        action: 'create-terminal-drawer-item',
                        icon: <LucideIcon icon={SquareTerminal} name="square-terminal" />,
                        attributes: { 'data-item-id': 'default-shell' },
                      }),
                      startable(aiShellMenuItem(aiProviders, defaultAiProvider)),
                      // New chats belong to the AI chat feature area; chats already open keep their tabs
                      // (HS2-3GJZGG).
                      ...(featureOn('ai-chat')
                        ? [
                            startable({
                              label: 'AI Chat',
                              action: 'create-terminal-drawer-item',
                              icon: <LucideIcon icon={MessageSquare} name="message-square" />,
                              attributes: { 'data-item-id': 'ai-chat', 'data-feature': 'ai-chat' },
                            }),
                            {
                              label: 'Saved Conversation…',
                              action: 'open-saved-conversation',
                              ...(hostActionsAvailable
                                ? {}
                                : {
                                    disabled: true,
                                    disabledReason: hostOnlyDisabledReason('conversation-open', false),
                                  }),
                              icon: <LucideIcon icon={FolderOpen} name="folder-open" />,
                              attributes: { 'data-feature': 'ai-chat' },
                            },
                          ]
                        : []),
                    ]}
                  />
                </ToolbarControlGroup>
              }
              end={
                <>
                  {!mobile && selectedChat?.toolbar}
                  {selectedSession && search && phoneSearch && (
                    // Phone Search (HS2-7HPXCY): full screen with the search bar. Pressed while a search
                    // with a query keeps its highlights in the terminal after Exit.
                    <ToolbarControlGroup appearance="borderless" buttonAppearance="push" single content="icon">
                      <button
                        type="button"
                        {...TERMINALS_ACTIONS.openTerminalFocusSearch.attrs}
                        aria-label="Search Terminal"
                        aria-pressed={search.hasQuery ? 'true' : 'false'}
                        title="Search terminal"
                      >
                        <LucideIcon icon={Search} name="search" />
                      </button>
                    </ToolbarControlGroup>
                  )}
                  {selectedSession && search && !phoneSearch && (
                    // Search the selected terminal (HS2-TWZSZF): an iconic, borderless trigger until it is
                    // activated, then Kerf's expanded field; Kerf collapses it again when it empties and blurs.
                    <ToolbarControlGroup
                      appearance={search.open ? 'contained' : 'borderless'}
                      expanded={search.open}
                      single
                      content="search"
                      focusRing="halo"
                      visibility="hide-collapsed-tiny"
                    >
                      <SearchField
                        presentation="toolbar-group"
                        id={TERMINAL_SEARCH_FIELD_ID}
                        label="Search Terminal"
                        model={search.model}
                        placeholder="Search terminal"
                        clearLabel="Clear Terminal Search"
                        collapsible
                        expanded={search.open}
                        expandLabel="Search Terminal"
                      />
                    </ToolbarControlGroup>
                  )}
                  {selectedSession && search?.open && search.count && !search.countCompact && !phoneSearch && (
                    // The match count beside the open field (HS2-M5QPED), as a borderless text control that
                    // steps to the next match (Enter does the same in the field). SearchField has no in-field
                    // result readout and the rail's end zone holds only controls (KF-8CDT8B).
                    <ToolbarControlGroup appearance="borderless" single content="text">
                      <button
                        type="button"
                        {...TERMINALS_ACTIONS.nextTerminalSearchMatch.attrs}
                        data-terminal-search-count=""
                        disabled={!search.hasMatches}
                        aria-label={`Next Match, ${search.count}`}
                        title="Next match"
                      >
                        {search.count}
                      </button>
                    </ToolbarControlGroup>
                  )}
                  <ToolbarControlGroup
                    className="terminal-drawer__actions"
                    appearance="borderless"
                    single={!railClipboard && !selectedSession}
                  >
                    {railClipboard && (
                      <button
                        type="button"
                        {...TERMINALS_ACTIONS.copyTerminalText.attrs}
                        aria-label="Copy Terminal Text"
                        title="Copy terminal text"
                      >
                        <LucideIcon icon={Copy} name="copy" />
                      </button>
                    )}
                    {railClipboard && (
                      <button
                        type="button"
                        {...TERMINALS_ACTIONS.pasteTerminalText.attrs}
                        aria-label="Paste"
                        title="Paste"
                      >
                        <LucideIcon icon={ClipboardPaste} name="clipboard-paste" />
                      </button>
                    )}
                    {showRailPrepareText && (
                      <button
                        type="button"
                        {...TERMINALS_ACTIONS.prepareTerminalText.attrs}
                        aria-label="Prepare Terminal Text…"
                        title="Prepare terminal text…"
                      >
                        <LucideIcon icon={SquarePen} name="square-pen" />
                      </button>
                    )}
                    {selectedSession && (
                      // Clear the selected terminal's display, like Command-K in macOS Terminal (HS2-N2AG8V).
                      <button
                        type="button"
                        {...TERMINALS_ACTIONS.clearTerminal.attrs}
                        data-terminal-id={selectedSession.id}
                        aria-label="Clear Terminal"
                        title="Clear terminal"
                      >
                        <LucideIcon icon={Eraser} name="eraser" />
                      </button>
                    )}
                    <button
                      type="button"
                      {...TERMINALS_ACTIONS.toggleTerminalDrawer.attrs}
                      aria-label="Hide Terminal Drawer"
                      title="Hide terminal drawer"
                    >
                      <LucideIcon icon={PanelBottomClose} name="panel-bottom-close" />
                    </button>
                  </ToolbarControlGroup>
                </>
              }
            >
              {tabs}
            </TabBar>
          </div>
          {selectedSession && search?.open && search.countCompact && !phoneSearch && (
            // A narrow rail gives the count's room to the field, Clear, and Hide (HS2-HPDX81); screen
            // readers still hear it. The TabBar's end zone holds only control groups, so it sits beside.
            <span class="wa-visually-hidden" role="status" data-terminal-search-count-status="">
              {search.count ?? ''}
            </span>
          )}
        </header>
      )}
      {chatFocus && selectedChat && (
        // The full-screen chat's bar (HS2-RDF0YF): its controls, then Exit, like the terminal search bar.
        <Toolbar
          label="AI Chat Focus Controls"
          density="compact"
          trailing={
            <>
              {selectedChat.toolbar}
              <ToolbarControlGroup size="compact" appearance="borderless" single content="mixed">
                <button
                  type="button"
                  {...TERMINALS_ACTIONS.exitTerminalFocusMode.attrs}
                  aria-label="Exit chat focus"
                  title="Exit chat focus"
                >
                  <LucideIcon size="s" icon={Minimize2} name="minimize-2" />
                  <span>Exit</span>
                </button>
              </ToolbarControlGroup>
            </>
          }
        />
      )}
      {searchBar && search && (
        <TerminalFocusSearch
          model={search.model}
          count={search.count}
          hasMatches={search.hasMatches}
          hasQuery={search.hasQuery}
        />
      )}
      {selectedSession?.kind === 'ai' && !selectedSession.alive && selectedSession.exit_code !== undefined && (
        <StateBanner
          tone="danger"
          title={`AI Terminal Exited (Status ${selectedSession.exit_code})`}
          detail="Its output remains in this tab briefly so you can inspect the launch failure."
          copyLayout="stacked"
        />
      )}
      <div class="terminal-drawer__content">
        {selectedChat ? (
          selectedChat.content
        ) : accessNotice && !selectedPending ? (
          // Terminals and the grid's terminal tiles would attach and be refused; say why instead.
          <EmptyState
            title={accessNotice.title}
            detail={accessNotice.detail}
            icon={<LucideIcon icon={Lock} name="lock" />}
            rootAttributes={{ 'data-drawer-access-notice': '' }}
          />
        ) : selectedSession ? (
          <TerminalSession session={selectedSession} mobile={mobile} focus={focusMode} />
        ) : selectedPending?.failure ? (
          <EmptyState
            title={`${selectedPending.name} Could Not Start`}
            detail={selectedPending.failure}
            icon={<LucideIcon icon={TriangleAlert} name="triangle-alert" />}
            action={
              <Row gap="xs">
                <Button
                  emphasis="primary"
                  action={TERMINALS_ACTIONS.retryFailedDrawerTab.value}
                  rootAttributes={{ 'data-pending-tab-id': selectedPending.id }}
                >
                  Retry
                </Button>
                <Button
                  action={TERMINALS_ACTIONS.closeFailedDrawerTab.value}
                  rootAttributes={{ 'data-pending-tab-id': selectedPending.id }}
                >
                  Close
                </Button>
              </Row>
            }
          />
        ) : selectedPending ? (
          <EmptyState title={`Starting ${selectedPending.name}…`} busy />
        ) : (
          <TerminalDashboard
            groups={[{ projectId, projectName, sessions, chats: gridChats, itemOrder: orderedIds }]}
            width={gridSize.width}
            height={gridSize.height}
            fitAcross={fitAcross}
            fitHigh={fitHigh}
            grouping="flow"
            layoutMode="drawer"
            magnifiedKey={magnifiedKey}
            mobileMagnified={mobileMagnified}
            touchClipboard={touchClipboard}
            loading={loading}
            message={message}
            contextMenu={contextMenu}
            contextMenuActions={DRAWER_CONTEXT_MENU_ACTIONS}
          />
        )}
      </div>
      {terminalFocus && !searchBar && focusTextSize?.keyboardVisible && focusTextSize.keyBar && (
        <TerminalKeyBar {...focusTextSize.keyBar} />
      )}
      {terminalFocus && !searchBar && focusTextSize && !focusTextSize.keyboardVisible && (
        // Glass gives the forced-dark toolbar controls a readable backing over either terminal theme
        // (HS2-TDWK2Q). The key bar's Fn row carries text size and clipboard when the keyboard is up.
        <FloatingToolbar
          label="Terminal Focus Controls"
          position="top-start"
          safeAreaInsets
          className="terminal-drawer__focus-controls"
        >
          <ToolbarControlGroup single content="icon" shape="pill" material="glass">
            <button
              type="button"
              {...TERMINALS_ACTIONS.cycleMobileTerminalColumns.attrs}
              data-columns={String(focusTextSize.columns)}
              aria-label={`Text Size: ${focusTextSize.columns} Columns. Change Text Size`}
              title="Change text size"
            >
              <LucideIcon size="s" icon={ALargeSmall} name="a-large-small" />
            </button>
          </ToolbarControlGroup>
          {search && selectedSession && (
            // The tap-to-focus full screen gets Search too (HS2-7HPXCY, answer 4).
            <ToolbarControlGroup single content="icon" shape="pill" material="glass">
              <button
                type="button"
                {...TERMINALS_ACTIONS.openTerminalFocusSearch.attrs}
                aria-label="Search Terminal"
                title="Search terminal"
              >
                <LucideIcon size="s" icon={Search} name="search" />
              </button>
            </ToolbarControlGroup>
          )}
          <ToolbarControlGroup content="icon" shape="pill" material="glass" label="Clipboard">
            <button
              type="button"
              {...TERMINALS_ACTIONS.copyTerminalText.attrs}
              aria-label="Copy Terminal Text"
              title="Copy terminal text"
            >
              <LucideIcon size="s" icon={Copy} name="copy" />
            </button>
            <button type="button" {...TERMINALS_ACTIONS.pasteTerminalText.attrs} aria-label="Paste" title="Paste">
              <LucideIcon size="s" icon={ClipboardPaste} name="clipboard-paste" />
            </button>
            <button
              type="button"
              {...TERMINALS_ACTIONS.prepareTerminalText.attrs}
              aria-label="Prepare Terminal Text…"
              title="Prepare terminal text…"
            >
              <LucideIcon size="s" icon={SquarePen} name="square-pen" />
            </button>
          </ToolbarControlGroup>
        </FloatingToolbar>
      )}
      {terminalFocus && !searchBar && (
        <FloatingToolbar label="Terminal Focus Exit" position="top-end" safeAreaInsets>
          <ToolbarControlGroup single content="mixed" shape="pill" material="glass">
            <button
              type="button"
              {...TERMINALS_ACTIONS.exitTerminalFocusMode.attrs}
              aria-label="Exit terminal focus"
              title="Exit terminal focus"
            >
              <LucideIcon size="s" icon={Minimize2} name="minimize-2" />
              <span>Exit</span>
            </button>
          </ToolbarControlGroup>
        </FloatingToolbar>
      )}
    </section>
  );
}
