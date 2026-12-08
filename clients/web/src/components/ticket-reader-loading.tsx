import './ticket-reader-loading.css';

import { DialogSurface } from '@kerfjs/ui/surface-scaffold';

import { INSPECTOR_AND_EDITOR_TARGETS } from '../interaction-attrs/inspector-and-editor';
import { TicketInspectorSkeleton } from './ticket-inspector-skeleton';
import { TICKET_READER_DIALOG } from './ticket-reader';

export interface TicketReaderLoadingProps {
  /** The ticket's slug as the click knew it. */
  slug: string;
  projectName?: string;
  /** Readers already open beneath it: the loading reader is the top layer of their stack. */
  stackPosition?: number;
  stackSize?: number;
}

/**
 * The ticket reader while its ticket loads (HS2-5P2WK0): the reader modal at its own size, holding the
 * inspector skeleton's reader presentation. Its Close (or Escape) cancels the open.
 */
export function TicketReaderLoading({ slug, projectName, stackPosition = 1, stackSize = 1 }: TicketReaderLoadingProps) {
  return (
    <DialogSurface
      {...TICKET_READER_DIALOG}
      label={`Opening ${slug}${projectName ? ` in ${projectName}` : ''}`}
      stack={{
        open: true,
        active: true,
        position: stackPosition,
        count: stackSize,
      }}
      rootAttributes={{
        ...INSPECTOR_AND_EDITOR_TARGETS.ticketReaderLoadingDialog.attrs,
        'data-key': 'ticket-reader-loading',
      }}
    >
      <div class="ticket-reader-loading">
        <TicketInspectorSkeleton slug={slug} presentation="reader" />
      </div>
    </DialogSurface>
  );
}
