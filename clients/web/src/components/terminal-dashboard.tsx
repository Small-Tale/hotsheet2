import '@kerfjs/ui/floating-toolbar.css';
import './terminal-dashboard.css';

import { uiColor } from '@kerfjs/ui/css-values';
import { FloatingToolbar } from '@kerfjs/ui/floating-toolbar';
import { List } from '@kerfjs/ui/list';
import { ListHeader } from '@kerfjs/ui/list-header';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuEntry } from '@kerfjs/ui/popup-menu';
import { Text } from '@kerfjs/ui/text';
import { Toolbar } from '@kerfjs/ui/toolbar';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { computed, type ReadonlySignal } from 'kerfjs';
import type { SafeHtml } from 'kerfjs/jsx-runtime';
import {
  CircleCheck,
  ExternalLink,
  EyeOff,
  Heart,
  HeartOff,
  Maximize2,
  MessageSquare,
  Minimize2,
  Minus,
  Plus,
} from 'lucide';

import type { TerminalAiConnection, TerminalHalt, TerminalOrchestrator, TerminalQuestion } from '../api';
import { contextMenuAnchor } from '../context-menu-position';
import { TERMINALS_ACTIONS, TERMINALS_TARGETS } from '../interaction-attrs/terminals';
import type { MobileTerminalViewport } from '../mobile-terminal-focus';
import { type AiConnectionState } from '../terminal-ai-connection';
import { feedbackPrimaryMenuItem } from '../terminal-feedback-primary';
import {
  TERMINAL_TILE_HORIZONTAL_CHROME,
  TERMINAL_TILE_VERTICAL_CHROME,
  terminalDrawerGridLayout,
  terminalGridLayout,
} from '../terminal-grid-layout';
import { terminalPhysicalScale } from '../terminal-viewport';
import {
  TERMINAL_VISIBILITY_TYPES,
  type TerminalVisibilityGroup,
  type TerminalVisibilityType,
} from '../terminal-visibility';
import { FixedAspectTerminalCard } from './fixed-aspect-terminal-card';
import { keyFor, TerminalCard } from './terminal-card';
import { type TerminalKeyBarProps } from './terminal-key-bar';
import { TileState } from './terminal-tile-state';

export interface TerminalDashboardSession {
  id: string;
  kind?: 'shell' | 'ai';
  projectId: string;
  projectName: string;
  title?: string;
  /** The derived default tab name a reset restores (HS2-2Q7KTX). */
  defaultTitle?: string;
  /** Whether a user rename (saved or in flight) supplies `title` rather than the default. */
  named?: boolean;
  alive: boolean;
  exit_code?: number;
  busy: boolean;
  cwd?: string;
  progress?: number;
  /** The AI session halted on an API error (HS2-HJ4D1H). */
  halt?: TerminalHalt;
  question?: TerminalQuestion;
  /** The AI tool an `ai` terminal launched (for example `codex`). */
  tool?: string;
  /** The session's own `SessionStart` report (HS2-EV1XK3). */
  ai_connection?: TerminalAiConnection;
  last_hook_report?: TerminalAiConnection;
  /** Live `hotsheet-mcp` presence for this terminal (HS2-670ADP). */
  mcp_connected?: boolean;
  /** The project's primary session for proactive feedback delivery (HS2-YHQM67). */
  feedback_primary?: boolean;
  /** HS2-H3S7YQ: a person chose this session as the primary. */
  feedback_primary_chosen?: boolean;
  /** HS2-H3S7YQ: the session accepts pushed messages, so it may be chosen as the primary. */
  feedback_eligible?: boolean;
  /** Whether the terminal's AI session reaches Hot Sheet, derived by `deriveAiConnectionStates`. */
  aiConnection?: AiConnectionState;
  /** The server advertises session push for this live terminal connection. */
  canMessage?: boolean;
  /** HS2-6MNMVB: an orchestrator started this session here; a person may take it over. */
  orchestrator?: TerminalOrchestrator;
  /** HS2-G2X7RT: `false` while the session's tool may wait on a first-run question in this terminal. */
  tool_ready?: boolean;
  scrollback: string;
}

