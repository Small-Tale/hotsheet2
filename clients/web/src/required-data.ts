/**
 * Required data attributes on delegated action hosts (HS2-YASXJT, from HS2-BMENC8).
 *
 * A delegated handler often reads an id from the element its selector matched, such as
 * `data-item-id` on a run-command button. The selector does not guarantee that attribute, so a
 * `dataset.itemId!` assertion would pass `undefined` on to the handler when a control is rendered
 * without it. `requireData` states the contract instead: it returns the value, or throws a
 * {@link MissingDataAttributeError} that names the attribute. An empty value counts as missing,
 * since every caller reads an id or an action name. Reads whose absence is a normal case stay
 * plain optional `dataset` reads.
 */

/** A delegated action host lacks a data attribute its handler requires. */
export class MissingDataAttributeError extends Error {
  override readonly name = 'MissingDataAttributeError';

  constructor(
    /** The `dataset` key, such as `itemId`. */
    readonly key: string,
    /** The `data-*` attribute name, such as `data-item-id`. */
    readonly attribute: string,
  ) {
    super(`Required ${attribute} attribute is missing or empty.`);
  }
}

/** The `data-*` attribute name for a `dataset` key: `itemId` is `data-item-id`. */
export function dataAttributeName(key: string): string {
  return `data-${key.replace(/[A-Z]/gu, (letter) => `-${letter.toLowerCase()}`)}`;
}

/**
 * The non-empty value of `element`'s `data-*` attribute for the `dataset` key `key`. Throws a
 * {@link MissingDataAttributeError} when the element is absent (a `closest()` that found no host),
 * has no `dataset`, or lacks the attribute or has it empty.
 */
export function requireData(element: Element | null | undefined, key: string): string {
  // Read `dataset` structurally: unit tests drive delegated handlers with plain element fakes
  // in Node, where `HTMLElement` and `SVGElement` are not defined.
  const { dataset } = (element ?? {}) as Partial<HTMLOrSVGElement>;
  const value = dataset?.[key];
  if (value === undefined || value === '') throw new MissingDataAttributeError(key, dataAttributeName(key));
  return value;
}
