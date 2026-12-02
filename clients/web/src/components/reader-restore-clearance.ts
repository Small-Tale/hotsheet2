/**
 * HS2-7D85SD: keep the phone ticket reader's last actions clear of the terminal drawer's restore control.
 *
 * With the drawer collapsed, the Workbench restore corner floats the app's Terminal Drawer Controls
 * toolbar over the bottom-end of the work area. In the phone NavStack the ticket reader's Pane content
 * scrolls beneath that corner, so its last actions, such as a feedback response's Respond button,
 * could rest under the toolbar, and a control focused there stayed covered.
 *
 * The reader's NavStack view opts its Pane into `scrollClearance="block-end"`. This wiring measures how
 * far the toolbar covers the block end of the scrollport the reader column scrolls in and publishes it
 * on the app shell as Kerf's inherited `--kui-scroll-clearance-block-end` context, the same contract
 * the drawer chat's floating composer uses (`embedded-composer-clearance.ts`). The Pane adds it to its
 * block padding and `scroll-padding`: content still scrolls beneath the toolbar, while its last item and
 * anything focused or scrolled into view rest above it. Only Panes that opt in read the context.
 *
 * Interim until Kerf's Workbench restore corner publishes this clearance itself (KF-9ZG865).
 */
export const RESTORE_CLEARANCE_PROPERTY = '--kui-scroll-clearance-block-end';

const SHELL_SELECTOR = '.app-shell';
const COLUMN_SELECTOR = '.ticket-inspector-panel--reader';
// The app's wrapper renders no box of its own; the toolbar inside it is what covers the content.
const CONTROL_SELECTOR = '.app-shell__restore-control-theme [role="toolbar"]';

export interface ClearanceBox {
  readonly top: number;
  readonly bottom: number;
  readonly left: number;
  readonly right: number;
}

/**
 * The block-end clearance a scrollport needs: how far a control's top edge reaches above its bottom,
 * when the two overlap sideways. An absent control, or one beside or outside the scrollport, needs none.
 */
export function restoreClearance(scrollport: ClearanceBox | undefined, control: ClearanceBox | undefined): number {
  if (!scrollport || !control || control.bottom <= control.top || control.right <= control.left) return 0;
  if (control.right <= scrollport.left || control.left >= scrollport.right) return 0;
  if (control.top >= scrollport.bottom || control.bottom <= scrollport.top) return 0;
  return Math.ceil(scrollport.bottom - control.top);
}

export interface RestoreClearanceEnvironment {
  createResizeObserver: (callback: () => void) => Pick<ResizeObserver, 'observe' | 'unobserve' | 'disconnect'>;
  createMutationObserver: (callback: () => void) => Pick<MutationObserver, 'observe' | 'disconnect'>;
  requestFrame: (callback: () => void) => number;
  cancelFrame: (handle: number) => void;
  /** The element a column scrolls in: its nearest scrolling ancestor, or itself. */
  scrollportOf: (column: HTMLElement) => Element;
}

const browserEnvironment: RestoreClearanceEnvironment = {
  createResizeObserver: (callback) => new ResizeObserver(callback),
  createMutationObserver: (callback) => new MutationObserver(callback),
  requestFrame: (callback) => requestAnimationFrame(callback),
  cancelFrame: (handle) => {
    cancelAnimationFrame(handle);
  },
  scrollportOf: (column) => {
    for (let node = column.parentElement; node; node = node.parentElement) {
      const overflow = getComputedStyle(node).overflowY;
      if (overflow === 'auto' || overflow === 'scroll') return node;
    }
    return column;
  },
};

/** Wire the app shell under `root`; the disposer stops observing and removes the clearance. */
export function wireReaderRestoreClearance(root: HTMLElement, environment?: RestoreClearanceEnvironment): () => void {
  if (!environment && (typeof ResizeObserver === 'undefined' || typeof MutationObserver === 'undefined'))
    return () => {};
  const env = environment ?? browserEnvironment;
  const observed = new Set<Element>();
  let published: HTMLElement | undefined;
  /** The phone reader's scrollport; a reader in the desktop dialog sits in the top layer, above the toolbar. */
  const scrollport = () => {
    const column = Array.from(root.querySelectorAll<HTMLElement>(COLUMN_SELECTOR)).find(
      (candidate) => !candidate.closest('dialog'),
    );
    return column ? env.scrollportOf(column) : undefined;
  };
  const control = () => root.querySelector<HTMLElement>(CONTROL_SELECTOR) ?? undefined;
  const publish = () => {
    const shell = root.querySelector<HTMLElement>(SHELL_SELECTOR) ?? undefined;
    if (published && published !== shell) published.style.removeProperty(RESTORE_CLEARANCE_PROPERTY);
    published = shell;
    if (!shell) return;
    // Kerf hides the toolbar while a side overlay covers its region; the overlay covers the reader
    // too, so the clearance stays and is already right when the overlay closes.
    const value = `${restoreClearance(scrollport()?.getBoundingClientRect(), control()?.getBoundingClientRect())}px`;
    if (shell.style.getPropertyValue(RESTORE_CLEARANCE_PROPERTY) !== value)
      shell.style.setProperty(RESTORE_CLEARANCE_PROPERTY, value);
  };
  const resize = env.createResizeObserver(publish);
  const sync = () => {
    const targets = new Set<Element>();
    const port = scrollport(),
      shown = control();
    if (port) targets.add(port);
    if (shown) targets.add(shown);
    for (const target of observed)
      if (!targets.has(target)) {
        resize.unobserve(target);
        observed.delete(target);
      }
    for (const target of targets)
      if (!observed.has(target)) {
        resize.observe(target);
        observed.add(target);
      }
    publish();
  };
  let frame: number | undefined;
  const mutations = env.createMutationObserver(() => {
    if (frame !== undefined) return;
    frame = env.requestFrame(() => {
      frame = undefined;
      sync();
    });
  });
  // Structure (the reader or the control rendering), and a re-render that rewrites the shell's
  // `style`; an unchanged value is never rewritten, so a publish settles after one more frame.
  mutations.observe(root, { childList: true, subtree: true, attributes: true, attributeFilter: ['style'] });
  sync();
  return () => {
    if (frame !== undefined) env.cancelFrame(frame);
    mutations.disconnect();
    resize.disconnect();
    observed.clear();
    published?.style.removeProperty(RESTORE_CLEARANCE_PROPERTY);
    published = undefined;
  };
}
