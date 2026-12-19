import type { Signal } from 'kerfjs';

import { type Capabilities, type CustomView, type TicketRow as WireTicketRow } from '../api';
import { boardGroupMoveTargets } from '../board-pagination';
import { type TicketStatus } from '../components/status-badge';
import { type TicketCloseDialogState } from '../components/ticket-close-dialog';
import {
  TicketContextMenuSurface,
  type TicketContextMenuSurfaceProps,
} from '../components/ticket-context-menu-surface';
import { type TicketPriority } from '../components/ticket-row';
import { type TicketViewActionSpec } from '../components/workspace-header';
import { featureOn } from '../feature-areas';
import {
  canBulkUpdate,
  isBulkReopenSelection,
  ticketGroupDisabledReason,
  ticketGroupMenuModel,
  ticketUpNextDisabledReason,
} from '../ticket-bulk-operations';
import { isTicketDropTarget, NEW_TICKET_LAUNCHER_DROP_KEY } from '../ticket-drop-target';
import { ticketGroupKey, type TicketGroupOption, ticketGroupValue } from '../ticket-groups';
import { milestoneSelectionDisabledReason } from '../ticket-milestone-fields';
import {
  ALL_TICKETS_SCOPE,
  isArchivedTicket,
  isTrashedTicket,
  type TicketScope,
  type TicketView,
} from '../ticket-views';
import { withContextRows } from './milestone-member-rows';

/** Live application bindings createTicketViewSurface reads (HS2-K0VC2C). */
export interface TicketViewSurfaceDependencies {
  canStageNewTicketAttachments: () => boolean;
  capabilitiesFor: (connectionId: string) => Capabilities | undefined;
  isGitSource: (connectionId: string) => boolean;
  /** A connection's ticket source display name, for the Up Next disabled reason (HS2-Y32T8A). */
  sourceNameFor?: (connectionId: string) => string | undefined;
  customViewFor: (view: TicketView, projectId?: string) => CustomView | undefined;
  priority: (value?: string) => TicketPriority;
  selectedTicketKeys: Signal<string[]>;
  status: (value?: string) => TicketStatus;
  ticketCloseDialog: Signal<TicketCloseDialogState | undefined>;
  ticketContextMenu: Signal<
    | {
        x: number;
        y: number;
        ticketKey: string;
        hideUpNext?: boolean;
        group?: string;
        groupScope?: string;
        qualifiedId?: string;
      }
    | undefined
  >;
  tickets: Signal<WireTicketRow[]>;
  /** HS2-9WXBGF: the inspected milestone's loaded member rows, for a menu opened on an inspector card. */
  contextTicketRows?: () => WireTicketRow[];
  /** Every known group in the project, for the Add to Group submenu (HS2-TX17CM, HS2-9KZSD4). */
  ticketGroups: () => readonly TicketGroupOption[];
  /** A stored group value's display name, and whether same-named duplicates can merge into it. */
  ticketGroupName: (group: string) => string;
  ticketGroupMergeable: (group: string) => boolean;
  /** An Add to Group › Automatic request is running (HS2-4C32A0). */
  automaticGroupBusy: () => boolean;
  /** The project merges Verified into Completed, so the board has no Verified column. */
  hideVerifiedColumn?: () => boolean;
}

/**
 * Ticket view titles, the view's primary action spec, and the ticket context-menu surface.
 * Extracted from the application runtime without behavior changes (HS2-K0VC2C).
 */
