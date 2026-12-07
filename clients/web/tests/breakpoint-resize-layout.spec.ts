import { expect, type Page, test } from '@playwright/test';

import { openDemoProject } from './mobile-project-fixture';
import { waitForSettledMotion } from './settled-motion';

/**
 * Crossing the app's 1024px phone breakpoint and back restores the desktop layout as it was, in the
 * shipped shell with synthetic demo tickets (no customer content).
 */

type Box = { x: number; width: number };
type RailState = { rail: Box; content: Box; motion: string | null } | null;

/** Each side rail's own box, its sliding content box, and its Workbench collapse motion. */
function rails(page: Page) {
  return page.evaluate(() => {
    const read = (id: string): RailState => {
      const rail = document.getElementById(id);
      const content = rail?.querySelector(':scope > .kui-workbench__panel-content');
      if (!rail || !content) return null;
      const box = (element: Element) => {
        const { x, width } = element.getBoundingClientRect();
        return { x: Math.round(x), width: Math.round(width) };
      };
      return { rail: box(rail), content: box(content), motion: rail.getAttribute('data-collapse-motion') };
    };
    return { left: read('app-left-rail'), right: read('app-right-rail') };
  });
}

/** Count the rail content transitions that start from now on, by panel id. */
async function watchRailTransitions(page: Page) {
  await page.evaluate(() => {
    const seen: string[] = [];
    (window as unknown as { hs2RailTransitions: string[] }).hs2RailTransitions = seen;
    document.addEventListener('transitionrun', (event) => {
      const target = event.target as Element;
      if (!target.classList.contains('kui-workbench__panel-content')) return;
      const rail = target.closest('#app-left-rail, #app-right-rail');
      if (rail) seen.push(`${rail.id}:${event.propertyName}`);
    });
  });
  return () => page.evaluate(() => [...(window as unknown as { hs2RailTransitions: string[] }).hs2RailTransitions]);
}

/** Wait until two more frames have rendered, so a rail restore scheduled for the next frame has applied. */
function twoFrames(page: Page) {
  return page.evaluate(
    () =>
      new Promise<void>((resolve) => {
        requestAnimationFrame(() =>
          requestAnimationFrame(() => {
            resolve();
          }),
        );
      }),
  );
}

/** The page does not scroll sideways, and no shown rail or the work area reaches past the right edge. */
function overflowingRightEdge(page: Page) {
  return page.evaluate(() => {
    const regions = [
      document.getElementById('app-left-rail'),
      document.getElementById('app-right-rail'),
      document.querySelector('.app-shell__work-area'),
    ].filter((element): element is Element => element !== null && element.getAttribute('data-collapsed') !== 'true');
    return [
      ...(document.documentElement.scrollWidth > window.innerWidth ? ['document'] : []),
      ...regions
        .filter((element) => element.getBoundingClientRect().right > window.innerWidth + 0.5)
        .map((element) => element.id || element.className),
    ];
  });
}

