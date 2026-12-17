import { expect, type Locator, type Page, test } from '@playwright/test';

import { appRequests } from './app-requests';
import { openMockedProject } from './open-mocked-project';
import { waitForSettledMotion } from './settled-motion';
import { installTerminalFixture, project } from './terminal-feedback-fixture';

// HS2-R7ATJS: a selected drawer tab is revealed whole after selection, resize and strip scroll. HS2-6CY096
// turned whole-tab snapping off, so the strip scrolls freely and a clipped tab is revealed at its nearest
// edge, never jumped to the strip start. Long synthetic names make the full-width tabs (HS2-MDJCV9)
// overflow the strip at every size below.
const terminals = [
  { id: 'build', name: 'Build watcher for the synthetic app' },
  { id: 'logs', name: 'Log tail of the synthetic service' },
  { id: 'deploy', name: 'Deploy shell for staging' },
];

async function installNames(page: Page) {
  await installTerminalFixture(page);
  // Registered after the fixture, so these answers win for the paths they match.
  await page.route(appRequests, (route) => {
    const path = new URL(route.request().url()).pathname;
    if (path.endsWith('/terminals') && route.request().method() === 'GET')
      return route.fulfill({
        json: terminals.map((terminal) => ({ ...terminal, alive: true, busy: false, cwd: project.root })),
      });
    const detail = terminals.find((terminal) => path.endsWith(`/terminals/${terminal.id}`));
    if (detail && route.request().method() === 'GET')
      return route.fulfill({
        json: { ...detail, alive: true, busy: false, cwd: project.root, scrollback: `${detail.id}\n` },
      });
    return route.fallback();
  });
}

/**
 * Whether the tab lies wholly inside its strip's visible box, with the geometry for a failure message.
 * Since Kerf beta.161 (KF-6YXHHD) the non-snap reveal measures the padded scrollport, so a revealed tab no
 * longer sits under the strip's 1 px border; the tolerance is subpixel rounding only (HS2-QT9G3F).
 */
function visibility(tab: Locator) {
  return tab.evaluate((element) => {
    const strip = element.parentElement!,
      left = strip.getBoundingClientRect().left + strip.clientLeft,
      right = left + strip.clientWidth,
      box = element.getBoundingClientRect(),
      tolerance = 0.5;
    return {
      whole: box.left >= left - tolerance && box.right <= right + tolerance,
      overflows: strip.scrollWidth > strip.clientWidth,
      tab: [Math.round(box.left - left), Math.round(box.right - left)],
      strip: Math.round(strip.clientWidth),
    };
  });
}

const wholeInOverflowingStrip = { whole: true, overflows: true };

