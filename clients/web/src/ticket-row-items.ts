import type { TicketRowProps } from './components/ticket-row';

/**
 * HS2-49RW6Q: stable row items for the keyed `each()` lists of the ticket list and board columns.
 *
 * Kerf's `each()` memoizes a row's HTML by the item object's identity. The workspace builds fresh
 * row props on every app render, so without this every pass re-ran all ~400 `TicketRow` templates
 * even when only an AI turn's progress changed. An interner hands back the previous object while a
 * ticket's final row props are structurally unchanged, and a new object as soon as any prop changes,
 * so only that ticket's row renders again.
 */

/** Structural equality for plain row data: primitives, arrays and plain objects; an undefined field equals a missing one. */
export function samePlainValue(left: unknown, right: unknown): boolean {
  if (Object.is(left, right)) return true;
  if (typeof left !== 'object' || typeof right !== 'object' || left === null || right === null) return false;
  if (Array.isArray(left) || Array.isArray(right)) {
    if (!Array.isArray(left) || !Array.isArray(right) || left.length !== right.length) return false;
    return left.every((value, index) => samePlainValue(value, right[index]));
  }
  if (Object.getPrototypeOf(left) !== Object.getPrototypeOf(right)) return false;
  const leftRecord = left as Record<string, unknown>,
    rightRecord = right as Record<string, unknown>,
    leftKeys = Object.keys(leftRecord).filter((key) => leftRecord[key] !== undefined),
    rightKeys = Object.keys(rightRecord).filter((key) => rightRecord[key] !== undefined);
  if (leftKeys.length !== rightKeys.length) return false;
  return leftKeys.every((key) => Object.hasOwn(rightRecord, key) && samePlainValue(leftRecord[key], rightRecord[key]));
}

/**
 * Remembers the row items one collection rendered last pass. Each `intern` call is one render of that
 * collection: entries for tickets it no longer shows are dropped, so the cache holds at most the
 * collection's current rows.
 */
export class RowItemInterner<T extends object> {
  #previous = new Map<string, T>();

  intern(items: readonly T[], keyOf: (item: T) => string): T[] {
    const next = new Map<string, T>();
    const result = items.map((item) => {
      const key = keyOf(item);
      // A key repeated within one pass keeps its fresh object: `each()` rejects one object at two indices.
      if (next.has(key)) return item;
      const previous = this.#previous.get(key),
        stable = previous !== undefined && samePlainValue(previous, item) ? previous : item;
      next.set(key, stable);
      return stable;
    });
    this.#previous = next;
    return result;
  }

  get size() {
    return this.#previous.size;
  }
}

/** Interners per collection key, created on first use and dropped by `resetRowItemInterners`. */
export class RowItemInterners<T extends object> {
  #byCollection = new Map<string, RowItemInterner<T>>();

  for(collection: string): RowItemInterner<T> {
    let interner = this.#byCollection.get(collection);
    if (!interner) {
      interner = new RowItemInterner<T>();
      this.#byCollection.set(collection, interner);
    }
    return interner;
  }

  reset() {
    this.#byCollection.clear();
  }
}

/**
 * A Kerf `each()` list key part from arbitrary text (a group value, a ticket key). Kerf accepts only
 * letters, digits and `_ . : / -` without `--`; every other character, `_` and `-` included, becomes
 * `_<hex code point>_`, so distinct inputs stay distinct.
 */
export function eachKeyPart(value: string): string {
  let out = '';
  for (const char of value) out += /[A-Za-z0-9.:/]/u.test(char) ? char : `_${char.codePointAt(0)!.toString(16)}_`;
  return out || '_';
}

/** The row item interners of every keyed ticket collection (the workspace and terminal-rail lists and columns). */
export const ticketRowItemInterners = new RowItemInterners<TicketRowProps>();

/** Test teardown: forget every collection's remembered row items. */
export function resetTicketRowItemInterners() {
  ticketRowItemInterners.reset();
}

/** The identity a row item interns under: its source-qualified id, else its slug. */
export function ticketRowItemKey(row: Pick<TicketRowProps, 'qualifiedId' | 'slug'>): string {
  return row.qualifiedId ?? row.slug;
}

/**
 * Interns a keyed collection's rows, grouped into the segments it renders, in one pass, so rows that
 * move between segments keep their objects. Without a collection key the rows pass through unchanged.
 */
export function internSegmentRows(
  collection: string | undefined,
  segments: readonly TicketRowProps[][],
): TicketRowProps[][] {
  if (collection === undefined) return [...segments];
  const stable = ticketRowItemInterners.for(collection).intern(segments.flat(), ticketRowItemKey);
  let offset = 0;
  return segments.map((items) => stable.slice(offset, (offset += items.length)));
}

/** The `each()` key of one of a keyed collection's lists, or undefined for an unkeyed collection. */
export function segmentEachKey(collection: string | undefined, part: string): string | undefined {
  return collection === undefined ? undefined : `${eachKeyPart(collection)}/${part}`;
}
