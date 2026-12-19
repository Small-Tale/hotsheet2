/**
 * HS2-SZ8J5G: `noUncheckedIndexedAccess` types every indexed read as possibly `undefined`. Unit and
 * Playwright tests read fixture rows, recorded calls and captured events by index, where a missing
 * entry means the behavior under test did not happen. `defined` turns that case into a failing
 * test with a readable message instead of a non-null assertion or a later `TypeError`.
 *
 * Product code handles missing entries itself (early return, `?.`, defaults); this helper is for
 * tests and their fixtures only.
 */
export function defined<T>(value: T | undefined, what = 'value'): T {
  if (value === undefined) throw new Error(`Expected ${what} to be defined`);
  return value;
}
