import { TicketCloseDialog } from './ticket-close-dialog';
import { TicketGroupContextMenu, type TicketGroupContextMenuProps } from './ticket-group-context-menu';
import { TicketRowContextMenu } from './ticket-row-context-menu';

type TicketCloseDialogProps = Parameters<typeof TicketCloseDialog>[0];

type TicketRowContextMenuProps = Parameters<typeof TicketRowContextMenu>[0];

export interface TicketContextMenuSurfaceProps {
  menu?: TicketRowContextMenuProps;
  /** The group header menu, shown in place of the ticket menu (HS2-8CDFKR). */
  groupMenu?: TicketGroupContextMenuProps;
  closeDialog: TicketCloseDialogProps['state'];
}

export function TicketContextMenuSurface({ menu, groupMenu, closeDialog }: TicketContextMenuSurfaceProps) {
  return (
    <>
      {groupMenu ? <TicketGroupContextMenu {...groupMenu} /> : menu && <TicketRowContextMenu {...menu} />}
      <TicketCloseDialog state={closeDialog} />
    </>
  );
}
