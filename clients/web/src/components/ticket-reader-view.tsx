import './ticket-reader-view.css';

import type { NavStackView } from '@kerfjs/ui/nav-stack';
import { Text } from '@kerfjs/ui/text';
import type { SafeHtml } from 'kerfjs';

import { INSPECTOR_AND_EDITOR_TARGETS } from '../interaction-attrs/inspector-and-editor';
import { AttachmentContextMenuSurface } from './attachment-context-menu-surface';
import { ChangeEvidenceSurface } from './change-evidence-surface';
import { type ReaderLayerSurfaceProps } from './reader-layer-surface';
import type { SidebarPanelParts } from './sidebar-panel';
import { TicketBlockerDialog } from './ticket-blocker-dialog';
import { TicketFollowUpLinkDialog } from './ticket-follow-up-link-dialog';
import { ticketInspectorPanel } from './ticket-inspector';

export interface TicketReaderViewProps extends ReaderLayerSurfaceProps {
  /** The NavStack view key (`reader:<frame id>`). */
  viewKey: string;
  /** The ticket's project when it is not the selected project: shown under the ticket number. */
  otherProjectName?: string;
}

/**
 * A ticket reader as one pushed view of the phone navigation stack (HS2-AZTESX). It is the reader's
 * own inspector parts (presentation `reader`) without Minimize or Close, since Kerf's Back dismisses
 * it: the ticket number and actions join the stack's toolbar after Back, the title, notices, and tabs
 * pin above the scrolling section. The content is the reader root and the pinned header carries the
 * same frame identity, so every reader interaction routes to that frame exactly as inside the modal.
 */
export function ticketReaderNavigationView({
  viewKey,
  otherProjectName,
  attachmentMenu,
  evidence,
  followUpLinkDialog,
  blockerDialog,
  active = true,
  frameId = 'ticket-reader',
  readOnly = false,
  ...props
}: TicketReaderViewProps): NavStackView {
  const parts = ticketInspectorPanel({
    ...props,
    canUpdate: readOnly ? false : props.canUpdate,
    canAddNotes: readOnly ? false : props.canAddNotes,
    canEditNotes: readOnly ? false : props.canEditNotes,
    canDeleteNotes: readOnly ? false : props.canDeleteNotes,
    upNextEligible: readOnly ? false : props.upNextEligible,
    attachmentsEnabled: readOnly ? false : props.attachmentsEnabled,
    presentation: 'reader',
    pushed: true,
    notesScope: frameId,
  });
  const frame = (part: 'header' | 'content', children: SafeHtml) => (
    <div
      class="ticket-reader-view"
      // The content is the reader's root (`data-component="ticket-reader"`); the pinned header routes
      // to the same frame through `data-reader-part` and `data-reader-frame-id`.
      {...(part === 'content' ? INSPECTOR_AND_EDITOR_TARGETS.ticketReader.attrs : {})}
      data-reader-part={part}
      data-reader-frame-id={frameId}
      data-reader-active={String(active)}
      data-large-text={String(props.largeText ?? false)}
    >
      {children}
    </div>
  );
  return {
    key: viewKey,
    toolbar: { leading: parts.toolbar.leading, trailing: parts.toolbar.trailing },
    header: frame(
      'header',
      <>
        {otherProjectName && (
          <Text variant="p" size="compact" tone="quiet" wrap="truncate">
            {otherProjectName}
          </Text>
        )}
        {parts.header}
      </>,
    ),
    content: frame(
      'content',
      <>
        {parts.content}
        <AttachmentContextMenuSurface menu={attachmentMenu} />
        <ChangeEvidenceSurface evidence={evidence} />
        <TicketFollowUpLinkDialog state={followUpLinkDialog} />
        <TicketBlockerDialog state={blockerDialog} />
      </>,
    ),
    // HS2-7D85SD: the content scrolls beneath the terminal drawer's floating restore control, and its
    // last actions, and anything focused or scrolled into view, rest above it.
    pane: { ...parts.pane, scrollClearance: 'block-end' },
  };
}

/** A right-rail surface's panel parts as one pushed phone view, without the rail's toggle (HS2-AZTESX). */
export function panelNavigationView(key: string, parts: SidebarPanelParts): NavStackView {
  return {
    key,
    toolbar: { leading: parts.toolbar.leading, center: parts.toolbar.center, trailing: parts.toolbar.trailing },
    header: parts.header,
    content: parts.content,
    footer: parts.footer,
    pane: parts.pane,
  };
}
