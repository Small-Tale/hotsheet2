import { Badge } from '@kerfjs/ui/badge';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuEntry } from '@kerfjs/ui/popup-menu';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { delegate } from 'kerfjs';
import { createScope } from 'kerfjs/scope';
import { Layers2, X } from 'lucide';

import { INSPECTOR_AND_EDITOR_ACTIONS } from '../interaction-attrs/inspector-and-editor';
import {
  closableItems,
  type MinimizedDialogItem,
  minimizedItemAccessibleDescription,
  minimizedItemName,
} from '../minimized-dialogs';

/**
 * One minimized dialog as the floating control lists it: a ticket reader (HS2-Q8WF64) or another
 * minimized dialog kind such as the new-ticket composer (HS2-3JR0ZH). `minimizedAt` is optional
 * here because the control lists items in the order it is given.
 */
export type MinimizedTicketSummary = Omit<MinimizedDialogItem, 'minimizedAt'> & { minimizedAt?: number };

/** One project's minimized items under its heading on a cross-project page (HS2-G5AD9Z). */
export interface MinimizedTicketGroup {
  /** The project's name, the group's heading. */
  label: string;
  tickets: readonly MinimizedTicketSummary[];
}

export type MinimizedTicketsControlProps =
  /** A project page: the current tab's items, with Restore All and Close All. */
  | { tickets: readonly MinimizedTicketSummary[]; groups?: never }
  /**
   * A cross-project page (Workspace Grid, Stats, Systems): every open project's items, grouped
   * under each project's heading. Restoring opens the owning project; one page cannot show several
   * projects' dialogs, so there is no Restore All or Close All (HS2-G5AD9Z).
   */
  | { groups: readonly MinimizedTicketGroup[]; tickets?: never };

/** The control's Lucide icon everywhere it stands for minimized items, chosen by the maintainer (HS2-Q8WF64). */
const MINIMIZED_ICON = <LucideIcon icon={Layers2} name="layers-2" />;

/**
 * The Minimized control (named "Minimized" since AI prompts joined it, HS2-Y1MACR): the current
 * project tab's minimized dialogs (ticket readers, HS2-Q8WF64; the new-ticket composer, HS2-3JR0ZH)
 * and every minimized AI question or permission request, as one button in the workspace's floating
 * control cluster beside the Terminal Drawer button. One minimized item restores on click. Several
 * show a corner count and open a menu that lists each item, a reader's title on a second line, with
 * its draft indicator, then Restore All and Close All…. A cross-project page lists every open
 * project's items under one heading per project instead, without Restore All or Close All
 * (HS2-G5AD9Z).
 * Renders nothing while nothing is minimized.
 */
export function MinimizedTicketsControl(props: MinimizedTicketsControlProps) {
  const { groups } = props,
    tickets = groups ? groups.flatMap((group) => group.tickets) : props.tickets;
  const only = tickets.at(0);
  if (!only) return null;
  // On a cross-project page the single item names its project, since restoring opens it.
  const project = groups?.find((group) => group.tickets.includes(only))?.label;
  if (tickets.length === 1)
    return (
      <ToolbarControlGroup single label="Minimized">
        <button
          type="button"
          {...INSPECTOR_AND_EDITOR_ACTIONS.restoreMinimizedTicket.attrs}
          data-minimized-item-id={only.id}
          data-minimized-kind={only.kind}
          data-minimized-tickets-control="single"
          aria-label={`Restore ${minimizedItemName(only)}${project ? ` in ${project}` : ''}${only.draft ? ` (${only.draft})` : ''}`}
          title={`Restore ${only.shortLabel}${project ? ` in ${project}` : ''}`}
        >
          {MINIMIZED_ICON}
        </button>
      </ToolbarControlGroup>
    );
  const row = (ticket: MinimizedTicketSummary): PopupMenuEntry => ({
    label: ticket.label,
    // A reader's title is the row's second line; focus announces it with the draft badge (HS2-E7AR4S).
    description: ticket.description,
    accessibleDescription: minimizedItemAccessibleDescription(ticket),
    action: INSPECTOR_AND_EDITOR_ACTIONS.restoreMinimizedTicket.value,
    icon: <LucideIcon icon={ticket.icon.icon} name={ticket.icon.name} />,
    details: ticket.draft ? (
      <Badge tone="warning" appearance="solid" size="compact">
        {ticket.draft}
      </Badge>
    ) : undefined,
    attributes: { 'data-minimized-item-id': ticket.id, 'data-minimized-kind': ticket.kind },
  });
  const closable = closableItems(tickets);
  const items: PopupMenuEntry[] = groups
    ? groups.flatMap((group): PopupMenuEntry[] => [{ kind: 'heading', label: group.label }, ...group.tickets.map(row)])
    : [
        { kind: 'heading', label: 'Minimized' },
        ...tickets.map(row),
        { kind: 'divider' },
        {
          label: 'Restore All',
          action: INSPECTOR_AND_EDITOR_ACTIONS.restoreAllMinimizedTickets.value,
          icon: MINIMIZED_ICON,
        },
        // AI prompts stay until answered, so Close All covers only the rest (HS2-Y1MACR).
        ...(closable.length > 0
          ? [
              {
                label: closable.some((ticket) => ticket.draft) ? 'Close All…' : 'Close All',
                action: INSPECTOR_AND_EDITOR_ACTIONS.closeAllMinimizedTickets.value,
                icon: <LucideIcon icon={X} name="x" />,
              },
            ]
          : []),
      ];
  return (
    <ToolbarControlGroup single nestedDropdown label="Minimized">
      <PopupMenu
        label={`${tickets.length} Minimized`}
        icon={
          <>
            {MINIMIZED_ICON}
            <Badge placement="corner" tone="neutral" appearance="solid" size="compact" ariaHidden>
              {tickets.length}
            </Badge>
          </>
        }
        caret={false}
        placement="top-end"
        rootAttributes={{ 'data-minimized-tickets-control': 'menu' }}
        items={items}
      />
    </ToolbarControlGroup>
  );
}

/** What the owner does with each minimized-ticket command. */
export interface MinimizedTicketsControlBindings {
  readonly restore: (id: string) => void;
  readonly restoreAll: () => void;
  readonly closeAll: () => void;
}

/** Wire every MinimizedTicketsControl under `root`; production restores dialogs, the demo a fixture. */
export function wireMinimizedTicketsControl(root: HTMLElement, bindings: MinimizedTicketsControlBindings): () => void {
  const lifetime = createScope();
  lifetime.add(
    delegate(root, 'click', INSPECTOR_AND_EDITOR_ACTIONS.restoreMinimizedTicket.selector, (_event, target) => {
      const id = (target as HTMLElement).dataset.minimizedItemId;
      if (id) bindings.restore(id);
    }),
  );
  lifetime.add(
    delegate(root, 'click', INSPECTOR_AND_EDITOR_ACTIONS.restoreAllMinimizedTickets.selector, () => {
      bindings.restoreAll();
    }),
  );
  lifetime.add(
    delegate(root, 'click', INSPECTOR_AND_EDITOR_ACTIONS.closeAllMinimizedTickets.selector, () => {
      bindings.closeAll();
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
