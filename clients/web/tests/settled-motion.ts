import type { Page } from '@playwright/test';

/**
 * Wait until every finite animation and transition on the page has stopped running, including
 * those inside shadow roots (HS2-D7QM9D). A Kerf/Web Awesome dialog fades its panel in with an
 * animation on the `dialog` inside the `wa-dialog` shadow root; `document.getAnimations()` and the
 * host's `getAnimations({ subtree: true })` do not report it, so a capture gated on those alone can
 * catch the panel half transparent, with the inspector or list painting through it. Infinite
 * animations (spinners, busy bars) never settle and are ignored.
 */
export async function waitForSettledMotion(page: Page): Promise<void> {
  await page.waitForFunction(() => {
    const roots: Array<Document | ShadowRoot> = [document];
    for (let index = 0; index < roots.length; index += 1)
      for (const element of roots[index]!.querySelectorAll('*')) if (element.shadowRoot) roots.push(element.shadowRoot);
    return roots
      .flatMap((root) => root.getAnimations())
      .every(
        (animation) => animation.playState !== 'running' || animation.effect?.getComputedTiming().endTime === Infinity,
      );
  });
}
