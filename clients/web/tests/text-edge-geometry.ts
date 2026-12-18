import { expect, type Locator } from '@playwright/test';

/** The left edge of the glyphs of the first text an element renders, measured with a Range, not its box. */
export function textLeft(target: Locator) {
  return target.evaluate((element) => {
    const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT, {
      acceptNode: (node) => (node.textContent?.trim() ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_SKIP),
    });
    const text = walker.nextNode();
    if (!text) return Number.NaN;
    const range = document.createRange();
    range.selectNodeContents(text);
    return range.getBoundingClientRect().left;
  });
}

/**
 * HS2-R9EDXN: an inline settings message starts on the same text edge as its section heading.
 * Retried until a resized layout settles.
 */
export async function expectOnTextEdge(message: Locator, heading: Locator) {
  await expect(async () => {
    const [messageLeft, headingLeft] = await Promise.all([textLeft(message), textLeft(heading)]);
    expect(Math.abs(messageLeft - headingLeft), `message ${messageLeft} vs heading ${headingLeft}`).toBeLessThanOrEqual(
      1,
    );
  }).toPass({ timeout: 5_000 });
}