export function createTicketViewSurface(dependencies: TicketViewSurfaceDependencies) {
  const {
    canStageNewTicketAttachments,
    capabilitiesFor,
    isGitSource,
    sourceNameFor,
    customViewFor,
    priority,
    selectedTicketKeys,
    status,
    ticketCloseDialog,
    ticketContextMenu,
    tickets,
    ticketGroups,
    ticketGroupName,
    ticketGroupMergeable,
    automaticGroupBusy,
  } = dependencies;
  function ticketViewTitle(view: TicketScope) {
    if (view === ALL_TICKETS_SCOPE) return 'All Tickets';
    return view === 'archive'
      ? 'Archive'
      : view === 'trash'
        ? 'Trash'
        : view === 'backlog'
          ? 'Backlog'
          : view === 'errors'
            ? 'Ticket errors'
            : (customViewFor(view)?.name ?? 'Queue');
  }
  function ticketViewActionSpec(
    view: TicketView,
    canCreate: boolean,
    label?: string,
    size?: 'default' | 'compact',
  ): TicketViewActionSpec | undefined {
    return view === 'trash'
      ? { kind: 'empty-trash' }
      : canCreate
        ? {
            kind: 'new-ticket',
            attachmentsEnabled: canStageNewTicketAttachments(),
            label,
            size,
            dropTarget: isTicketDropTarget(NEW_TICKET_LAUNCHER_DROP_KEY),
          }
        : undefined;
  }
  // The Automatic choice belongs to the Automatic ticket grouping feature (HS2-3GJZGG).
  const withAutomaticBusy = (model: ReturnType<typeof ticketGroupMenuModel>) =>
    model && {
      ...model,
      automatic: featureOn('auto-grouping'),
      ...(automaticGroupBusy() ? { automaticBusy: true } : {}),
    };
  function ticketContextMenuSurface() {
    const menu = ticketContextMenu.value;
    let props: TicketContextMenuSurfaceProps['menu'];
    if (menu?.group) {
      const members = tickets.value.filter((item) => {
        const value = ticketGroupValue(item);
        return value !== undefined && ticketGroupKey(value) === ticketGroupKey(menu.group!);
      });
      return (
        <TicketContextMenuSurface
          groupMenu={{
            x: menu.x,
            y: menu.y,
            group: menu.group,
            scope: menu.groupScope,
            name: ticketGroupName(menu.group),
            mergeable: ticketGroupMergeable(menu.group),
            disabledReason: ticketGroupDisabledReason(members, capabilitiesFor),
            // HS2-4AYKJK: Move Group to › another status column, for a group in a board column.
            moveTargets: boardGroupMoveTargets(menu.groupScope ?? 'list', dependencies.hideVerifiedColumn?.() ?? false),
            moveDisabledReason: canBulkUpdate(members, capabilitiesFor)
              ? undefined
              : 'One or more tickets in this group do not support status changes.',
          }}
          closeDialog={ticketCloseDialog.value}
        />
      );
    }
    if (menu) {
      // HS2-9WXBGF: a menu opened on an inspector card acts on that ticket alone, which the ticket
      // list may not have loaded; the selection and list-only entries do not apply to it.
      // Workers' selected ticket is a context row too, so its More menu finds it (HS2-HJC6ZW).
      const standalone = menu.qualifiedId !== undefined,
        rows = withContextRows(tickets.value, dependencies.contextTicketRows?.() ?? []),
        // Menu targets are selection keys (source-qualified ids), never bare slugs (HS2-0SB96H).
        ticket = rows.find((item) => item.qualified_id === menu.ticketKey),
        keys = !standalone && selectedTicketKeys.value.length ? selectedTicketKeys.value : [menu.ticketKey],
        selected = rows.filter((item) => keys.includes(item.qualified_id)),
        onlyCompleted = keys.length === 1 && ticket?.status === 'completed',
        reopenable = keys.length === 1 && (ticket?.status === 'verified' || ticket?.status === 'archive'),
        allCompleted =
          keys.length > 0 &&
          keys.every((key) => rows.find((item) => item.qualified_id === key)?.status === 'completed'),
        capabilities = ticket ? capabilitiesFor(ticket.connection_id) : undefined;
      props = {
        x: menu.x,
        y: menu.y,
        category: ticket?.category,
        priority: priority(ticket?.priority),
        status: status(ticket?.status),
        upNextEligible: keys.every((key) => {
          const value = rows.find((item) => item.qualified_id === key)?.status;
          return value === 'not_started' || value === 'started';
        }),
        upNextDisabledReason: ticketUpNextDisabledReason(selected, capabilitiesFor, sourceNameFor),
        hideUpNext: standalone || menu.hideUpNext,
        ...(standalone ? { duplicateDisabledReason: 'Duplicate works on the ticket list’s selection.' } : {}),
        verifyAction: allCompleted && (capabilities?.update ?? true),
        notWorkingAction: onlyCompleted && (capabilities?.not_working_report ?? false) && featureOn('not-working'),
        reopenAction: reopenable && (capabilities?.not_working_report ?? false),
        bulkReopenAction: !standalone && isBulkReopenSelection(selected, keys.length),
        closeAction: keys.length === 1 && Boolean(capabilities?.close && capabilities.close_reasons),
        selectionCount: keys.length,
        canBulkUpdate: canBulkUpdate(selected, capabilitiesFor),
        milestone: { disabledReason: milestoneSelectionDisabledReason(selected, capabilitiesFor) },
        canCreateFollowUp: Boolean(ticket && isGitSource(ticket.connection_id)),
        allInBacklog: selected.length > 0 && selected.every((item) => item.status === 'backlog'),
        allInArchive: selected.length > 0 && selected.every(isArchivedTicket),
        allInTrash: selected.length > 0 && selected.every(isTrashedTicket),
        // Ticket groups and saved views is an optional feature area (HS2-3GJZGG).
        group:
          !standalone && featureOn('ticket-groups')
            ? withAutomaticBusy(ticketGroupMenuModel(selected, ticketGroups(), capabilitiesFor))
            : undefined,
      };
    }
    return <TicketContextMenuSurface menu={props} closeDialog={ticketCloseDialog.value} />;
  }
  return { ticketViewTitle, ticketViewActionSpec, ticketContextMenuSurface };
}