export interface TerminalDashboardGroup {
  projectId: string;
  projectName: string;
  sessions: TerminalDashboardSession[];
  chats?: WorkspaceGridChat[];
  itemOrder?: string[];
}

export interface WorkspaceGridChat {
  id: string;
  projectId: string;
  projectName: string;
  name: string;
  tool: string;
  busy?: boolean;
  /** A running turn's summary is a value hole the turn clock advances in place (HS2-AP0W1V). */
  summary?: string | ReadonlySignal<string>;
}

/** Phone-only presentation of the magnified terminal (HS2-WMN626): the overlay tracks the visual
 * viewport so the virtual keyboard shrinks it, and a top toolbar (close + text size) is shown only
 * while the keyboard is hidden. */
export interface MobileMagnifiedTerminal {
  viewport: MobileTerminalViewport;
  keyboardVisible: boolean;
  columns: number;
  /** Special-key accessory bar state, shown above the soft keyboard (HS2-CKS78M). */
  keyBar?: TerminalKeyBarProps;
}

export interface TerminalDashboardProps {
  groups: TerminalDashboardGroup[];
  width: number;
  height: number;
  fitAcross: number;
  fitHigh: number;
  fitPhone?: number;
  phoneViewport?: boolean;
  fullscreen?: boolean;
  grouping?: 'project' | 'flow';
  layoutMode?: 'responsive' | 'drawer';
  visibilityGroups?: readonly TerminalVisibilityGroup[];
  activeVisibilityGroupId?: string;
  visibilityScope?: string;
  magnifiedKey?: string;
  mobileMagnified?: MobileMagnifiedTerminal;
  /**
   * Touch-first device at a desktop width (coarse primary pointer, HS2-5DHHPV): the magnified terminal's
   * toolbar carries the same Copy and Paste actions as the phone toolbar.
   */
  touchClipboard?: boolean;
  hiddenKeys?: readonly string[];
  visibleTypes?: readonly TerminalVisibilityType[];
  loading?: boolean;
  message?: string;
  contextMenu?: { key: string; x: number; y: number };
  /**
   * Actions offered by the tile More actions menu. The project drawer grid omits `hide`, because
   * terminal visibility is scoped to the workspace dashboard and the drawer never applies it.
   */
  contextMenuActions?: readonly TerminalContextMenuAction[];
  /**
   * The Minimized control (HS2-G5AD9Z). On the Workspace Grid it joins the grid's floating controls,
   * first, as it joins the terminal drawer's restore corner on project pages, so the two never overlap.
   */
  minimizedControl?: SafeHtml;
}
export type TerminalContextMenuAction = 'open' | 'hide' | 'clear-halt' | 'feedback-primary';
const ALL_CONTEXT_MENU_ACTIONS: readonly TerminalContextMenuAction[] = [
  'open',
  'hide',
  'clear-halt',
  'feedback-primary',
];
/** The tile menu's feedback-primary command (HS2-H3S7YQ), shared with the drawer tab menu's rule. */
function feedbackPrimaryEntry(session: TerminalDashboardSession, key: string): PopupMenuEntry {
  const item = feedbackPrimaryMenuItem(session);
  return {
    label: item.label,
    action: TERMINALS_ACTIONS.setFeedbackPrimary.value,
    icon:
      item.command === 'clear' ? (
        <LucideIcon icon={HeartOff} name="heart-off" />
      ) : (
        <LucideIcon icon={Heart} name="heart" />
      ),
    ...(item.disabledReason
      ? { disabled: true, disabledReason: item.disabledReason }
      : item.description
        ? { description: item.description }
        : {}),
    attributes: { 'data-item-id': key, 'data-feedback-command': item.command },
  };
}
const chatKeyFor = (chat: WorkspaceGridChat) => `${chat.projectId}:${chat.id}`;
export const WORKSPACE_CHAT_PREVIEW_NATURAL_WIDTH = 300;
export const WORKSPACE_CHAT_PREVIEW_NATURAL_HEIGHT = 180;

