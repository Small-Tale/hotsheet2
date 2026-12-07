import '@kerfjs/ui/floating-toolbar.css';
import './terminal-dashboard.css';

import { uiColor } from '@kerfjs/ui/css-values';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Text } from '@kerfjs/ui/text';
import { Toolbar } from '@kerfjs/ui/toolbar';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { ClipboardPaste, Copy, Ellipsis, ExternalLink, TriangleAlert, X } from 'lucide';

import { TERMINALS_ACTIONS, TERMINALS_TARGETS } from '../interaction-attrs/terminals';
import { aiConnectionIcon, aiConnectionLabel, aiPrimaryIcon } from '../terminal-ai-connection';
import { terminalPreviewText } from '../terminal-grid-layout';
import { orchestratorTabNameKeep } from '../terminal-names';
import type { TerminalCardFit } from './fixed-aspect-terminal-card';
import type { MobileMagnifiedTerminal, TerminalDashboardSession } from './terminal-dashboard';
import { TerminalKeyBar } from './terminal-key-bar';
import { TileState } from './terminal-tile-state';

/**
 * The grid tile's `project › terminal` caption, cut in the middle to keep a kept suffix (HS2-3RBYJK).
 * The suffix tells two sessions of one project apart, so a box too narrow for both parts collapses
 * the head to an ellipsis and keeps the suffix whole (HS2-4BY5TT, Kerf KF-0VGEKH).
 */
function TileCaption({ caption, keep }: { caption: string; keep: number | undefined }) {
  return keep === undefined ? (
    <Text variant="span" weight="strong" wrap="truncate" color={uiColor('neutral-on-normal')}>
      {caption}
    </Text>
  ) : (
    <Text
      variant="span"
      weight="strong"
      wrap="truncate"
      truncate="middle"
      truncateKeep={keep}
      truncatePriority="suffix"
      color={uiColor('neutral-on-normal')}
    >
      {caption}
    </Text>
  );
}

export const keyFor = (session: TerminalDashboardSession) => `${session.projectId}:${session.id}`;

