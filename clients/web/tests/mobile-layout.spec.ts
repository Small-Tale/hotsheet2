import { expect, type Locator, type Page, test } from '@playwright/test';

import { HOST_CPU_TOPIC } from '../src/host-channel-feed';
import type { HostCpuFrame } from '../src/host-cpu-feed';
import { isRecord, tryParseJson } from '../src/json-value';
import { REALTIME_PROTOCOL } from '../src/realtime-protocol';
import { TERMINAL_DRAWER_RESIZE_END_EVENT } from '../src/terminal-viewport';
import { defined } from '../src/test-defined';
import { appRequests } from './app-requests';
import { activateKeepingFocus, appCommandModifier, focusTabKey } from './engine-input';
import { routeAllFeaturesOn } from './feature-areas-route';
import { mockHostChannel } from './host-channel-fixture';
import { capabilities, DEFAULT_TERMINALS, openDemoProject, project, ticket } from './mobile-project-fixture';
import { expectDroppedPhoneInspector } from './phone-stack';
import { mockProjectChannels } from './project-channels-fixture';
import { expectProjectSidebarLayout, showProjectSidebarAt } from './project-sidebar-layout';
import { waitForSettledMotion } from './settled-motion';
import { resizeToLayout } from './viewport-layout';

/** The pixel size a PNG capture records in its IHDR header. */
const pngSize = (png: Buffer) => ({ width: png.readUInt32BE(16), height: png.readUInt32BE(20) });

type ToastEntranceWindow = Window & {
  __toastEntrance: Promise<{ top: number; viewportHeight: number; coversTop: boolean }[]>;
};

async function observeToastEntrance(page: Page) {
  await page.evaluate(() => {
    (window as unknown as ToastEntranceWindow).__toastEntrance = new Promise((resolve) => {
      const observer = new MutationObserver(() => {
        const item = document.querySelector('[data-app-toast]');
        if (!item) return;
        observer.disconnect();
        const samples: { top: number; viewportHeight: number; coversTop: boolean }[] = [];
        const sample = () => {
          if (item.isConnected) {
            samples.push({
              top: item.getBoundingClientRect().top,
              viewportHeight: window.innerHeight,
              coversTop: Boolean(document.elementFromPoint(window.innerWidth - 40, 5)?.closest('[data-app-toast]')),
            });
          }
          if (samples.length === 20) resolve(samples);
          else requestAnimationFrame(sample);
        };
        requestAnimationFrame(sample);
      });
      observer.observe(document.body, { childList: true, subtree: true });
    });
  });
}

async function expectToastEntranceAtBottom(page: Page) {
  const samples = await page.evaluate(() => (window as unknown as ToastEntranceWindow).__toastEntrance);
  expect(samples).toHaveLength(20);
  expect(samples.every(({ top, viewportHeight, coversTop }) => top > viewportHeight * 0.65 && !coversTop)).toBe(true);
}

// Mobile single-column layout with overlay sidebars (HS2-ZK51WP): below the desktop size floor the
// project sidebar and ticket inspector overlay the single main column, only one is open at a time,
// and a click-away scrim dismisses whichever is open.

test('keeps a long title readable at the real phone list width (HS2-KWPCFP)', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const title = 'Improve search results when several filters change together';
  await openDemoProject(page, false, 1, DEFAULT_TERMINALS, title);
  const row = page.locator('[data-component="summary-row"][data-ticket-slug="HS2-M1"]');
  await expect(row).toBeVisible();
  const metrics = await row.locator('.ticket-list-row__identity').evaluate((node) => {
    const strong = node.querySelector('strong')!;
    const clip = node.getBoundingClientRect();
    const range = document.createRange();
    let visibleTitleCharacters = 0;
    for (let index = 0; index < strong.textContent.length; index += 1) {
      range.setStart(strong.firstChild!, index);
      range.setEnd(strong.firstChild!, index + 1);
      if ([...range.getClientRects()].some((rect) => rect.top >= clip.top && rect.bottom <= clip.bottom + 1)) {
        visibleTitleCharacters += 1;
      }
    }
    return {
      width: node.closest('.ticket-list-row')!.getBoundingClientRect().width,
      visibleTitleCharacters,
      overflow: document.documentElement.scrollWidth - window.innerWidth,
    };
  });
  expect(metrics.width).toBeGreaterThan(300);
  expect(metrics.visibleTitleCharacters).toBeGreaterThanOrEqual(12);
  expect(metrics.overflow).toBeLessThanOrEqual(0);
  await row.screenshot({ path: test.info().outputPath('phone-list-long-title-390.png') });
});

test('shows the shared title clamp in real list and column views (HS2-PQGMWX)', async ({ page }) => {
  const title = 'Real conflict outcome with a long title that has to wrap at narrow widths';
  await page.setViewportSize({ width: 1440, height: 900 });
  await openDemoProject(page, false, 1, DEFAULT_TERMINALS, title);
  const row = page.locator('[data-component="summary-row"][data-ticket-slug="HS2-M1"]');
  await expect(row).toHaveAttribute('aria-label', `HS2-M1: ${title}`);

  for (const [name, width, height] of [
    ['wide', 1440, 900],
    ['medium', 1024, 800],
    ['narrow', 390, 844],
    ['wide-again', 1440, 900],
  ] as const) {
    await page.setViewportSize({ width, height });
    await expect(row).toBeVisible();
    await waitForSettledMotion(page);
    await expect.poll(() => row.evaluate((node) => node.getBoundingClientRect().left)).toBeGreaterThanOrEqual(0);
    await expect.poll(() => row.evaluate((node) => node.getBoundingClientRect().right)).toBeLessThanOrEqual(width);
    const clamp = row.locator('.kui-summary-row__title');
    await expect(clamp).toHaveCSS('-webkit-line-clamp', '2');
    await expect(row.locator('.ticket-list-row__title')).toHaveAttribute('title', title);
    await row.screenshot({ path: `target/visual-captures/hs2-pqgmwx-list-${name}.png` });
  }

  await page.getByRole('button', { name: 'Columns View' }).click();
  await expect(row).toHaveAttribute('data-presentation', 'card');
  await expect(row.locator('.kui-summary-row__title')).toHaveCSS('-webkit-line-clamp', '4');
  await expect(row).toHaveAttribute('aria-label', `HS2-M1: ${title}`);
  await row.screenshot({ path: 'target/visual-captures/hs2-pqgmwx-column-narrow.png' });
});

test('gives a list row a third title line while it is 260px wide or narrower (HS2-W5GA81)', async ({ page }) => {
  const title = 'Real conflict outcome with a long title that has to wrap across several lines at the narrowest widths';
  await page.setViewportSize({ width: 1440, height: 900 });
  await openDemoProject(page, false, 1, DEFAULT_TERMINALS, title);
  const row = page.locator('[data-component="summary-row"][data-ticket-slug="HS2-M1"]');
  const clamp = row.locator('.kui-summary-row__title');
  // The visible title lines: the clamped title box's height over one line of its text.
  const visibleLines = () =>
    clamp.evaluate((node) => {
      const lineHeight = Number.parseFloat(getComputedStyle(node).lineHeight);
      return Math.round(node.getBoundingClientRect().height / lineHeight);
    });
  for (const [name, width, height] of [
    ['wide', 1440, 900],
    ['phone', 390, 844],
    ['narrow', 280, 700],
    ['phone-again', 390, 844],
    ['narrow-again', 280, 700],
    ['wide-again', 1440, 900],
  ] as const) {
    await page.setViewportSize({ width, height });
    await expect(row).toBeVisible();
    await waitForSettledMotion(page);
    const rowWidth = await row.evaluate((node) => node.getBoundingClientRect().width);
    const lines = rowWidth <= 260 ? 3 : 2;
    if (name.startsWith('narrow')) expect(rowWidth).toBeLessThanOrEqual(260);
    else expect(rowWidth).toBeGreaterThan(260);
    await expect(clamp).toHaveCSS('-webkit-line-clamp', String(lines));
    await expect.poll(visibleLines).toBe(lines);
    expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(0);
    await row.screenshot({ path: test.info().outputPath(`hs2-w5ga81-list-${name}-${width}.png`) });
  }
});

test('mobile floating controls stay inside the dynamic viewport and safe area (HS2-43N9ZB)', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDemoProject(page, true);
  await page.evaluate(() => {
    document.documentElement.style.setProperty('--hotsheet-safe-area-bottom', '48px');
    // ResizableRegion owns its restore control and consumes Kerf's component-safe-area contract.
    document.documentElement.style.setProperty(['--kui', 'safe-area-block-end'].join('-'), '48px');
  });
  const restore = page.getByRole('button', { name: 'Show Terminal Drawer' }),
    restoreToolbar = page.locator('.kui-workbench__restore[data-panel="bottom"] .kui-floating-toolbar');
  await expect(restore).toBeVisible();
  const rootGeometry = await page.evaluate(() => ({
    innerHeight,
    html: document.documentElement.getBoundingClientRect().height,
    body: document.body.getBoundingClientRect().height,
    app: document.querySelector('#app')!.getBoundingClientRect().height,
    shell: document.querySelector('[data-component="app-shell"]')!.getBoundingClientRect().height,
  }));
  expect(rootGeometry).toEqual({ innerHeight: 844, html: 844, body: 844, app: 844, shell: 844 });
  const restoreBottom = await restoreToolbar.evaluate((node) => innerHeight - node.getBoundingClientRect().bottom);
  expect(restoreBottom).toBeCloseTo(64, 0);
  await page.screenshot({ path: 'target/visual-captures/hs2-43n9zb-mobile-drawer-restore.png', fullPage: true });
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  const zoom = page.getByRole('toolbar', { name: 'Workspace Grid Controls' });
  await expect(zoom).toBeVisible();
  // `.terminal-dashboard__zoom` is the zero-size safe-area anchor; measure the floating toolbar itself.
  const zoomBottom = await zoom.evaluate((node) => innerHeight - node.getBoundingClientRect().bottom);
  expect(zoomBottom).toBeCloseTo(64, 0);
  await page.screenshot({ path: 'target/visual-captures/hs2-43n9zb-mobile-floating-controls.png', fullPage: true });
});

/** Scroll the production workspace to its end and compare the last target with the actual floating toolbar. */
async function expectWorkspaceEndClearsRestore(page: Page, target: Locator) {
  const workspace = page.getByRole('region', { name: 'Ticket Workspace' }),
    restore = page.getByRole('toolbar', { name: 'Terminal Drawer Controls' }),
    restoreSelector = '[role="toolbar"][aria-label="Terminal Drawer Controls"]';
  await expect(restore).toBeVisible();
  // HS2-MEA101: the toolbar mounts before Workbench's next measured clearance. A scroll
  // to the old end stays there when the padding grows (the workspace has overflow-anchor:none).
  // Wait for the actual overlap to be reserved before making the one scroll to the end.
  await expect
    .poll(() =>
      workspace.evaluate((node, selector) => {
        if (node.getAttribute('data-bottom-edge') !== 'true') return true;
        const toolbar = document.querySelector(selector)?.getBoundingClientRect();
        if (!toolbar?.width || !toolbar.height) return false;
        const overlap = Math.ceil(node.getBoundingClientRect().bottom - toolbar.top);
        return overlap <= 0 || parseFloat(getComputedStyle(node).scrollPaddingBottom) >= overlap;
      }, restoreSelector),
    )
    .toBe(true);
  await workspace.evaluate((node) => (node.scrollTop = node.scrollHeight));
  await expect
    .poll(() =>
      target.evaluate((node, selector) => {
        const targetBox = node.getBoundingClientRect(),
          restoreBox = document.querySelector(selector)?.getBoundingClientRect();
        return targetBox.width && targetBox.height && restoreBox?.width && restoreBox.height
          ? restoreBox.top - targetBox.bottom
          : -Infinity;
      }, restoreSelector),
    )
    .toBeGreaterThanOrEqual(0);
}

test('HS2-FW9CJT clears the terminal restore corner when the phone list just fits', async ({ page, browserName }) => {
  const tickets = Array.from({ length: 6 }, (_value, index) =>
    ticket(
      `HS2-M${index + 1}`,
      'started',
      `Synthetic ticket ${index + 1} with a longer title that wraps onto the next line`,
    ),
  );
  await page.setViewportSize({ width: 390, height: 844 });
  await openDemoProject(page, true, tickets.length, DEFAULT_TERMINALS, undefined, {
    tickets,
    openExtras: { codexHooksChanged: '.codex/hooks.json' },
  });
  await expect(page.getByText('Review Updated Codex Hooks')).toBeVisible();
  const workspace = page.getByRole('region', { name: 'Ticket Workspace' }),
    lastRow = workspace.getByRole('option').last(),
    restore = page.getByRole('toolbar', { name: 'Terminal Drawer Controls' });
  await expect(workspace.getByRole('option')).toHaveCount(tickets.length);
  await expectWorkspaceEndClearsRestore(page, lastRow);
  await page.screenshot({
    path: test.info().outputPath(`hs2-fw9cjt-${browserName}-list-light-390.png`),
    animations: 'disabled',
  });

  await restore.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  await expect(workspace).toHaveAttribute('data-bottom-edge', 'false');
  await expect(workspace).toHaveCSS('scroll-padding-bottom', 'auto');
  await page.getByRole('button', { name: 'Hide Terminal Drawer' }).click();
  await expect(workspace).toHaveAttribute('data-bottom-edge', 'true');
  await expectWorkspaceEndClearsRestore(page, lastRow);

  await page.emulateMedia({ colorScheme: 'dark' });
  for (const width of [1100, 1440, 390]) {
    await resizeToLayout(page, { width, height: width === 390 ? 844 : 900 });
    await expectWorkspaceEndClearsRestore(page, lastRow);
    await page.screenshot({
      path: test.info().outputPath(`hs2-fw9cjt-${browserName}-list-dark-${width}.png`),
      animations: 'disabled',
    });
  }
});

