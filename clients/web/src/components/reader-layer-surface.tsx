import { AttachmentContextMenuSurface } from './attachment-context-menu-surface';
import type { ChangeEvidenceDialogProps } from './change-evidence-surface';
import { ChangeEvidenceSurface } from './change-evidence-surface';
import type { AttachmentContextMenuProps } from './gallery-surface';
import { TicketBlockerDialog, type TicketBlockerDialogState } from './ticket-blocker-dialog';
import { TicketFollowUpLinkDialog, type TicketFollowUpLinkDialogState } from './ticket-follow-up-link-dialog';
import { TicketReader, type TicketReaderProps } from './ticket-reader';

export type ReaderLayerSurfaceProps = TicketReaderProps & {
  attachmentMenu?: AttachmentContextMenuProps;
  evidence?: ChangeEvidenceDialogProps;
  /** The follow-up link dialog this reader opened; it renders inside the modal reader (HS2-NXSMC7). */
  followUpLinkDialog?: TicketFollowUpLinkDialogState;
  /** The Add Blocker dialog this reader opened; it renders inside the modal reader (HS2-15PE59). */
  blockerDialog?: TicketBlockerDialogState;
};

export function ReaderLayerSurface({
  attachmentMenu,
  evidence,
  followUpLinkDialog,
  blockerDialog,
  ...reader
}: ReaderLayerSurfaceProps) {
  return (
    <TicketReader
      {...reader}
      overlay={
        <>
          <AttachmentContextMenuSurface menu={attachmentMenu} />
          <ChangeEvidenceSurface evidence={evidence} />
          <TicketFollowUpLinkDialog state={followUpLinkDialog} />
          <TicketBlockerDialog state={blockerDialog} />
        </>
      }
    />
  );
}
