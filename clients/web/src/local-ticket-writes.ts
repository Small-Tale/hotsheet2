/**
 * This client's ticket writes, per source-qualified ticket id (HS2-DX9X13).
 *
 * A background read of a ticket can be answered with the copy from before a save of this client's,
 * if the save began while the read was out. Showing that answer would put the pre-save values back
 * and reset the ticket's concurrency token. A reader takes a `mark` before it sends, and after the
 * answer arrives asks whether a write `overlapped` it: one was in flight when it was sent, or one
 * began before the answer. Such an answer is stale for this client; wait for the writes to
 * `settle` and read again.
 */
export interface TicketWriteMark {
  readonly epoch: number;
  readonly busy: boolean;
}

export class LocalTicketWrites {
  private readonly epochs = new Map<string, number>();
  private readonly inFlight = new Map<string, number>();
  private readonly waiters = new Map<string, Array<() => void>>();

  /** A write to `keys` begins; call the returned function once when it settles. */
  begin(keys: Iterable<string>): () => void {
    const started = [...new Set(keys)];
    for (const key of started) {
      this.epochs.set(key, (this.epochs.get(key) ?? 0) + 1);
      this.inFlight.set(key, (this.inFlight.get(key) ?? 0) + 1);
    }
    let released = false;
    return () => {
      if (released) return;
      released = true;
      for (const key of started) {
        const left = (this.inFlight.get(key) ?? 1) - 1;
        if (left > 0) {
          this.inFlight.set(key, left);
          continue;
        }
        this.inFlight.delete(key);
        const waiting = this.waiters.get(key) ?? [];
        this.waiters.delete(key);
        for (const wake of waiting) wake();
      }
    };
  }

  /** Taken before a read of `key` is sent. */
  mark(key: string): TicketWriteMark {
    return { epoch: this.epochs.get(key) ?? 0, busy: this.inFlight.has(key) };
  }

  /** Whether a write to `key` overlapped the read that took `mark`. */
  overlapped(key: string, mark: TicketWriteMark): boolean {
    return mark.busy || (this.epochs.get(key) ?? 0) !== mark.epoch;
  }

  /** Resolves once no write to `key` is in flight. */
  settled(key: string): Promise<void> {
    if (!this.inFlight.has(key)) return Promise.resolve();
    return new Promise((resolve) => {
      const waiting = this.waiters.get(key) ?? [];
      waiting.push(resolve);
      this.waiters.set(key, waiting);
    });
  }
}
