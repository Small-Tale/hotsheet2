/**
 * Reveal a clipped tab of a Kerf `TabBar` strip with the smallest scroll (HS2-6CY096).
 *
 * The project and terminal drawer strips scroll freely; they no longer snap to tab starts
 * (HS2-6CY096 retired HS2-R7ATJS's snap-start reveal). A clipped tab is scrolled only as far as its
 * nearest edge, so it never jumps to the strip start. A tab already wholly in view is left alone so a
 * fit change never undoes the user's scroll.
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

/** Scroll a clipped tab just into view at its nearest edge; leave a wholly visible tab alone. */
export function revealClippedTab(tab: Element | null | undefined): void {
  const item = tab?.closest<HTMLElement>('[data-component="tab-bar-item"]');
  const strip = item?.parentElement;
  if (!item || !strip) return;
  const stripLeft = strip.getBoundingClientRect().left + strip.clientLeft,
    itemBox = item.getBoundingClientRect();
  if (!tabClippedByStrip(itemBox, { left: stripLeft, right: stripLeft + strip.clientWidth })) return;
  item.scrollIntoView({ block: 'nearest', inline: 'nearest' });
}