test('HS2-FW9CJT makes the last collapsed group menu reachable after scrolling on a phone', async ({
  page,
  browserName,
}) => {
  const tickets = Array.from({ length: 15 }, (_value, index) => ({
    ...ticket(`HS2-M${index + 1}`, 'started', `Synthetic grouped-list ticket ${index + 1}`),
    ...(index === 0 ? { group: 'Release planning' } : {}),
  }));
  await page.setViewportSize({ width: 390, height: 844 });
  await page.emulateMedia({ colorScheme: 'dark' });
  await openDemoProject(page, true, tickets.length, DEFAULT_TERMINALS, undefined, { tickets });
  const frame = page.getByRole('group', { name: 'Release planning group' }),
    toggle = frame.getByRole('button', { name: /Release planning, 1 ticket/ }),
    overflow = frame.getByRole('button', { name: 'Release planning Group Actions' });
  await toggle.click();
  await expect(toggle).toHaveAttribute('aria-expanded', 'false');
  await expect(frame).toHaveJSProperty('nextElementSibling', null);
  await expectWorkspaceEndClearsRestore(page, frame);
  await page.screenshot({
    path: test.info().outputPath(`hs2-fw9cjt-${browserName}-group-dark-390.png`),
    animations: 'disabled',
  });
  await overflow.click();
  await expect(page.getByRole('menuitem', { name: 'Select All in Group' })).toBeVisible();
});

test('gives a focused mobile terminal the visual viewport until explicit exit (HS2-GMTQZM)', async ({
  page,
}, testInfo) => {
  await page.addInitScript(() => {
    const viewport = Object.assign(new EventTarget(), {
      offsetLeft: 0,
      offsetTop: 0,
      width: 390,
      height: 844,
    });
    Object.defineProperty(window, 'visualViewport', { configurable: true, value: viewport });
    Object.defineProperty(window, '__setTerminalTestViewport', {
      configurable: true,
      value: (next: { left: number; top: number; width: number; height: number }) => {
        viewport.offsetLeft = next.left;
        viewport.offsetTop = next.top;
        viewport.width = next.width;
        viewport.height = next.height;
        viewport.dispatchEvent(new Event('resize'));
      },
    });
  });
  await page.setViewportSize({ width: 390, height: 844 });
  await openDemoProject(page, true);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  const shell = page.locator('[data-component="app-shell"]'),
    drawer = page.locator('[data-component="terminal-drawer"]');
  await drawer.locator('[data-tab-kind="terminal"][data-terminal-id="codex-main"] .kui-tab-bar-item__select').click();
  const terminalInput = drawer.locator('.terminal-session:not([hidden]) .xterm-helper-textarea');
  await terminalInput.focus();
  await expect(terminalInput).toBeFocused();
  await expect(shell).toHaveAttribute('data-terminal-focus-mode', 'true');
  await expect(drawer).toHaveAttribute('data-focus-mode', 'true');
  await expect(drawer.locator('.terminal-drawer__rail')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Exit terminal focus' })).toBeVisible();
  // Read the drawer until it settles into the full viewport, on whole pixels: under load a single
  // read can land mid-layout or on a sub-pixel rect (HS2-YRNF79).
  const drawerBox = async () => {
    const box = await drawer.boundingBox();
    return (
      box && {
        x: Math.round(box.x),
        y: Math.round(box.y),
        width: Math.round(box.width),
        height: Math.round(box.height),
        bottom: Math.round(box.y + box.height),
      }
    );
  };
  await expect.poll(drawerBox).toEqual({ x: 0, y: 0, width: 390, height: 844, bottom: 844 });
  await page.screenshot({ path: testInfo.outputPath('mobile-terminal-focus-full.png') });

  await page.evaluate(() => {
    (
      window as unknown as Window & {
        __setTerminalTestViewport: (next: { left: number; top: number; width: number; height: number }) => void;
      }
    ).__setTerminalTestViewport({ left: 4, top: 18, width: 382, height: 492 });
  });
  await expect.poll(drawerBox).toEqual({ x: 4, y: 18, width: 382, height: 492, bottom: 510 });
  await expect(terminalInput).toBeFocused();
  await drawer.screenshot({ path: testInfo.outputPath('mobile-terminal-focus-keyboard.png') });

  await page.getByRole('button', { name: 'Exit terminal focus' }).click();
  await expect(shell).toHaveAttribute('data-terminal-focus-mode', 'false');
  await expect(drawer).toHaveAttribute('data-focus-mode', 'false');
  await expect(drawer.locator('.terminal-drawer__rail')).toBeVisible();
  await expect(
    drawer.locator('[data-tab-kind="terminal"][data-terminal-id="codex-main"] .kui-tab-bar-item__select'),
  ).toBeFocused();
  await terminalInput.focus();
  await expect(drawer).toHaveAttribute('data-focus-mode', 'true');
  await page.setViewportSize({ width: 1024, height: 700 });
  await expect(shell).toHaveAttribute('data-mobile', 'false');
  await expect(shell).toHaveAttribute('data-terminal-focus-mode', 'false');
  await expect(drawer).toHaveAttribute('data-focus-mode', 'false');
});

test('exposes the phone text-size control in drawer focus mode, cycling with a toast and hiding under the keyboard (HS2-ZSFAHF)', async ({
  page,
}, testInfo) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.addInitScript(() => {
    const fake = Object.assign(new EventTarget(), { offsetLeft: 0, offsetTop: 0, width: 390, height: 844, scale: 1 });
    Object.defineProperty(window, 'visualViewport', { configurable: true, get: () => fake });
    (window as unknown as { __setVisualViewport: (height: number) => void }).__setVisualViewport = (height) => {
      fake.height = height;
      fake.dispatchEvent(new Event('resize'));
    };
  });
  await openDemoProject(page, true);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  const drawer = page.locator('[data-component="terminal-drawer"]');
  await drawer.locator('[data-tab-kind="terminal"][data-terminal-id="codex-main"] .kui-tab-bar-item__select').click();
  await drawer.locator('.terminal-session:not([hidden]) .xterm-helper-textarea').focus();
  await expect(drawer).toHaveAttribute('data-focus-mode', 'true');
  // The drawer focus mode now offers the same text-size control as the magnified terminal (HS2-ZSFAHF).
  const textSize = drawer.getByRole('button', { name: /^Text Size: \d+ Columns/ });
  await expect(textSize).toBeVisible();
  await drawer.screenshot({ path: testInfo.outputPath('drawer-focus-text-size.png') });
  const before = await textSize.getAttribute('data-columns');
  await observeToastEntrance(page);
  await textSize.click();
  const toast = page.locator('[data-app-toast]');
  await expect(toast).toHaveText(/^Terminal text size: \d+ columns$/);
  await expectToastEntranceAtBottom(page);
  await page.screenshot({ path: testInfo.outputPath('app-toast-phone.png') });
  await expect(textSize).not.toHaveAttribute('data-columns', before!);
  await page.waitForTimeout(1_000);
  const firstMessage = await toast.textContent();
  await textSize.click();
  await expect(toast).not.toHaveText(firstMessage!);
  await page.waitForTimeout(1_650);
  await expect(toast).toBeVisible(); // The first toast's timeout cannot clear its replacement.
  await expect(toast).toHaveCount(0, { timeout: 1_500 });
  // Hidden while the virtual keyboard is presented, then shown again when it hides.
  await page.evaluate(() => {
    (window as unknown as { __setVisualViewport: (h: number) => void }).__setVisualViewport(420);
  });
  await expect(textSize).toBeHidden();
  await page.evaluate(() => {
    (window as unknown as { __setVisualViewport: (h: number) => void }).__setVisualViewport(844);
  });
  await expect(textSize).toBeVisible();
  await textSize.click();
  await expect(toast).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(toast).toHaveCount(0);
});

test('shows the application toast through the Kerf overlay toast at a wide viewport (HS2-KEHG7H, HS2-E4F1WM)', async ({
  page,
}, testInfo) => {
  await page.setViewportSize({ width: 1100, height: 760 });
  await openDemoProject(page);
  await page.locator('[data-component="summary-row"][data-ticket-slug="HS2-M1"]').click();
  await observeToastEntrance(page);
  await page.getByRole('button', { name: 'Copy ticket number HS2-M1' }).click();
  const toast = page.locator('[data-app-toast]');
  await expect(toast).toBeVisible();
  await expect(toast).toContainText('HS2-M1');
  // Kerf's region centers the toast along the bottom edge (HS2-E4F1WM).
  const box = (await toast.boundingBox())!;
  expect(Math.abs(box.x + box.width / 2 - 1100 / 2)).toBeLessThanOrEqual(1);
  await expectToastEntranceAtBottom(page);
  await page.screenshot({ path: testInfo.outputPath('app-toast-wide.png') });
});

test('mobile viewport uses a single-column layout with an overlay sidebar and no right rail (HS2-ZK51WP, HS2-AZTESX)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDemoProject(page);
  const shell = page.locator('[data-component="app-shell"]');
  await expect(shell).toHaveAttribute('data-mobile', 'true');
  const sidebar = page.locator('#app-left-rail');
  const scrim = page.locator('.app-shell__scrim');
  // Single column: the sidebar overlay starts closed, the scrim is absent, and the right rail gives
  // way to the phone navigation stack (HS2-AZTESX).
  await expect(sidebar).toHaveAttribute('data-collapsed', 'true');
  await expect(sidebar).toHaveAttribute('data-presentation', 'overlay');
  await expect(page.locator('#app-right-rail')).toHaveCount(0);
  await expect(page.locator('section#app')).toHaveAttribute('data-compact-navigation-active', 'true');
  await expect(page.getByRole('button', { name: 'Show Ticket Inspector' })).toHaveCount(0);
  await expect(scrim).toHaveCount(0);

  // Open the project sidebar as an overlay.
  await page.getByRole('button', { name: 'Show Project Sidebar' }).click();
  await expect(sidebar).toHaveAttribute('data-collapsed', 'false');
  await expect(scrim).toBeVisible();
  // The sidebar overlays the main column rather than sitting beside it.
  await expect(sidebar).toHaveCSS('position', 'absolute');
  await expect(sidebar.locator('.kui-workbench__panel-content')).toHaveCSS('transform', 'none');

  await page.screenshot({ path: 'target/visual-captures/hs2-zk51wp-mobile-sidebar-overlay.png', fullPage: true });

  // Click-away scrim dismisses the open sidebar and returns to a single column. Click the scrim strip
  // on the side the left sidebar does not cover.
  await scrim.click({ position: { x: 370, y: 400 } });
  await expect(sidebar).toHaveAttribute('data-collapsed', 'true');
  await expect(scrim).toHaveCount(0);
  await page.screenshot({ path: 'target/visual-captures/hs2-zk51wp-mobile-single-column.png', fullPage: true });
});

test('mobile side panels cover the terminal drawer and pad interactive content inside safe areas (HS2-3BVWME)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDemoProject(page, true);
  await page.evaluate(() => {
    document.documentElement.style.setProperty('--hotsheet-safe-area-top', '13px');
    document.documentElement.style.setProperty('--hotsheet-safe-area-right', '11px');
    document.documentElement.style.setProperty('--hotsheet-safe-area-bottom', '37px');
    document.documentElement.style.setProperty('--hotsheet-safe-area-left', '7px');
  });
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  const shell = page.locator('[data-component="app-shell"]'),
    sidebarRegion = page.locator('#app-left-rail');
  await page.getByRole('button', { name: 'Show Project Sidebar' }).click();
  await expect(sidebarRegion).toHaveAttribute('data-collapsed', 'false');
  await expect(sidebarRegion.locator('.kui-workbench__panel-content')).toHaveCSS('transform', 'none');
  await expect
    .poll(() =>
      sidebarRegion.evaluate((node) => {
        const rect = node.getBoundingClientRect();
        return { top: rect.top, bottom: rect.bottom, viewportBottom: innerHeight };
      }),
    )
    .toEqual({ top: 0, bottom: 844, viewportBottom: 844 });
  // The pane surface reaches every edge; Kerf's Pane pads its pinned header, footer, and scroller slots
  // once (no app-level container padding on top of it, HS2-4A29RR).
  const sidebar = sidebarRegion.locator('[data-component="pane"]').first();
  await expect(sidebar).toHaveCSS('padding-top', '0px');
  await expect(sidebar).toHaveCSS('padding-bottom', '0px');
  await expect(sidebar.locator('> .kui-pane__header')).toHaveCSS('padding-top', '13px');
  // A header holding only a Toolbar hands its inline inset to that toolbar (8px toolbar gap + 7px inset).
  await expect(sidebar.locator('> .kui-pane__header > .kui-toolbar')).toHaveCSS('padding-left', '15px');
  await expect(sidebar.locator('> .kui-pane__footer')).toHaveCSS('padding-bottom', '37px');
  await expect(sidebar.locator('> .kui-pane__content')).toHaveCSS('padding-left', '7px');
  expect(await sidebar.locator('> .kui-pane__footer').evaluate((node) => node.getBoundingClientRect().bottom)).toBe(
    844,
  );
  await page.screenshot({
    path: 'target/visual-captures/hs2-3bvwme-mobile-sidebar-full-height.png',
    fullPage: true,
    animations: 'disabled',
  });

  await page.locator('.app-shell__scrim').click({ position: { x: 380, y: 400 } });
  await page.locator('[data-ticket-slug="HS2-M1"]').click();
  // The ticket pushes onto the phone navigation stack, and the terminal drawer stays docked under the
  // stack at every depth (HS2-AZTESX).
  const pushed = page.locator('#app-compact-navigation [data-nav-key="reader:workspace-reader"]');
  await expect(pushed).toBeVisible();
  const drawer = page.locator('#app-bottom-drawer');
  await expect(drawer).toBeVisible();
  await expect
    .poll(async () => {
      const view = await pushed.boundingBox(),
        dock = await drawer.boundingBox();
      return view && dock ? Math.round(view.y + view.height) <= Math.round(dock.y) + 1 : false;
    })
    .toBe(true);
  // The stack's toolbar takes the device's top inset.
  expect(
    await page
      .locator('#app-compact-navigation [data-nav-back]')
      .first()
      .evaluate((node) => node.getBoundingClientRect().top),
  ).toBeGreaterThanOrEqual(13);
  await expect(shell).toHaveAttribute('data-mobile', 'true');
  await page.screenshot({
    path: 'target/visual-captures/hs2-3bvwme-mobile-pushed-ticket-over-drawer.png',
    fullPage: true,
    animations: 'disabled',
  });
});

