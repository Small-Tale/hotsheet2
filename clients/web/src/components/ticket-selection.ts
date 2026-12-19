/**
 * Ticket selection reducers. Every function treats a ticket's identity as an opaque key and never
 * parses it. Two linked sources can expose the same slug, so a key that must tell them apart is the
 * row's source-qualified id (`connection_id:native_id`, `TicketRow.qualified_id`), never the bare
 * slug (HS2-K2RBQK); `ticketSelectionKeys`, `selectedTicketRows`, and `restoreTicketSelection`
 * convert between rows and those keys.
 */
export interface TicketSelectionState {
  anchor?: string;
  selected: ReadonlySet<string>;
}

export interface TicketSelectionIntent {
  range?: boolean;
  toggle?: boolean;
}

/** A plain activation of the one fully loaded ticket already selected changes nothing. */
export function isPlainTicketReselection(
  selectedSlugs: readonly string[],
  loadedSlug: string | undefined,
  slug: string,
  intent: TicketSelectionIntent = {},
): boolean {
  return (
    !intent.range && !intent.toggle && loadedSlug === slug && selectedSlugs.length === 1 && selectedSlugs[0] === slug
  );
}

export function updateTicketSelection(
  orderedSlugs: readonly string[],
  state: TicketSelectionState,
  slug: string,
  intent: TicketSelectionIntent = {},
): TicketSelectionState {
  if (!orderedSlugs.includes(slug)) return state;
  if (intent.range && state.anchor && orderedSlugs.includes(state.anchor)) {
    const start = orderedSlugs.indexOf(state.anchor);
    const end = orderedSlugs.indexOf(slug);
    const range = orderedSlugs.slice(Math.min(start, end), Math.max(start, end) + 1);
    return { anchor: state.anchor, selected: new Set(intent.toggle ? [...state.selected, ...range] : range) };
  }
  if (intent.toggle) {
    const selected = new Set(state.selected);
    if (selected.has(slug)) selected.delete(slug);
    else selected.add(slug);
    return { anchor: slug, selected };
  }
  return { anchor: slug, selected: new Set([slug]) };
}

/**
 * Keep a selection consistent with the rows a live refresh left (HS2-QW3PGE, HS2-YAME3D). Selected
 * rows that left are dropped in their order. The range anchor clears whenever its own row left, even
 * when it was toggled off and so is no longer selected; an anchor whose row stayed is kept even when
 * every selected row left, so a later Shift click still ranges from it. A later range without an
 * anchor is a plain selection (`updateTicketSelection`).
 */
export function pruneTicketSelection(
  liveSlugs: ReadonlySet<string>,
  state: { readonly anchor?: string; readonly selected: readonly string[] },
): { anchor?: string; selected: string[] } {
  return {
    anchor: state.anchor !== undefined && liveSlugs.has(state.anchor) ? state.anchor : undefined,
    selected: state.selected.filter((slug) => liveSlugs.has(slug)),
  };
}

/**
 * Select a ticket group's members from a click on its frame (HS2-3GHMPB). `members` are the group's
 * tickets in one container, collapsed members included; `orderedSlugs` is that container in drawn
 * order with collapsed groups' members where they sit, as a column Select All reads it.
 *
 * - No modifier: exactly the members.
 * - Toggle (Cmd on macOS, Ctrl elsewhere): when every member is selected, deselect them; otherwise
 *   add the rest, keeping other selections.
 * - Range (Shift): from the anchor through the members, as a row range runs; with toggle, added to
 *   the selection. Without a usable anchor it is a plain selection.
 *
 * A plain or toggle click anchors on the first member, so a later range starts there.
 */
export function updateGroupSelection(
  orderedSlugs: readonly string[],
  state: TicketSelectionState,
  members: readonly string[],
  intent: TicketSelectionIntent = {},
): TicketSelectionState {
  if (members.length === 0) return state;
  const first = members[0];
  if (intent.range && state.anchor && orderedSlugs.includes(state.anchor)) {
    const positions = [state.anchor, ...members]
      .map((slug) => orderedSlugs.indexOf(slug))
      .filter((index) => index >= 0);
    const range = new Set([
      ...orderedSlugs.slice(Math.min(...positions), Math.max(...positions) + 1),
      // A member the order does not draw still belongs to the group's selection.
      ...members,
    ]);
    return { anchor: state.anchor, selected: new Set(intent.toggle ? [...state.selected, ...range] : range) };
  }
  if (intent.toggle) {
    const selected = new Set(state.selected),
      all = members.every((slug) => selected.has(slug));
    for (const slug of members) {
      if (all) selected.delete(slug);
      else selected.add(slug);
    }
    return { anchor: first, selected };
  }
  return { anchor: first, selected: new Set(members) };
}

