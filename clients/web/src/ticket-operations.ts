import type { NoteActor } from './api';

export type TicketPatch = Record<string, unknown>;
export interface TicketSnapshot {
  slug: string;
  [field: string]: unknown;
}
interface Change {
  /** The ticket's source-qualified id, so two sources sharing a slug never swap history (HS2-1QXSGE). */
  key: string;
  before: TicketPatch;
  after: TicketPatch;
}
type Transaction =
  | { kind: 'fields'; changes: Change[] }
  | { kind: 'external'; undo: () => Promise<boolean>; redo: () => Promise<boolean> };

/** Bound retained patches and external undo closures during a long-lived browser session. */
export const MAX_TICKET_HISTORY_TRANSACTIONS = 30;

/** Project-scoped, field-aware history. Remote changes win over stale undo entries. */
export class TicketHistory {
  private undoStack: Transaction[] = [];
  private redoStack: Transaction[] = [];
  /** Settles once every in-flight execute/undo/redo has recorded its outcome (HS2-K90QHF). */
  private pending: Promise<unknown> = Promise.resolve();
  constructor(
    private readonly read: (key: string) => TicketSnapshot | undefined,
    /**
     * Save `patch`. On success it may report the confirmed copy the save replaced, which becomes the
     * change's undo values (HS2-SSGSR9).
     */
    private readonly apply: (
      key: string,
      patch: TicketPatch,
      saved?: (replaced: TicketSnapshot) => void,
    ) => Promise<boolean>,
  ) {}
  /** Apply and record `patch` for the ticket whose source-qualified id is `key`. */
  async execute(key: string, patch: TicketPatch): Promise<boolean> {
    return this.executeMany([{ key, patch }]);
  }
  executeMany(operations: Array<{ key: string; patch: TicketPatch }>): Promise<boolean> {
    // Apply immediately (optimistic UI must not wait), but track it so a following undo/redo waits for the
    // transaction to be recorded instead of silently finding an empty stack (HS2-K90QHF).
    return this.trackMutation(this.executeNow(operations));
  }
  private async executeNow(operations: Array<{ key: string; patch: TicketPatch }>): Promise<boolean> {
    const changes = operations.flatMap(({ key, patch }) => {
      const current = this.read(key);
      return current
        ? [
            {
              key,
              before: Object.fromEntries(
                Object.keys(patch).map((field) => [field, ticketSnapshotValue(current, field)]),
              ),
              after: patch,
            },
          ]
        : [];
    });
    if (changes.length !== operations.length) return false;
    for (const change of changes) {
      // The shown ticket can still carry an older unsettled edit to the same field, so the values read
      // above are provisional: the save reports what it actually replaced (HS2-SSGSR9).
      const saved = (replaced: TicketSnapshot) => {
        change.before = Object.fromEntries(
          Object.keys(change.after).map((field) => [
            field,
            field in replaced || field === 'milestone' || field === 'due_on'
              ? ticketSnapshotValue(replaced, field)
              : change.before[field],
          ]),
        );
      };
      if (!(await this.apply(change.key, change.after, saved))) return false;
    }
    this.record({ kind: 'fields', changes });
    return true;
  }
  recordExternal(undo: () => Promise<boolean>, redo: () => Promise<boolean>): void {
    this.record({ kind: 'external', undo, redo });
  }
  private record(transaction: Transaction): void {
    this.undoStack.push(transaction);
    if (this.undoStack.length > MAX_TICKET_HISTORY_TRANSACTIONS) this.undoStack.shift();
    this.redoStack = [];
  }
  undo(): Promise<boolean> {
    return this.trackMutation(this.pending.then(() => this.move(this.undoStack, this.redoStack, true)));
  }
  redo(): Promise<boolean> {
    return this.trackMutation(this.pending.then(() => this.move(this.redoStack, this.undoStack, false)));
  }
  /** Track an already-started operation so later history moves see its outcome. */
  trackMutation(operation: Promise<boolean>): Promise<boolean> {
    const previous = this.pending;
    this.pending = Promise.all([previous, operation.catch(() => false)]);
    return operation;
  }
  private async move(source: Transaction[], destination: Transaction[], undo: boolean): Promise<boolean> {
    const transaction = source.at(-1);
    if (!transaction) return false;
    if (transaction.kind === 'external') {
      if (!(await (undo ? transaction.undo() : transaction.redo()))) return false;
      source.pop();
      destination.push(transaction);
      return true;
    }
    for (const change of undo ? [...transaction.changes].reverse() : transaction.changes) {
      const current = this.read(change.key);
      if (!current) return false;
      const patch = matchingFields(current, undo ? change.after : change.before, undo ? change.before : change.after);
      if (Object.keys(patch).length && !(await this.apply(change.key, patch))) return false;
    }
    source.pop();
    destination.push(transaction);
    return true;
  }
}

function ticketSnapshotValue(current: TicketSnapshot, key: string): unknown {
  return key === 'milestone' || key === 'due_on' ? (current[key] ?? null) : current[key];
}

function matchingFields(current: TicketSnapshot, expected: TicketPatch, replacement: TicketPatch): TicketPatch {
  return Object.fromEntries(
    Object.keys(expected)
      .filter((key) => JSON.stringify(ticketSnapshotValue(current, key)) === JSON.stringify(expected[key]))
      .map((key) => [key, replacement[key]]),
  );
}

export interface ClipboardTicket {
  id: string;
  slug: string;
  connection_id: string;
  native_id: string;
  title: string;
  details: string;
  category: string;
  priority?: string;
  status?: string;
  up_next: boolean;
  tags: string[];
  /** `actor` keeps a pasted note's original authorship (HS2-XF81CJ). */
  notes: Array<{ kind: string; text: string; summary?: string; confidence?: number; actor?: NoteActor }>;
  attachments: Array<{ id: string; filename: string }>;
}
export function deduplicateTitle(title: string, existing: readonly string[]): string {
  const occupied = new Set(existing.map((value) => value.toLocaleLowerCase()));
  if (!occupied.has(title.toLocaleLowerCase())) return title;
  if (!occupied.has(`${title} (Copy)`.toLocaleLowerCase())) return `${title} (Copy)`;
  let suffix = 2;
  while (occupied.has(`${title} (Copy ${suffix})`.toLocaleLowerCase())) suffix += 1;
  return `${title} (Copy ${suffix})`;
}