test('mobile ticket scrollers reach the screen bottom and inset their content for the home indicator (HS2-4A29RR)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 843 });
  await openDemoProject(page, true, 30);
  await expect(page.locator('[data-ticket-slug="HS2-M1"]')).toBeVisible();
  await page.evaluate(() => {
    document.documentElement.style.setProperty('--hotsheet-safe-area-top', '47px');
    document.documentElement.style.setProperty('--hotsheet-safe-area-bottom', '34px');
  });
  // The simulated safe-area change accompanies a viewport resize, triggering Workbench measurement.
  await page.setViewportSize({ width: 390, height: 844 });
  const geometry = (selector: string) =>
    page
      .locator(selector)
      .first()
      .evaluate((node) => {
        const rect = node.getBoundingClientRect(),
          style = getComputedStyle(node);
        // WebKit serializes a computed 105.2px as 105.199997px; compare lengths in tenths of a pixel
        // so both engines check the same layout (HS2-Y8KKWR).
        const px = (value: string) => Math.round(Number.parseFloat(value) * 10) / 10;
        return {
          top: rect.top,
          bottom: rect.bottom,
          paddingTop: px(style.paddingTop),
          paddingBottom: px(style.paddingBottom),
          scrollPaddingBottom: px(style.scrollPaddingBottom),
        };
      });
  // The top bar is the Workbench work area's Pane header, which sits under the translucent status
  // bar: the header surface starts at the edge and pads by the inset, and the toolbar inside it
  // keeps Kerf's own 8px gap above the control band (HS2-P289N2).
  const toolbar = page.locator('[data-component="toolbar"][aria-label="Workspace Toolbar"]').first(),
    paneHeader = toolbar.locator('xpath=ancestor::*[contains(@class, "kui-pane__header")][1]');
  expect(
    await paneHeader.evaluate((node) => ({
      top: node.getBoundingClientRect().top,
      paddingTop: getComputedStyle(node).paddingTop,
    })),
  ).toEqual({ top: 0, paddingTop: '47px' });
  expect(
    await toolbar.evaluate((node) => ({
      top: node.getBoundingClientRect().top,
      paddingTop: getComputedStyle(node).paddingTop,
    })),
  ).toEqual({ top: 47, paddingTop: '8px' });
  expect(
    await toolbar
      .locator('button')
      .first()
      .evaluate((node) => node.getBoundingClientRect().top),
  ).toBe(57);
  // The server-busy wave and its label hang from the bottom of the translucent status bar, not
  // under it, so iOS never blurs them (HS2-KWBEC7).
  for (const component of ['server-busy-bars', 'server-busy-message'])
    await expect(page.locator(`[data-component="${component}"]`)).toHaveCSS('top', '47px');
  // The list scroller reaches the bottom edge with the inset inside its padding and scroll padding.
  const restore = page.getByRole('toolbar', { name: 'Terminal Drawer Controls' });
  await expect(restore).toBeVisible();
  const listBottomClearance = Math.ceil(844 - (await restore.boundingBox())!.y);
  await expect
    .poll(() => geometry('.app-shell__workspace'))
    .toMatchObject({
      bottom: 844,
      paddingBottom: Math.round((11.2 + listBottomClearance) * 10) / 10,
      scrollPaddingBottom: listBottomClearance,
    });
  await page.locator('.app-shell__workspace').evaluate((node) => {
    node.scrollTop = node.scrollHeight;
  });
  await page.screenshot({ path: 'target/visual-captures/hs2-4a29rr-mobile-list-bottom.png', animations: 'disabled' });
  // Each board column scroller does the same.
  await page.getByLabel('Columns View').click();
  await expect(page.locator('.ticket-board-column__tickets').first()).toBeVisible();
  expect(await geometry('.ticket-board-column__tickets')).toMatchObject({
    bottom: 844,
    paddingBottom: 50,
    scrollPaddingBottom: 34,
  });
  // Page to the populated Started column and scroll it to its end for the capture.
  await page
    .locator('.ticket-board-column')
    .nth(1)
    .evaluate((node) => {
      node.scrollIntoView({ inline: 'start', block: 'nearest', behavior: 'instant' });
      const tickets = node.querySelector<HTMLElement>('.ticket-board-column__tickets')!;
      tickets.scrollTop = tickets.scrollHeight;
    });
  await page.screenshot({ path: 'target/visual-captures/hs2-4a29rr-mobile-board-bottom.png', animations: 'disabled' });
  // An expanded terminal drawer owns the bottom edge, so the scrollers return to their ordinary padding.
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  await expect(page.locator('#app-bottom-drawer[data-collapsed="false"]')).toBeVisible();
  await expect.poll(() => geometry('.ticket-board-column__tickets')).toMatchObject({ paddingBottom: 16 });
  // The view switch renders on the next animation frame, not inside the click: until then the workspace
  // is still the edge-to-edge board (no bottom padding). A one-shot read raced that frame under load
  // (HS2-474BX8), so wait for the list presentation and then for its padding.
  await page.getByLabel('List View').click();
  await expect(page.locator('.app-shell__workspace')).toHaveAttribute('data-presentation', 'inset');
  await expect.poll(() => geometry('.app-shell__workspace')).toMatchObject({ paddingBottom: 11.2 });
});

test('mobile keyboard shortcuts toggle mutually exclusive sidebar overlays without changing desktop preferences (HS2-KN79XP)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDemoProject(page);
  const modifier = await appCommandModifier(page);
  const sidebar = page.locator('#app-left-rail'),
    scrim = page.locator('.app-shell__scrim');
  // Push and pop a ticket first, so focus rests on its row in the list.
  await page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-M1"]').click();
  await page.locator('#app-compact-navigation [data-nav-back]').first().click();
  await expect(page.locator('#app-compact-navigation [data-nav-key^="reader:"]')).toHaveCount(0);
  await page.keyboard.press(`${modifier}+b`);
  await expect(sidebar).toHaveAttribute('data-collapsed', 'false');
  await expect(scrim).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-kn79xp-mobile-keyboard-overlays.png', fullPage: true });
  await page.keyboard.press(`${modifier}+b`);
  await expect(sidebar).toHaveAttribute('data-collapsed', 'true');
  await expect(scrim).toHaveCount(0);
  // A phone has no right rail (HS2-AZTESX): the inspector shortcut pushes nothing over a ticket list.
  await page.keyboard.press(`${modifier}+Alt+Shift+b`);
  await expect(page.locator('#app-right-rail')).toHaveCount(0);
  await expect(page.locator('#app-compact-navigation [data-nav-key="inspector"]')).toHaveCount(0);
  await expect(scrim).toHaveCount(0);
  // The persisted desktop preferences survive the phone session.
  await page.setViewportSize({ width: 1280, height: 800 });
  await expect(sidebar).toHaveAttribute('data-collapsed', 'false');
  await expect(page.locator('#app-right-rail')).toHaveAttribute('data-collapsed', 'false');
});

test('mobile pages the columns view one snapped column at a time and keeps the board on desktop (HS2-ZYJMDP)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDemoProject(page);
  await expect(page.locator('[data-ticket-slug="HS2-M1"]')).toBeVisible();
  const board = page.locator('[data-component="ticket-board"]');
  const track = board.locator('[data-component="column-track"]');
  const columns = board.locator('[data-component="ticket-board-column"]');

  // The Columns toggle is offered on mobile and presents the paged board edge to edge.
  await page.getByRole('button', { name: 'Columns View' }).click();
  await expect(board).toHaveAttribute('data-layout', 'paged');
  await expect(page.locator('[data-component="ticket-list"]')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Columns View' })).toHaveAttribute('aria-pressed', 'true');
  await expect(page.locator('.app-shell__workspace')).toHaveAttribute('data-presentation', 'edge-to-edge');
  await expect(track).toHaveCSS('scroll-snap-type', 'x mandatory');
  const geometry = await track.evaluate((element) => {
    const bounds = element.getBoundingClientRect(),
      cells = [...element.querySelectorAll('[data-component="ticket-board-column"]')].map((cell) =>
        cell.getBoundingClientRect(),
      );
    return { board: bounds, first: cells[0], second: cells[1], overflow: element.scrollWidth - element.clientWidth };
  });
  // One column nearly fills the board while the next one peeks in at the trailing edge.
  expect(geometry.first?.width).toBeGreaterThan(geometry.board.width * 0.85);
  expect(geometry.first?.width).toBeLessThan(geometry.board.width);
  expect(geometry.second?.left).toBeLessThan(geometry.board.right);
  expect(geometry.overflow).toBeGreaterThan(defined(geometry.first).width);
  await page.screenshot({ path: 'target/visual-captures/hs2-j62968-board-phone.png', fullPage: true });

  // A partial horizontal scroll settles on the nearest column start once it is released: that column's
  // leading edge rests at the board's 8px scroll padding.
  const columnInset = (index: number) =>
    track.evaluate(
      (element, target) =>
        Math.round(
          element.querySelectorAll('[data-component="ticket-board-column"]')[target]!.getBoundingClientRect().left -
            element.getBoundingClientRect().left,
        ),
      index,
    );
  const scrollLeft = () => track.evaluate((element) => Math.round(element.scrollLeft));
  await track.hover();
  await page.mouse.wheel(Math.round(defined(geometry.first).width * 0.7), 0);
  await expect.poll(() => columnInset(1), { timeout: 5000 }).toBe(8);
  const second = await scrollLeft();
  expect(second).toBeGreaterThan(0);
  // A short scroll back still rests on a column start, never between columns. Chromium returns to the
  // nearest start (this column); WebKit snaps a discrete wheel tick onward in its direction (the first
  // column), so the spec asserts the snap both engines share (HS2-Y8KKWR).
  await page.mouse.wheel(-Math.round(defined(geometry.first).width * 0.3), 0);
  await expect
    .poll(async () => (await columnInset(0)) === 8 || (await columnInset(1)) === 8, { timeout: 5000 })
    .toBe(true);
  await page.mouse.wheel(-Math.round(defined(geometry.first).width * 0.8), 0);
  await expect.poll(scrollLeft, { timeout: 5000 }).toBe(0);
  await expect.poll(() => columnInset(0), { timeout: 5000 }).toBe(8);
  await expect(columns.first()).toBeInViewport({ ratio: 0.95 });

  // Tapping a ticket inside the paged board pushes its reader, and Back returns to the board (HS2-AZTESX).
  await board.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-M1"]').scrollIntoViewIfNeeded();
  await board.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-M1"]').click();
  await expect(page.locator('#app-compact-navigation [data-nav-key="reader:workspace-reader"]')).toBeVisible();
  await page.locator('#app-compact-navigation [data-nav-back]').first().click();
  await expect(page.locator('#app-compact-navigation [data-nav-key="reader:workspace-reader"]')).toHaveCount(0);

  // Growing to desktop keeps the board preference in the side-by-side grid layout, and back again.
  await page.setViewportSize({ width: 1280, height: 800 });
  await expect(board).toHaveAttribute('data-layout', 'grid');
  await expect(track).toHaveCSS('scroll-snap-type', 'none');
  await page.screenshot({ path: 'target/visual-captures/hs2-j62968-board-wide.png', fullPage: true });
  await expect(page.getByRole('button', { name: 'Columns View' })).toHaveAttribute('aria-pressed', 'true');
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(board).toHaveAttribute('data-layout', 'paged');
  await page.getByRole('button', { name: 'List View' }).click();
  await expect(page.locator('[data-component="ticket-list"]')).toBeVisible();
  await expect(board).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'List View' })).toHaveAttribute('aria-pressed', 'true');
});

test('tapping a ticket pushes its reader, and Back returns to the list (HS2-N7RPFP, HS2-AZTESX)', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDemoProject(page);
  const pushed = page.locator('#app-compact-navigation [data-nav-key="reader:workspace-reader"]');
  await expect(page.locator('[data-ticket-slug="HS2-M1"]')).toBeVisible();
  await expect(pushed).toHaveCount(0);

  // Tapping the ticket row pushes its reader over the list and shows the ticket.
  await page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-M1"]').click();
  await expect(pushed).toBeVisible();
  // Ordinary Select content retains its name and selected text alongside the custom project control.
  // Kerf's Select trigger is a native combobox button that shows the chosen label.
  await expect(pushed.getByRole('combobox', { name: 'Category', exact: true })).toContainText('Bug');
  await expect(pushed.locator('kui-select[name="inspector-category"]')).toHaveJSProperty('value', 'bug');

  // Back returns to the list; the selection persists so tapping pushes it again.
  await page.locator('#app-compact-navigation [data-nav-back]').first().click();
  await expect(pushed).toHaveCount(0);
  await expect(page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-M1"]')).toHaveAttribute(
    'aria-selected',
    'true',
  );
  await page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-M1"]').click();
  await expect(pushed).toBeVisible();
});