/**
 * Select every ticket in `orderedSlugs`. The anchor is the first one a person can reach
 * (`reachableSlugs`, the rows drawn), so a later range selection starts from a visible row even
 * when the collection opens with a collapsed group (HS2-3SJ5G8).
 */
export function selectAllTickets(
  orderedSlugs: readonly string[],
  reachableSlugs: readonly string[] = orderedSlugs,
): TicketSelectionState {
  const selected = new Set(orderedSlugs);
  return { anchor: reachableSlugs.find((slug) => selected.has(slug)) ?? orderedSlugs[0], selected };
}

/** One entry of a collection in drawn order: a drawn ticket row, or the members a collapsed group hides. */
export type DrawnTicketEntry = { readonly slug: string } | { readonly hiddenSlugs: readonly string[] };

/**
 * Every ticket a collection holds, in drawn order and without duplicates: drawn rows, plus the
 * members of each collapsed group where that group sits (HS2-3SJ5G8). A column header's Select
 * All and ⌘A select these, so a collapsed group's tickets are selected with the rest.
 */
export function collectionTicketSlugs(entries: readonly DrawnTicketEntry[]): string[] {
  const slugs = new Set<string>();
  for (const entry of entries) {
    if ('slug' in entry) slugs.add(entry.slug);
    else for (const slug of entry.hiddenSlugs) slugs.add(slug);
  }
  return [...slugs];
}

/** The attribute a collapsed group carries its hidden members' keys in (HS2-3SJ5G8, HS2-0SB96H). */
export const HIDDEN_TICKET_KEYS_ATTRIBUTE = 'data-ticket-group-hidden-keys';

/** The attribute value a collapsed group carries for its hidden members' keys (HS2-3SJ5G8). */
export function encodeHiddenTicketKeys(keys: readonly string[]): string {
  return JSON.stringify(keys);
}

/** Read a collapsed group's hidden member keys; a missing or malformed value holds none. */
export function decodeHiddenTicketKeys(value: string | undefined): string[] {
  if (!value) return [];
  try {
    const parsed: unknown = JSON.parse(value);
    return Array.isArray(parsed) ? parsed.filter((slug): slug is string => typeof slug === 'string' && !!slug) : [];
  } catch {
    return [];
  }
}

export function adjacentTicketSlug(orderedSlugs: readonly string[], slug: string, delta: -1 | 1): string | undefined {
  const index = orderedSlugs.indexOf(slug);
  if (index < 0) return orderedSlugs[0];
  return orderedSlugs[Math.max(0, Math.min(orderedSlugs.length - 1, index + delta))];
}

/** The fields a ticket row exposes for qualified selection (HS2-K2RBQK). */
export interface QualifiedTicketRow {
  readonly qualified_id: string;
  readonly slug: string;
}

/** The selection keys of `rows`, in their order: each row's source-qualified id (HS2-K2RBQK). */
export function ticketSelectionKeys(rows: readonly QualifiedTicketRow[]): string[] {
  return rows.map((row) => row.qualified_id);
}

/**
 * The rows a selection names, in selection order (HS2-K2RBQK). A key matches only the row with that
 * qualified id, so a sibling source's ticket that shares the slug is never a target; a key whose row
 * left resolves to nothing.
 */
export function selectedTicketRows<T extends QualifiedTicketRow>(rows: readonly T[], keys: readonly string[]): T[] {
  const byKey = new Map(rows.map((row) => [row.qualified_id, row]));
  return [...new Set(keys)].flatMap((key) => {
    const row = byKey.get(key);
    return row ? [row] : [];
  });
}

/**
 * Restore a persisted selection against the live rows (HS2-K2RBQK). A qualified key restores when its
 * row is live. An entry saved before selection was qualified is a bare slug: it restores only when
 * exactly one live row carries that slug, since with two sources sharing it the saved selection
 * cannot say which ticket was meant. Order follows the stored entries, without duplicates.
 */
export function restoreTicketSelection(rows: readonly QualifiedTicketRow[], stored: readonly string[]): string[] {
  const keys = new Set(rows.map((row) => row.qualified_id)),
    bySlug = new Map<string, string[]>();
  for (const row of rows) bySlug.set(row.slug, [...(bySlug.get(row.slug) ?? []), row.qualified_id]);
  const restored = new Set<string>();
  for (const entry of stored) {
    if (keys.has(entry)) restored.add(entry);
    else {
      const matches = bySlug.get(entry);
      if (matches?.length === 1 && matches[0] !== undefined) restored.add(matches[0]);
    }
  }
  return [...restored];
}
