/**
 * Reveal a tab of a Kerf `snapTabs` strip without a short snap (HS2-R7ATJS).
 *
 * The strip snaps mandatorily to each tab's start. `scrollIntoView({ inline: 'nearest' })` asks for the
 * position that just fits the tab's end, which is not a snap position, so the browser settles on the
 * nearest snap position instead. That is often an earlier tab's start, which leaves the selected tab
 * partly or wholly clipped. Kerf keeps snap end room so every tab's start is reachable, and its own
 * controlled-selection reveal aligns the tab's start; aligning the start here lands on the same snap
 * position. A tab already wholly in view is left alone so a fit change never undoes the user's scroll.
 */

/** Visible horizontal span of a scroll container, in viewport coordinates. */
export interface StripSpan {
  left: number;
  right: number;
}

/** Whether any part of the tab lies outside the strip's visible span (half-pixel tolerance for subpixel layout). */
export function tabClippedByStrip(tab: StripSpan, strip: StripSpan): boolean {
  return tab.left < strip.left - 0.5 || tab.right > strip.right + 0.5;
}

/** Align a clipped tab's start with its strip's snap start edge; leave a wholly visible tab alone. */
export function revealSnapTab(tab: Element | null | undefined): void {
  const item = tab?.closest<HTMLElement>('[data-component="tab-bar-item"]');
  const strip = item?.parentElement;
  if (!item || !strip) return;
  const stripLeft = strip.getBoundingClientRect().left + strip.clientLeft,
    itemBox = item.getBoundingClientRect();
  if (!tabClippedByStrip(itemBox, { left: stripLeft, right: stripLeft + strip.clientWidth })) return;
  item.scrollIntoView({ block: 'nearest', inline: 'start' });
}