/** The grid can cold-create a dedicated viewport before its drawer session has ever rendered. */
export function createDedicatedTerminalTileViewport(projectId: string, terminalId: string): HTMLElement {
  const element = document.createElement('div');
  element.className = 'terminal-viewport terminal-viewport--dedicated';
  element.dataset.key = `dedicated-viewport:${projectId}:${terminalId}`;
  element.setAttribute('data-morph-skip', '');
  element.dataset.component = 'terminal-viewport';
  element.dataset.projectId = projectId;
  element.dataset.terminalId = terminalId;
  element.dataset.displayMode = 'interactive';
  element.dataset.mountPolicy = 'keep-alive';
  element.dataset.geometryReady = 'false';
  element.inert = true;
  element.setAttribute('aria-hidden', 'true');
  element.setAttribute('aria-label', `${terminalId} interactive terminal`);
  return element;
}

/** A chat tile's preview text; a running turn's summary stays a value hole (HS2-AP0W1V). */
function chatTileSummary(chat: WorkspaceGridChat) {
  const fallback = `Open ${chat.name} to continue the conversation.`,
    summary = chat.summary;
  if (summary === undefined || typeof summary === 'string') return summary || fallback;
  return <span>{computed(() => summary.value || fallback)}</span>;
}

function WorkspaceGridChatCard({ chat, previewScale = 1 }: { chat: WorkspaceGridChat; previewScale?: number }) {
  const key = chatKeyFor(chat),
    state = chat.busy ? 'Working' : 'Ready',
    scale = Math.max(0, previewScale);
  return (
    <article
      class="terminal-tile workspace-chat-tile"
      data-key={key}
      {...TERMINALS_TARGETS.workspaceChatTile.attrs}
      data-chat-key={key}
      data-project-id={chat.projectId}
      data-chat-id={chat.id}
      data-busy={String(Boolean(chat.busy))}
      data-preview-only="true"
      {...TERMINALS_ACTIONS.openGridAiChat.attrs}
      data-item-id={key}
      tabindex="0"
      aria-label={`Open ${chat.name} in ${chat.projectName}`}
    >
      <div class="terminal-tile__preview workspace-chat-tile__preview">
        <div
          class="workspace-chat-tile__preview-surface"
          data-preview-scale={String(scale)}
          style={`--workspace-chat-preview-scale:${scale};--workspace-chat-preview-natural-width:${WORKSPACE_CHAT_PREVIEW_NATURAL_WIDTH}px;--workspace-chat-preview-natural-height:${WORKSPACE_CHAT_PREVIEW_NATURAL_HEIGHT}px`}
        >
          <span class="workspace-chat-tile__preview-icon">
            <LucideIcon icon={MessageSquare} name="message-square" size={8} color={uiColor('brand-on-quiet')} />
          </span>
          <div>
            <Text variant="span" size="medium" wrap="truncate">
              <strong>{chat.tool} AI Chat</strong>
            </Text>
            <Text variant="p" size="medium" tone="quiet" wrap="anywhere" maxLines={3} flush>
              {chatTileSummary(chat)}
            </Text>
          </div>
        </div>
      </div>
      <div class="terminal-tile__footer">
        <Toolbar
          position="footer"
          label={`${chat.name} AI Chat`}
          leading={
            <>
              <TileState state={state} />
              <button
                type="button"
                class="terminal-tile__identity"
                {...TERMINALS_ACTIONS.openGridAiChat.attrs}
                data-item-id={key}
                data-project-id={chat.projectId}
                data-chat-id={chat.id}
                aria-label={`Open ${chat.name} in ${chat.projectName}`}
              >
                <strong>
                  {chat.projectName}
                  <span aria-hidden="true"> › </span>
                  {chat.name}
                </strong>
              </button>
            </>
          }
        />
      </div>
    </article>
  );
}

