/**
 * A keyed record's entry, or `undefined` when the key is absent (HS2-CPM8A5).
 *
 * The client keeps per-project and per-connection state in `Record<string, V>` signals, whose static
 * type claims every key is present. Reading through this helper states the runtime truth instead
 * of disabling `no-unnecessary-condition` at each defensive fallback. Only own keys count, so an
 * inherited name such as `constructor` is never mistaken for an entry.
 */
export function entryOf<V>(record: Readonly<Record<string, V>>, key: string): V | undefined {
  return Object.hasOwn(record, key) ? record[key] : undefined;
}
