/**
 * Leaving a project with a ticket edit open (HS2-6DN83Q).
 *
 * A ticket's focus-loss saves write through the selection they find when they run. A project switch
 * clears the selection and makes another project active, so a save left queued either found no
 * ticket and dropped the edit, or wrote it into the next project. Leaving a project therefore
 * follows the rule of a ticket-selection change (HS2-QW3PGE): while the old project and ticket are
 * still active, start the pending saves so each resolves its own ticket, keep the local recovery copy
 * of anything they cannot send (text typed while a save was already in flight), then cancel the
 * queues so nothing is written once the next project is active.
 */
export interface ProjectSwitchEdits {
  /** Start the selected ticket's pending saves; `undefined` when none is queued or in flight. */
  flushSelectedTicketEdits: () => Promise<boolean> | undefined;
  /** Keep a local recovery copy of every unsent edit, keyed to its own project and ticket. */
  captureTicketDraftRecovery: () => void;
  /** Drop the queued edits so no later save resolves the next project's selection. */
  cancelTicketDrafts: () => void;
  /** Where a failure to keep a recovery copy is reported; the switch goes on regardless. */
  report?: (reason: unknown) => void;
}

/** Resolves `false` when a started save failed; the switch never waits for it. */
export function leaveProjectTicketEdits({
  flushSelectedTicketEdits,
  captureTicketDraftRecovery,
  cancelTicketDrafts,
  report,
}: ProjectSwitchEdits): Promise<boolean> | undefined {
  const saving = flushSelectedTicketEdits();
  try {
    captureTicketDraftRecovery();
  } catch (reason) {
    report?.(reason);
  }
  cancelTicketDrafts();
  return saving?.catch(() => false);
}