test('mobile replaces the project tabs and view title with select controls (HS2-4C5RM7)', async ({
  page,
}, testInfo) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname,
      other = path.includes('other-checkout');
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) {
      const root = request.postDataJSON().root as string;
      return route.fulfill({
        status: 201,
        json: root === '/work/other' ? project('other-checkout', root) : project('demo-checkout', root),
      });
    }
    // Only the mobile Add-project button reaches the folder chooser here (the first project opens via the dialog form).
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: '/work/other' } });
    if (path.endsWith('/providers'))
      return route.fulfill({
        json: [
          {
            connection_id: 'git-local',
            provider: 'git',
            display_name: 'Hot Sheet Git',
            locator: '/tickets',
            default: true,
            capabilities,
          },
        ],
      });
    if (path.endsWith('/tickets'))
      return route.fulfill({
        json: {
          items: other ? [ticket('HS2-OTHER1', 'started')] : [ticket('HS2-M1', 'started')],
          counts: {
            total: 1,
            queued: 1,
            backlog: 0,
            archive: 0,
            open: 1,
            up_next: 0,
            active: 0,
            started: 1,
            completed_today: 0,
            completion_trend: [0, 0, 0, 0, 0, 0, 0],
          },
        },
      });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (
      path.endsWith('/terminals') ||
      path.endsWith('/connections') ||
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/views') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    return route.continue();
  });
  await routeAllFeaturesOn(page);
  // Every project's channels idle as a quiet server's do; a case that mocks the host channel itself
  // routes it later, which takes precedence (HS2-SEZK6F).
  await mockProjectChannels(page, { project: 'demo-checkout', anyProject: true });
  await page.goto('/');
  await page.getByRole('button', { name: 'Open Project' }).click();
  await page.getByRole('button', { name: 'Local Project' }).click();
  await page.getByRole('textbox', { name: /^Project Folder/ }).fill('/work/demo');
  await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();
  await expect(page.locator('[data-ticket-slug="HS2-M1"]')).toBeVisible();

  // The horizontal project tab strip is replaced by a project Select; no project tabs render.
  const projectSelect = page.locator('kui-select[name="mobile-project"]');
  await expect(projectSelect).toBeVisible();
  await expect(projectSelect).toHaveAttribute('value', 'demo-checkout');
  const projectCombobox = page.getByRole('combobox', { name: 'Project', exact: true });
  await expect(projectCombobox).toContainText('demo');
  await expect(projectCombobox).toHaveAccessibleName('Project');
  await expect(page.locator('[data-tab-kind="project"]')).toHaveCount(0);
  await expect(page.locator('.project-tab-bar--mobile')).toBeVisible();

  // The page-header view title is replaced by a view Select that switches ticket views.
  const viewSelect = page.locator('kui-select[name="mobile-view"]');
  await expect(viewSelect).toBeVisible();
  await expect(viewSelect.locator('xpath=..')).toHaveAttribute('data-component', 'toolbar-control-group');
  await expect(viewSelect).toHaveAttribute('value', 'all');
  await viewSelect.locator('.kui-select__trigger').click();
  await viewSelect.locator('.kui-select__option[data-value="backlog"]').click();
  await expect(viewSelect).toHaveJSProperty('value', 'backlog');
  // Programmatic state → live control (bidirectional binding).
  await viewSelect.evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'all';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect(viewSelect).toHaveJSProperty('value', 'all');

  // Adding a project opens and activates it; the project Select then switches the active project.
  await page.locator('.project-tab-bar--mobile').getByRole('button', { name: 'Add Project' }).click();
  await page.getByRole('button', { name: 'Local Project' }).click();
  await expect(projectSelect).toHaveAttribute('value', 'other-checkout');
  await expect(projectCombobox).toContainText('other');
  await expect(projectSelect.locator('.project-tab-bar__selected-project')).toHaveText('other');
  await expect(page.locator('[data-ticket-slug="HS2-OTHER1"]')).toBeVisible();
  await projectSelect.locator('.kui-select__trigger').click();
  await projectSelect.locator('.kui-select__option[data-value="demo-checkout"]').click();
  await expect(projectSelect).toHaveJSProperty('value', 'demo-checkout');
  await expect(page.locator('[data-ticket-slug="HS2-M1"]')).toBeVisible();
  await expect(projectCombobox).toHaveAccessibleName('Project');
  await expect(projectCombobox).toContainText('demo');
  await expect(projectSelect.locator('.project-tab-bar__selected-project')).toHaveText('demo');
  const projectGeometry = await projectSelect.evaluate((element) => ({
    host: element.getBoundingClientRect().height,
    control: element.querySelector(':scope > .kui-select__trigger')!.getBoundingClientRect().height,
  }));
  expect(Math.abs(projectGeometry.host - projectGeometry.control)).toBeLessThan(1);
  await page.screenshot({ path: testInfo.outputPath('q6-beta28-mobile-project-accessible-name.png') });
  // The same stable name survives destruction/recreation of the responsive bar.
  await page.setViewportSize({ width: 1280, height: 900 });
  await expect(page.locator('[data-tab-kind="project"]')).toHaveCount(2);
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(projectCombobox).toHaveAccessibleName('Project');
  await expect(projectSelect).toHaveJSProperty('value', 'demo-checkout');
});

test('mobile toolbar drops the project name, uses borderless content-fit selects, and hides the segmented control while searching (HS2-0SARDD)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDemoProject(page);
  await expect(page.locator('[data-ticket-slug="HS2-M1"]')).toBeVisible();
  // 1. The project name is gone from the main toolbar (the mobile project Select carries it instead).
  await expect(page.locator('.workspace-header__identity')).toHaveCount(0);
  // 2 & 3. The project and view selects are borderless (their combobox trigger has no border).
  // Kerf's toolbar-borderless Select presentation may keep a transparent 1px border on the trigger,
  // so "borderless" means no visible border, not a zero border width.
  const comboBorderless = (name: string) =>
    page.locator(`kui-select[name="${name}"]`).evaluate((node) => {
      const part = node.querySelector(':scope > .kui-select__trigger');
      if (!part) return 'no-trigger';
      const style = getComputedStyle(part);
      return style.borderTopWidth === '0px' || style.borderTopColor === 'rgba(0, 0, 0, 0)';
    });
  expect(await comboBorderless('mobile-project')).toBe(true);
  expect(await comboBorderless('mobile-view')).toBe(true);
  // ...and sized to the selected label rather than stretching to fill the bar.
  const [selectBox, barBox] = await Promise.all([
    page.locator('kui-select[name="mobile-project"]').boundingBox(),
    page.locator('.project-tab-bar--mobile').boundingBox(),
  ]);
  expect(selectBox!.width).toBeLessThan(barBox!.width * 0.5);
  await page.screenshot({ path: 'target/visual-captures/claude/hs2-0sardd-mobile-toolbar.png', fullPage: true });
  // 4. Opening search hides the view-mode segmented control to give the field more space.
  const switcher = page.locator('.view-mode-switcher');
  await expect(switcher).toBeVisible();
  await page.getByRole('button', { name: 'Search tickets' }).click();
  await expect(page.getByLabel('Search tickets')).toBeVisible();
  await expect(switcher).toBeHidden();
  await page.screenshot({ path: 'target/visual-captures/claude/hs2-0sardd-mobile-search.png', fullPage: true });
});

test('resizing from mobile back to desktop restores the side-by-side layout (HS2-ZK51WP)', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDemoProject(page);
  const shell = page.locator('[data-component="app-shell"]');
  const sidebar = page.locator('#app-left-rail');
  await page.getByRole('button', { name: 'Show Project Sidebar' }).click();
  await expect(sidebar).toHaveAttribute('data-collapsed', 'false');
  // Growing past the breakpoint drops mobile mode and its ephemeral open state.
  await page.setViewportSize({ width: 1280, height: 800 });
  await expect(shell).toHaveAttribute('data-mobile', 'false');
  await expect(sidebar).not.toHaveCSS('position', 'absolute');
  // Desktop default has the sidebar visible in-flow.
  await expect(sidebar).toHaveAttribute('data-collapsed', 'false');
});

test('keeps reopened ticket content within the viewport across desktop and mobile transitions (HS2-5JKNGS, HS2-AZTESX)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 720 });
  await openDemoProject(page);
  await page.locator('[data-ticket-slug="HS2-M1"]').click();
  const shell = page.locator('[data-component="app-shell"]'),
    inspector = page.locator('#app-right-rail'),
    pushed = page.locator('#app-compact-navigation [data-nav-key="reader:workspace-reader"]'),
    row = page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-M1"]');
  await expect(inspector).toHaveAttribute('data-collapsed', 'false');
  // A phone shows the ticket as a pushed reader instead of the right rail; reopen it through a row tap.
  for (const width of [940, 390, 1023, 1024, 1280]) {
    await page.setViewportSize({ width, height: 844 });
    await expect(shell).toHaveAttribute('data-mobile', String(width < 1024));
    const content = width < 1024 ? pushed : inspector;
    if (width < 1024 && (await pushed.count()) === 0) await row.click();
    if (width >= 1024) await expect(inspector).toHaveAttribute('data-collapsed', 'false');
    await expect
      .poll(() =>
        content.evaluate((node) => {
          const rect = node.getBoundingClientRect();
          return rect.left >= -1 && rect.right <= innerWidth + 1 && rect.width > 250;
        }),
      )
      .toBe(true);
    const notes = content.locator('[data-component="ticket-notes"]');
    await notes.scrollIntoViewIfNeeded();
    await expect(notes.getByRole('button', { name: 'Add Note', exact: true }).last()).toBeInViewport();
    if (width === 940 || width === 390)
      await page.screenshot({
        path: `target/visual-captures/hs2-5jkngs-inspector-${width}-settled.png`,
        animations: 'disabled',
      });
    if (width < 1024) {
      await page.locator('#app-compact-navigation [data-nav-back]').first().click();
      await expect(pushed).toHaveCount(0);
      await expect(page.locator('.app-shell__scrim')).toHaveCount(0);
      await row.click();
      await expect(pushed).toBeVisible();
      await expect
        .poll(() => pushed.evaluate((node) => node.getBoundingClientRect().right <= innerWidth + 1))
        .toBe(true);
    }
  }
  await inspector
    .locator('[data-component="ticket-notes"]')
    .screenshot({ path: 'target/visual-captures/hs2-5jkngs-inspector-desktop-restored.png', animations: 'disabled' });
});

for (const initialWidth of [390, 1280]) {
  test(`keeps the mobile shell stationary through search focus, clear, typing and resize from ${initialWidth}px (HS2-JBTPNR)`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: initialWidth, height: 844 });
    await openDemoProject(page);
    const shell = page.locator('[data-component="app-shell"]'),
      editor = page.getByRole('searchbox', { name: 'Search tickets' }),
      field = page.locator('[data-search-field-id="workspace-search"]'),
      group = page.locator('.ticket-search-field').filter({ has: field });
    const expectContained = async (mobile: boolean) => {
      await expect.poll(() => shell.evaluate((node) => node.scrollLeft)).toBe(0);
      await expect
        .poll(() =>
          editor.evaluate((node) => {
            const rect = node.getBoundingClientRect();
            return rect.left >= 0 && rect.right <= innerWidth;
          }),
        )
        .toBe(true);
      if (mobile) {
        const [shellBox, mainBox] = await Promise.all([
          shell.boundingBox(),
          page.locator('.app-shell__main').boundingBox(),
        ]);
        expect(mainBox!.x).toBeCloseTo(shellBox!.x, 0);
        expect(mainBox!.width).toBeCloseTo(shellBox!.width, 0);
      }
    };
    for (const width of [initialWidth, 390, 1280]) {
      await page.setViewportSize({ width, height: 844 });
      await expect(shell).toHaveAttribute('data-mobile', String(width < 1024));
      await page.getByRole('button', { name: 'Search tickets', exact: true }).click();
      await expect(editor).toBeFocused();
      await expectContained(width < 1024);
      for (let attempt = 0; attempt < 2; attempt += 1) {
        await editor.fill('has:attachment ');
        await page.getByRole('button', { name: 'Clear search', exact: true }).click();
        await page.keyboard.type('continued');
        await expect(editor).toBeFocused();
        await expect(editor).toHaveText('continued');
        await expectContained(width < 1024);
      }
      await expect(page.getByText('Searching tickets', { exact: true })).toHaveCount(0);
      await page.screenshot({
        path: `target/visual-captures/hs2-jbtpnr-search-${initialWidth}-to-${width}.png`,
        animations: 'disabled',
      });
      await page.getByRole('button', { name: 'Clear search', exact: true }).click();
      await page.getByRole('button', { name: 'Add Project', exact: true }).focus();
      await expect(group).toHaveAttribute('data-expanded', 'false');
    }
  });
}

test('preserves child scrolling and usable mobile overlays after search focus (HS2-JBTPNR)', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 600 });
  await openDemoProject(page, false, 30);
  const shell = page.locator('[data-component="app-shell"]'),
    workspace = page.locator('.app-shell__workspace'),
    scrim = page.locator('.app-shell__scrim');
  await page.getByRole('button', { name: 'Search tickets', exact: true }).click();
  await page.getByRole('searchbox', { name: 'Search tickets' }).fill('continued');
  await page.getByRole('button', { name: 'Clear search', exact: true }).click();
  await page.getByRole('button', { name: 'Add Project', exact: true }).focus();
  await workspace.hover();
  await page.mouse.wheel(0, 600);
  await expect.poll(() => workspace.evaluate((node) => node.scrollTop)).toBeGreaterThan(100);
  await expect.poll(() => shell.evaluate((node) => node.scrollLeft)).toBe(0);
  await page.getByRole('button', { name: 'Show Project Sidebar' }).click();
  const sidebar = page.locator('#app-left-rail');
  await expect
    .poll(() =>
      sidebar.evaluate((node) => {
        const rect = node.getBoundingClientRect();
        return rect.left >= -1 && rect.right <= innerWidth;
      }),
    )
    .toBe(true);
  await expect(sidebar.getByRole('button', { name: /^Queue / })).toBeInViewport();
  await page.screenshot({ path: 'target/visual-captures/hs2-jbtpnr-sidebar-mobile.png', animations: 'disabled' });
  await scrim.click({ position: { x: 380, y: 300 } });
  await workspace.hover();
  await page.mouse.wheel(0, -3000);
  await page.locator('[data-ticket-slug="HS2-M1"]').click();
  // The ticket pushes onto the phone navigation stack (HS2-AZTESX); its Pane content is the view's one
  // scroll owner.
  const pushed = page.locator('#app-compact-navigation [data-nav-key="reader:workspace-reader"]'),
    body = pushed.locator('[data-component="pane"] > .kui-pane__content').first();
  await expect
    .poll(() =>
      pushed.evaluate((node) => {
        const rect = node.getBoundingClientRect();
        return rect.left >= -1 && rect.right <= innerWidth + 1;
      }),
    )
    .toBe(true);
  await body.hover();
  await page.mouse.wheel(0, 600);
  await expect.poll(() => body.evaluate((node) => node.scrollTop)).toBeGreaterThan(0);
  await expect(pushed.getByRole('button', { name: 'Add Note', exact: true }).last()).toBeInViewport();
  await page.screenshot({ path: 'target/visual-captures/hs2-jbtpnr-inspector-mobile.png', animations: 'disabled' });
  await page.locator('#app-compact-navigation [data-nav-back]').first().click();
  await expect(pushed).toHaveCount(0);
  await expect(scrim).toHaveCount(0);
  await expect.poll(() => shell.evaluate((node) => node.scrollLeft)).toBe(0);
});

