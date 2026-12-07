import { expect, type Locator } from '@playwright/test';

/**
 * Where a Kerf Switch draws its label text and its track. `target` is the switch input
 * (`role="switch"`), which sits invisibly over the drawn track. The label text is the first text the
 * switch's root renders, measured with a Range so it is the glyphs' edge, not the label box's.
 */
export function switchGeometry(target: Locator) {
  return target.evaluate((input) => {
    const root = input.closest('[data-component="switch"]') ?? input.parentElement!;
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
      acceptNode: (node) => (node.textContent?.trim() ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP),
    });
    const text = walker.nextNode();
    const range = document.createRange();
    if (text) range.selectNodeContents(text);
    const label = range.getBoundingClientRect(),
      track = input.getBoundingClientRect(),
      row = root.getBoundingClientRect();
    return {
      labelLeft: label.left,
      labelRight: label.right,
      trackLeft: track.left,
      trackRight: track.right,
      trackTop: track.top,
      rowRight: row.right,
    };
  });
}

/**
 * HS2-MPWBX4: a settings switch trails its row. The label leads and the track sits after it, at the
 * end of the switch's own box.
 */
export async function expectTrailingSwitch(target: Locator) {
  const box = await switchGeometry(target);
  expect(box.trackLeft, `track right of label ${JSON.stringify(box)}`).toBeGreaterThan(box.labelRight);
  expect(Math.abs(box.rowRight - box.trackRight), `track at the row end ${JSON.stringify(box)}`).toBeLessThanOrEqual(2);
  return box;
}