type GridItem = { kind: 'terminal'; session: TerminalDashboardSession } | { kind: 'chat'; chat: WorkspaceGridChat };

function Grid({
  sessions,
  chats = [],
  itemOrder = [],
  layout,
  magnifiedKey,
}: {
  sessions: TerminalDashboardSession[];
  chats?: WorkspaceGridChat[];
  itemOrder?: string[];
  layout: ReturnType<typeof terminalGridLayout>;
  magnifiedKey?: string;
}) {
  const style = `--terminal-tile-width:${layout.tileWidth}px;--terminal-tile-height:${layout.tileHeight}px;--terminal-grid-fit:${layout.fit}`,
    chatPreviewScale = terminalPhysicalScale(
      WORKSPACE_CHAT_PREVIEW_NATURAL_WIDTH,
      WORKSPACE_CHAT_PREVIEW_NATURAL_HEIGHT,
      Math.max(1, layout.tileWidth - TERMINAL_TILE_HORIZONTAL_CHROME),
      Math.max(1, layout.tileHeight - TERMINAL_TILE_VERTICAL_CHROME),
    );
  const rank = new Map(itemOrder.map((id, index) => [id, index])),
    items: GridItem[] = [
      ...sessions.map((session) => ({ kind: 'terminal' as const, session })),
      ...chats.map((chat) => ({ kind: 'chat' as const, chat })),
    ];
  if (itemOrder.length)
    items.sort(
      (left, right) =>
        (rank.get(left.kind === 'terminal' ? left.session.id : left.chat.id) ?? Number.MAX_SAFE_INTEGER) -
        (rank.get(right.kind === 'terminal' ? right.session.id : right.chat.id) ?? Number.MAX_SAFE_INTEGER),
    );
  return (
    <div
      class="terminal-grid"
      data-component="terminal-grid"
      data-basis={layout.basis}
      data-fit={String(layout.fit)}
      style={style}
    >
      {items.map((item) =>
        item.kind === 'terminal' ? (
          <TerminalCard session={item.session} previewPaused={keyFor(item.session) === magnifiedKey} />
        ) : (
          <WorkspaceGridChatCard chat={item.chat} previewScale={chatPreviewScale} />
        ),
      )}
    </div>
  );
}

/**
 * The dashboard's empty, loading, and message copy (HS2-1Q6GER): a centered Kerf List of Text with no
 * icon slot, so a short (about 100px) drawer grid never clips the title as EmptyState's geometry did.
 * Loading and message copy is a polite status region.
 */
function DashboardFeedback({
  title,
  status = false,
  children,
}: {
  title?: string;
  status?: boolean;
  children: string;
}) {
  // The filled List gathers the title and copy in its middle with its gap (KF-3ZJ9PF, Kerf beta.106).
  return (
    <List
      fill
      gap="2xs"
      hAlign="center"
      vAlign="middle"
      rootAttributes={{ 'data-terminal-dashboard-feedback': 'true', ...(status ? { role: 'status' as const } : {}) }}
    >
      {title ? (
        <Text variant="p" align="center" flush>
          <strong>{title}</strong>
        </Text>
      ) : undefined}
      <Text variant="p" tone="quiet" align="center" flush>
        {children}
      </Text>
    </List>
  );
}

