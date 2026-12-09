import { type CoalescedInput, createCoalescedInput, createKeyedCoalescedInput } from './debounced-autosave';

/**
 * Keystroke coalescing for the ticket text editors (HS2-EQTXTJ). Writing an editor's draft signal
 * re-renders the whole workspace, which made every keystroke in a title, details, note, or blocked
 * reason editor wait on that render. Like HS2-9CWDSB's conflict field, the textarea keeps the live
 * text and the draft signal catches up when typing pauses. Anything that reads drafts for logic
 * (finishing or saving an edit, a refresh merge, switching tickets, page hide) calls
 * `flushDraftInputs()` first, so it always sees the text the user typed.
 */
const pending = new Set<CoalescedInput<unknown>>();

export function coalescedDraft<T>(publish: (value: T) => void, delay?: number): CoalescedInput<T> {
  return tracked(createCoalescedInput(publish, delay));
}

/**
 * A `coalescedDraft` shared by several drafts, such as one field across linked reader frames
 * (HS2-WV0VPE): typing into a different draft (by `keyOf`) publishes the previous one first.
 */
export function coalescedKeyedDraft<T>(
  keyOf: (value: T) => string,
  publish: (value: T) => void,
  delay?: number,
): CoalescedInput<T> {
  return tracked(createKeyedCoalescedInput(keyOf, publish, delay));
}

function tracked<T>(input: CoalescedInput<T>): CoalescedInput<T> {
  const coalesced: CoalescedInput<T> = {
    schedule(value) {
      pending.add(coalesced);
      input.schedule(value);
    },
    flush() {
      pending.delete(coalesced);
      input.flush();
    },
    cancel() {
      pending.delete(coalesced);
      input.cancel();
    },
    pending: () => input.pending(),
  };
  return coalesced;
}

/**
 * Schedule a keystroke's value, or publish it at once when it is `urgent` (HS2-VX4PW6): a key that
 * changes another control, such as enabling a dialog's submit button, renders right away, so that
 * control never lags the text and an immediate Enter is never refused by a stale disabled button.
 */
export function scheduleDraft<T>(input: CoalescedInput<T>, value: T, urgent = false): void {
  input.schedule(value);
  if (urgent) input.flush();
}

/** Publish every editor draft still waiting for a typing pause. */
export function flushDraftInputs(): void {
  for (const input of [...pending]) input.flush();
}
