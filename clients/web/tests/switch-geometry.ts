import { expect, type Locator } from '@playwright/test';

/**
 * Where a Kerf Switch draws its label text and its track. `target` is the switch input
 * (`role="switch"`), which sits invisibly over the drawn track. The label text is the first text the
 * switch's root renders, measured with a Range so it is the glyphs' edge, not the label box's.
 */
export function switchGeometry(target: Locator) {
  return target.evaluate((input) => {
    const root = input.closest('[data-component="switch"]') ?? input.parentElement!;
    // A hidden-label Switch is the trailing control of a static ListItem whose label names it
    // (KF-CQYM8J, HS2-5F2DF7): the row's own label leads, and the row's content box ends at the track.
    const row =
      root.getAttribute('data-label-placement') === 'hidden'
        ? (root.closest('[data-component="list-item"]') ?? root)
        : root;
    const walker = document.createTreeWalker(row, NodeFilter.SHOW_TEXT, {
      acceptNode: (node) => (node.textContent?.trim() ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP),
    });
    const text = walker.nextNode();
    const range = document.createRange();
    if (text) range.selectNodeContents(text);
    const label = range.getBoundingClientRect(),
      track = input.getBoundingClientRect(),
      box = row.getBoundingClientRect(),
      endInset = row === root ? 0 : Number.parseFloat(getComputedStyle(row).paddingRight) || 0;
    return {
      labelLeft: label.left,
      labelRight: label.right,
      trackLeft: track.left,
      trackRight: track.right,
      trackTop: track.top,
      rowRight: box.right - endInset,
    };
  });
}

/**
 * HS2-MPWBX4: a settings switch trails its row. The label leads and the track sits after it, at the
 * end of the switch's own box, or of its ListItem row's content when the row's label names it.
 */
export async function expectTrailingSwitch(target: Locator) {
  const box = await switchGeometry(target);
  expect(box.trackLeft, `track right of label ${JSON.stringify(box)}`).toBeGreaterThan(box.labelRight);
  expect(Math.abs(box.rowRight - box.trackRight), `track at the row end ${JSON.stringify(box)}`).toBeLessThanOrEqual(2);
  return box;
}