for (const widths of [
  [1280, 390, 1280],
  [1440, 1024, 390, 1440],
] as const) {
  test(`HS2-WKFVZ7 HS2-HA9RRG restores both rails without motion across ${widths.join(' → ')}`, async ({
    page,
  }, testInfo) => {
    const shell = page.locator('[data-component="app-shell"]');
    await page.setViewportSize({ width: widths[0], height: 844 });
    await openDemoProject(page, false, 3);
    await page.locator('[data-action="select-ticket-row"]').first().click();
    await expect(page.locator('#app-right-rail')).toHaveAttribute('data-collapsed', 'false');
    await expect.poll(async () => (await rails(page)).left?.content.x).toBe(0);
    const initial = await rails(page);
    expect(initial.left?.motion).toBe('slide');
    const transitions = await watchRailTransitions(page);

    for (const width of widths.slice(1)) {
      await page.setViewportSize({ width, height: 844 });
      await expect(shell).toHaveAttribute('data-mobile', String(width < 1024));
      await twoFrames(page);
      const now = await rails(page);
      if (width < 1024) {
        // The phone: the sidebar is a closed overlay at once, never sliding out over the column, and
        // the right rail gives way to the navigation stack (HS2-AZTESX).
        expect(now.left?.content.x).toBe(-(now.left?.content.width ?? 0));
        expect(now.right).toBeNull();
      } else {
        // Desktop again: both rails are back at their resting geometry on the frame they return.
        expect(now.left?.content).toEqual(initial.left?.content);
        if (width === widths[0]) expect(now.right?.content).toEqual(initial.right?.content);
        else expect(now.right?.content.x).toBe((now.right?.rail.x ?? 0) + 1);
      }
      expect(await overflowingRightEdge(page)).toEqual([]);
      await page.screenshot({ path: testInfo.outputPath(`hs2-wkfvz7-${width}.png`) });
    }
    expect(await transitions()).toEqual([]);

    // The person's own Hide and Show keep the slide once the crossing has settled.
    await expect(page.locator('#app-left-rail')).toHaveAttribute('data-collapse-motion', 'slide');
    await page.getByRole('button', { name: 'Hide Project Sidebar' }).click();
    await expect(page.locator('#app-left-rail')).toHaveAttribute('data-collapsed', 'true');
    await expect.poll(transitions).toContain('app-left-rail:transform');
    await page.getByRole('button', { name: 'Show Project Sidebar' }).click();
    await expect.poll(async () => (await rails(page)).left?.content.x).toBe(0);
  });
}

test('HS2-5DQAE5 keeps the Code Review inspector inside the viewport across desktop → phone → desktop', async ({
  page,
}, testInfo) => {
  const shell = page.locator('[data-component="app-shell"]');
  const rightRail = page.locator('#app-right-rail');
  const codeReview = rightRail.getByRole('tab', { name: 'Code Review' });
  await page.setViewportSize({ width: 1280, height: 720 });
  await openDemoProject(page);
  // The demo fixture serves HS2-M1's detail, so its inspector finishes loading.
  const row = page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-M1"]');
  await row.click();
  await expect(rightRail).toHaveAttribute('data-collapsed', 'false');
  await codeReview.click();
  await expect(codeReview).toHaveAttribute('aria-selected', 'true');
  const initial = await rails(page);

  await page.setViewportSize({ width: 390, height: 844 });
  await expect(shell).toHaveAttribute('data-mobile', 'true');
  await twoFrames(page);
  // The phone has no right rail to clip: its surfaces push onto the navigation stack (HS2-AZTESX).
  await expect(rightRail).toHaveCount(0);
  await expect(row).toHaveAttribute('aria-selected', 'true');
  expect(await overflowingRightEdge(page)).toEqual([]);
  await page.screenshot({ path: testInfo.outputPath('hs2-5dqae5-390.png') });

  await page.setViewportSize({ width: 1280, height: 720 });
  await expect(shell).toHaveAttribute('data-mobile', 'false');
  await twoFrames(page);
  expect((await rails(page)).right).toEqual(initial.right);
  await expect(codeReview).toHaveAttribute('aria-selected', 'true');
  expect(await overflowingRightEdge(page)).toEqual([]);
  await page.screenshot({ path: testInfo.outputPath('hs2-5dqae5-1280-return.png') });
});

