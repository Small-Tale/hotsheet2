import type { CoalescedInput } from './debounced-autosave';
import { coalescedDraft } from './draft-input-coalescing';
import type { InlineSearchToken } from './inline-search';

export interface SearchProjectionState {
  readonly query: string;
  readonly tokens: readonly InlineSearchToken[];
}

/**
 * The search a projection state asks for: its trimmed text and its chips, with their offsets
 * (HS2-BK1A5F). Whitespace the user adds or removes around the text leaves it unchanged.
 */
export function searchProjectionSignature(state: SearchProjectionState): string {
  return JSON.stringify([state.query.trim(), state.tokens]);
}

/** The search last sent: its signature and the search generation it was sent under. */
export interface IssuedSearch {
  readonly signature: string;
  readonly generation: number;
}

/**
 * Whether the search already sent still answers a newly published state, so publishing it needs no
 * new request (HS2-BK1A5F): it asks for the same search, nothing has superseded that search since
 * (a sort, scope, or edit bumps the generation), and no other search is waiting to start. A search
 * that was armed and then held off by typing bumped the generation, so it is never skipped.
 */
export function issuedSearchCovers(
  issued: IssuedSearch | undefined,
  next: SearchProjectionState,
  generation: number,
  searchArmed: boolean,
): boolean {
  return (
    !searchArmed &&
    issued !== undefined &&
    issued.generation === generation &&
    issued.signature === searchProjectionSignature(next)
  );
}

/**
 * Whether a search edit changes what the rest of the app shows beyond the typed text: a chip was
 * committed, removed, or reordered, or the search text was cleared (HS2-X72PD6). These publish at
 * once; plain typing waits for a pause. The first character typed into an empty search is plain
 * typing too: publishing it at once rendered the whole app mid-typing (HS2-XQ3FZW). Its search
 * starts at the pause, as it did before, so results arrive no later.
 */
export function isStructuralSearchChange(previous: SearchProjectionState, next: SearchProjectionState): boolean {
  if (previous.query.trim() && !next.query.trim()) return true;
  if (previous.tokens.length !== next.tokens.length) return true;
  return previous.tokens.some((token, index) => token.raw !== next.tokens[index]?.raw);
}

/**
 * Coalesce the workspace search model's per-keystroke state into the app's `searchQuery` and
 * `searchTokens` projections (HS2-X72PD6). Writing them re-renders the whole workspace, so plain
 * typing, including the first character, publishes when typing pauses (the ticket search request
 * was already debounced), while structural edits, and programmatic replacements passed as
 * `immediate`, publish immediately.
 * The pending text joins the editor drafts, so `flushDraftInputs()` (or `flush()`) publishes it
 * before logic reads the projection.
 */
export function createSearchProjection(
  current: () => SearchProjectionState,
  publish: (next: SearchProjectionState, coalesced: boolean) => void,
  delay?: number,
): {
  update(next: SearchProjectionState, options?: { immediate?: boolean }): void;
  flush(): void;
  cancel(): void;
  pending(): boolean;
} {
  const typing: CoalescedInput<SearchProjectionState> = coalescedDraft((next) => {
    publish(next, true);
  }, delay);
  return {
    update(next, { immediate = false } = {}) {
      if (immediate || isStructuralSearchChange(current(), next)) {
        typing.cancel();
        publish(next, false);
      } else typing.schedule(next);
    },
    flush: () => {
      typing.flush();
    },
    cancel: () => {
      typing.cancel();
    },
    pending: () => typing.pending(),
  };
}
