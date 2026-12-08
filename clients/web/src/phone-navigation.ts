/** The phone work area as a navigation stack (HS2-AZTESX).
 *
 * Below the phone breakpoint the Workbench's work area is Kerf's compact NavStack: the workspace (the
 * ticket list, board, or the current page) is its root view, and everything the desktop shows in the
 * right rail or the ticket reader is pushed over it. The stack is derived from state the app already
 * owns rather than kept beside it, so a reader frame, its drafts, and its project routing stay the one
 * model the desktop reader uses:
 *
 * - an `inspector` entry while a phone right-rail surface that has content of its own is open
 *   (an orchestration card, the orchestration settings project, a machine, an unreadable ticket);
 * - the workspace reader (the selected ticket) while it is open on a single selection;
 * - every open linked reader frame, in stack order, at any depth;
 * - a `loading` entry on top while a ticket open is pending, so a slow link open shows at once; Back
 *   cancels that open (HS2-SJ3CAD).
 *
 * These pure helpers own the derivation and the Back policy so they stay unit-testable. */

/** The frame id of the workspace reader, which shows the selected ticket. */
export const PHONE_WORKSPACE_READER = 'workspace-reader';

/** The NavStack view key of the pending ticket open's loading view (HS2-SJ3CAD). */
export const PHONE_READER_LOADING_KEY = 'reader-loading';

export type PhoneNavigationEntry =
  | { kind: 'inspector'; key: 'inspector' }
  | { kind: 'reader'; key: string; frameId: string }
  | { kind: 'loading'; key: typeof PHONE_READER_LOADING_KEY; slug: string };

export interface PhoneNavigationInput {
  /** The viewport is below the phone breakpoint. */
  mobile: boolean;
  /** A right-rail surface is open whose content is worth a view of its own. */
  inspectorPushed: boolean;
  /** The workspace reader is open. */
  workspaceReaderOpen: boolean;
  /** Exactly one ticket is selected, so the workspace reader has a ticket to show. */
  singleSelection: boolean;
  /** The open linked reader frames, oldest first. */
  linkedFrameIds: readonly string[];
  /** The ticket a pending open is loading, once its loading view is due (HS2-SJ3CAD). */
  pendingReaderSlug?: string;
}

/** The NavStack view key of a reader frame's pushed view. */
export function phoneReaderViewKey(frameId: string): string {
  return `reader:${frameId}`;
}

/** The pushed views above the root, oldest first. Desktop pushes nothing. */
export function phoneNavigationEntries(input: PhoneNavigationInput): PhoneNavigationEntry[] {
  if (!input.mobile) return [];
  const entries: PhoneNavigationEntry[] = [];
  if (input.inspectorPushed) entries.push({ kind: 'inspector', key: 'inspector' });
  // Multi-selection never pushes (HS2-AZTESX decision 6): the reader shows one ticket.
  if (input.workspaceReaderOpen && input.singleSelection)
    entries.push({
      kind: 'reader',
      key: phoneReaderViewKey(PHONE_WORKSPACE_READER),
      frameId: PHONE_WORKSPACE_READER,
    });
  for (const frameId of input.linkedFrameIds)
    entries.push({ kind: 'reader', key: phoneReaderViewKey(frameId), frameId });
  if (input.pendingReaderSlug !== undefined)
    entries.push({ kind: 'loading', key: PHONE_READER_LOADING_KEY, slug: input.pendingReaderSlug });
  return entries;
}

/** What the person sees after Back: the entry to close, or nothing at the root. */
export function phoneNavigationBackTarget(entries: readonly PhoneNavigationEntry[]): PhoneNavigationEntry | undefined {
  return entries.at(-1);
}

/**
 * The accessible name of Back on the top view: the view it returns to (Kerf `backLabel`). The root is
 * the workspace, named by its title.
 */
export function phoneNavigationBackLabel(
  entries: readonly PhoneNavigationEntry[],
  names: { root: string; entry: (entry: PhoneNavigationEntry) => string },
): string {
  const previous = entries.length > 1 ? entries.at(-2) : undefined;
  return `Back to ${previous ? names.entry(previous) : names.root}`;
}
