import './corrupt-ticket-row.css';

import { uiColor } from '@kerfjs/ui/css-values';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { SummaryRow } from '@kerfjs/ui/summary-row';
import { FileWarning, RefreshCw } from 'lucide';

import type { CorruptTicket } from '../api';
import { NAVIGATION_AND_TABS_ACTIONS } from '../interaction-attrs/navigation-and-tabs';
import type { TicketRowListEdge } from './ticket-row';

const filename = (path: string) => path.split(/[\\/]/).filter(Boolean).at(-1);

export function corruptTicketIdentity(ticket: CorruptTicket) {
  return ticket.slug ?? ticket.id ?? filename(ticket.path) ?? 'Unreadable Ticket';
}

export interface CorruptTicketRecoveryState {
  pending?: 'reveal' | 'repair' | 'names';
  message?: string;
  failed?: boolean;
}
export const corruptTicketKey = (ticket: CorruptTicket) => `${ticket.store}:${ticket.path}`;

/** A selectable diagnostic row whose full recovery flow opens in the inspector. */
export function CorruptTicketRow({
  ticket,
  recovery,
  selected = false,
  listEdge,
}: {
  ticket: CorruptTicket;
  recovery?: CorruptTicketRecoveryState;
  selected?: boolean;
  /** Rounds the row's corners at the edge of its clipping list section, as TicketRow does. */
  listEdge?: TicketRowListEdge;
}) {
  const identity = corruptTicketIdentity(ticket);
  const upgradeRequired = ticket.error_code === 'upgrade_required';
  const key = corruptTicketKey(ticket);
  return (
    <div class="corrupt-ticket-row" data-component="corrupt-ticket-row" data-selected={String(selected)}>
      <SummaryRow
        className="corrupt-ticket-row__surface"
        semanticRole="group"
        ariaLabel={`Unreadable ticket ${identity}`}
        selected={selected}
        listEdge={listEdge}
        rail="danger"
        titleLines={3}
        rootAttributes={{ 'data-corrupt-key': key }}
        leading={
          <span class="corrupt-ticket-row__icon">
            <LucideIcon
              icon={upgradeRequired ? RefreshCw : FileWarning}
              name={upgradeRequired ? 'refresh-cw' : 'file-warning'}
              size={26.4}
              color={uiColor('danger-on-quiet')}
            />
          </span>
        }
        title={
          <button
            type="button"
            class="corrupt-ticket-row__select"
            {...NAVIGATION_AND_TABS_ACTIONS.selectCorruptTicket.attrs}
            data-corrupt-key={key}
            aria-label={`Open recovery for ${identity}`}
          >
            <strong>{identity}</strong>
            <span>{upgradeRequired ? 'Hot Sheet 2 update required' : 'Ticket file could not be read'}</span>
          </button>
        }
        metadata={
          recovery?.message && !selected ? (
            <p
              class="corrupt-ticket-row__recovery"
              data-failed={String(Boolean(recovery.failed))}
              role={recovery.failed ? 'alert' : 'status'}
            >
              {recovery.message}
            </p>
          ) : undefined
        }
      />
    </div>
  );
}