for (const initialWidth of [390, 1280]) {
  test(`keeps Clear typing in search before frames from ${initialWidth}px (HS2-NNNFFR)`, async ({ page }, testInfo) => {
    await page.setViewportSize({ width: initialWidth, height: 844 });
    await openDemoProject(page);
    const editor = page.getByRole('searchbox', { name: 'Search tickets' });
    const field = page.locator('[data-search-field-id="workspace-search"]');
    const outside = page.getByRole('button', { name: 'Add Project', exact: true });
    // Input tasks may arrive before the next frame. Hold only frames scheduled by
    // the Clear click so Playwright's ordinary pointer actionability still runs.
    await page.evaluate(() => {
      const request = window.requestAnimationFrame.bind(window);
      const cancel = window.cancelAnimationFrame.bind(window);
      const pending = new Map<number, FrameRequestCallback>();
      let clearing = false;
      let sequence = 0;
      document.addEventListener(
        'click',
        (event) => {
          clearing =
            event.target instanceof Element && Boolean(event.target.closest('[data-action="clear-ticket-search"]'));
        },
        true,
      );
      window.addEventListener('click', () => {
        clearing = false;
      });
      window.requestAnimationFrame = (callback) => {
        if (!clearing) return request(callback);
        pending.set(--sequence, callback);
        return sequence;
      };
      window.cancelAnimationFrame = (id) => {
        if (!pending.delete(id)) cancel(id);
      };
      Object.assign(window, {
        flushClearFrames: () => {
          const callbacks = [...pending.values()];
          pending.clear();
          for (const callback of callbacks) callback(performance.now());
        },
      });
    });
    const flushFrames = () =>
      page.evaluate(() => {
        (window as unknown as { flushClearFrames(): void }).flushClearFrames();
      });
    for (const width of [initialWidth, initialWidth === 390 ? 1280 : 390, initialWidth]) {
      await page.setViewportSize({ width, height: 844 });
      await page.getByRole('button', { name: 'Search tickets', exact: true }).click();
      await expect(editor).toBeFocused();
      for (let attempt = 0; attempt < 2; attempt += 1) {
        await editor.fill('has:attachment ');
        await expect(editor.locator('[data-component="search-field-token"]')).toHaveCount(1);
        await page.getByRole('button', { name: 'Clear search', exact: true }).click();
        // Never refocus or wait for focus before typing: c is also the page's create shortcut.
        await page.keyboard.type('continued');
        expect(
          await editor.evaluate((node) => ({ focused: document.activeElement === node, text: node.textContent })),
        ).toEqual({ focused: true, text: 'continued' });
        await expect(page.getByRole('dialog', { name: 'Create ticket', exact: true })).toHaveCount(0);
        await expect(field).toHaveAttribute('data-expanded', 'true');
        // An old clear must not collapse a newer replacement selection to a caret.
        await page.keyboard.press('ControlOrMeta+A');
        await flushFrames();
        await page.keyboard.type('next query');
        await expect(editor).toHaveText('next query');
      }
      await page.screenshot({
        path: testInfo.outputPath(`clear-focus-${initialWidth}-to-${width}.png`),
        animations: 'disabled',
      });
      await page.getByRole('button', { name: 'Clear search', exact: true }).click();
      await outside.focus();
      await flushFrames();
      await expect(outside).toBeFocused();
      await expect(field).toHaveAttribute('data-expanded', 'false');
    }
  });
}

test('blacks out the app behind a focused drawer terminal so nothing shows around it (HS2-JQPRXV)', async ({
  page,
}, testInfo) => {
  await page.addInitScript(() => {
    const viewport = Object.assign(new EventTarget(), { offsetLeft: 0, offsetTop: 0, width: 390, height: 844 });
    Object.defineProperty(window, 'visualViewport', { configurable: true, value: viewport });
    Object.defineProperty(window, '__setTerminalTestViewport', {
      configurable: true,
      value: (next: { left: number; top: number; width: number; height: number }) => {
        viewport.offsetLeft = next.left;
        viewport.offsetTop = next.top;
        viewport.width = next.width;
        viewport.height = next.height;
        viewport.dispatchEvent(new Event('resize'));
      },
    });
  });
  await page.setViewportSize({ width: 390, height: 844 });
  await openDemoProject(page, true);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  const drawer = page.locator('[data-component="terminal-drawer"]');
  await drawer.locator('[data-tab-kind="terminal"][data-terminal-id="codex-main"] .kui-tab-bar-item__select').click();
  await drawer.locator('.terminal-session:not([hidden]) .xterm-helper-textarea').focus();
  await expect(drawer).toHaveAttribute('data-focus-mode', 'true');
  // Shrink the focused terminal to a sub-viewport box (as the iOS keyboard does), leaving a gap below.
  await page.evaluate(() => {
    (
      window as unknown as {
        __setTerminalTestViewport: (next: { left: number; top: number; width: number; height: number }) => void;
      }
    ).__setTerminalTestViewport({ left: 4, top: 18, width: 382, height: 492 });
  });
  await expect
    .poll(async () => {
      const box = await drawer.boundingBox();
      return box && { y: Math.round(box.y), bottom: Math.round(box.y + box.height) };
    })
    .toEqual({ y: 18, bottom: 510 });
  // A point in the gap below the terminal box must be covered by the terminal backdrop, not the app.
  const coversGap = await page.evaluate(() => {
    const focus = document.querySelector('[data-component="terminal-drawer"][data-focus-mode="true"]');
    const hit = document.elementFromPoint(195, 700);
    return Boolean(focus && hit && (hit === focus || focus.contains(hit)));
  });
  expect(coversGap).toBe(true);
  await page.screenshot({ path: testInfo.outputPath('focus-blackout.png') });
});

test('opens the drawer grid tile More actions menu from a phone tap, in front of the terminal (HS2-V2CCN6)', async ({
  browser,
}, testInfo) => {
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true }),
    page = await context.newPage();
  await openDemoProject(page, true);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  const drawer = page.locator('[data-component="terminal-drawer"]');
  await drawer.getByRole('button', { name: 'Project Grid' }).tap();
  await expect(drawer).toHaveAttribute('data-mode', 'grid');
  const more = drawer.getByRole('button', { name: 'More Actions for Codex Main' });
  await more.tap();
  const menu = page.locator('[data-context-menu="terminal"]');
  await expect(menu.getByRole('menu', { name: 'Terminal Actions' })).toBeVisible();
  // Open plus Receive Feedback Notifications (HS2-H3S7YQ); never Hide.
  await expect(menu.locator('.kui-popup-menu__item')).toHaveCount(2);
  await expect(menu.locator('[data-action="set-feedback-primary"]')).toHaveCount(1);
  await expect(menu.getByText('Hide Terminal')).toHaveCount(0);
  // The menu must be painted in front of the terminal grid, not merely present in the DOM.
  const inFront = await menu.evaluate((node) => {
    const box = node.querySelector(':scope > .kui-popup-menu__menu')!.getBoundingClientRect(),
      hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
    return Boolean(hit && (hit === node || node.contains(hit)));
  });
  expect(inFront).toBe(true);
  await page.screenshot({ path: testInfo.outputPath('drawer-grid-tile-menu-phone.png') });
  await menu.getByText('Open').tap();
  await expect(menu).toHaveCount(0);
  await expect(drawer).toHaveAttribute('data-mode', 'dedicated');
  // The same menu opens from a magnified ("zoomed") drawer tile, in front of the magnified terminal.
  // Open focuses the terminal, which enters phone focus mode; leave it to reach the tab rail.
  const exitFocus = page.getByRole('button', { name: 'Exit terminal focus' });
  if (await exitFocus.isVisible()) await exitFocus.tap();
  await drawer.getByRole('button', { name: 'Project Grid' }).tap();
  await drawer
    .locator('[data-component="terminal-tile"][data-action="preview-terminal"] .terminal-tile__preview')
    .first()
    .tap();
  const magnified = drawer.getByRole('dialog', { name: /Magnified/ });
  await expect(magnified).toBeVisible();
  await magnified.getByRole('button', { name: 'More Actions for Codex Main' }).tap();
  await expect(menu.getByRole('menu').first()).toBeVisible();
  // The magnified terminal is a top-layer popover (HS2-Z9PQSC); the menu's own popup opens in the top
  // layer after it, so probe the visible menu item rather than the wrapper's positioning anchor.
  const item = menu.locator('.kui-popup-menu__item').first();
  await expect(item).toBeVisible();
  expect(
    await item.evaluate((node) => {
      const box = node.getBoundingClientRect(),
        hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
      return Boolean(hit && (hit === node || node.contains(hit) || hit.closest('[data-context-menu="terminal"]')));
    }),
  ).toBe(true);
  await page.screenshot({ path: testInfo.outputPath('drawer-magnified-tile-menu-phone.png') });
  await context.close();
});

test('keeps every tab strip horizontally scrollable only (HS2-QG4K9W)', async ({ browser }) => {
  for (const width of [390, 1440]) {
    const phone = width < 500,
      context = await browser.newContext({ viewport: { width, height: 844 }, hasTouch: phone, isMobile: phone }),
      page = await context.newPage();
    await openDemoProject(page, true);
    await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
    const drawerTabs = page.locator('.terminal-drawer__views .kui-tab-bar__tabs');
    await expect(drawerTabs).toBeVisible();
    // The drawer strip grows with its tabs rather than clipping them into a vertical scroll range.
    expect(await drawerTabs.evaluate((element) => element.scrollHeight - element.clientHeight)).toBeLessThanOrEqual(0);
    await page.locator('[data-ticket-slug]').first().click();
    await expect(page.locator('.ticket-inspector__tabs .kui-tab-bar__tabs').first()).toBeVisible();
    const strips = page.locator('.kui-tab-bar__tabs');
    await expect.poll(() => strips.count()).toBeGreaterThanOrEqual(phone ? 2 : 3);
    for (const strip of await strips.all()) {
      if (!(await strip.isVisible())) continue;
      expect(await strip.evaluate((element) => getComputedStyle(element).overflowY)).toBe('hidden');
      // Mobile WebKit has no mouse wheel; a programmatic vertical scroll proves the same thing in every
      // engine: the strip has no vertical range for any wheel or swipe to move (HS2-Y8KKWR).
      if (!(phone && browser.browserType().name() === 'webkit')) {
        const box = (await strip.boundingBox())!;
        await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
        await page.mouse.wheel(0, 40);
      }
      await strip.evaluate((element) => {
        element.scrollBy({ top: 40, behavior: 'instant' });
      });
      await expect.poll(() => strip.evaluate((element) => element.scrollTop)).toBe(0);
    }
    await context.close();
  }
});

test('keeps overflowing phone drawer tabs and actions reachable with free scrolling (HS2-3P7TZV, HS2-6CY096)', async ({
  browser,
}, testInfo) => {
  const context = await browser.newContext({
      viewport: { width: 390, height: 844 },
      deviceScaleFactor: 2,
      hasTouch: true,
      isMobile: true,
    }),
    page = await context.newPage();
  await openDemoProject(page, true, 1, [
    { id: 'codex-main', alive: true, busy: true, cwd: '/work/demo' },
    { id: 'terminal-feedback', alive: true, busy: false, cwd: '/work/demo' },
    { id: 'release-notes', alive: true, busy: false, cwd: '/work/demo' },
  ]);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  const drawer = page.locator('[data-component="terminal-drawer"]'),
    strip = drawer.locator('.terminal-drawer__views [data-kui-tab-list]'),
    gridTab = drawer.getByRole('button', { name: 'Project Grid' }),
    peers = drawer.locator('.terminal-drawer__views [data-tab-kind="terminal"]');
  await expect(peers).toHaveCount(3);
  await expect(strip).not.toHaveAttribute('data-snap-tabs', /.*/);
  // The expanded drawer and `transitioning=true` render together, so a later `false` is the end of the motion.
  const shell = page.locator('[data-component="app-shell"]');
  await expect(page.locator('#app-bottom-drawer')).toHaveAttribute('data-collapsed', 'false');
  await expect(shell).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
  expect(await strip.evaluate((node) => node.scrollWidth - node.clientWidth)).toBeGreaterThan(0);
  const createBox = await drawer.locator('[data-terminal-drawer-create]').boundingBox();
  expect((createBox?.x ?? Infinity) + (createBox?.width ?? 0)).toBeLessThanOrEqual(390);
  await peers.last().tap();
  await expect(peers.last()).toHaveAttribute('data-selected', 'true');
  await expect.poll(() => strip.evaluate((node) => node.scrollLeft)).toBeGreaterThan(0);
  // Without snap end room the last tab is still revealed (HS2-6CY096): whole when it fits, or from its start
  // when it is wider than the strip (content allocation, HS2-RDF0YF). The tolerance is the 1 px strip
  // border Kerf's non-snap reveal measures from (KF-6YXHHD).
  await expect
    .poll(() =>
      peers.last().evaluate((tab) => {
        const tabStrip = tab.closest<HTMLElement>('[data-kui-tab-list]')!,
          left = tabStrip.getBoundingClientRect().left + tabStrip.clientLeft,
          box = tab.getBoundingClientRect();
        const tolerance = tabStrip.clientLeft + 0.5;
        if (box.width > tabStrip.clientWidth) return Math.abs(box.left - left) <= tolerance;
        return box.left >= left - tolerance && box.right <= left + tabStrip.clientWidth + tolerance;
      }),
    )
    .toBe(true);
  await strip.screenshot({ path: testInfo.outputPath('hs2-6y8hsh-strip-after-reveal-390.png') });
  await drawer.getByRole('button', { name: 'New Drawer Item' }).tap();
  await expect(drawer.locator('[data-terminal-drawer-create] > .kui-popup-menu__trigger')).toHaveAttribute(
    'aria-expanded',
    'true',
  );
  await page.keyboard.press('Escape');
  await gridTab.tap();
  await expect(drawer).toHaveAttribute('data-mode', 'grid');
  await strip.screenshot({ path: testInfo.outputPath('hs2-6y8hsh-strip-grid-selected-390.png') });
  await page.screenshot({ path: testInfo.outputPath('hs2-6y8hsh-strip-grid-390-after.png') });
  await context.close();
});