export function TerminalCard({
  session,
  mode = 'preview',
  previewPaused = false,
  mobile,
  touchClipboard = false,
  fit = 'grid',
}: {
  session: TerminalDashboardSession;
  mode?: 'preview' | 'magnified';
  previewPaused?: boolean;
  mobile?: MobileMagnifiedTerminal;
  touchClipboard?: boolean;
  fit?: TerminalCardFit;
}) {
  const key = keyFor(session);
  const dashboardPreview = mode === 'preview',
    magnified = mode === 'magnified',
    // Phone chrome and touch-first desktops (HS2-FRB545, HS2-5DHHPV) put Copy and Paste in the toolbar.
    clipboardActions = magnified && (Boolean(mobile) || touchClipboard);
  const preview = terminalPreviewText(session.scrollback) || 'Terminal is ready.';
  const viewport =
    dashboardPreview && previewPaused ? (
      <div
        class="terminal-tile__preview-placeholder"
        data-component="terminal-preview-placeholder"
        data-project-id={session.projectId}
        data-terminal-id={session.id}
        aria-hidden="true"
      />
    ) : (
      <div
        class={`terminal-viewport${dashboardPreview ? ' terminal-viewport--scaled-preview' : ''}`}
        data-key={`${dashboardPreview ? 'preview' : 'viewport'}:${key}`}
        data-morph-skip
        data-component="terminal-viewport"
        data-project-id={session.projectId}
        data-terminal-id={session.id}
        data-display-mode={dashboardPreview ? 'scaled-preview' : 'interactive'}
        data-mount-policy={dashboardPreview ? 'visible-progressive' : 'immediate'}
        data-grid-policy={dashboardPreview ? 'dashboard-80x24' : undefined}
        data-geometry-ready="false"
        aria-hidden={dashboardPreview ? 'true' : undefined}
        aria-label={dashboardPreview ? undefined : `${session.title ?? session.id} interactive terminal`}
      />
    );
  return (
    <article
      class="terminal-tile"
      data-key={key}
      {...TERMINALS_TARGETS.terminalTile.attrs}
      data-fixed-aspect-terminal-card={mode}
      data-fit={fit}
      data-terminal-key={key}
      data-busy={String(session.busy)}
      data-alive={String(session.alive)}
      data-halted={session.halt ? 'true' : undefined}
      data-magnified={String(magnified)}
      data-mobile-chrome={magnified && mobile ? 'true' : undefined}
      data-keyboard-visible={magnified && mobile ? String(mobile.keyboardVisible) : undefined}
      data-preview-only={String(dashboardPreview)}
      data-preview-paused={String(dashboardPreview && previewPaused)}
      data-action={dashboardPreview ? 'preview-terminal' : undefined}
      tabindex={dashboardPreview ? '0' : undefined}
      aria-label={dashboardPreview ? `Preview ${session.title ?? session.id}` : undefined}
    >
      <div class="terminal-tile__preview">
        <pre>{preview}</pre>
        <div class="terminal-tile__viewport-frame">{viewport}</div>
      </div>
      {magnified && mobile?.keyboardVisible && mobile.keyBar && <TerminalKeyBar {...mobile.keyBar} />}
      {/* App-owned footer slot: it keeps the card's fixed footer band and phone ordering, and tunes the
          Kerf Toolbar inside it only through public toolbar tokens (HS2-XHA5QA). */}
      <div class="terminal-tile__footer">
        <Toolbar
          position="footer"
          label={`${session.title ?? session.id} Terminal`}
          leading={
            <>
              {magnified && mobile && (
                <ToolbarControlGroup single appearance="borderless" content="icon">
                  <button
                    type="button"
                    class="terminal-tile__close"
                    {...TERMINALS_ACTIONS.closeMagnifiedTerminal.attrs}
                    aria-label={`Close ${session.title ?? session.id}`}
                    title="Close"
                  >
                    <LucideIcon size="s" icon={X} name="x" />
                  </button>
                </ToolbarControlGroup>
              )}
              {session.halt ? (
                // A halted AI session (HS2-HJ4D1H) replaces the state dot: it is waiting for the user.
                <span
                  class="terminal-tile__halt"
                  role="img"
                  aria-label={`Stopped: ${session.halt.message}`}
                  title={`Stopped: ${session.halt.message}`}
                >
                  <LucideIcon size="s" icon={TriangleAlert} name="triangle-alert" color={uiColor('danger-on-quiet')} />
                </span>
              ) : (
                <>
                  <TileState state={session.busy ? 'Busy' : session.alive ? 'Idle' : 'Exited'} />
                  {session.aiConnection && (
                    <span
                      class="terminal-tile__ai-connection"
                      data-ai-connection={session.aiConnection}
                      data-ai-primary={session.feedback_primary === true ? 'true' : undefined}
                      role="img"
                      aria-label={aiConnectionLabel(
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
                    >
                      <LucideIcon
                        size="s"
                        icon={aiConnectionIcon(session.aiConnection).icon}
                        name={aiConnectionIcon(session.aiConnection).name}
                        color={uiColor(aiConnectionIcon(session.aiConnection).tone)}
                      />
                      {(() => {
                        // The primary role beside the plug, as on the drawer tab (HS2-1WFGX1).
                        const primary = aiPrimaryIcon(session.aiConnection, session.feedback_primary);
                        return primary ? (
                          <LucideIcon size="s" icon={primary.icon} name={primary.name} color={uiColor(primary.tone)} />
                        ) : undefined;
                      })()}
                    </span>
                  )}
                </>
              )}
              <button
                type="button"
                class="terminal-tile__identity"
                {...TERMINALS_ACTIONS.openTerminalProject.attrs}
                data-item-id={key}
                aria-label={`Open ${session.title ?? session.id} in ${session.projectName}`}
              >
                {magnified && mobile ? (
                  // Phone toolbar: the terminal's own name leads, with its project as a subtitle, so a narrow
                  // identity still names the terminal instead of truncating inside the project (HS2-8NQRJB).
                  <>
                    <strong>{session.title ?? session.id}</strong>
                    <span class="terminal-tile__identity-project">{session.projectName}</span>
                  </>
                ) : (
                  // An orchestrator's sessions of one project differ only in their run suffix, so the caption
                  // keeps it and ellipsizes the middle, as the drawer tab does (HS2-3RBYJK, HS2-8KZF59).
                  <TileCaption
                    caption={`${session.projectName} › ${session.title ?? session.id}`}
                    keep={session.orchestrator ? orchestratorTabNameKeep(session.title ?? session.id) : undefined}
                  />
                )}
              </button>
              {/* Progress follows the identity in the shrinking leading zone, so the trailing zone holds
                  one unwrappable action group and a narrow card truncates the identity instead. */}
              {session.progress !== undefined && (
                <Text variant="span" size="compact" tone="quiet">
                  {session.progress}%
                </Text>
              )}
            </>
          }
          trailing={
            <>
              {/* Kerf's borderless control group owns the actions' sizing, hover, and focus chrome. */}
              <ToolbarControlGroup
                appearance="borderless"
                content="icon"
                size={magnified && mobile ? 'default' : 'compact'}
                label="Terminal Actions"
              >
                {clipboardActions && (
                  <button
                    type="button"
                    class="terminal-tile__clipboard"
                    {...TERMINALS_ACTIONS.copyTerminalText.attrs}
                    aria-label="Copy Terminal Text"
                    title="Copy terminal text"
                  >
                    <LucideIcon size="s" icon={Copy} name="copy" />
                  </button>
                )}
                {clipboardActions && (
                  <button
                    type="button"
                    class="terminal-tile__clipboard"
                    {...TERMINALS_ACTIONS.pasteTerminalText.attrs}
                    aria-label="Paste"
                    title="Paste"
                  >
                    <LucideIcon size="s" icon={ClipboardPaste} name="clipboard-paste" />
                  </button>
                )}
                <button
                  type="button"
                  class="terminal-tile__menu"
                  {...TERMINALS_ACTIONS.openTerminalContextMenu.attrs}
                  data-item-id={key}
                  aria-label={`More Actions for ${session.title ?? session.id}`}
                  title="More actions"
                >
                  <LucideIcon size="s" icon={Ellipsis} name="ellipsis" />
                </button>
                {/* The phone toolbar leaves this to More actions → Open (and the identity), so the identity keeps
                    room beside Copy and Paste at 390px (HS2-8NQRJB). */}
                {magnified && !mobile && (
                  <button
                    type="button"
                    class="terminal-tile__open"
                    {...TERMINALS_ACTIONS.openTerminalProject.attrs}
                    data-terminal-key={key}
                    aria-label={`Open ${session.title ?? session.id} in Project Terminal Drawer`}
                    title="Open in project terminal drawer"
                  >
                    <LucideIcon size="s" icon={ExternalLink} name="external-link" />
                  </button>
                )}
              </ToolbarControlGroup>
            </>
          }
        />
      </div>
    </article>
  );
}
