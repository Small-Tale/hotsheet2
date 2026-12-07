import { expect, type Locator } from '@playwright/test';

/**
 * HS2-D6T8EH: the prompt dialog is a scrollport, so a shadow painted by anything inside it near its
 * edge is clipped into square corners. The dialog paints the shadow on its own rounded box instead.
 */
export async function expectUnclippedPromptShadow(popup: Locator) {
  const frame = await popup.evaluate((dialog) => {
    const style = getComputedStyle(dialog),
      box = dialog.getBoundingClientRect(),
      clipped = [...dialog.querySelectorAll('*')].flatMap((element) => {
        const shadow = getComputedStyle(element).boxShadow,
          rect = element.getBoundingClientRect(),
          reach = 24;
        const nearEdge =
          rect.left - box.left < reach ||
          box.right - rect.right < reach ||
          rect.top - box.top < reach ||
          box.bottom - rect.bottom < reach;
        return shadow !== 'none' && nearEdge ? [`${element.tagName}.${element.className}: ${shadow}`] : [];
      });
    return { shadow: style.boxShadow, radius: style.borderTopLeftRadius, overflow: style.overflowY, clipped };
  });
  expect(frame.overflow).toBe('auto');
  expect(frame.shadow).not.toBe('none');
  expect(frame.radius).toBe('16px');
  expect(frame.clipped).toEqual([]);
}