test('resizing the phone drawer never focuses its terminal, only a tap does (HS2-YD7RZ7)', async ({
  browser,
}, testInfo) => {
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true }),
    page = await context.newPage();
  await openDemoProject(page, true);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  const shell = page.locator('[data-component="app-shell"]'),
    drawer = page.locator('[data-component="terminal-drawer"]'),
    terminalInput = drawer.locator('.terminal-session:not([hidden]) .xterm-helper-textarea');
  // Opening a terminal tab on a phone does not auto-focus it either.
  await drawer.locator('[data-tab-kind="terminal"][data-terminal-id="codex-main"] .kui-tab-bar-item__select').tap();
  await expect(drawer.locator('.terminal-session:not([hidden]) [data-geometry-ready="true"]')).toHaveCount(1);
  await expect(terminalInput).not.toBeFocused();
  await expect(shell).toHaveAttribute('data-terminal-focus-mode', 'false');

  const handle = page.locator('#app-bottom-drawer [data-kui-resize-handle]').first(),
    before = (await drawer.boundingBox())!.height;
  for (const delta of [-120, 80]) {
    const resize = await page.evaluateHandle((eventType) => {
      const state = { settled: false };
      window.addEventListener(
        eventType,
        () => {
          state.settled = true;
        },
        { once: true },
      );
      return state;
    }, TERMINAL_DRAWER_RESIZE_END_EVENT);
    const box = (await handle.boundingBox())!,
      x = box.x + box.width / 2,
      y = box.y + box.height / 2;
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x, y + delta / 2);
    await page.mouse.move(x, y + delta);
    await page.mouse.up();
    // The refit and automatic-focus guard run synchronously on the settled drawer event.
    await expect
      .poll(() => resize.evaluate(({ settled }) => settled), { message: 'terminal drawer resize settled' })
      .toBe(true);
    await resize.dispose();
    await expect(terminalInput).not.toBeFocused();
    await expect(shell).toHaveAttribute('data-terminal-focus-mode', 'false');
    await expect(drawer.locator('.terminal-drawer__rail')).toBeVisible();
  }
  expect((await drawer.boundingBox())!.height).not.toBe(before);
  await page.screenshot({ path: testInfo.outputPath('phone-drawer-after-resize.png') });

  // A direct tap on the terminal still focuses it and enters phone focus mode.
  await drawer.locator('.terminal-session:not([hidden]) .terminal-viewport').first().tap();
  await expect(terminalInput).toBeFocused();
  await expect(shell).toHaveAttribute('data-terminal-focus-mode', 'true');
  await context.close();
});

test('phone terminal drawer keeps the home-indicator inset below every content view and grows its minimum (HS2-ZEC4QV)', async ({
  page,
}, testInfo) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDemoProject(page, true);
  await page.evaluate(() => {
    document.documentElement.style.setProperty('--hotsheet-safe-area-bottom', '34px');
  });
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  const drawer = page.locator('[data-component="terminal-drawer"]'),
    handle = page.getByRole('separator', { name: 'Resize Terminal drawer' }),
    gap = (selector: string) =>
      page
        .locator(selector)
        .evaluateAll((nodes) => nodes.map((node) => innerHeight - node.getBoundingClientRect().bottom));
  await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
  // Kerf's Workbench pads the drawer's panel content by the bottom inset; the app adds no second one.
  await expect(page.locator('#app-bottom-drawer .kui-workbench__panel-content')).toHaveCSS('padding-bottom', '34px');
  await expect(drawer).toHaveCSS('padding-bottom', '0px');
  await expect.poll(() => gap('[data-component="terminal-drawer"] .terminal-drawer__content')).toEqual([34]);
  // The resize range reflects the padded minimum (228px usable + 34px inset).
  await expect(handle).toHaveAttribute('aria-valuemin', '262');
  await expect(handle).toHaveAttribute('aria-valuenow', '320');
  // Vertically scrolling grid (two across): the scroller itself ends above the inset.
  const grid = drawer.locator('.terminal-dashboard'),
    zoomIn = grid.getByRole('button', { name: /^Zoom In/ });
  await expect(grid).toHaveAttribute('data-fit', '2');
  await expect.poll(() => gap('[data-component="terminal-drawer"] .terminal-dashboard__content')).toEqual([34]);
  const zoomToolbar = grid.getByRole('toolbar', { name: 'Workspace Tile Zoom' });
  // The zoom toolbar hangs off the padded edge (its own 16px inset), not below it.
  expect((await gap('[data-component="terminal-drawer"] [aria-label="Workspace Tile Zoom"]'))[0]).toBeCloseTo(50, 0);
  await expect(zoomToolbar).toBeVisible();
  await page.screenshot({ path: testInfo.outputPath('drawer-grid-two-across.png'), animations: 'disabled' });
  // One-row grid (horizontal scrolling): every tile stops above the inset.
  await zoomIn.click();
  await expect(grid).toHaveAttribute('data-fit', '1');
  await expect
    .poll(async () => (await gap('[data-component="terminal-drawer"] .terminal-tile')).every((value) => value >= 34))
    .toBe(true);
  await page.screenshot({ path: testInfo.outputPath('drawer-grid-one-row.png'), animations: 'disabled' });
  // A single terminal view ends above the inset too.
  await drawer.locator('[data-tab-kind="terminal"][data-terminal-id="codex-main"] .kui-tab-bar-item__select').click();
  await expect(drawer.locator('.terminal-session:not([hidden]) [data-geometry-ready="true"]')).toHaveCount(1);
  await expect.poll(() => gap('[data-component="terminal-drawer"] .terminal-session:not([hidden])')).toEqual([34]);
  await page.screenshot({ path: testInfo.outputPath('drawer-single-terminal.png'), animations: 'disabled' });
  // Keyboard shrinking stops at the padded minimum, and one more step collapses the drawer.
  await handle.focus();
  for (let step = 0; step < 4; step += 1) await page.keyboard.press('ArrowDown');
  await expect(handle).toHaveAttribute('aria-valuenow', '262');
  await page.keyboard.press('ArrowDown');
  await expect(page.getByRole('button', { name: 'Show Terminal Drawer' })).toBeVisible();
});

test('Kerf drives the phone overlays: Escape closes, Tab stays inside, focus returns to the opener, and the desktop preference survives (HS2-Y1B1Y1)', async ({
  page,
  browserName,
}, testInfo) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDemoProject(page);
  const sidebar = page.locator('#app-left-rail'),
    inspector = page.locator('#app-right-rail'),
    scrim = page.locator('.app-shell__scrim'),
    showSidebar = page.getByRole('button', { name: 'Show Project Sidebar' });
  // The passive backdrop carries no app action; the outside press is Kerf's.
  await expect(scrim).toHaveCount(0);
  // WebKit never focuses a clicked button, so focus return is checked from a keyboard-activated opener.
  await activateKeepingFocus(showSidebar, browserName);
  await expect(sidebar).toHaveAttribute('data-collapsed', 'false');
  await expect(scrim).toBeVisible();
  await expect(scrim).not.toHaveAttribute('data-action', /.+/);
  // An open overlay takes focus; Tab cycles inside it rather than reaching the covered column. Kerf moves
  // every Tab itself (KF-ZYWBMY), so macOS WebKit's plain Tab, which skips buttons without Full Keyboard
  // Access, stays inside and wraps as well as its Option+Tab does (HS2-VRBQB2).
  await expect.poll(() => sidebar.evaluate((node) => node.contains(document.activeElement))).toBe(true);
  const keys = [...new Set(['Tab', 'Shift+Tab', focusTabKey(browserName), focusTabKey(browserName, { back: true })])];
  for (const key of keys) {
    const back = key.includes('Shift');
    // Each press keeps focus inside, moves it, and within a bounded number of presses wraps past an end.
    const positions: number[] = [];
    let wrapped = false;
    for (let step = 0; step < 200 && !wrapped; step += 1) {
      await page.keyboard.press(key);
      const position = await sidebar.evaluate((node) =>
        node.contains(document.activeElement) ? [...node.querySelectorAll('*')].indexOf(document.activeElement!) : -1,
      );
      expect(position, `${key} press ${step + 1} leaves the overlay`).toBeGreaterThanOrEqual(0);
      const previous = positions.at(-1);
      expect(position, `${key} press ${step + 1} does not move focus`).not.toBe(previous);
      if (previous !== undefined && (back ? position > previous : position < previous)) wrapped = true;
      positions.push(position);
    }
    expect(wrapped, `${key} wraps inside the overlay`).toBe(true);
  }
  // Escape closes it and focus returns to the control that opened it.
  await page.keyboard.press('Escape');
  await expect(sidebar).toHaveAttribute('data-collapsed', 'true');
  await expect(scrim).toHaveCount(0);
  await expect(showSidebar).toBeFocused();
  // A ticket tap pushes its reader with the sidebar closed (HS2-AZTESX); Back never touches the persisted
  // desktop inspector preference.
  await showSidebar.click();
  await expect(sidebar).toHaveAttribute('data-collapsed', 'false');
  await page.keyboard.press('Escape');
  await page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-M1"]').click();
  const pushed = page.locator('#app-compact-navigation [data-nav-key="reader:workspace-reader"]');
  await expect(pushed).toBeVisible();
  await expect(sidebar).toHaveAttribute('data-collapsed', 'true');
  await page.screenshot({ path: testInfo.outputPath('phone-pushed-ticket.png'), animations: 'disabled' });
  await page.locator('#app-compact-navigation [data-nav-back]').first().click();
  await expect(pushed).toHaveCount(0);
  await page.setViewportSize({ width: 1280, height: 800 });
  await expect(inspector).toHaveAttribute('data-collapsed', 'false');
  await expect(sidebar).toHaveAttribute('data-collapsed', 'false');
  await expect(inspector).toHaveAttribute('data-presentation', 'inline');
  expect(
    await page.evaluate(
      () =>
        (
          JSON.parse(localStorage.getItem('hotsheet.layout.workspace-preferences.v1') ?? '{}') as {
            inspectorVisible?: boolean;
          }
        ).inspectorVisible,
    ),
  ).not.toBe(false);
});

/** Height and sizing styles of a textarea, read from the live element. */
const textareaSizing = (textarea: import('@playwright/test').Locator) =>
  textarea.evaluate((node: HTMLTextAreaElement) => {
    const style = getComputedStyle(node);
    return {
      // Layout height, unaffected by a dialog's opening scale animation.
      height: node.offsetHeight,
      minHeight: Number.parseFloat(style.minHeight),
      resize: style.resize,
      fieldSizing: style.getPropertyValue('field-sizing'),
      overflows: node.scrollHeight > node.clientHeight + 1,
    };
  });
const textLines = (count: number) => Array.from({ length: count }, (_, index) => `Line ${index + 1}`).join('\n');

test('touch textareas grow with their content instead of offering a resize grip (HS2-6PC150)', async ({
  browser,
}, testInfo) => {
  const context = await browser.newContext({
      viewport: { width: 390, height: 844 },
      hasTouch: true,
      isMobile: true,
      colorScheme: 'dark',
    }),
    page = await context.newPage();
  expect(await page.evaluate(() => matchMedia('(pointer: coarse)').matches)).toBe(true);
  await openDemoProject(page);
  await expect(page.locator('[data-ticket-slug="HS2-M1"]')).toBeVisible();

  // New ticket details start at one comfortable line and grow line by line as the user types.
  await page.getByRole('button', { name: /New ticket/ }).tap();
  const dialog = page.locator('[data-dialog-component="quick-ticket-composer"]');
  await expect(dialog).toHaveJSProperty('open', true);
  const details = dialog.locator('[name="new-ticket-details"]');
  const empty = await textareaSizing(details);
  expect(empty).toMatchObject({ resize: 'none', fieldSizing: 'content', overflows: false });
  expect(empty.height).toBeGreaterThanOrEqual(empty.minHeight - 0.5);
  await details.tap();
  await details.fill(textLines(3));
  const three = await textareaSizing(details);
  expect(three.height).toBeGreaterThan(empty.height + 30);
  expect(three.overflows).toBe(false);
  await details.fill(textLines(8));
  const eight = await textareaSizing(details);
  expect(eight.height).toBeGreaterThan(three.height + 60);
  expect(eight.overflows).toBe(false);
  // Clearing shrinks it back, and typing again grows it again.
  await details.fill('');
  expect((await textareaSizing(details)).height).toBeCloseTo(empty.height, 0);
  await details.fill(textLines(4));
  expect((await textareaSizing(details)).height).toBeGreaterThan(three.height);
  await page.screenshot({ path: testInfo.outputPath('touch-new-ticket-details-grown.png') });
  // A long entry grows past the screen; the dialog scrolls so its actions stay reachable.
  await details.fill(textLines(30));
  const cancel = dialog.getByRole('button', { name: 'Cancel' });
  await cancel.scrollIntoViewIfNeeded();
  await expect(cancel).toBeInViewport();
  await cancel.tap();
  await expect(dialog).toHaveJSProperty('open', false);

  // The inspector's details editor and the note composer grow the same way.
  await page.locator('[data-ticket-slug="HS2-M1"]').tap();
  // The tap pushes the ticket's reader onto the phone navigation stack (HS2-AZTESX).
  const inspector = page.locator('#app-compact-navigation [data-nav-key="reader:workspace-reader"]');
  await inspector
    .locator('[data-action="edit-markdown"]')
    .first()
    .click({ position: { x: 4, y: 4 } });
  const source = inspector.locator('[name="markdown-source"]');
  await expect(source).toBeFocused();
  const sourceEmpty = await textareaSizing(source);
  expect(sourceEmpty).toMatchObject({ resize: 'none', fieldSizing: 'content' });
  await source.fill(textLines(10));
  const sourceGrown = await textareaSizing(source);
  expect(sourceGrown.height).toBeGreaterThan(sourceEmpty.height + 60);
  expect(sourceGrown.overflows).toBe(false);
  await inspector.getByRole('button', { name: 'Add Note', exact: true }).first().tap();
  const note = inspector.getByRole('textbox', { name: 'New note' });
  await expect(note).toBeVisible();
  const noteEmpty = await textareaSizing(note);
  expect(noteEmpty).toMatchObject({ resize: 'none', fieldSizing: 'content' });
  await note.fill(textLines(9));
  const noteGrown = await textareaSizing(note);
  expect(noteGrown.height).toBeGreaterThan(noteEmpty.height + 40);
  expect(noteGrown.overflows).toBe(false);
  await context.close();
});

