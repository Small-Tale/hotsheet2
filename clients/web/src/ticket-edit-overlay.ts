import type { TicketPatch } from './ticket-operations';

/**
 * This client's unsettled edits to each ticket, over the last copy the server confirmed (HS2-1YA4BP).
 *
 * Edits to one ticket are sent one at a time, but each shows its value at once, so an older edit can
 * still be waiting on the server while newer ones are already on screen. The shown ticket is always the
 * confirmed copy with the pending edits re-applied in order. Each edit settles on its own:
 * - **confirmed**: the server's copy becomes the confirmed copy, and the newer edits stay shown on it;
 * - **rejected**: only its own fields return to the confirmed copy, and the other edits stay shown;
 * - **rebased**: a conflict refetch moves the confirmed copy while the edit is retried.
 *
 * A rollback therefore never restores another edit's unsaved value, and a success never hides a failure
 * that happened while it was pending.
 */
export interface TicketEditSettlement<C> {
  /** The confirmed copy after the settlement, or undefined when none was recorded. */
  readonly confirmed: C | undefined;
  /** The edits still unsettled for the ticket, oldest first; re-apply them to `confirmed` to show it. */
  readonly pending: readonly TicketPatch[];
  /** Whether another edit to the ticket failed while this one was pending; its error must stay shown. */
  readonly failedMeanwhile: boolean;
  /**
   * For a confirmation, the confirmed copy this edit replaced: what the server held just before it
   * saved. Undo restores these values, never an earlier edit's unsaved one (HS2-SSGSR9).
   */
  readonly replaced?: C;
}

interface PendingEdit {
  readonly id: number;
  readonly patch: TicketPatch;
  /** The ticket's failure count when this edit started. */
  readonly failuresAtStart: number;
}

interface Entry<C> {
  confirmed: C;
  edits: PendingEdit[];
  failures: number;
}

export class TicketEditOverlay<C> {
  private readonly entries = new Map<string, Entry<C>>();
  private nextId = 1;

  /**
   * Record a new edit to `key`. `confirmed` supplies the server-confirmed copy and is read only when the
   * ticket has no other unsettled edit; otherwise the recorded copy already is the confirmed one.
   */
  begin(key: string, patch: TicketPatch, confirmed: () => C): number {
    const id = this.nextId++;
    let entry = this.entries.get(key);
    if (!entry) {
      entry = { confirmed: confirmed(), edits: [], failures: 0 };
      this.entries.set(key, entry);
    }
    entry.edits.push({ id, patch, failuresAtStart: entry.failures });
    return id;
  }

  /** The edits still unsettled for `key`, oldest first. */
  pending(key: string): readonly TicketPatch[] {
    return this.entries.get(key)?.edits.map((edit) => edit.patch) ?? [];
  }

  /** The confirmed copy for `key`, while it has unsettled edits. */
  confirmed(key: string): C | undefined {
    return this.entries.get(key)?.confirmed;
  }

  /** A conflict refetch: `update` the confirmed copy from the server's; every pending edit stays. */
  rebase(key: string, update: (confirmed: C) => C): TicketEditSettlement<C> {
    const entry = this.entries.get(key);
    if (entry) entry.confirmed = update(entry.confirmed);
    return { confirmed: entry?.confirmed, pending: this.pending(key), failedMeanwhile: false };
  }

  /** Edit `id` was saved: `update` the confirmed copy from the server's answer. */
  confirm(key: string, id: number, update: (confirmed: C) => C): TicketEditSettlement<C> {
    const entry = this.entries.get(key);
    if (!entry) return { confirmed: undefined, pending: [], failedMeanwhile: false };
    const replaced = entry.confirmed;
    entry.confirmed = update(entry.confirmed);
    return { ...this.settle(key, entry, id, false), replaced };
  }

  /**
   * Edit `id` did not save: its fields return to the confirmed copy. A `reported` failure (an error the
   * user is shown) is remembered for the edits still pending; a conflict shown in its own surface is not.
   */
  reject(key: string, id: number, { reported = true } = {}): TicketEditSettlement<C> {
    const entry = this.entries.get(key);
    if (!entry) return { confirmed: undefined, pending: [], failedMeanwhile: false };
    const counted = reported && entry.edits.some((edit) => edit.id === id);
    if (counted) entry.failures += 1;
    return this.settle(key, entry, id, counted);
  }

  private settle(key: string, entry: Entry<C>, id: number, rejected: boolean): TicketEditSettlement<C> {
    const edit = entry.edits.find((item) => item.id === id);
    entry.edits = entry.edits.filter((item) => item.id !== id);
    // Failures recorded since this edit started, not counting its own rejection.
    const failedMeanwhile = edit ? entry.failures - edit.failuresAtStart - (rejected ? 1 : 0) > 0 : false;
    const settlement = { confirmed: entry.confirmed, pending: entry.edits.map((item) => item.patch), failedMeanwhile };
    if (entry.edits.length === 0) this.entries.delete(key);
    return settlement;
  }
}
