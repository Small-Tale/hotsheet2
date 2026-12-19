/**
 * HS2-2V0XVP: the phone ticket header clamps its title to three lines and offers "Show full title".
 * The toggle belongs only to a title the clamp actually cuts; a title that fits needs no disclosure.
 *
 * This wiring measures each collapsed title heading and publishes `data-title-clipped` on its
 * disclosure. The stylesheet shows the toggle for a clipped title, or for an expanded one so it can
 * collapse again. A `ResizeObserver` follows width changes and a `MutationObserver` picks up
 * disclosures as they render and re-publishes the flag when a re-render drops it.
 *
 * HS2-8R0NV7: the observer watches the whole app, so it only schedules a measurement for records
 * that can change a disclosure (see `mutationAffectsTitleDisclosure`). Streamed chat chunks and
 * editor typing elsewhere in the page cost a record check, not a query and layout read per title.
 *
 * HS2-9NPDMF: each publish is also recorded by ticket key and presentation, and the inspector
 * template emits the recorded flag, so a render pass keeps it rather than dropping it for a
 * republish in a later frame.
 */
import { isTitlePresentation, recordTicketTitleClip } from '../ticket-title-disclosure';

const DISCLOSURE_SELECTOR = '[data-ticket-title-disclosure]';
const TITLE_SELECTOR = ':scope > h1';

/** Whether a clamped box hides content: more content height than it shows (sub-pixel slack ignored). */
export function titleIsClipped(box: { scrollHeight: number; clientHeight: number }): boolean {
  return box.scrollHeight > box.clientHeight + 1;
}

/** The part of a `MutationRecord` the filter reads. */
export type TitleClipMutation = Pick<
  MutationRecord,
  'type' | 'target' | 'addedNodes' | 'removedNodes' | 'attributeName'
>;

function isElement(node: Node): node is Element {
  return node.nodeType === 1;
}

/** Whether `node` is a disclosure or holds one in its subtree (removed subtrees are still searchable). */
function holdsDisclosure(node: Node): boolean {
  return isElement(node) && (node.matches(DISCLOSURE_SELECTOR) || node.querySelector(DISCLOSURE_SELECTOR) !== null);
}

/**
 * HS2-8R0NV7: whether a mutation can change what a title disclosure shows or its published flag.
 * It counts when its target is, or sits inside, a disclosure (heading text, re-render, the expanded
 * flag, or a re-render dropping `data-title-clipped`), or when it adds or removes a disclosure.
 * Setting `data-title-clipped` is the wiring's own write and never counts, so a publish cannot feed
 * itself. Anything else, such as a streamed chat chunk, cannot affect a title.
 */
export function mutationAffectsTitleDisclosure(record: TitleClipMutation): boolean {
  if (record.type === 'attributes') {
    const target = record.target;
    if (!isElement(target) || !target.matches(DISCLOSURE_SELECTOR)) return false;
    return record.attributeName !== 'data-title-clipped' || !target.hasAttribute('data-title-clipped');
  }
  const host = isElement(record.target) ? record.target : record.target.parentElement;
  if (host?.closest(DISCLOSURE_SELECTOR)) return true;
  if (record.type !== 'childList') return false;
  for (const node of Array.from(record.addedNodes)) if (holdsDisclosure(node)) return true;
  for (const node of Array.from(record.removedNodes)) if (holdsDisclosure(node)) return true;
  return false;
}

export interface TitleClipEnvironment {
  createResizeObserver: (callback: () => void) => Pick<ResizeObserver, 'observe' | 'unobserve' | 'disconnect'>;
  createMutationObserver: (
    callback: (records: readonly TitleClipMutation[]) => void,
  ) => Pick<MutationObserver, 'observe' | 'disconnect'>;
  requestFrame: (callback: () => void) => number;
  cancelFrame: (handle: number) => void;
}

const browserEnvironment: TitleClipEnvironment = {
  createResizeObserver: (callback) => new ResizeObserver(callback),
  createMutationObserver: (callback) => new MutationObserver(callback),
  requestFrame: (callback) => requestAnimationFrame(callback),
  cancelFrame: (handle) => {
    cancelAnimationFrame(handle);
  },
};

/** Wire every title disclosure under `root`; the disposer stops observing and removes the flags. */
export function wireTicketTitleClip(root: HTMLElement, environment?: TitleClipEnvironment): () => void {
  if (!environment && (typeof ResizeObserver === 'undefined' || typeof MutationObserver === 'undefined'))
    return () => {};
  const env = environment ?? browserEnvironment;
  const observed = new Set<Element>();
  const flagged = new Set<HTMLElement>();
  const disclosures = () => Array.from(root.querySelectorAll<HTMLElement>(DISCLOSURE_SELECTOR));
  const publish = (disclosure: HTMLElement) => {
    // An expanded title shows everything, so its last collapsed measurement stands.
    if (disclosure.dataset.titleExpanded === 'true' && disclosure.dataset.titleClipped !== undefined) return;
    const title = disclosure.querySelector<HTMLElement>(TITLE_SELECTOR);
    const clipped = String(title ? titleIsClipped(title) : false);
    flagged.add(disclosure);
    const ticketKey = disclosure.dataset.ticketKey ?? disclosure.dataset.ticketSlug;
    const { presentation } = disclosure.dataset;
    if (ticketKey && isTitlePresentation(presentation))
      recordTicketTitleClip(ticketKey, presentation, clipped === 'true');
    if (disclosure.dataset.titleClipped !== clipped) disclosure.dataset.titleClipped = clipped;
  };
  const resize = env.createResizeObserver(() => {
    for (const disclosure of disclosures()) publish(disclosure);
  });
  const sync = () => {
    const titles = new Set<Element>();
    for (const disclosure of disclosures()) {
      const title = disclosure.querySelector(TITLE_SELECTOR);
      if (title) titles.add(title);
      publish(disclosure);
    }
    for (const title of observed)
      if (!titles.has(title)) {
        resize.unobserve(title);
        observed.delete(title);
      }
    for (const title of titles)
      if (!observed.has(title)) {
        resize.observe(title);
        observed.add(title);
      }
    for (const disclosure of flagged) if (!disclosure.isConnected) flagged.delete(disclosure);
  };
  let frame: number | undefined;
  const mutations = env.createMutationObserver((records) => {
    if (frame !== undefined || !records.some(mutationAffectsTitleDisclosure)) return;
    frame = env.requestFrame(() => {
      frame = undefined;
      sync();
    });
  });
  // Structure, the disclosure's own expanded flag, and the published flag so a re-render that drops
  // it is noticed; the filter ignores the wiring's own writes, so a publish never feeds itself.
  mutations.observe(root, {
    childList: true,
    subtree: true,
    characterData: true,
    attributes: true,
    attributeFilter: ['data-title-expanded', 'data-title-clipped'],
  });
  sync();
  return () => {
    if (frame !== undefined) env.cancelFrame(frame);
    mutations.disconnect();
    resize.disconnect();
    observed.clear();
    for (const disclosure of flagged) delete disclosure.dataset.titleClipped;
    flagged.clear();
  };
}