test('fine-pointer textareas keep the vertical resize grip and fixed sizing (HS2-6PC150)', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  expect(await page.evaluate(() => matchMedia('(pointer: coarse)').matches)).toBe(false);
  await openDemoProject(page);
  await page.getByRole('button', { name: /New ticket/ }).click();
  const details = page.locator('[data-dialog-component="quick-ticket-composer"] [name="new-ticket-details"]');
  const before = await textareaSizing(details);
  expect(before).toMatchObject({ resize: 'vertical', fieldSizing: 'fixed' });
  await details.fill(textLines(8));
  const after = await textareaSizing(details);
  // A fixed-size field scrolls its text instead of growing line by line; the grip resizes it.
  expect(after.height).toBeLessThan(before.height + 8);
  expect(after.overflows).toBe(true);
});

test('side panels settle cleanly across a 1280 -> 390 -> 1280 resize with the sidebar and inspector open (HS2-D2GC8Q)', async ({
  page,
}) => {
  // Crossing to the phone layout closes both side panels by design (HS2-ZK51WP); the inspector
  // that looked "offset and clipped on the right" right after the resize was that close still
  // sliding out. Pin that each panel settles fully closed, reopens fully inside the viewport,
  // and returns to its inline desktop geometry.
  await page.setViewportSize({ width: 1280, height: 844 });
  await openDemoProject(page);
  await page.locator('[data-ticket-slug="HS2-M1"]').click();
  const sidebar = page.locator('#app-left-rail'),
    inspector = page.locator('#app-right-rail');
  const settled = async () => {
    // A phone renders no right rail (HS2-AZTESX), so only the rails present settle.
    for (const rail of [sidebar, inspector])
      if ((await rail.count()) > 0)
        await rail.locator('> .kui-workbench__panel-content').evaluate(async (node) => {
          // A cancelled animation's `finished` rejects; it is settled, not a failure (HS2-QVHFMX).
          await Promise.all(node.getAnimations().map((animation) => animation.finished.catch(() => undefined)));
        });
  };
  // How much of each rail's panel content is on screen (0 when fully slid out).
  const onScreen = (rail: typeof sidebar) =>
    rail.locator('> .kui-workbench__panel-content').evaluate((node) => {
      const rect = node.getBoundingClientRect();
      return Math.max(0, Math.min(rect.right, innerWidth) - Math.max(rect.left, 0));
    });
  const geometry = (rail: typeof sidebar) =>
    rail.locator('> .kui-workbench__panel-content').evaluate((node) => {
      const rect = node.getBoundingClientRect();
      return { left: Math.round(rect.left), right: Math.round(rect.right), width: Math.round(rect.width) };
    });
  await expect(sidebar).toHaveAttribute('data-collapsed', 'false');
  await expect(inspector).toHaveAttribute('data-collapsed', 'false');
  await settled();
  const desktop = { sidebar: await geometry(sidebar), inspector: await geometry(inspector) };
  expect(desktop.inspector.right).toBe(1280);
  await page.screenshot({ path: 'target/visual-captures/hs2-d2gc8q-1280-before.png' });

  await page.setViewportSize({ width: 390, height: 844 });
  await expect(sidebar).toHaveAttribute('data-collapsed', 'true');
  // A phone has no right rail; the ticket pushes onto the navigation stack instead (HS2-AZTESX).
  await expect(inspector).toHaveCount(0);
  await sidebar.locator('> .kui-workbench__panel-content').evaluate(async (node) => {
    await Promise.all(node.getAnimations().map((animation) => animation.finished.catch(() => undefined)));
  });
  expect(await onScreen(sidebar)).toBe(0);
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(390);
  await page.screenshot({ path: 'target/visual-captures/hs2-d2gc8q-390-settled.png' });

  await page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-M1"]').click();
  const pushed = page.locator('#app-compact-navigation [data-nav-key="reader:workspace-reader"]');
  await expect(pushed).toBeVisible();
  await expect
    .poll(() =>
      pushed.evaluate((node) => {
        const rect = node.getBoundingClientRect();
        return { left: Math.round(rect.left), right: Math.round(rect.right) };
      }),
    )
    .toEqual({ left: 0, right: 390 });
  await page.screenshot({ path: 'target/visual-captures/hs2-d2gc8q-390-inspector.png' });
  await page.locator('#app-compact-navigation [data-nav-back]').first().click();
  await expect(pushed).toHaveCount(0);
  await page.getByRole('button', { name: 'Show Project Sidebar' }).click();
  await expect(sidebar).toHaveAttribute('data-collapsed', 'false');
  await settled();
  const phoneSidebar = await geometry(sidebar);
  expect(phoneSidebar.left).toBe(0);
  expect(phoneSidebar.right).toBeLessThanOrEqual(390);
  await page.screenshot({ path: 'target/visual-captures/hs2-d2gc8q-390-sidebar.png' });

  await page.setViewportSize({ width: 1280, height: 844 });
  await expect(sidebar).toHaveAttribute('data-collapsed', 'false');
  await expect(inspector).toHaveAttribute('data-collapsed', 'false');
  await settled();
  expect({ sidebar: await geometry(sidebar), inspector: await geometry(inspector) }).toEqual(desktop);
  await page.screenshot({ path: 'target/visual-captures/hs2-d2gc8q-1280-after.png' });
});

test('pane chrome draws scroll dividers only while content scrolls beneath it (HS2-TAZJ0V)', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 420 });
  await openDemoProject(page);
  await page.getByRole('button', { name: 'Show Project Sidebar' }).click();
  const sidebar = page.locator('#app-left-rail [data-component="pane"]').first(),
    header = sidebar.locator('> .kui-pane__header'),
    footer = sidebar.locator('> .kui-pane__footer'),
    content = sidebar.locator('> .kui-pane__content');
  // The app root calls wireScrollDividers once; at the top only the footer has content beyond it.
  await expect(footer).toHaveAttribute('data-scroll-divider', /t/);
  await expect(header).not.toHaveAttribute('data-scroll-divider', /b/);
  await content.evaluate((node) => {
    node.scrollTo({ top: node.scrollHeight });
  });
  await expect(header).toHaveAttribute('data-scroll-divider', /b/);
  await expect(footer).not.toHaveAttribute('data-scroll-divider', /t/);
  await content.evaluate((node) => {
    node.scrollTo({ top: 0 });
  });
  await expect(header).not.toHaveAttribute('data-scroll-divider', /b/);
});

const hostSocketPath = '/__hotsheet/project-api/demo-checkout/rt/host/ws';

function mockReportingSidebarHost(page: Page) {
  return mockHostChannel(page, hostSocketPath, {
    [HOST_CPU_TOPIC]: {
      seq: 1,
      status: 'live',
      sampled_at: new Date().toISOString(),
      busy_percent: 42,
      core_percent: [42],
      interval_ms: 2_000,
    },
  });
}

test('keeps the Project Pane until the selected host reports and remembers Host Stats (HS2-4F4EBG)', async ({
  page,
}, testInfo) => {
  const pageKey = 'hotsheet.project.demo-checkout.sidebar-page';
  const cpuEndpoint = /\/host-health\/cpu\?/u;
  const noReport = { status: 404, json: { error: 'Host statistics unavailable' } };
  const now = Date.now();
  let reporting = false;
  let publishStale!: () => void;
  const nextSample = new Promise<void>((resolve) => {
    publishStale = resolve;
  });
  await page.clock.setFixedTime(now);
  await page.setViewportSize({ width: 390, height: 420 });
  // HS2-A6AYZ7: this case intentionally exercises the legacy CPU fallback, including
  // its HTTP status transitions. The peer must negotiate an incompatible protocol first.
  await page.routeWebSocket(
    (url) => url.pathname === hostSocketPath,
    (socket) => {
      socket.onMessage((raw) => {
        const message = tryParseJson(raw.toString());
        if (isRecord(message) && message.type === 'hello')
          socket.send(JSON.stringify({ type: 'incompatible', protocol: REALTIME_PROTOCOL + 1 }));
      });
    },
  );
  await openDemoProject(page, undefined, undefined, undefined, undefined, { channels: ['tickets'] });
  await page.evaluate((key) => {
    localStorage.setItem(key, 'host-stats');
  }, pageKey);
  await page.route(cpuEndpoint, async (route) => {
    if (!reporting) return route.fulfill(noReport);
    const after = new URL(route.request().url()).searchParams.get('after');
    if (after === '2') return route.fulfill({ status: 503, json: { error: 'Host disconnected' } });
    if (after === '1') await nextSample;
    const stale = after === '1';
    const frame: HostCpuFrame = {
      seq: stale ? 2 : 1,
      status: 'live',
      sampled_at: new Date(now - (stale ? 60_000 : 0)).toISOString(),
      busy_percent: 42,
      core_percent: [42],
      interval_ms: 2_000,
    };
    return route.fulfill({ json: frame });
  });

  const sidebar = page.locator('#app-left-rail [data-component="pane"]').first(),
    content = sidebar.locator('> .kui-pane__content'),
    footer = sidebar.locator('> .kui-pane__footer'),
    pager = sidebar.locator('#project-sidebar-pages'),
    compact = content.locator('[data-host-resource-summary="compact"]'),
    hostStats = sidebar.locator('[data-host-stats-page]'),
    hostHeader = hostStats.locator('[data-host-header="local"]');
  try {
    const request = page.waitForResponse((response) => cpuEndpoint.test(response.url()) && response.status() === 404);
    await showProjectSidebarAt(page, 390, 420);
    await request;
    await expect(pager).toHaveCount(0);
    await expect(compact).toBeVisible();
    await expect(footer).toHaveAttribute('data-scroll-divider', /t/u);
    await footer.screenshot({ path: testInfo.outputPath('project-pane-phone-footer-divider.png') });

    reporting = true;
    await expect(pager).toHaveAttribute('data-page', 'host-stats');
    await expect(hostStats.getByRole('region', { name: 'CPU: 42%', exact: true })).toBeVisible();
    // The header states the report's real freshness (HS2-34KY0D).
    await expect(hostHeader).toContainText('This computer · updated just now');
    await sidebar.screenshot({ path: testInfo.outputPath('host-stats-first-report-phone.png') });
    const shell = page.locator('[data-component="app-shell"]'),
      scale = await page.evaluate(() => devicePixelRatio);
    for (const [label, width] of [
      ['wide', 1440],
      ['medium', 1024],
      ['phone', 390],
      ['wide-return', 1440],
    ] as const) {
      await showProjectSidebarAt(page, width);
      await expect(pager).toHaveAttribute('data-page', 'host-stats');
      await expect(hostStats.getByRole('region', { name: 'CPU: 42%', exact: true })).toBeVisible();
      // The sidebar crop is the same at every width, so capture the whole viewport: the image then
      // shows the shell at this width, including the narrow-to-wide return (HS2-CBC8BA).
      await expect.poll(async () => Math.round((await shell.boundingBox())!.width)).toBe(width);
      await expectProjectSidebarLayout(page, true);
      await waitForSettledMotion(page);
      const capture = await page.screenshot({
        path: testInfo.outputPath(`host-stats-report-${label}.png`),
        animations: 'disabled',
      });
      expect(pngSize(capture)).toEqual({ width: width * scale, height: 900 * scale });
    }
    const disconnected = page.waitForResponse(
      (response) => cpuEndpoint.test(response.url()) && response.status() === 503,
    );
    await showProjectSidebarAt(page, 390, 420);
    publishStale();
    await expect(hostStats.getByRole('region', { name: 'CPU: Unavailable', exact: true })).toBeVisible();
    await expect(pager).toHaveAttribute('data-page', 'host-stats');
    // A sample already past its cutoff is never "updated just now" (HS2-34KY0D), and the host's later
    // disconnect keeps the last report's age rather than claiming a current one.
    await expect(hostHeader).toContainText('This computer · not updating · last report 1m ago');
    await expect(hostHeader).not.toContainText('updated just now');
    expect(await page.evaluate(() => [innerWidth, innerHeight])).toEqual([390, 420]);
    await sidebar.screenshot({ path: testInfo.outputPath('host-stats-stale-phone.png') });
    await disconnected;
    await expect(hostHeader).toContainText('This computer · not updating · last report 1m ago');
    await showProjectSidebarAt(page, 1440, 900);
    await expect(hostHeader).toContainText('not updating · last report 1m ago');
    expect(await page.evaluate(() => [innerWidth, innerHeight])).toEqual([1440, 900]);
    await sidebar.screenshot({ path: testInfo.outputPath('host-stats-stale-wide.png') });
    await showProjectSidebarAt(page, 390);

    reporting = false;
    await page.reload();
    await expect(compact).toBeVisible();
    await expect(pager).toHaveCount(0);
    expect(await page.evaluate((key) => localStorage.getItem(key), pageKey)).toBe('host-stats');
  } finally {
    publishStale();
  }
});