export function TerminalDashboard({
  groups,
  width,
  height,
  fitAcross,
  fitHigh,
  fitPhone,
  phoneViewport,
  fullscreen = false,
  grouping = 'flow',
  layoutMode = 'responsive',
  magnifiedKey,
  mobileMagnified,
  touchClipboard = false,
  hiddenKeys = [],
  visibleTypes = TERMINAL_VISIBILITY_TYPES,
  loading = false,
  message = '',
  contextMenu,
  contextMenuActions = ALL_CONTEXT_MENU_ACTIONS,
  minimizedControl,
}: TerminalDashboardProps) {
  const hidden = new Set(hiddenKeys);
  const visibleGroups = groups
    .map((group) => ({
      ...group,
      sessions: group.sessions.filter(
        (session) => visibleTypes.includes(session.kind === 'ai' ? 'ai' : 'shell') && !hidden.has(keyFor(session)),
      ),
      chats: (group.chats ?? []).filter((chat) => visibleTypes.includes('chat') && !hidden.has(chatKeyFor(chat))),
    }))
    .filter((group) => group.sessions.length + group.chats.length > 0);
  const sessions = visibleGroups.flatMap((group) => group.sessions);
  const chats = visibleGroups.flatMap((group) => group.chats);
  const menuSession = contextMenu && sessions.find((session) => keyFor(session) === contextMenu.key);
  const layout =
    layoutMode === 'drawer'
      ? terminalDrawerGridLayout(width, height, fitHigh)
      : terminalGridLayout(width, height, fitAcross, fitHigh, fitPhone, phoneViewport);
  const magnified = groups.flatMap((group) => group.sessions).find((session) => keyFor(session) === magnifiedKey);
  // One menu signal serves every grid; only the grid that shows the targeted tile renders it.
  const menuTargetsThisGrid =
    contextMenu !== undefined &&
    (sessions.some((session) => keyFor(session) === contextMenu.key) ||
      chats.some((chat) => chatKeyFor(chat) === contextMenu.key));
  return (
    <section
      class="terminal-dashboard"
      data-component="terminal-dashboard"
      data-layout-mode={layoutMode}
      data-basis={layout.basis}
      data-fit={String(layout.fit)}
      aria-label="Workspace Grid"
    >
      <div
        class="terminal-dashboard__content"
        data-terminal-grid-measure="true"
        data-ticket-scroll-owner="terminal-grid"
      >
        {/* A refresh keeps the last snapshot's tiles on screen: replacing them with a loading state
            would unmount every live terminal and remount it once the refresh lands (HS2-AMNNBR). */}
        {loading && sessions.length + chats.length === 0 ? (
          <DashboardFeedback status>Loading workspace items…</DashboardFeedback>
        ) : message ? (
          <DashboardFeedback status>{message}</DashboardFeedback>
        ) : sessions.length + chats.length === 0 ? (
          <DashboardFeedback title="Nothing open yet">
            Open a project terminal or AI chat to add it to this grid.
          </DashboardFeedback>
        ) : grouping === 'flow' ? (
          <Grid
            sessions={sessions}
            chats={chats}
            itemOrder={visibleGroups.length === 1 ? visibleGroups[0]?.itemOrder : undefined}
            layout={layout}
            magnifiedKey={magnifiedKey}
          />
        ) : (
          visibleGroups.map((group) => (
            <section class="terminal-dashboard__project" data-key={group.projectId} data-project-id={group.projectId}>
              <ListHeader
                label={group.projectName}
                count={group.sessions.length + group.chats.length}
                countLabel={`${group.sessions.length + group.chats.length} workspace items`}
                density="compact"
              />
              <Grid
                sessions={group.sessions}
                chats={group.chats}
                itemOrder={group.itemOrder}
                layout={layout}
                magnifiedKey={magnifiedKey}
              />
            </section>
          ))
        )}
      </div>
      <div class="terminal-dashboard__zoom">
        <FloatingToolbar
          label={layoutMode === 'drawer' ? 'Workspace Tile Zoom' : 'Workspace Grid Controls'}
          position="bottom-end"
        >
          {minimizedControl}
          {layoutMode !== 'drawer' && (
            <ToolbarControlGroup single>
              <button
                type="button"
                {...TERMINALS_ACTIONS.toggleTerminalGridFullscreen.attrs}
                aria-label={fullscreen ? 'Exit workspace grid full screen' : 'Enter workspace grid full screen'}
                aria-pressed={String(fullscreen)}
                title={fullscreen ? 'Exit full screen' : 'Full screen'}
              >
                <LucideIcon icon={fullscreen ? Minimize2 : Maximize2} name={fullscreen ? 'minimize-2' : 'maximize-2'} />
              </button>
            </ToolbarControlGroup>
          )}
          <ToolbarControlGroup>
            <button
              type="button"
              {...TERMINALS_ACTIONS.zoomTerminalGrid.attrs}
              data-zoom-direction="out"
              disabled={layout.fit >= layout.max}
              aria-label={`Zoom Out, Fit More Items ${layout.basis}`}
              title="Zoom out"
            >
              <LucideIcon icon={Minus} name="minus" />
            </button>
            <button
              type="button"
              {...TERMINALS_ACTIONS.zoomTerminalGrid.attrs}
              data-zoom-direction="in"
              disabled={layout.fit <= 1}
              aria-label={`Zoom In, Fit Fewer Items ${layout.basis}`}
              title="Zoom in"
            >
              <LucideIcon icon={Plus} name="plus" />
            </button>
          </ToolbarControlGroup>
        </FloatingToolbar>
      </div>
      {magnified && (
        // A manual popover, opened by `wireTopLayerOverlays`, so the magnified terminal sits in the top
        // layer above the Workbench's rails, drawer clip, and every other surface (HS2-Z9PQSC).
        <div
          class="terminal-dashboard__magnified"
          popover="manual"
          data-top-layer-overlay
          role="dialog"
          aria-modal="true"
          aria-label={`Magnified ${magnified.title ?? magnified.id}`}
          {...TERMINALS_ACTIONS.dismissMagnifiedTerminal.attrs}
          data-mobile={String(Boolean(mobileMagnified))}
          data-keyboard-visible={mobileMagnified ? String(mobileMagnified.keyboardVisible) : undefined}
          style={
            mobileMagnified
              ? `--terminal-magnified-left:${mobileMagnified.viewport.left}px;--terminal-magnified-top:${mobileMagnified.viewport.top}px;--terminal-magnified-width:${mobileMagnified.viewport.width}px;--terminal-magnified-height:${mobileMagnified.viewport.height}px`
              : undefined
          }
        >
          <FixedAspectTerminalCard
            session={magnified}
            mode="magnified"
            mobile={mobileMagnified}
            touchClipboard={touchClipboard}
          />
        </div>
      )}
      {contextMenu && menuTargetsThisGrid && (
        <PopupMenu
          context
          anchor={contextMenuAnchor(contextMenu.x, contextMenu.y)}
          label="Terminal Actions"
          rootAttributes={{ 'data-context-menu': 'terminal', 'data-terminal-key': contextMenu.key }}
          items={[
            ...(contextMenuActions.includes('clear-halt') && menuSession?.halt
              ? [
                  {
                    label: 'Clear stopped state',
                    action: TERMINALS_ACTIONS.clearTerminalHalt.value,
                    icon: <LucideIcon icon={CircleCheck} name="circle-check" />,
                    attributes: { 'data-item-id': contextMenu.key },
                  },
                ]
              : []),
            // HS2-H3S7YQ: choose this AI session for the project's feedback notifications, or clear it.
            ...(contextMenuActions.includes('feedback-primary') && menuSession
              ? [feedbackPrimaryEntry(menuSession, contextMenu.key)]
              : []),
            ...(contextMenuActions.includes('open')
              ? [
                  {
                    label: 'Open',
                    action: 'open-terminal-project',
                    icon: <LucideIcon icon={ExternalLink} name="external-link" />,
                    attributes: { 'data-item-id': contextMenu.key },
                  },
                ]
              : []),
            ...(contextMenuActions.includes('hide')
              ? [
                  {
                    label: 'Hide Terminal',
                    action: 'hide-dashboard-terminal',
                    icon: <LucideIcon icon={EyeOff} name="eye-off" />,
                    attributes: { 'data-item-id': contextMenu.key },
                  },
                ]
              : []),
          ]}
        />
      )}
    </section>
  );
}