test('HS2-XQN8Q2 keeps the toast dismiss control inside its surface across wide → medium → narrow → wide', async ({
  page,
}, testInfo) => {
  // Keep the toast up while the viewport changes: stretch only its reading-time timer.
  await page.addInitScript(() => {
    const original = window.setTimeout.bind(window);
    window.setTimeout = ((handler: TimerHandler, delay?: number, ...rest: unknown[]) =>
      original(
        handler,
        new Error().stack?.includes('toast-lifetime') ? 600_000 : delay,
        ...rest,
      )) as typeof window.setTimeout;
  });
  await page.setViewportSize({ width: 2048, height: 1128 });
  await openDemoProject(page);
  // The reader is a modal dialog, so the toast stack is hosted inside it (HS2-M2G31B).
  await page.locator('[data-component="summary-row"][data-ticket-slug="HS2-M1"]').dblclick();
  const reader = page.locator('dialog[data-reader-dialog][open]');
  await reader.getByRole('button', { name: 'Copy ticket number HS2-M1' }).first().click();
  const toast = page.locator('wa-toast-item:has(.app-toast)');
  await expect(toast).toBeVisible();
  for (const [width, height] of [
    [2048, 1128],
    [1100, 900],
    [390, 844],
    [2048, 1128],
  ] as const) {
    await page.setViewportSize({ width, height });
    await twoFrames(page);
    await waitForSettledMotion(page);
    const geometry = await toast.evaluate((item) => {
      const box = (element: Element | null | undefined) => {
        if (!element) return null;
        const { left, right } = element.getBoundingClientRect();
        return { left, right };
      };
      return {
        viewport: window.innerWidth,
        item: box(item),
        button: box(item.shadowRoot?.querySelector('[part~="close-button"]')),
        icon: box(item.shadowRoot?.querySelector('[part~="close-icon"]')),
      };
    });
    expect(geometry.item && geometry.button && geometry.icon).toBeTruthy();
    const { item, button, icon } = geometry as Record<'item' | 'button' | 'icon', { left: number; right: number }>;
    expect(item.left).toBeGreaterThanOrEqual(0);
    expect(item.right).toBeLessThanOrEqual(geometry.viewport);
    expect(button.left).toBeGreaterThanOrEqual(item.left);
    expect(button.right).toBeLessThanOrEqual(item.right);
    // The glyph keeps a clear inset from the surface's trailing edge.
    expect(item.right - icon.right).toBeGreaterThanOrEqual(8);
    await page.screenshot({ path: testInfo.outputPath(`hs2-xqn8q2-${width}.png`) });
  }
  await toast.locator('[part~="close-button"]').click();
  await expect(toast).toHaveCount(0);
});

// HS2-BW5NJ1: the phone reader's Pane opts into Kerf's block-end scroll clearance, so its footer
// (provider and "Updated … ago") comes to rest above the floating restore control once the reader
// is scrolled to its end, whether the reader opened at phone width or was pushed by a resize down.
for (const resized of [false, true] as const)
  test(`HS2-BW5NJ1 the phone reader footer scrolls clear of the restore control when ${resized ? 'pushed by 2048 → 1100 → 390' : 'opened at 390'}`, async ({
    page,
  }, testInfo) => {
    await page.setViewportSize(resized ? { width: 2048, height: 1128 } : { width: 390, height: 844 });
    await openDemoProject(page);
    await page.locator('[data-component="summary-row"][data-ticket-slug="HS2-M1"]').dblclick();
    if (resized)
      for (const [width, height] of [
        [1100, 900],
        [390, 844],
      ] as const) {
        await page.setViewportSize({ width, height });
        await twoFrames(page);
        await waitForSettledMotion(page);
      }
    const reader = page.locator('[data-component="ticket-reader"]');
    const footer = reader.getByText(/^Updated /);
    const restore = page.getByRole('button', { name: 'Show Terminal Drawer' });
    await expect(footer).toBeVisible();
    await expect(restore).toBeVisible();
    // The reader is the pushed phone view, not the desktop modal reader.
    await expect(page.locator('dialog[data-reader-dialog][open]')).toHaveCount(0);
    // Content scrolls beneath the floating control (Kerf scroll clearance); scroll the reader's own
    // scroll owner to its end, where the last content comes to rest clear of the control.
    const scrolled = await footer.evaluate((node) => {
      let scroller = node.parentElement;
      while (
        scroller &&
        !(/(auto|scroll)/.test(getComputedStyle(scroller).overflowY) && scroller.scrollHeight > scroller.clientHeight)
      )
        scroller = scroller.parentElement;
      if (!scroller) return 0;
      scroller.scrollTop = scroller.scrollHeight;
      return scroller.scrollTop;
    });
    expect(scrolled).toBeGreaterThan(0);
    await twoFrames(page);
    await waitForSettledMotion(page);
    const [text, control] = await Promise.all([footer.boundingBox(), restore.boundingBox()]);
    expect(text!.y + text!.height).toBeLessThanOrEqual(control!.y);
    expect(text!.y + text!.height).toBeLessThanOrEqual(844);
    await page.screenshot({ path: testInfo.outputPath(`hs2-bw5nj1-${resized ? 'resized' : 'direct'}-390.png`) });
  });