test('HS2-R7ATJS reveals the selected drawer tab whole after selection, resize and strip scroll', async ({
  page,
  browserName,
}) => {
  await page.setViewportSize({ width: 1000, height: 900 });
  await installNames(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  const drawer = page.locator('[data-component="terminal-drawer"]'),
    tab = (id: string) => drawer.locator(`[data-tab-kind="terminal"][data-terminal-id="${id}"]`),
    last = tab('deploy'),
    // The scrolling strip is the tab items' own parent.
    strip = last.locator('xpath=..');
  await expect(drawer.locator('[data-tab-kind="terminal"]')).toHaveCount(terminals.length);
  for (const width of [1000, 1280, 1440]) {
    await page.setViewportSize({ width, height: 900 });
    // From the Project Grid, where no strip tab is selected, to the last tab.
    await drawer.getByRole('button', { name: 'Project Grid' }).click();
    await waitForSettledMotion(page);
    await last.getByRole('tab').click();
    await expect(last).toHaveAttribute('data-selected', 'true');
    await expect.poll(() => visibility(last), `${width} px grid to last tab`).toMatchObject(wholeInOverflowingStrip);
    // From one strip tab to another and back.
    await tab('build').getByRole('tab').click();
    await expect.poll(() => visibility(tab('build')), `${width} px first tab`).toMatchObject(wholeInOverflowingStrip);
    await last.getByRole('tab').click();
    await expect.poll(() => visibility(last), `${width} px first to last tab`).toMatchObject(wholeInOverflowingStrip);
  }
  // Wide to narrow and back with the last tab selected: each fit change keeps it whole.
  for (const width of [1440, 1000, 1280, 1000, 1440]) {
    await page.setViewportSize({ width, height: 900 });
    await waitForSettledMotion(page);
    await expect.poll(() => visibility(last), `${width} px after resize`).toMatchObject(wholeInOverflowingStrip);
  }
  await page.setViewportSize({ width: 1000, height: 900 });
  await expect.poll(() => visibility(last), '1000 px before strip scroll').toMatchObject(wholeInOverflowingStrip);
  await page.screenshot({ path: `target/visual-captures/hs2-r7atjs-${browserName}-1000-selected-last.png` });
  // Scroll the strip back to its start, then to its end: the last tab lands whole at the strip end.
  await strip.hover();
  await page.mouse.wheel(-2000, 0);
  await expect
    .poll(() => strip.evaluate((element) => Math.abs(element.scrollLeft)), 'strip scrolled to its start')
    .toBeLessThanOrEqual(4);
  await page.mouse.wheel(2000, 0);
  await expect
    .poll(
      () => strip.evaluate((element) => element.scrollWidth - element.clientWidth - Math.abs(element.scrollLeft)),
      'strip scrolled to its end',
    )
    .toBeLessThanOrEqual(1);
  await expect.poll(() => visibility(last), '1000 px after strip scroll').toMatchObject(wholeInOverflowingStrip);
  await page.screenshot({ path: `target/visual-captures/hs2-r7atjs-${browserName}-1000-scrolled-end.png` });
});

// HS2-6CY096: the strip has no whole-tab snapping. A scroll stays exactly where the user leaves it,
// selecting a tab already wholly in view never scrolls, and a clipped tab moves only to its nearest edge
// instead of jumping to the strip start.
test('HS2-6CY096 keeps the drawer strip where the user scrolls it and never jumps a selected tab to the start', async ({
  page,
}) => {
  await page.setViewportSize({ width: 900, height: 900 });
  await installNames(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  const drawer = page.locator('[data-component="terminal-drawer"]'),
    items = drawer.locator('[data-tab-kind="terminal"]'),
    strip = items.first().locator('xpath=..');
  await expect(items).toHaveCount(terminals.length);
  await drawer.getByRole('button', { name: 'Project Grid' }).click();
  await waitForSettledMotion(page);
  await expect(strip).not.toHaveAttribute('data-snap-tabs', /.*/);
  expect(await strip.evaluate((element) => getComputedStyle(element).scrollSnapType)).toBe('none');
  const scrollLeft = () => strip.evaluate((element) => Math.round(Math.abs(element.scrollLeft)));
  /** Resolves after a few frames, long enough for a mandatory snap to settle. */
  const frames = () =>
    page.evaluate(
      () =>
        new Promise<void>((resolve) => {
          let left = 6;
          const step = () => {
            if (--left === 0) resolve();
            else requestAnimationFrame(step);
          };
          requestAnimationFrame(step);
        }),
    );
  // A partial scroll that lands between tab starts stays exactly where the user leaves it.
  await strip.evaluate((element) => {
    element.scrollLeft = 37;
  });
  await frames();
  expect(await scrollLeft(), 'free scroll position').toBe(37);
  /** A tab the strip shows wholly, or the one its trailing edge cuts, with a point on its visible part. */
  const find = (kind: 'whole' | 'clipped') =>
    strip.evaluate((element, wanted) => {
      const left = element.getBoundingClientRect().left + element.clientLeft,
        right = left + element.clientWidth;
      for (const item of element.querySelectorAll<HTMLElement>('[data-tab-kind="terminal"]')) {
        const box = item.getBoundingClientRect(),
          whole = box.left >= left - 0.5 && box.right <= right + 0.5,
          clipped = box.left < right - 24 && box.right > right + 4;
        if (wanted === 'whole' ? whole : clipped)
          return {
            id: item.dataset.terminalId!,
            x: (box.left + Math.min(box.right, right)) / 2,
            y: box.top + box.height / 2,
          };
      }
      return undefined;
    }, kind);
  // Selecting a tab already wholly in view leaves the scroll alone.
  const whole = await find('whole');
  expect(whole, 'a wholly visible drawer tab').toBeDefined();
  await page.mouse.click(whole!.x, whole!.y);
  await expect(drawer.locator(`[data-tab-kind="terminal"][data-terminal-id="${whole!.id}"]`)).toHaveAttribute(
    'data-selected',
    'true',
  );
  await frames();
  expect(await scrollLeft(), 'selecting a visible tab does not scroll').toBe(37);
  // Selecting a tab cut by the trailing edge reveals it whole at that edge, not at the strip start.
  const clipped = await find('clipped');
  expect(clipped, 'a drawer tab cut by the trailing edge').toBeDefined();
  const pressed = drawer.locator(`[data-tab-kind="terminal"][data-terminal-id="${clipped!.id}"]`);
  await page.mouse.click(clipped!.x, clipped!.y);
  await expect(pressed).toHaveAttribute('data-selected', 'true');
  await expect.poll(() => visibility(pressed)).toMatchObject(wholeInOverflowingStrip);
  // Kerf reveals into the padded scrollport (KF-6YXHHD), so the strip's own inline-end padding stays
  // visible beside the revealed tab (HS2-QT9G3F).
  const gaps = await pressed.evaluate((element) => {
    const container = element.parentElement!,
      left = container.getBoundingClientRect().left + container.clientLeft,
      box = element.getBoundingClientRect();
    return {
      start: Math.round(box.left - left),
      end: Math.round(left + container.clientWidth - box.right),
      padding: Number.parseFloat(getComputedStyle(container).paddingRight) || 0,
    };
  });
  expect(Math.abs(gaps.end - gaps.padding), 'revealed at its nearest (trailing) padding edge').toBeLessThanOrEqual(1);
  expect(gaps.start, 'not jumped to the strip start').toBeGreaterThan(gaps.padding + 1);
});

// HS2-BS7N4T: Kerf's focus reveal once scrolled a partly hidden drawer tab away from the pointer on
// press, so the click or context menu landed on the strip. Kerf beta.158 keeps the pressed tab under
// the pointer (KF-YNJ6WK, KF-A0JF2K), so no app fallback remains (HS2-6CJJDB). The mouse presses the tab's visible part directly, without Playwright's own scroll into
// view, which would reveal the tab before the press and hide the defect.
test('HS2-BS7N4T selects or opens the menu of a partly hidden drawer tab pressed at its visible part @ci-webkit', async ({
  page,
}) => {
  // At 900 px the last tab straddles the strip's trailing edge in both Chromium and WebKit.
  await page.setViewportSize({ width: 900, height: 900 });
  await installNames(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  const drawer = page.locator('[data-component="terminal-drawer"]'),
    items = drawer.locator('[data-tab-kind="terminal"]'),
    menu = page.locator('[data-context-menu="app-tab"]');
  await expect(items).toHaveCount(terminals.length);
  // The scrolling strip is the tab items' own parent.
  const strip = items.first().locator('xpath=..');
  /** Scrolls the strip to its start and finds the tab its trailing edge cuts, with a point on its visible part. */
  const clippedTab = async () => {
    await strip.evaluate((element) => {
      element.scrollLeft = 0;
    });
    await waitForSettledMotion(page);
    await expect.poll(() => strip.evaluate((element) => Math.abs(element.scrollLeft))).toBeLessThanOrEqual(4);
    const found = await strip.evaluate((element) => {
      const right = element.getBoundingClientRect().left + element.clientLeft + element.clientWidth;
      for (const item of element.querySelectorAll<HTMLElement>('[data-tab-kind="terminal"]')) {
        const box = item.getBoundingClientRect();
        if (box.left < right - 24 && box.right > right + 4)
          return { id: item.dataset.terminalId!, x: (box.left + right) / 2, y: box.top + box.height / 2 };
      }
      return undefined;
    });
    expect(found, 'a drawer tab is cut by the strip edge').toBeDefined();
    return found!;
  };
  await drawer.getByRole('button', { name: 'Project Grid' }).click();

  // Right-click: the pressed tab's own menu opens.
  const right = await clippedTab();
  await page.mouse.click(right.x, right.y, { button: 'right' });
  // The menu host is not itself a box; its Rename item shows the menu opened.
  await expect(menu).toHaveAttribute('data-terminal-id', right.id);
  await expect(menu.locator('[data-tab-action="rename"]')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(menu).toHaveCount(0);

  // Left click: the pressed tab is selected.
  const left = await clippedTab();
  const pressed = drawer.locator(`[data-tab-kind="terminal"][data-terminal-id="${left.id}"]`);
  await expect(pressed).not.toHaveAttribute('data-selected', 'true');
  await page.mouse.click(left.x, left.y);
  await expect(pressed).toHaveAttribute('data-selected', 'true');
});