test('Project and Host Stats pages each drive the sidebar Pane scroll dividers (HS2-Q7GQWJ)', async ({
  page,
}, testInfo) => {
  // Kerf pairs Pane chrome with a sole-child PagedView's active page (KF-71MMW9, KF-ES1T1R) through the
  // same app-root wireScrollDividers call that HS2-TAZJ0V pins for the single-page Pane.
  await page.setViewportSize({ width: 1440, height: 600 });
  await mockReportingSidebarHost(page);
  await openDemoProject(page, undefined, undefined, undefined, undefined, { channels: ['tickets'] });

  const sidebar = page.locator('#app-left-rail [data-component="pane"]').first(),
    header = sidebar.locator('> .kui-pane__header'),
    footer = sidebar.locator('> .kui-pane__footer'),
    pager = sidebar.locator('#project-sidebar-pages'),
    scroller = (id: string) => pager.locator(`.kui-paged-view__page[data-paged-view-page="${id}"]`);

  /** Scroll the page to `at` (0 start, 0.5 middle, 1 end) and expect the chrome to follow it. */
  async function expectDividers(id: string, at: number, capture?: string) {
    const page_ = scroller(id);
    const range = await page_.evaluate((node, fraction) => {
      node.scrollTo({ top: Math.round((node.scrollHeight - node.clientHeight) * fraction), behavior: 'instant' });
      return node.scrollHeight - node.clientHeight;
    }, at);
    // The page must overflow, or a missing divider would prove nothing.
    expect(range).toBeGreaterThan(16);
    if (at > 0) await expect(header).toHaveAttribute('data-scroll-divider', /b/u);
    else await expect(header).not.toHaveAttribute('data-scroll-divider', /b/u);
    if (at < 1) await expect(footer).toHaveAttribute('data-scroll-divider', /t/u);
    else await expect(footer).not.toHaveAttribute('data-scroll-divider', /t/u);
    if (capture) await sidebar.screenshot({ path: testInfo.outputPath(capture), animations: 'disabled' });
  }

  async function select(id: 'project' | 'host-stats') {
    const label = id === 'project' ? 'Page 1 of 2: Project' : 'Page 2 of 2: Host Stats';
    // Both pages exist while the host reports; clicking the already-selected tab is a no-op.
    await expect(pager).toHaveAttribute('data-page', /^(?:project|host-stats)$/u);
    if ((await pager.getAttribute('data-page')) !== id) await pager.getByRole('tab', { name: label }).click();
    await expect(pager).toHaveAttribute('data-page', id);
    // Wait for the page slide to come to rest, so the chrome and captures show the settled page.
    await expect
      .poll(() =>
        scroller(id).evaluate((node) =>
          Math.round(node.getBoundingClientRect().left - node.parentElement!.getBoundingClientRect().left),
        ),
      )
      .toBe(0);
  }

  try {
    await showProjectSidebarAt(page, 1440, 600);
    await expect(pager).toHaveAttribute('data-page', 'project');
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [label, width] of [
        ['wide', 1440],
        ['medium', 1024],
        ['narrow', 390],
        ['wide-return', 1440],
      ] as const) {
        // Short enough that both pages overflow, at the phone height HS2-TAZJ0V uses.
        await showProjectSidebarAt(page, width, width < 1024 ? 420 : 600);
        await expectProjectSidebarLayout(page, true);
        await select('project');
        // Each page keeps its own scroll position; the checks below scroll it to start, middle and end.
        await expectDividers('project', 0, `project-top-${label}-${scheme}.png`);
        await expectDividers('project', 0.5, `project-middle-${label}-${scheme}.png`);
        await expectDividers('project', 1, `project-bottom-${label}-${scheme}.png`);
        await select('host-stats');
        // The Project page stays at its end while the Host Stats page's own position drives the chrome.
        await expectDividers('host-stats', 0, `host-stats-top-${label}-${scheme}.png`);
        await expectDividers('host-stats', 0.5, `host-stats-middle-${label}-${scheme}.png`);
        await expectDividers('host-stats', 1, `host-stats-bottom-${label}-${scheme}.png`);
        // Back on Project, its retained end position drives the chrome again.
        await select('project');
        await expect(header).toHaveAttribute('data-scroll-divider', /b/u);
        await expect(footer).not.toHaveAttribute('data-scroll-divider', /t/u);
        await expectDividers('project', 0);
      }
    }
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
  }
});

test('the Project sidebar footer and page dots fit the 600px desktop floor and a short phone (HS2-K0DMGD)', async ({
  page,
}, testInfo) => {
  // The AppShell's 1024x600 floor (docs/ux-components.md 2.1) is what the desktop host enforces. At that
  // height the sidebar Pane's footer and the PagedView page dots must stay on screen and clickable.
  await page.setViewportSize({ width: 1440, height: 600 });
  await mockReportingSidebarHost(page);
  await openDemoProject(page, undefined, undefined, undefined, undefined, { channels: ['tickets'] });

  const sidebar = page.locator('#app-left-rail [data-component="pane"]').first(),
    footer = sidebar.locator('> .kui-pane__footer'),
    pager = sidebar.locator('#project-sidebar-pages'),
    drive = footer.getByRole('button', { name: /^Drive with /u }),
    dot = (name: string) => pager.getByRole('tab', { name, exact: true });

  try {
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [label, width, height] of [
        ['wide', 1440, 600],
        ['medium', 1024, 600],
        ['narrow', 390, 420],
        ['wide-return', 1440, 600],
      ] as const) {
        await showProjectSidebarAt(page, width, height);
        await expectProjectSidebarLayout(page, true);
        await expect(pager).toHaveAttribute('data-page', /^(?:project|host-stats)$/u);
        const viewport = await page.evaluate(() => innerHeight);
        expect(viewport).toBe(height);
        // The Pane ends at the window's bottom edge, not below it.
        await expect
          .poll(async () => {
            const box = (await sidebar.boundingBox())!;
            return Math.round(box.y + box.height);
          })
          .toBeLessThanOrEqual(height);
        await expect(footer).toBeInViewport({ ratio: 1 });
        await expect(drive).toBeInViewport({ ratio: 1 });
        // A trial click runs the hit-target check without starting a Drive turn.
        await drive.click({ trial: true });
        for (const [name, id] of [
          ['Page 2 of 2: Host Stats', 'host-stats'],
          ['Page 1 of 2: Project', 'project'],
        ] as const) {
          await expect(dot(name)).toBeInViewport({ ratio: 1 });
          await dot(name).click();
          await expect(pager).toHaveAttribute('data-page', id);
        }
        await waitForSettledMotion(page);
        await page.screenshot({
          path: testInfo.outputPath(`sidebar-floor-${label}-${width}x${height}-${scheme}.png`),
          animations: 'disabled',
        });
      }
    }
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
  }
});

test('opening project statistics on a phone leaves the UI interactive, with no stranded scrim (HS2-S2XQP8, HS2-G9R4WG)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  // The server's `GET /checkouts/{id}/confidence-report` shape, with the user's report's band totals.
  const band = (
    name: string,
    range: string,
    completions: number,
    verified: number,
    reopened: number,
    mean?: number,
  ) => ({
    band: name,
    range,
    completions,
    verified,
    reopened,
    pending: completions - verified - reopened,
    ...(verified + reopened ? { reopen_rate: reopened / (verified + reopened) } : {}),
    ...(mean === undefined ? {} : { mean_confidence: mean }),
  });
  await openDemoProject(page);
  // Registered after the fixture's catch-all route so it takes precedence.
  await page.route('**/checkouts/demo-checkout/confidence-report', (route) =>
    route.fulfill({
      json: {
        completions: 1880,
        scored: 559,
        bands: [
          band('verified', '90-100', 275, 254, 3, 94.1),
          band('assumed', '70-89', 283, 242, 9, 81.6),
          band('partial', '40-69', 1, 1, 0, 60),
          band('unverified', '0-39', 0, 0, 0),
          band('unscored', 'no score', 1321, 1170, 41),
        ],
        events: [
          { slug: 'HS2-YMG48C', completed_at: '2026-10-11T06:00:00Z', confidence: 78, outcome: 'pending' },
          { slug: 'HS2-79TVFH', completed_at: '2026-10-11T05:00:00Z', confidence: 78, outcome: 'pending' },
          { slug: 'HS2-Q1WCCY', completed_at: '2026-10-10T05:00:00Z', confidence: 92, outcome: 'verified' },
          ...Array.from({ length: 5 }, (_, index) => ({
            slug: `HS2-STAT${index}`,
            completed_at: `2026-10-0${index + 1}T05:00:00Z`,
            confidence: 88,
            outcome: 'verified',
          })),
        ],
      },
    }),
  );
  await page.route('**/checkouts/demo-checkout/analytics', (route) =>
    route.fulfill({
      json: {
        stores: [
          {
            store_id: 'demo-store',
            ticket_flow: {
              total: 12,
              open: 7,
              completed: 5,
              current_by_status: { 'Not Started': 3, Started: 4, Completed: 5 },
              current_by_category: { feature: 6, bug: 4, task: 2 },
              throughput_by_day: { '2026-10-30': 2 },
              cycle_time_seconds: { samples: 5, average: 172800, p50: 86400, p95: 345600 },
              historical_cumulative_flow_available: false,
            },
            usage: {
              events: 8,
              tokens_in: 120000,
              tokens_out: 35000,
              cost_usd: 2.48,
              by_model: { 'model-a': 2.48 },
              by_ticket: {},
              by_day: {},
            },
          },
        ],
        unavailable_sources: [],
      },
    }),
  );
  const git = (totalBytes: number) => ({
    loose_objects: 0,
    loose_bytes: 0,
    packed_objects: 9,
    packs: 1,
    packed_bytes: totalBytes,
    total_bytes: totalBytes,
  });
  await page.route('**/checkouts/demo-checkout/repository/size', (route) =>
    route.fulfill({
      json: {
        checkout_id: 'demo-checkout',
        thresholds: { warning_bytes: 5_000_000_000, critical_bytes: 10_000_000_000 },
        level: 'ok',
        entries: [
          {
            kind: 'code',
            label: 'demo',
            locator: '/work/demo',
            status: 'measured',
            git: git(94_000_000),
            shared_with_code: false,
            level: 'ok',
          },
          {
            kind: 'ticket_store',
            connection_id: 'local',
            provider: 'git',
            label: 'demo.hs2',
            locator: '/work/demo.hs2',
            status: 'measured',
            git: git(794_000_000),
            attachments: { bytes: 80_000_000, files: 112, truncated: false },
            shared_with_code: false,
            level: 'ok',
          },
        ],
      },
    }),
  );
  const shell = page.locator('[data-component="app-shell"]'),
    scrim = page.locator('.app-shell__scrim'),
    calibration = page.locator('[data-component="confidence-calibration"]');
  await expect(shell).toHaveAttribute('data-mobile', 'true');
  // Open stats from the open phone sidebar (its project summary) and from the strip's chart button.
  await page.getByRole('button', { name: 'Show Project Sidebar' }).click();
  await expect(scrim).toBeVisible();
  await page.locator('[data-component="project-summary"]').click();
  await expect(shell).toHaveAttribute('data-mode', 'stats');
  await expect(page.getByRole('region', { name: 'demo Project Statistics' })).toBeVisible();
  await expect(scrim).toHaveCount(0);
  // Nothing covers the page: the topmost element at the centre belongs to the statistics region.
  const hit = await page.evaluate(() =>
    Boolean(
      document
        .elementFromPoint(window.innerWidth / 2, window.innerHeight / 2)
        ?.closest('section[aria-label="demo Project Statistics"]'),
    ),
  );
  expect(hit).toBe(true);
  await expect(calibration).toHaveAttribute('data-state', 'ready');
  await expect(calibration).toContainText('1880 completions, 559 scored');
  const statsContent = page.getByRole('region', { name: 'demo Project Statistics' }).locator('> .kui-pane__content');
  await expect.poll(() => statsContent.evaluate((node) => node.scrollHeight - node.clientHeight)).toBeGreaterThan(0);
  await statsContent.hover();
  await page.mouse.wheel(0, 400);
  await expect.poll(() => statsContent.evaluate((node) => node.scrollTop)).toBeGreaterThan(0);
  await statsContent.evaluate((node) => {
    node.scrollTo({ top: node.scrollHeight });
  });
  await expect(page.getByRole('heading', { name: 'Ticket store: demo.hs2' })).toBeInViewport();
  await page.screenshot({ path: test.info().outputPath('hs2-s2xqp8-phone-stats.png') });
  await page.screenshot({ path: 'target/visual-captures/hs2-dx3eww-project-stats-phone.png' });
  // The Pane remains the sole scroll owner while the phone stats page stays interactive.
  await expect(page.locator('.app-shell__workspace')).toHaveJSProperty('scrollTop', 0);
  await expect(scrim).toHaveCount(0);
  for (const width of [390, 768]) {
    await page.setViewportSize({ width, height: 844 });
    await expect(page.getByRole('region', { name: 'demo Project Statistics' })).toBeVisible();
    await expectDroppedPhoneInspector(page);
  }
  // The project Select returns to the project, where the scrim follows the remembered rail again.
  const strip = page.locator('.project-tab-bar');
  await strip.getByRole('button', { name: 'Cross-Project Stats' }).click();
  const crossProjectStats = page.getByRole('region', { name: 'Cross-Project Stats' });
  await expect(crossProjectStats).toBeVisible();
  await expect(crossProjectStats.locator('[data-component="stats-dashboard"]')).toContainText('12');
  await expectDroppedPhoneInspector(page);
  await expect(scrim).toHaveCount(0);
  // Back to project stats at a wide viewport, with the same loaded report and no scrim.
  await page.setViewportSize({ width: 1280, height: 800 });
  await strip.getByRole('tab', { name: 'demo' }).click();
  await expect(shell).toHaveAttribute('data-mode', 'project');
  await page.locator('[data-component="project-summary"]').click();
  await expect(shell).toHaveAttribute('data-mode', 'stats');
  await expect(calibration).toHaveAttribute('data-state', 'ready');
  await expect(scrim).toHaveCount(0);
  // Wide stats keeps the rails the user left in place, showing their empty states (HS2-MGQDY2).
  await expect(page.locator('#app-left-rail')).toHaveCount(1);
  await expect(page.locator('#app-right-rail')).toHaveCount(1);
  await strip.getByRole('button', { name: 'Cross-Project Stats' }).click();
  await expect(page.locator('#app-left-rail')).toHaveCount(1);
  await page.screenshot({ path: 'target/visual-captures/hs2-mgqdy2-cross-project-stats-wide.png' });
  await strip.getByRole('tab', { name: 'demo' }).click();
  await page.locator('[data-component="project-summary"]').click();
  await expect(calibration).toHaveAttribute('data-state', 'ready');
  await expect.poll(() => statsContent.evaluate((node) => node.scrollHeight - node.clientHeight)).toBeGreaterThan(0);
  await statsContent.hover();
  await page.mouse.wheel(0, 400);
  await expect.poll(() => statsContent.evaluate((node) => node.scrollTop)).toBeGreaterThan(0);
  await page.screenshot({ path: test.info().outputPath('hs2-s2xqp8-wide-stats.png') });
  await page.setViewportSize({ width: 2048, height: 1128 });
  await statsContent.evaluate((node) => {
    node.scrollTo({ top: 0 });
  });
  await page.screenshot({ path: 'target/visual-captures/hs2-dx3eww-project-stats-wide-top.png' });
  await statsContent.hover();
  await page.mouse.wheel(0, 2000);
  await expect.poll(() => statsContent.evaluate((node) => node.scrollTop)).toBeGreaterThan(0);
  await expect(page.getByRole('heading', { name: 'Ticket store: demo.hs2' })).toBeInViewport();
  await page.screenshot({ path: 'target/visual-captures/hs2-dx3eww-project-stats-wide-bottom.png' });
});
