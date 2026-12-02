/**
 * HS2-2V0XVP: the phone ticket header clamps its title to three lines and offers "Show full title".
 * The toggle belongs only to a title the clamp actually cuts; a title that fits needs no disclosure.
 *
 * This wiring measures each collapsed title heading and publishes `data-title-clipped` on its
 * disclosure. The stylesheet shows the toggle for a clipped title, or for an expanded one so it can
 * collapse again. A `ResizeObserver` follows width changes and a `MutationObserver` picks up
 * disclosures as they render and re-publishes the flag when a re-render drops it.
 */
const DISCLOSURE_SELECTOR = '[data-ticket-title-disclosure]';
const TITLE_SELECTOR = ':scope > h1';

/** Whether a clamped box hides content: more content height than it shows (sub-pixel slack ignored). */
export function titleIsClipped(box: { scrollHeight: number; clientHeight: number }): boolean {
  return box.scrollHeight > box.clientHeight + 1;
}

export interface TitleClipEnvironment {
  createResizeObserver: (callback: () => void) => Pick<ResizeObserver, 'observe' | 'unobserve' | 'disconnect'>;
  createMutationObserver: (callback: () => void) => Pick<MutationObserver, 'observe' | 'disconnect'>;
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
  const mutations = env.createMutationObserver(() => {
    if (frame !== undefined) return;
    frame = env.requestFrame(() => {
      frame = undefined;
      sync();
    });
  });
  // Structure and the disclosure's own expanded flag; `data-title-clipped` is not watched, so a
  // publish never feeds itself.
  mutations.observe(root, {
    childList: true,
    subtree: true,
    characterData: true,
    attributes: true,
    attributeFilter: ['data-title-expanded'],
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
