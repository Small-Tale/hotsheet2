import { expect, test } from '@playwright/test';

import { defined } from '../src/test-defined';
import { openMockedProject } from './open-mocked-project';
import { waitForSettledMotion } from './settled-motion';
import { installTerminalFixture, project } from './terminal-feedback-fixture';

test.use({ deviceScaleFactor: 2 });

// HS2-MDJCV9 supersedes HS2-A7QPW4's shrink-then-scroll: a local project tab keeps its full width. At
// 1024px with the drawer grid open the bar has no room left for this tab, so the strip yields its stages:
// the Global Dashboards buttons fold into one menu and the launcher compacts to "Ticket…", which gives the
// tab its whole name back. Under Kerf's content allocation (HS2-JS47HP, KF-NC70QT) the tab is never cut to
// the strip, even before the stages yield.
test('keeps a project tab name whole at medium width with the drawer grid open by yielding the strip (HS2-A7QPW4)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await installTerminalFixture(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  const drawer = page.locator('[data-component="terminal-drawer"]');
  await drawer.getByRole('button', { name: 'Project Grid' }).click();
  const tab = page.locator('[data-component="project-tab-bar"] [data-tab-kind="project"]');
  const label = tab.locator('.kui-tab-bar-item__name');
  const strip = page.locator('[data-component="project-tab-bar"] .kui-tab-bar__tabs');
  const bar = page.locator('.project-tab-bar:not(.project-tab-bar--mobile)');
  const launcher = bar.locator('[data-component="quick-ticket-composer-launcher"]');
  const dashboardMenu = bar.locator('[data-dashboard-menu]');
  const geometry = () =>
    tab.evaluate((element) => {
      const name = element.querySelector<HTMLElement>('.kui-tab-bar-item__name')!;
      const scroller = element.closest<HTMLElement>('.kui-tab-bar__tabs')!;
      const tabRect = element.getBoundingClientRect();
      const stripRect = scroller.getBoundingClientRect();
      return {
        ellipsized: name.scrollWidth > name.clientWidth,
        textOverflow: getComputedStyle(name).textOverflow,
        insideStrip: tabRect.left >= stripRect.left - 2 && tabRect.right <= stripRect.right + 2,
      };
    });
  await expect(label).toHaveText('Terminal feedback');
  await expect.poll(geometry).toMatchObject({ ellipsized: false, insideStrip: true });
  await expect(launcher).toHaveText('New ticket…');
  await expect(dashboardMenu).toHaveCount(0);
  await page.screenshot({ path: 'target/visual-captures/hs2-a7qpw4-wide.png', animations: 'disabled' });
  await page.setViewportSize({ width: 1024, height: 900 });
  // Both stages yield, and the name comes back whole inside the strip.
  await expect(dashboardMenu).toBeVisible();
  await expect(launcher).toHaveText('Ticket…');
  await expect.poll(geometry).toEqual({ ellipsized: false, textOverflow: 'clip', insideStrip: true });
  await expect(strip).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-a7qpw4-after-1024.png', animations: 'disabled' });
  await page.setViewportSize({ width: 390, height: 900 });
  await expect(tab).toHaveCount(0);
  await page.screenshot({ path: 'target/visual-captures/hs2-a7qpw4-narrow.png', animations: 'disabled' });
  await page.setViewportSize({ width: 1440, height: 900 });
  await expect.poll(geometry).toMatchObject({ ellipsized: false, insideStrip: true });
  // Room returns once the bar has it: the full launcher label and the dashboard buttons.
  await expect(launcher).toHaveText('New ticket…');
  await expect(dashboardMenu).toHaveCount(0);
  await page.screenshot({ path: 'target/visual-captures/hs2-a7qpw4-wide-again.png', animations: 'disabled' });
});

test('never ellipsizes a remote project tab name (HS2-08P0V5)', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await installTerminalFixture(page);
  const remoteName = 'synthetic-studio-workstation · Terminal feedback';
  // The same fixture project, opened under a remote composite id so the shell renders it as a remote tab.
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({
      status: 201,
      json: { ...project, id: 'remote:01ARZ3NDEKTSV4RRFFQ69G5FAV:terminal-feedback', name: remoteName },
    }),
  );
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  await page.locator('[data-component="terminal-drawer"]').getByRole('button', { name: 'Project Grid' }).click();
  const tab = page.locator('[data-component="project-tab-bar"] [data-tab-kind="project"][data-location="remote"]');
  await expect(tab.locator('.kui-tab-bar-item__name')).toHaveText(remoteName);
  // Readable means unellipsized AND wholly inside the visible strip, not merely unclipped by its own box.
  const geometry = () =>
    tab.evaluate((element) => {
      const name = element.querySelector<HTMLElement>('.kui-tab-bar-item__name')!;
      const scroller = element.closest<HTMLElement>('.kui-tab-bar__tabs')!;
      const nameRect = name.getBoundingClientRect(),
        tabRect = element.getBoundingClientRect(),
        stripRect = scroller.getBoundingClientRect();
      return {
        ellipsized: name.scrollWidth > name.clientWidth,
        fullName: name.textContent,
        nameInsideStrip: nameRect.left >= stripRect.left - 1 && nameRect.right <= stripRect.right + 1,
        tabInsideStrip: tabRect.left >= stripRect.left - 1 && tabRect.right <= stripRect.right + 1,
        nameWidth: Math.round(nameRect.width),
        stripWidth: Math.round(stripRect.width),
      };
    });
  await expect.poll(geometry).toMatchObject({ ellipsized: false, fullName: remoteName, nameInsideStrip: true });
  await page.screenshot({ path: 'target/visual-captures/hs2-08p0v5-wide.png', animations: 'disabled' });
  // Every project tab keeps its full width (HS2-MDJCV9). The one remote tab is wider than Kerf's whole strip
  // here, so under content allocation (HS2-JS47HP, KF-NC70QT) it keeps its whole name with its start
  // revealed, and the strip pans through the rest; the strip's stages have yielded their room to it.
  await page.setViewportSize({ width: 1024, height: 900 });
  const startInside = () =>
    tab.evaluate((element) => {
      const tabRect = element.getBoundingClientRect(),
        stripRect = element.closest<HTMLElement>('.kui-tab-bar__tabs')!.getBoundingClientRect();
      return tabRect.left >= stripRect.left - 1 && tabRect.left < stripRect.right;
    });
  await expect.poll(geometry).toMatchObject({ ellipsized: false, fullName: remoteName });
  await expect.poll(startInside).toBe(true);
  const bar = page.locator('.project-tab-bar:not(.project-tab-bar--mobile)');
  await expect(bar.locator('[data-dashboard-menu]')).toBeVisible();
  await expect(bar.locator('[data-component="quick-ticket-composer-launcher"]')).toHaveText('Ticket…');
  await page.screenshot({ path: 'target/visual-captures/hs2-08p0v5-after-1024.png', animations: 'disabled' });
  await page.setViewportSize({ width: 1440, height: 900 });
  await expect.poll(geometry).toMatchObject({ ellipsized: false, fullName: remoteName, nameInsideStrip: true });
  await expect(bar.locator('[data-component="quick-ticket-composer-launcher"]')).toHaveText('New ticket…');
});

type TerminalFrame = {
  ready?: string;
  hidden: boolean;
  viewportHeight: number;
  screenHeight: number;
  contained: boolean;
};
type TerminalFrameState = typeof window & {
  __terminalFrameSamples?: Record<string, Promise<Array<TerminalFrame | undefined>>>;
};

/**
 * Samples the terminal once per painted frame: a task queued from a frame callback runs after
 * that frame's paint. WebKit, unlike Chromium, does not align input with frames, so a click can
 * be handled between the frame callback and the sampling task. That sample would then show the
 * input's layout before the browser has run the frame callbacks that fit the terminal, a state
 * never painted, so it is taken again after the next frame instead (HS2-4Q3FGW).
 */
async function startTerminalFrameSampling(page: import('@playwright/test').Page, selector: string, frameCount = 45) {
  return page.evaluate(
    ({ selector, frameCount }) => {
      const state = window as TerminalFrameState,
        id = `terminal-frames-${performance.now()}-${Math.random()}`;
      state.__terminalFrameSamples ??= {};
      state.__terminalFrameSamples[id] = new Promise((resolve) => {
        const frames: Array<TerminalFrame | undefined> = [],
          inputEvents = ['pointerdown', 'pointerup', 'mousedown', 'mouseup', 'click', 'dblclick', 'keydown', 'keyup'];
        let inputSinceFrame = false;
        const noteInput = () => {
          inputSinceFrame = true;
        };
        for (const type of inputEvents) window.addEventListener(type, noteInput, true);
        const schedule = () =>
          requestAnimationFrame(() => {
            inputSinceFrame = false;
            setTimeout(sample);
          });
        const sample = () => {
          if (inputSinceFrame) {
            schedule();
            return;
          }
          const element = document.querySelector<HTMLElement>(selector),
            screen = element?.querySelector<HTMLElement>('.xterm-screen'),
            terminal = element?.querySelector<HTMLElement>('.terminal');
          if (!element || !screen || !terminal) frames.push(undefined);
          else {
            const viewportRect = element.getBoundingClientRect(),
              screenRect = screen.getBoundingClientRect();
            frames.push({
              ready: element.dataset.geometryReady,
              hidden: getComputedStyle(terminal).visibility === 'hidden',
              viewportHeight: viewportRect.height,
              screenHeight: screenRect.height,
              contained:
                screenRect.left >= viewportRect.left - 1 &&
                screenRect.top >= viewportRect.top - 1 &&
                screenRect.right <= viewportRect.right + 1 &&
                screenRect.bottom <= viewportRect.bottom + 1,
            });
          }
          if (frames.length === frameCount) {
            for (const type of inputEvents) window.removeEventListener(type, noteInput, true);
            resolve(frames);
          } else schedule();
        };
        sample();
      });
      return id;
    },
    { selector, frameCount },
  );
}

async function finishTerminalFrameSampling(page: import('@playwright/test').Page, id: string) {
  return page.evaluate(async (sampleId) => {
    const state = window as TerminalFrameState,
      frames = await state.__terminalFrameSamples![sampleId];
    Reflect.deleteProperty(state.__terminalFrameSamples!, sampleId);
    return frames;
  }, id);
}

async function doubleClickDrawerRail(
  page: import('@playwright/test').Page,
  drawer: import('@playwright/test').Locator,
) {
  const box = await drawer.locator('.terminal-drawer__rail').boundingBox();
  if (!box) throw new Error('Terminal drawer rail is not visible');
  await page.mouse.dblclick(box.x + box.width / 2, box.y + box.height - 2);
}

async function clickTerminalReference(
  page: import('@playwright/test').Page,
  viewport: import('@playwright/test').Locator,
  reference: string,
  assertPointer = false,
) {
  const output = 'HS2-EXACT HS2-SHARED @terminal-feedback/HS2-QUALIFIED HS2-MISSING',
    column = output.indexOf(reference),
    screen = viewport.locator('.xterm-screen'),
    box = await screen.boundingBox(),
    row = viewport.locator('.xterm-rows > div').nth(2),
    rowBox = await row.boundingBox();
  if (!box || !rowBox || column < 0) throw new Error(`Cannot locate terminal reference ${reference}`);
  const cols = Number((await viewport.getAttribute('data-grid-size'))?.split('x')[0] ?? 80),
    point = { x: box.x + ((column + 0.5) * box.width) / cols, y: rowBox.y + rowBox.height / 2 };
  await page.mouse.move(box.x - 4, box.y - 4);
  await page.mouse.move(point.x, point.y);
  if (assertPointer)
    await expect
      .poll(() =>
        viewport.evaluate((element) => getComputedStyle(element.querySelector<HTMLElement>('.xterm-screen')!).cursor),
      )
      .toBe('pointer');
  await page.mouse.click(point.x, point.y);
}

test('keeps magnified terminal focus inside the modal and removes a leading zsh replay marker', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await installTerminalFixture(page, true);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  const dashboard = page.getByRole('region', { name: 'Workspace Grid' }),
    tile = dashboard.locator('[data-terminal-key="terminal-feedback:nano"]'),
    preview = tile.locator('[data-display-mode="scaled-preview"]');
  await expect(preview).toHaveAttribute('data-geometry-ready', 'true');
  const rowText = async (locator: typeof preview) =>
    (await locator.locator('.xterm-rows > div').allTextContents()).map((text) => text.trimEnd()).filter(Boolean);
  await expect.poll(() => rowText(preview)).toEqual(['prompt %']);
  await tile.click();
  const magnified = dashboard.getByRole('dialog', { name: 'Magnified nano' }),
    viewport = magnified.locator('[data-display-mode="interactive"]'),
    sidebar = page.locator('#app-left-rail'),
    inspector = page.locator('#app-right-rail'),
    sidebarHandle = page.locator('[data-kui-resize-handle][data-region-id="app-left-rail"]'),
    inspectorHandle = page.locator('[data-kui-resize-handle][data-region-id="app-right-rail"]');
  await expect(viewport.locator('.xterm-helper-textarea')).toBeFocused();
  await expect.poll(() => rowText(viewport)).toEqual(['prompt %']);
  const focusPresentation = await page.locator('.app-shell__work-area').evaluate((element) => ({
    outline: getComputedStyle(element).outlineColor,
    border: getComputedStyle(element, '::after').borderColor,
  }));
  expect(focusPresentation).toEqual({ outline: 'rgba(0, 0, 0, 0)', border: 'rgba(0, 0, 0, 0)' });
  await expect(sidebar).toHaveAttribute('data-separator', 'hidden');
  await expect(inspector).toHaveAttribute('data-separator', 'hidden');
  for (const handle of [sidebarHandle, inspectorHandle])
    expect(await handle.evaluate((element) => getComputedStyle(element, '::before').backgroundColor)).toBe(
      'rgba(0, 0, 0, 0)',
    );
  await page.screenshot({ path: 'target/visual-captures/hs2-fxj64w-magnified-wide-after.png', fullPage: true });
  await page.setViewportSize({ width: 1024, height: 650 });
  await expect(viewport.locator('.xterm-helper-textarea')).toBeFocused();
  await expect(sidebar).toHaveAttribute('data-separator', 'hidden');
  await expect(inspector).toHaveAttribute('data-separator', 'hidden');
  for (const handle of [sidebarHandle, inspectorHandle])
    expect(await handle.evaluate((element) => getComputedStyle(element, '::before').backgroundColor)).toBe(
      'rgba(0, 0, 0, 0)',
    );
  await page.screenshot({ path: 'target/visual-captures/hs2-fxj64w-magnified-narrow-after.png', fullPage: true });
});

test('opens ticket references from interactive terminals without linking scaled previews (HS2-2DW829)', async ({
  page,
}, testInfo) => {
  await page.setViewportSize({ width: 1280, height: 820 });
  await installTerminalFixture(page, false, true);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  const dashboard = page.getByRole('region', { name: 'Workspace Grid' }),
    tile = dashboard.locator('[data-terminal-key="terminal-feedback:nano"]'),
    preview = tile.locator('[data-display-mode="scaled-preview"]');
  await expect(preview).toHaveAttribute('data-geometry-ready', 'true');
  await expect(preview.locator('.xterm-rows')).toContainText('HS2-EXACT');
  const previewScreen = (await preview.locator('.xterm-screen').boundingBox())!;
  await page.mouse.move(previewScreen.x + previewScreen.width / 20, previewScreen.y + previewScreen.height / 8);
  await expect
    .poll(() =>
      preview.evaluate((element) => getComputedStyle(element.querySelector<HTMLElement>('.xterm-screen')!).cursor),
    )
    .not.toBe('pointer');
  await tile.click();
  const magnified = dashboard.getByRole('dialog', { name: 'Magnified nano' }),
    viewport = magnified.locator('[data-display-mode="interactive"]'),
    remount = async () => {
      if (await magnified.count()) {
        await magnified.click({ position: { x: 5, y: 5 } });
        await expect(magnified).toHaveCount(0);
      }
      await tile.click();
      await expect(viewport).toHaveAttribute('data-geometry-ready', 'true');
      await expect(viewport.locator('.xterm-rows')).toContainText('HS2-QUALIFIED');
    };
  await expect(viewport).toHaveAttribute('data-geometry-ready', 'true');
  await expect(viewport.locator('.xterm-rows')).toContainText('HS2-QUALIFIED');
  await clickTerminalReference(page, viewport, 'HS2-EXACT', true);
  let reader = page.getByRole('dialog', { name: 'Read and edit HS2-EXACT in Terminal feedback' });
  await expect(reader).toContainText('Opened HS2-EXACT from the terminal.');
  await reader.getByRole('button', { name: 'Close Ticket Reader' }).click();
  await expect(reader).toHaveCount(0);
  await remount();
  await clickTerminalReference(page, viewport, 'HS2-MISSING');
  await expect(page.locator('[data-app-toast]')).toContainText('No exact match for HS2-MISSING.');
  await remount();
  await clickTerminalReference(page, viewport, 'HS2-SHARED');
  const choice = page.locator('[data-dialog-component="ticket-link-choice-dialog"]');
  await expect(choice).toHaveJSProperty('open', true);
  await expect(choice.getByRole('button').filter({ hasText: 'Shared terminal destination' })).toHaveCount(2);
  await page.keyboard.press('Escape');
  await expect(choice).toHaveCount(0);
  await remount();
  await clickTerminalReference(page, viewport, '@terminal-feedback/HS2-QUALIFIED');
  reader = page.getByRole('dialog', { name: 'Read and edit HS2-QUALIFIED in Terminal feedback' });
  await expect(reader).toContainText('Opened HS2-QUALIFIED from the terminal.');
  await page.screenshot({ path: testInfo.outputPath('terminal-ticket-reader-wide.png'), fullPage: true });
  await reader.getByRole('button', { name: 'Close Ticket Reader' }).click();
  await expect(reader).toHaveCount(0);
  const selectableRow = (await viewport.locator('.xterm-rows > div').nth(2).boundingBox())!;
  const cellWidth = selectableRow.width / 80;
  await page.mouse.move(selectableRow.x - 4, selectableRow.y - 4);
  await page.mouse.move(selectableRow.x + cellWidth * 22.5, selectableRow.y + selectableRow.height / 2);
  await expect(viewport.locator('.xterm-screen')).toHaveCSS('cursor', 'pointer');
  await page.mouse.down();
  await page.mouse.move(selectableRow.x + cellWidth * 28.5, selectableRow.y + selectableRow.height / 2, {
    steps: 5,
  });
  await page.mouse.up();
  await expect(viewport.locator('.xterm-selection > div').first()).toBeVisible();
  await expect(page.locator('[data-component="ticket-reader"]')).toHaveCount(0);
  await page.screenshot({ path: testInfo.outputPath('terminal-ticket-selection-wide.png'), fullPage: true });
  await viewport.click({ position: { x: 20, y: 80 } });
  await expect(viewport.locator('.xterm-selection > div')).toHaveCount(0);
  await clickTerminalReference(page, viewport, '@terminal-feedback/HS2-QUALIFIED', true);
  await expect(reader).toContainText('Opened HS2-QUALIFIED from the terminal.');
  await reader.getByRole('button', { name: 'Close Ticket Reader' }).click();
  await expect(reader).toHaveCount(0);
  await viewport.click({ position: { x: 20, y: 80 } });
  await page.keyboard.type('echo link-input');
  await expect
    .poll(() =>
      page.evaluate(() =>
        (
          window as unknown as { __terminalFeedbackSockets: Array<{ url: string; sent: unknown[] }> }
        ).__terminalFeedbackSockets
          .filter((socket) => socket.url.includes('/terminals/nano/attach'))
          .flatMap((socket) => socket.sent)
          .filter((value): value is string => typeof value === 'string' && !value.startsWith('{'))
          .join(''),
      ),
    )
    .toContain('echo link-input');
  await page.setViewportSize({ width: 1024, height: 650 });
  await expect(viewport).toHaveAttribute('data-grid-size', /^\d+x\d+$/);
  await expect(viewport).toHaveAttribute('data-grid-size', '80x24');
  await page.screenshot({ path: testInfo.outputPath('interactive-terminal-narrow.png'), fullPage: true });
});

test('fills fixed 80 by 24 Nano grids without stretching and keeps every dedicated row contained', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 1100 });
  await installTerminalFixture(page, false, false, { warmLimit: 0 });
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  const dashboard = page.getByRole('region', { name: 'Workspace Grid' }),
    tile = dashboard.locator(
      'article.terminal-tile[data-terminal-key="terminal-feedback:nano"][data-magnified="false"]',
    ),
    preview = tile.locator('[data-display-mode="scaled-preview"]'),
    geometry = (locator: typeof preview) =>
      locator.evaluate((element) => {
        const screen = element.querySelector<HTMLElement>('.xterm-screen')?.getBoundingClientRect(),
          box = element.getBoundingClientRect(),
          frameElement = element.closest<HTMLElement>('.terminal-tile__viewport-frame'),
          frame = frameElement?.getBoundingClientRect(),
          previewPanel = frameElement?.parentElement?.getBoundingClientRect(),
          cardElement = element.closest<HTMLElement>('.terminal-tile'),
          card = cardElement?.getBoundingClientRect(),
          footer = cardElement?.querySelector<HTMLElement>('.terminal-tile__footer')?.getBoundingClientRect(),
          matrix = new DOMMatrixReadOnly(getComputedStyle(element.querySelector<HTMLElement>('.terminal')!).transform),
          border = cardElement ? Number.parseFloat(getComputedStyle(cardElement).borderTopWidth) : 0;
        return screen && frame && previewPanel && card && footer
          ? {
              left: Math.abs(screen.left - box.left),
              top: Math.abs(screen.top - box.top),
              right: Math.abs(screen.right - box.right),
              bottom: Math.abs(screen.bottom - box.bottom),
              scaleSkew: Math.abs(matrix.a - matrix.d),
              aspect: screen.width / screen.height,
              frameAspect: frame.width / frame.height,
              viewportRight: Math.abs(box.right - frame.right),
              viewportBottom: Math.abs(box.bottom - frame.bottom),
              cardResidual: Math.abs(
                card.height - (frame.height + 2 * (frame.top - previewPanel.top) + footer.height + 2 * border),
              ),
            }
          : undefined;
      }),
    assertGridGeometry = async (locator = preview) => {
      await expect
        .poll(async () => {
          const value = await geometry(locator);
          return Boolean(
            value &&
            value.viewportRight <= 2 &&
            value.viewportBottom <= 2 &&
            value.cardResidual <= 1.5 &&
            value.scaleSkew < 0.001 &&
            Math.abs(value.frameAspect - 5 / 3) < 0.01,
          );
        })
        .toBe(true);
      const value = await geometry(locator);
      expect(value).toBeDefined();
      expect(value!.frameAspect).toBeCloseTo(5 / 3, 2);
      expect(value!.viewportRight).toBeLessThanOrEqual(2);
      expect(value!.viewportBottom).toBeLessThanOrEqual(2);
      expect(value!.cardResidual).toBeLessThanOrEqual(1.5);
      expect(value!.scaleSkew).toBeLessThan(0.001);
      return value!;
    };
  await expect(tile).toHaveCount(1);
  await expect(preview).toHaveAttribute('data-grid-size', '80x24');
  await expect(preview).toHaveAttribute('data-pty-size', '80x24');
  await expect(preview).toHaveAttribute('data-sizing-focus', 'true');
  await expect(preview).toHaveAttribute('data-viewport-visible', 'true');
  await expect(preview).toHaveAttribute('data-renderer', 'dom');
  await expect(preview.locator('canvas')).toHaveCount(0);
  await expect(preview).toHaveAttribute('data-geometry-ready', 'true');
  await expect(preview.locator('.xterm-rows')).toContainText('GNU nano');
  await expect(preview.locator('.xterm-rows')).toContainText('Exit');
  await expect(page.locator('kui-select[name="terminal-grouping"]')).toHaveCount(0);
  const wideAspect = (await assertGridGeometry()).aspect,
    wideFont = await preview.getAttribute('data-font-size');
  await waitForSettledMotion(page);
  await expect(preview).toHaveAttribute('data-font-size', wideFont!);
  await page.screenshot({
    path: 'target/visual-captures/hs2-hpjb1k-canonical-grid-post-paint-after.png',
    fullPage: true,
  });
  await page.setViewportSize({ width: 900, height: 580 });
  await expect(dashboard).toHaveAttribute('data-basis', 'high');
  await expect.poll(async () => Math.abs((await geometry(preview))!.aspect - wideAspect)).toBeLessThan(0.02);
  await assertGridGeometry();
  await page.screenshot({ path: 'target/visual-captures/hs2-ap9dsm-fixed-card-narrow-after.png', fullPage: true });
  await page.setViewportSize({ width: 1440, height: 1100 });
  for (let step = 0; step < 3; step += 1) await dashboard.getByRole('button', { name: /Zoom In/ }).click();
  await expect(dashboard).toHaveAttribute('data-fit', '1');
  await expect.poll(async () => Math.abs((await geometry(preview))!.aspect - wideAspect)).toBeLessThan(0.02);
  await assertGridGeometry();
  const menuButton = tile.getByRole('button', { name: 'More Actions for nano' });
  await menuButton.click();
  const footerMenu = dashboard.locator('[data-context-menu="terminal"]');
  await expect(footerMenu.getByText('Open')).toBeVisible();
  await expect(footerMenu.getByText('Hide Terminal')).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-rq290f-terminal-footer-menu-after.png', fullPage: true });
  await page.keyboard.press('Escape');
  await expect(footerMenu).toBeHidden();
  await expect(tile).toHaveCount(1);
  await tile.click();
  const magnified = dashboard.getByRole('dialog', { name: 'Magnified nano' }),
    magnifiedViewport = magnified.locator('[data-display-mode="interactive"]');
  await expect(tile).toHaveCount(1);
  await expect(
    magnified.locator('article.terminal-tile[data-terminal-key="terminal-feedback:nano"][data-magnified="true"]'),
  ).toHaveCount(1);
  await expect(magnifiedViewport).not.toHaveAttribute('data-grid-policy', 'dashboard-80x24');
  await expect(magnifiedViewport).toHaveAttribute('data-grid-size', '80x24');
  await expect
    .poll(async () => {
      const grid = await magnifiedViewport.getAttribute('data-grid-size'),
        pty = await magnifiedViewport.getAttribute('data-pty-size');
      return grid === pty;
    })
    .toBe(true);
  await expect(magnifiedViewport).toHaveAttribute('data-sizing-focus', 'true');
  await expect(magnifiedViewport).toHaveAttribute('data-renderer', 'dom');
  await expect(magnifiedViewport.locator('canvas')).toHaveCount(0);
  await expect(magnifiedViewport).toHaveAttribute('data-geometry-ready', 'true');
  await expect(magnifiedViewport.locator('.xterm-helper-textarea')).toBeFocused();
  await expect(magnifiedViewport.locator('.xterm-rows')).toContainText('Exit');
  await expect
    .poll(async () => {
      const value = await geometry(magnifiedViewport);
      return Boolean(
        value &&
        value.viewportRight <= 2 &&
        value.viewportBottom <= 2 &&
        value.scaleSkew < 0.001 &&
        // The magnified frame now follows the fixed grid aspect (HS2-KR0C0B).
        Math.abs(value.frameAspect - 5 / 3) < 0.02,
      );
    })
    .toBe(true);
  await page.screenshot({ path: 'target/visual-captures/hs2-kke1pm-fitted-magnified-after.png', fullPage: true });
  await magnified.getByRole('button', { name: 'Open nano in Project Terminal Drawer' }).click();
  const drawer = page.locator('[data-component="terminal-drawer"]');
  await expect(drawer).toHaveAttribute('data-mode', 'dedicated');
  await expect(drawer.getByRole('button', { name: 'Manage workspace visibility' })).toHaveCount(0);
  const dedicatedViewport = drawer.locator('[data-display-mode="interactive"]');
  await expect(dedicatedViewport).toHaveAttribute('data-renderer', 'dom');
  await expect(dedicatedViewport.locator('.xterm-screen .xterm-rows')).toBeVisible();
  // HS2-X6NDY5: the viewport mounts before its xterm runtime opens and fits it, so read its grid
  // only once the first fit is published. A slow macOS runner read null here and Playwright then
  // took that null as the matcher options ("reading 'timeout'").
  await expect(dedicatedViewport).toHaveAttribute('data-geometry-ready', 'true');
  await expect(dedicatedViewport).toHaveAttribute('data-grid-size', /^\d+x\d+$/);
  const initialGrid = (await dedicatedViewport.getAttribute('data-grid-size'))!;
  await doubleClickDrawerRail(page, drawer);
  await expect(drawer).toHaveAttribute('data-maximized', 'true');
  // The maximized drawer refits to a new grid and the PTY follows it; wait for both to settle.
  await expect
    .poll(async () => {
      const [grid, pty] = await Promise.all([
        dedicatedViewport.getAttribute('data-grid-size'),
        dedicatedViewport.getAttribute('data-pty-size'),
      ]);
      return grid !== initialGrid && grid === pty;
    })
    .toBe(true);
  await expect(dedicatedViewport).toHaveAttribute('data-sizing-focus', 'true');
  const dedicatedInput = drawer.getByRole('textbox', { name: 'Terminal input' });
  await expect(dedicatedInput).toBeFocused();
  await expect(
    dedicatedInput.evaluate((node) => getComputedStyle(node.closest<HTMLElement>('.terminal-viewport')!).overflow),
  ).resolves.toBe('hidden');
  const dedicatedEdges = await dedicatedViewport.evaluate((element) => {
    const box = element.getBoundingClientRect(),
      screen = element.querySelector<HTMLElement>('.xterm-screen')!.getBoundingClientRect(),
      rows = element.querySelector<HTMLElement>('.xterm-screen .xterm-rows')!.getBoundingClientRect();
    return {
      top: screen.top - box.top,
      bottom: box.bottom - screen.bottom,
      rowsContained:
        rows.left >= screen.left - 1 &&
        rows.top >= screen.top - 1 &&
        rows.right <= screen.right + 1 &&
        rows.bottom <= screen.bottom + 1,
    };
  });
  expect(dedicatedEdges.top).toBeGreaterThanOrEqual(0);
  expect(dedicatedEdges.bottom).toBeGreaterThanOrEqual(0);
  expect(dedicatedEdges.rowsContained).toBe(true);
  await page.screenshot({ path: 'target/visual-captures/hs2-hpjb1k-maximize-immediate-after.png', fullPage: true });
  await drawer.getByRole('button', { name: 'Project Grid' }).click();
  await expect(drawer).toHaveAttribute('data-mode', 'grid');
  await expect(drawer.locator('kui-select[name="terminal-visibility-group"]')).toHaveCount(0);
  await page.screenshot({ path: 'target/visual-captures/hs2-p0pyh7-drawer-without-visibility.png', fullPage: true });
  // The drawer grid tile's More actions menu renders (it used to set state nothing drew) with Open
  // only, since terminal visibility is dashboard-scoped; Open switches the drawer to that terminal
  // (HS2-V2CCN6).
  await drawer.getByRole('button', { name: 'More Actions for nano' }).click();
  const drawerMenu = drawer.locator('[data-context-menu="terminal"]');
  await expect(drawerMenu.getByRole('menu').first()).toBeVisible();
  // Open plus Receive Feedback Notifications (HS2-H3S7YQ); never Hide.
  await expect(drawerMenu.locator('.kui-popup-menu__item')).toHaveCount(2);
  await expect(drawerMenu.locator('[data-action="set-feedback-primary"]')).toHaveCount(1);
  await expect(drawerMenu.getByText('Hide Terminal')).toHaveCount(0);
  await expect(page.locator('[data-context-menu="terminal"]')).toHaveCount(1);
  await drawerMenu.getByText('Open').click();
  await expect(page.locator('[data-context-menu="terminal"]')).toHaveCount(0);
  await expect(drawer).toHaveAttribute('data-mode', 'dedicated');
});

test('releases magnified terminal resources and bounds duplicated scrollback', async ({ page }) => {
  const detailRequests: string[] = [];
  page.on('request', (request) => {
    if (/\/terminals\/[^/]+$/.test(new URL(request.url()).pathname)) detailRequests.push(request.url());
  });
  await page.setViewportSize({ width: 1180, height: 760 });
  await installTerminalFixture(page, false, false, { warmLimit: 0 });
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  const dashboard = page.getByRole('region', { name: 'Workspace Grid' }),
    tile = dashboard.locator('[data-component="terminal-tile"][data-terminal-key="terminal-feedback:nano"]'),
    preview = tile.locator('[data-display-mode="scaled-preview"]');
  await expect(preview).toHaveAttribute('data-scrollback-limit', '0');
  await expect(preview).toHaveAttribute('data-connection', 'connected');
  const baselineTerminals = await page.locator('.xterm').count(),
    liveSockets = () =>
      page.evaluate(
        () =>
          (
            window as unknown as { __terminalFeedbackSockets: Array<{ readyState: number; url: string }> }
          ).__terminalFeedbackSockets.filter((socket) => socket.readyState === 1 && socket.url.includes('/terminals/'))
            .length,
      ),
    baselineSockets = await liveSockets();
  expect(baselineSockets).toBe(baselineTerminals);
  expect(baselineSockets).toBeGreaterThan(0);
  for (let cycle = 0; cycle < 8; cycle += 1) {
    await tile.click();
    const magnified = dashboard.getByRole('dialog', { name: 'Magnified nano' }),
      viewport = magnified.locator('[data-display-mode="interactive"]');
    await expect(tile.locator('[data-component="terminal-preview-placeholder"]')).toBeVisible();
    await expect(tile.locator('[data-display-mode="scaled-preview"]')).toHaveCount(0);
    await expect(viewport).toHaveAttribute('data-scrollback-limit', '1000');
    await expect(viewport).toHaveAttribute('data-geometry-ready', 'true');
    await expect.poll(liveSockets).toBe(baselineSockets);
    if (cycle === 0) {
      await page.screenshot({
        path: 'target/visual-captures/hs2-acmrf6-magnified-placeholder-wide.png',
        fullPage: true,
        animations: 'disabled',
      });
      await page.setViewportSize({ width: 900, height: 650 });
      await expect(viewport).toHaveAttribute('data-geometry-ready', 'true');
      await page.screenshot({
        path: 'target/visual-captures/hs2-acmrf6-magnified-placeholder-narrow.png',
        fullPage: true,
        animations: 'disabled',
      });
      await page.setViewportSize({ width: 1180, height: 760 });
    }
    await magnified.click({ position: { x: 5, y: 5 } });
    await expect(magnified).toHaveCount(0);
    await expect(tile.locator('[data-component="terminal-preview-placeholder"]')).toHaveCount(0);
    await expect(tile.locator('[data-display-mode="scaled-preview"]')).toHaveAttribute('data-connection', 'connected');
    await expect.poll(liveSockets).toBe(baselineSockets);
    await expect(page.locator('.xterm')).toHaveCount(baselineTerminals);
    if (cycle === 0)
      await dashboard.screenshot({
        path: 'target/visual-captures/hs2-acmrf6-restored-preview.png',
        animations: 'disabled',
      });
  }
  expect(detailRequests).toHaveLength(0);
});

test('keeps a scrolled terminal anchored while animated output and size heartbeats arrive (HS2-CJBZPW)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await installTerminalFixture(page, false, false, { warmLimit: 0 });
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  const dashboard = page.getByRole('region', { name: 'Workspace Grid' }),
    tile = dashboard.locator('[data-terminal-key="terminal-feedback:nano"]'),
    preview = tile.locator('[data-display-mode="scaled-preview"]');
  await expect(preview).toHaveAttribute('data-connection', 'connected');
  await expect(preview).toHaveAttribute('data-geometry-ready', 'true');
  const previewSocketCount = await page.evaluate(
    () =>
      (
        window as unknown as {
          __terminalFeedbackSockets: Array<{ url: string }>;
        }
      ).__terminalFeedbackSockets.filter((item) => item.url.includes('/terminals/nano/attach')).length,
  );
  await tile.click();
  const magnified = dashboard.getByRole('dialog', { name: 'Magnified nano' }),
    terminal = magnified.locator('[data-display-mode="interactive"]'),
    rows = terminal.locator('.xterm-rows > div'),
    visibleRows = () => rows.allTextContents();
  await expect(terminal).toHaveAttribute('data-connection', 'connected');
  await expect(terminal).toHaveAttribute('data-geometry-ready', 'true');
  await expect
    .poll(() =>
      page.evaluate((priorCount) => {
        const sockets = (
          window as unknown as {
            __terminalFeedbackSockets: Array<{ readyState: number; sent: unknown[]; url: string }>;
          }
        ).__terminalFeedbackSockets.filter((item) => item.url.includes('/terminals/nano/attach'));
        const latest = sockets.at(-1);
        return (
          sockets.length > priorCount &&
          latest?.readyState === WebSocket.OPEN &&
          latest.sent.some((value) => typeof value === 'string' && value.includes('"resize"'))
        );
      }, previewSocketCount),
    )
    .toBe(true);
  const resizeCount = () =>
    page.evaluate(() => {
      const sockets = (
          window as unknown as {
            __terminalFeedbackSockets: Array<{ sent: unknown[]; url: string }>;
          }
        ).__terminalFeedbackSockets.filter((item) => item.url.includes('/terminals/nano/attach')),
        latest = sockets.at(-1);
      return latest?.sent.filter((value) => typeof value === 'string' && value.includes('"resize"')).length ?? 0;
    });
  await expect
    .poll(async () => {
      const before = await resizeCount();
      await page.waitForTimeout(250);
      return (await resizeCount()) === before;
    })
    .toBe(true);
  await terminal.evaluate(() => {
    const sockets = (
      window as unknown as {
        __terminalFeedbackSockets: Array<EventTarget & { readyState: number; url: string }>;
      }
    ).__terminalFeedbackSockets.filter((item) => item.url.includes('/terminals/nano/attach'));
    const output = Array.from({ length: 80 }, (_, index) => `history line ${String(index).padStart(3, '0')}\r\n`).join(
      '',
    );
    for (const socket of sockets)
      socket.dispatchEvent(new MessageEvent('message', { data: new TextEncoder().encode(output).buffer }));
  });
  await expect.poll(async () => (await visibleRows()).join('\n'), { timeout: 15_000 }).toContain('history line 079');
  await terminal.hover();
  // xterm 6 scrolls by the legacy `wheelDeltaY` on Chromium, and a synthetic 600px wheel reports only
  // 60 there: about half a magnified row per event, so the first can scroll nothing. Wheel until the
  // newest line leaves the screen (HS2-6657ED, HS2-W6TJXS).
  await expect(async () => {
    await page.mouse.wheel(0, -600);
    expect((await visibleRows()).join('\n')).not.toContain('history line 079');
  }).toPass();
  // WebKit reports the whole 600px delta, and its scroll lands after the check above passed: the rows
  // kept moving for another frame or more. Anchor to the rows once they hold still (HS2-Y8KKWR).
  await expect
    .poll(async () => {
      const before = (await visibleRows()).join('\n');
      await page.waitForTimeout(250);
      return (await visibleRows()).join('\n') === before;
    })
    .toBe(true);
  const anchoredRows = await visibleRows(),
    grid = (await terminal.getAttribute('data-grid-size'))!.split('x').map(Number);
  await terminal.evaluate((_element, [cols, rows]) => {
    const sockets = (
      window as unknown as {
        __terminalFeedbackSockets: Array<EventTarget & { readyState: number; url: string }>;
      }
    ).__terminalFeedbackSockets.filter((item) => item.url.includes('/terminals/nano/attach'));
    for (let frame = 0; frame < 12; frame += 1) {
      const output = `\r\u001b[2Kprocessing ${'.'.repeat((frame % 3) + 1)}`;
      for (const socket of sockets) {
        socket.dispatchEvent(
          new MessageEvent('message', {
            data: JSON.stringify({ pty_size: { cols, rows }, driven_by: 'another-viewer' }),
          }),
        );
        socket.dispatchEvent(new MessageEvent('message', { data: new TextEncoder().encode(output).buffer }));
      }
    }
  }, grid);
  await expect.poll(visibleRows).toEqual(anchoredRows);
  await page.screenshot({ path: 'target/visual-captures/hs2-cjbzpw-scrollback-wide.png', fullPage: true });

  await page.setViewportSize({ width: 1024, height: 700 });
  await expect.poll(async () => (await visibleRows()).join('\n')).not.toContain('history line 159');
  await page.screenshot({ path: 'target/visual-captures/hs2-cjbzpw-scrollback-narrow.png', fullPage: true });
});

test('keeps current terminal geometry through the complete drawer dashboard round trip', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await installTerminalFixture(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
  let drawer = page.locator('[data-component="terminal-drawer"]');
  await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
  await drawer.getByRole('menuitem', { name: 'Terminal' }).click();
  let dedicated = drawer.locator('[data-component="terminal-session"] [data-terminal-id="terminal-new"]');
  await expect(dedicated).toHaveAttribute('data-connection', 'connected');
  await dedicated.click();
  await page.keyboard.type('nano');
  await page.keyboard.press('Enter');
  await expect
    .poll(() =>
      page.evaluate(() =>
        (
          window as unknown as { __terminalFeedbackSockets: Array<{ url: string; sent: unknown[] }> }
        ).__terminalFeedbackSockets
          .filter((socket) => socket.url.includes('/terminals/terminal-new/attach'))
          .flatMap((socket) => socket.sent)
          .filter((value): value is string => typeof value === 'string' && !value.startsWith('{'))
          .join(''),
      ),
    )
    .toContain('nano');
  // The newest claim from a live viewer. A kept-alive drawer terminal reuses its first socket
  // across round trips (HS2-WGTQ6X), so closed preview sockets must not count as newer.
  const latestClaim = () =>
    page.evaluate(() => {
      const sockets = (
          window as unknown as {
            __terminalFeedbackSockets: Array<{ url: string; sent: unknown[]; readyState: number }>;
          }
        ).__terminalFeedbackSockets.filter(
          (socket) => socket.url.includes('/terminals/terminal-new/attach') && socket.readyState === 1,
        ),
        claims = sockets.flatMap((socket) =>
          socket.sent
            .filter((value): value is string => typeof value === 'string' && value.startsWith('{'))
            .map(
              (value) =>
                (JSON.parse(value) as { resize: { cols: number; rows: number; focus: boolean; visible: boolean } })
                  .resize,
            ),
        );
      return claims.at(-1);
    });
  const assertDedicated = async (viewport: typeof dedicated) => {
    const mobile = await page.evaluate(() => innerWidth <= 1024);
    await expect(viewport).toHaveAttribute('data-driving', 'true');
    await expect(viewport).toHaveAttribute('data-sizing-focus', 'true');
    await expect(viewport).toHaveAttribute('data-viewport-visible', 'true');
    await expect(viewport).toHaveAttribute('data-renderer', 'dom');
    await expect(viewport).toHaveAttribute('data-grid-size', mobile ? /^80x\d+$/ : /^\d+x\d+$/);
    await expect(viewport).toHaveAttribute('data-pty-size', /^\d+x\d+$/);
    const geometry = await viewport.evaluate((element) => {
      const box = element.getBoundingClientRect(),
        screen = element.querySelector<HTMLElement>('.xterm-screen')!.getBoundingClientRect(),
        rows = element.querySelector<HTMLElement>('.xterm-screen .xterm-rows')!.getBoundingClientRect();
      return {
        contained:
          screen.left >= box.left - 1 &&
          screen.top >= box.top - 1 &&
          screen.right <= box.right + 1 &&
          screen.bottom <= box.bottom + 1,
        grid: element.dataset.gridSize,
        pty: element.dataset.ptySize,
        bottom: box.bottom - screen.bottom,
        rowsContained:
          rows.left >= screen.left - 1 &&
          rows.top >= screen.top - 1 &&
          rows.right <= screen.right + 1 &&
          rows.bottom <= screen.bottom + 1,
      };
    });
    expect(geometry.contained).toBe(true);
    expect(geometry.bottom).toBeGreaterThanOrEqual(-1);
    expect(geometry.rowsContained).toBe(true);
    await expect
      .poll(async () => {
        const claim = await latestClaim(),
          [cols, rows] = geometry.grid!.split('x').map(Number);
        return {
          actual: claim ? `${claim.cols}x${claim.rows}` : undefined,
          expected: `${cols}x${rows}`,
        };
      })
      .toEqual({ actual: geometry.grid, expected: geometry.grid });
    const claim = await latestClaim();
    if (!claim) throw new Error('missing terminal resize claim');
    expect(claim).toMatchObject({ focus: true, visible: true });
    expect(`${claim.cols}x${claim.rows}`).toBe(geometry.grid);
    await expect(viewport).toHaveAttribute('data-pty-size', geometry.grid!);
    return geometry.grid!;
  };
  const resizeDrawer = async (delta: number) => {
    const handle = page.getByRole('separator', { name: 'Resize Terminal drawer' }),
      box = (await handle.boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width / 2, box.y + delta, { steps: 8 });
    await page.mouse.up();
  };
  const initial = await assertDedicated(dedicated);
  await resizeDrawer(-96);
  await expect.poll(() => dedicated.getAttribute('data-grid-size')).not.toBe(initial);
  const expanded = await assertDedicated(dedicated);
  await resizeDrawer(72);
  await expect.poll(() => dedicated.getAttribute('data-grid-size')).not.toBe(expanded);
  await assertDedicated(dedicated);
  const maximizeFramesId = await startTerminalFrameSampling(
    page,
    '[data-component="terminal-session"] [data-terminal-id="terminal-new"]',
  );
  await doubleClickDrawerRail(page, drawer);
  const maximizeFrames = await finishTerminalFrameSampling(page, maximizeFramesId),
    firstMaximizedFrame = defined(maximizeFrames).find(
      (frame) => frame && Math.abs(frame.viewportHeight - defined(maximizeFrames).find(Boolean)!.viewportHeight) > 40,
    );
  expect(firstMaximizedFrame).toBeDefined();
  expect(
    Math.abs(firstMaximizedFrame!.screenHeight - defined(maximizeFrames).find(Boolean)!.screenHeight),
  ).toBeGreaterThan(40);
  expect(firstMaximizedFrame!.contained).toBe(true);
  await expect(drawer).toHaveAttribute('data-maximized', 'true');
  await assertDedicated(dedicated);
  await page.screenshot({
    path: 'target/visual-captures/hs2-hpjb1k-post-paint-maximized-wide-after.png',
    fullPage: true,
  });
  const dashboardFramesId = await startTerminalFrameSampling(
    page,
    '[data-component="terminal-dashboard"] [data-terminal-key="terminal-feedback:terminal-new"] [data-display-mode="scaled-preview"]',
  );
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  const dashboardFrames = await finishTerminalFrameSampling(page, dashboardFramesId),
    firstDashboardFrame = defined(dashboardFrames).findIndex(Boolean),
    readyDashboardFrame = defined(dashboardFrames).findIndex((frame) => frame?.ready === 'true');
  expect(firstDashboardFrame).toBeGreaterThanOrEqual(0);
  expect(readyDashboardFrame - firstDashboardFrame).toBeLessThanOrEqual(4);
  expect(dashboardFrames?.slice(firstDashboardFrame, readyDashboardFrame).every((frame) => frame?.hidden)).toBe(true);
  const dashboard = page.getByRole('region', { name: 'Workspace Grid' }),
    tile = dashboard.locator('[data-terminal-key="terminal-feedback:terminal-new"]'),
    // The tile keeps the drawer's own instance (HS2-EYD24K) and claims a scaled 80×24 PTY, so
    // Nano redraws at 80×24 instead of the card's small cell count (HS2-JQCGQF).
    assertTiled = async (viewport: typeof dedicated) => {
      await expect(viewport).toHaveAttribute('data-presentation', 'tile');
      await expect(viewport).toHaveAttribute('data-grid-size', '80x24');
      await expect(viewport).toHaveAttribute('data-pty-size', '80x24');
      await expect.poll(async () => (await latestClaim()) ?? null).toMatchObject({ cols: 80, rows: 24, focus: true });
      await expect(viewport).toHaveAttribute('data-sizing-focus', 'true');
      await expect(viewport).toHaveAttribute('data-viewport-visible', 'true');
      await expect(viewport).toHaveAttribute('data-renderer', 'dom');
      await expect(viewport.locator('canvas')).toHaveCount(0);
      await expect(viewport).toHaveAttribute('data-geometry-ready', 'true');
      const contained = await viewport.evaluate((element) => {
        const screen = element.querySelector<HTMLElement>('.xterm-screen')!.getBoundingClientRect(),
          frame = element.closest<HTMLElement>('.terminal-tile__viewport-frame')!.getBoundingClientRect();
        return (
          screen.left >= frame.left - 1 &&
          screen.top >= frame.top - 1 &&
          screen.right <= frame.right + 1 &&
          screen.bottom <= frame.bottom + 1
        );
      });
      expect(contained).toBe(true);
    },
    assertFixedMagnified = async (viewport: typeof dedicated) => {
      await expect(viewport).not.toHaveAttribute('data-grid-policy', 'dashboard-80x24');
      await expect(viewport).toHaveAttribute('data-grid-size', '80x24');
      await expect(viewport).toHaveAttribute('data-sizing-focus', 'true');
      await expect(viewport).toHaveAttribute('data-viewport-visible', 'true');
      await expect(viewport).toHaveAttribute('data-renderer', 'dom');
      await expect(viewport).toHaveAttribute('data-geometry-ready', 'true');
      await expect
        .poll(async () => {
          const grid = await viewport.getAttribute('data-grid-size'),
            pty = await viewport.getAttribute('data-pty-size');
          return grid === pty;
        })
        .toBe(true);
    };
  await assertTiled(tile.locator('[data-presentation="tile"]'));
  const magnifiedFramesId = await startTerminalFrameSampling(
    page,
    '[data-magnified="true"] [data-display-mode="interactive"]',
  );
  await tile.click();
  const magnifiedFrames = await finishTerminalFrameSampling(page, magnifiedFramesId),
    firstMagnifiedFrame = defined(magnifiedFrames).findIndex(Boolean),
    readyMagnifiedFrame = defined(magnifiedFrames).findIndex((frame) => frame?.ready === 'true');
  expect(firstMagnifiedFrame).toBeGreaterThanOrEqual(0);
  expect(readyMagnifiedFrame - firstMagnifiedFrame).toBeLessThanOrEqual(3);
  expect(magnifiedFrames?.slice(firstMagnifiedFrame, readyMagnifiedFrame).every((frame) => frame?.hidden)).toBe(true);
  const magnified = dashboard.getByRole('dialog', { name: 'Magnified Terminal New' });
  await assertFixedMagnified(magnified.locator('[data-display-mode="interactive"]'));
  await magnified.click({ position: { x: 5, y: 5 } });
  await expect(magnified).toHaveCount(0);
  await assertTiled(tile.locator('[data-presentation="tile"]'));
  await tile.dblclick();
  drawer = page.locator('[data-component="terminal-drawer"]');
  await expect(drawer).toHaveAttribute('data-mode', 'dedicated');
  dedicated = drawer.locator('[data-component="terminal-session"] [data-terminal-id="terminal-new"]');
  await assertDedicated(dedicated);
  await page.screenshot({
    path: 'target/visual-captures/hs2-hpjb1k-post-paint-roundtrip-wide-after.png',
    fullPage: true,
  });
  await page.setViewportSize({ width: 900, height: 650 });
  await assertDedicated(dedicated);
  await page.screenshot({
    path: 'target/visual-captures/hs2-hpjb1k-post-paint-roundtrip-narrow-after.png',
    fullPage: true,
  });
});

// HS2-3ZBQDG: the size arbiter follows the last *interacted* viewport, so a device's steady
// heartbeats must not steal control from the device the user last touched. The client marks
// heartbeat/geometry claims `interacting:false` and genuine taps/keystrokes `interacting:true`.
test('marks genuine terminal interaction claims so the last-interacted viewport controls sizing (HS2-3ZBQDG)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await installTerminalFixture(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
  const drawer = page.locator('[data-component="terminal-drawer"]');
  await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
  await drawer.getByRole('menuitem', { name: 'Terminal' }).click();
  const dedicated = drawer.locator('[data-component="terminal-session"] [data-terminal-id="terminal-new"]');
  await expect(dedicated).toHaveAttribute('data-connection', 'connected');
  const claims = () =>
    page.evaluate(() => {
      const sockets = (
        window as unknown as { __terminalFeedbackSockets: Array<{ url: string; sent: unknown[] }> }
      ).__terminalFeedbackSockets.filter((socket) => socket.url.includes('/terminals/terminal-new/attach'));
      return sockets.flatMap((socket) =>
        socket.sent
          .filter((value): value is string => typeof value === 'string' && value.startsWith('{'))
          .map(
            (value) =>
              (JSON.parse(value) as { resize: { focus: boolean; visible: boolean; interacting: boolean } }).resize,
          ),
      );
    });
  // The connect/geometry claims exist and are non-interacting, so a peer device's heartbeats can never steal sizing.
  await expect.poll(async () => (await claims()).filter((claim) => !claim.interacting).length).toBeGreaterThan(0);
  await expect.poll(async () => (await claims()).every((claim) => typeof claim.interacting === 'boolean')).toBe(true);
  const beforeInteraction = (await claims()).length;
  // A deliberate keystroke is a genuine interaction → an interacting claim is sent.
  await dedicated.click();
  await page.keyboard.type('echo hi');
  await expect.poll(async () => (await claims()).some((claim) => claim.interacting)).toBe(true);
  // Interacting claims still report focus + visibility so the arbiter treats this viewport as a driver.
  const interacting = (await claims()).find((claim) => claim.interacting)!;
  expect(interacting.focus).toBe(true);
  expect(interacting.visible).toBe(true);
  expect((await claims()).length).toBeGreaterThan(beforeInteraction);
  // Evidence: the terminal still renders content (not empty) on a phone-width viewport.
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  await page.setViewportSize({ width: 390, height: 844 });
  // The tile now shows the drawer's own instance (HS2-EYD24K). Like every grid tile it claims
  // the same fixed 80×24 grid as a fresh Workspace Grid tile (HS2-7VV2KN, HS2-JQCGQF).
  const mobileTile = page
    .getByRole('region', { name: 'Workspace Grid' })
    .locator('[data-terminal-key="terminal-feedback:terminal-new"] [data-presentation="tile"]');
  await expect(mobileTile).toHaveAttribute('data-connection', 'connected');
  await expect(mobileTile).toHaveAttribute('data-sizing-focus', 'true');
  await expect(mobileTile).toHaveAttribute('data-grid-size', '80x24');
  await expect(mobileTile).toHaveAttribute('data-pty-size', '80x24');
  await expect(mobileTile.locator('.xterm-rows')).not.toBeEmpty();
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.getByRole('region', { name: 'Workspace Grid' }).screenshot({
    path: 'target/visual-captures/hs2-7vv2kn-two-tiles-phone-after.png',
  });
  await page.screenshot({ path: 'target/visual-captures/hs2-3zbqdg-mobile-terminal-grid.png', fullPage: true });
});

test('fits one 80x24 terminal per phone grid row and keeps phone zoom separate (HS2-7VV2KN)', async ({ page }) => {
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.setViewportSize({ width: 390, height: 844 });
  await installTerminalFixture(page, false, false, { warmLimit: 0 });
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  const dashboard = page.getByRole('region', { name: 'Workspace Grid' }),
    preview = dashboard.locator('[data-terminal-key="terminal-feedback:nano"] [data-display-mode="scaled-preview"]');
  await expect(dashboard).toHaveAttribute('data-fit', '1');
  await expect(preview).toHaveAttribute('data-grid-size', '80x24');
  await dashboard.getByRole('button', { name: /Zoom Out/ }).click();
  await expect(dashboard).toHaveAttribute('data-fit', '2');
  await page.reload();
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  await expect(dashboard).toHaveAttribute('data-fit', '2');
  await dashboard.getByRole('button', { name: /Zoom In/ }).click();
  await expect(dashboard).toHaveAttribute('data-fit', '1');
  await expect(preview).toHaveAttribute('data-grid-size', '80x24');
  await expect(preview).toHaveAttribute('data-pty-size', '80x24');
  // The zoom render widens the tile and frame at once, but the screen's scale follows a frame or more
  // later (frame ResizeObserver, then the geometry pass's frame). Sampling once as soon as the tile
  // was wide caught the zoomed-out scale on a slow macOS runner: screen 147.2 in a 342 frame. Wait
  // for the fit itself, which still fails if the screen never fills the frame (HS2-2G38E3).
  await expect
    .poll(async () =>
      preview.evaluate((node) => {
        const tile = node.closest('.terminal-tile')!,
          screen = node.querySelector('.xterm-screen')!,
          frame = node.parentElement!,
          screenWidth = screen.getBoundingClientRect().width,
          frameWidth = frame.getBoundingClientRect().width;
        return {
          rows: node.querySelectorAll('.xterm-rows > div').length,
          tileWidth: tile.getBoundingClientRect().width,
          screenFillsFrame: screenWidth > frameWidth * 0.9,
          screenWidth,
          frameWidth,
        };
      }),
    )
    .toMatchObject({ rows: 24, tileWidth: 366, screenFillsFrame: true });
  await page.screenshot({ path: 'target/visual-captures/hs2-7vv2kn-phone-after.png' });
  await page.setViewportSize({ width: 390, height: 600 });
  await expect(dashboard).toHaveAttribute('data-basis', 'across');
  await expect(dashboard).toHaveAttribute('data-fit', '1');
  await page.setViewportSize({ width: 1280, height: 900 });
  await expect(dashboard).toHaveAttribute('data-fit', '4');
  await page.screenshot({ path: 'target/visual-captures/hs2-7vv2kn-wide-after.png' });
});

test('a zoomed Workspace Grid terminal keeps 80x24 sizing across zoom, unzoom, zoom (HS2-6179FV)', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  // A real server round trip: the zoom focuses the terminal before its socket opens.
  await installTerminalFixture(page, false, false, { openDelayMs: 300, warmLimit: 0 });
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  const dashboard = page.getByRole('region', { name: 'Workspace Grid' }),
    tile = dashboard.locator('[data-component="terminal-tile"][data-terminal-key="terminal-feedback:nano"]'),
    preview = tile.locator('[data-display-mode="scaled-preview"]'),
    magnified = dashboard.getByRole('dialog', { name: 'Magnified nano' }),
    viewport = magnified.locator('[data-display-mode="interactive"]');
  await expect(preview).toHaveAttribute('data-pty-size', '80x24');
  // The interacting claims sent by the newest nano socket (the magnified viewport's).
  const newestInteractingClaims = () =>
    page.evaluate(() => {
      const sockets = (
          window as unknown as { __terminalFeedbackSockets: Array<{ url: string; sent: unknown[] }> }
        ).__terminalFeedbackSockets.filter((socket) => socket.url.includes('/terminals/nano/attach')),
        newest = sockets.at(-1)!;
      return newest.sent
        .filter((value): value is string => typeof value === 'string' && value.startsWith('{'))
        .map((value) => (JSON.parse(value) as { resize: { cols: number; rows: number; interacting: boolean } }).resize)
        .filter((claim) => claim.interacting)
        .map((claim) => `${claim.cols}x${claim.rows}`);
    });
  const zoomAndAssertFilled = async (capture: string) => {
    await tile.click();
    await expect(viewport).toHaveAttribute('data-geometry-ready', 'true');
    await expect(viewport.locator('.xterm-helper-textarea')).toBeFocused();
    await expect(viewport).toHaveAttribute('data-grid-size', '80x24');
    const grid = (await viewport.getAttribute('data-grid-size'))!;
    // Opening the zoom is a genuine interaction: its fixed-grid claim reaches the PTY, with
    // no keystroke or click inside the terminal needed.
    await expect.poll(newestInteractingClaims).toContain(grid);
    await expect(viewport).toHaveAttribute('data-pty-size', grid);
    await expect(viewport).toHaveAttribute('data-driving', 'true');
    await expect(viewport.locator('.xterm-rows')).toContainText(`${grid.replace('x', ' columns × ')} rows`);
    await page.screenshot({ path: `target/visual-captures/hs2-6179fv-${capture}.png`, fullPage: true });
    return grid;
  };
  const unzoom = async () => {
    await magnified.click({ position: { x: 5, y: 5 } });
    await expect(magnified).toHaveCount(0);
    // The restored tile preview reclaims its fixed dashboard grid.
    await expect(tile.locator('[data-display-mode="scaled-preview"]')).toHaveAttribute('data-pty-size', '80x24');
  };
  const wide = await zoomAndAssertFilled('zoomed-wide-after');
  await unzoom();
  expect(await zoomAndAssertFilled('rezoomed-wide-after')).toBe(wide);
  await unzoom();
  await page.setViewportSize({ width: 1100, height: 640 });
  expect(await zoomAndAssertFilled('zoomed-narrow-after')).toBe(wide);
  await unzoom();
});

test('renders dedicated terminal glyphs at 80xM through DOM on Mobile Safari (HS2-3ZBQDG, HS2-S708S3, HS2-MH44VW)', async ({
  browser,
  browserName,
}) => {
  const context = await browser.newContext({
      colorScheme: 'dark',
      deviceScaleFactor: 2,
      isMobile: true,
      userAgent:
        'Mozilla/5.0 (iPhone; CPU iPhone OS 27_0 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148 Version/27.0 Safari/604.1',
      viewport: { width: 390, height: 844 },
    }),
    page = await context.newPage();
  await installTerminalFixture(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
  const drawer = page.locator('[data-component="terminal-drawer"]');
  await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
  await drawer.getByRole('menuitem', { name: 'Terminal' }).click();
  const dedicated = drawer.locator('[data-component="terminal-session"] [data-terminal-id="terminal-new"]');
  await expect(dedicated).toHaveAttribute('data-connection', 'connected');
  // On a phone only a tap focuses a terminal, so creating one does not enter focus mode (HS2-YD7RZ7).
  await expect(page.getByRole('button', { name: 'Exit terminal focus' })).toHaveCount(0);
  await expect(drawer).toHaveAttribute('data-focus-mode', 'false');
  await expect(dedicated).toHaveAttribute('data-renderer', 'dom');
  await expect(dedicated.locator('canvas')).toHaveCount(0);
  await expect.poll(() => dedicated.locator('.xterm-rows').textContent()).toContain('GNU nano 8.4');
  await expect(dedicated).toHaveAttribute('data-grid-size', /^80x\d+$/);
  await expect
    .poll(async () => Number((await dedicated.getAttribute('data-grid-size'))!.split('x')[1]))
    .toBeGreaterThan(24);
  // A mobile reflow can publish its grid before the fitting frame publishes scale (HS2-MH44VW).
  await expect
    .poll(() =>
      dedicated.evaluate((element) => {
        const { geometryReady, gridSize, physicalScale } = element.dataset;
        const [columns, rows] = (gridSize ?? '').split('x').map(Number);
        const scale = Number(physicalScale);
        return geometryReady === 'true' && columns === 80 && rows! > 24 && scale > 0 && scale < 1;
      }),
    )
    .toBe(true);
  const scale = Number(await dedicated.getAttribute('data-physical-scale'));
  expect(scale).toBeGreaterThan(0);
  expect(scale).toBeLessThan(1);
  const measureGeometry = () =>
    dedicated.evaluate((element) => {
      const screen = element.querySelector<HTMLElement>('.xterm-screen')!.getBoundingClientRect(),
        viewport = element.getBoundingClientRect(),
        xterm = element.querySelector<HTMLElement>('.xterm')!.getBoundingClientRect(),
        xtermViewport = element.querySelector<HTMLElement>('.xterm-viewport')!.getBoundingClientRect(),
        scrollbar = element.querySelector<HTMLElement>('.scrollbar.vertical')!.getBoundingClientRect(),
        contentRight = viewport.right - parseFloat(getComputedStyle(element).paddingRight);
      return {
        contained:
          screen.left >= viewport.left - 1 &&
          screen.top >= viewport.top - 1 &&
          screen.right <= viewport.right + 1 &&
          screen.bottom <= viewport.bottom + 1,
        xtermRightError: Math.abs(contentRight - xterm.right),
        xtermViewportRightError: Math.abs(contentRight - xtermViewport.right),
        scrollbarRightError: Math.abs(contentRight - scrollbar.right),
      };
    });
  const geometry = await measureGeometry();
  expect(geometry.contained).toBe(true);
  expect(geometry.xtermRightError).toBeLessThanOrEqual(1);
  expect(geometry.xtermViewportRightError).toBeLessThanOrEqual(1);
  expect(geometry.scrollbarRightError).toBeLessThanOrEqual(1);
  await dedicated.evaluate(() => {
    const sockets = (
        window as unknown as {
          __terminalFeedbackSockets: Array<EventTarget & { readyState: number; url: string }>;
        }
      ).__terminalFeedbackSockets.filter((item) => item.url.includes('/terminals/terminal-new/attach')),
      output = Array.from({ length: 120 }, (_, index) => `scrollback line ${index}\r\n`).join('');
    for (const socket of sockets)
      socket.dispatchEvent(new MessageEvent('message', { data: new TextEncoder().encode(output).buffer }));
  });
  await expect(dedicated.locator('.xterm-rows')).toContainText('scrollback line 119');
  const scrollbar = dedicated.locator('.scrollbar.vertical');
  const sliderTop = () => scrollbar.locator('.slider').evaluate((slider: HTMLElement) => parseFloat(slider.style.top));
  await expect.poll(sliderTop).toBeGreaterThan(0);
  const bottom = await sliderTop();
  await dedicated.hover();
  // HS2-61GN1V: Playwright cannot send a native mouse wheel in mobile WebKit.
  if (browserName === 'webkit') await dedicated.locator('.xterm-screen').dispatchEvent('wheel', { deltaY: -800 });
  else await page.mouse.wheel(0, -800);
  await expect.poll(sliderTop).toBeLessThan(bottom);
  await expect(scrollbar).toHaveClass(/visible/);
  expect((await measureGeometry()).scrollbarRightError).toBeLessThanOrEqual(1);
  await page.screenshot({ path: 'target/visual-captures/hs2-qbmvfq-mobile-scrollbar-right-edge.png', fullPage: true });
  await dedicated.screenshot({ path: 'target/visual-captures/hs2-s708s3-mobile-dedicated-80xm.png', scale: 'css' });
  await context.close();
});

// HS2-SA08XA: magnification keeps the same 80×24 grid at phone width, scaling the screen to fit.
test('renders the magnified terminal at scaled 80x24 on a phone (HS2-SA08XA)', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await installTerminalFixture(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  const dashboard = page.getByRole('region', { name: 'Workspace Grid' }),
    tile = dashboard.locator('[data-terminal-key="terminal-feedback:nano"]');
  await expect(tile.locator('[data-display-mode="scaled-preview"]')).toHaveAttribute('data-geometry-ready', 'true');
  await tile.click();
  const magnified = dashboard.getByRole('dialog', { name: 'Magnified nano' }),
    viewport = magnified.locator('[data-display-mode="interactive"]');
  await expect(viewport).toHaveAttribute('data-geometry-ready', 'true');
  await expect(viewport).toHaveAttribute('data-grid-size', '80x24');
  await expect(viewport).toHaveAttribute('data-pty-size', '80x24');
  // Font metrics and the final physical transform fit the 80-column screen inside the frame.
  const scale = Number(await viewport.getAttribute('data-physical-scale'));
  expect(scale).toBeGreaterThan(0);
  const geometry = await viewport.evaluate((element) => {
    const screen = element.querySelector<HTMLElement>('.xterm-screen')!.getBoundingClientRect(),
      frame = element.closest<HTMLElement>('.terminal-tile__viewport-frame')!.getBoundingClientRect();
    return {
      withinWidth: screen.left >= frame.left - 1 && screen.right <= frame.right + 1,
      frameFillsHeight: frame.height > 500,
    };
  });
  expect(geometry.withinWidth).toBe(true);
  expect(geometry.frameFillsHeight).toBe(true);
  await page.screenshot({ path: 'target/visual-captures/hs2-z84f78-mobile-magnified.png', fullPage: true });
});

// HS2-WMN626: the phone magnified terminal follows the visual viewport (so the virtual keyboard
// shrinks it), clips instead of panning sideways, has no inset ring, and carries a top toolbar with
// Close and a fixed 80×24 grid that scales again when the keyboard changes available space.
test('adapts the phone magnified terminal to the keyboard with a fixed grid (HS2-WMN626)', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.addInitScript(() => {
    const fake = Object.assign(new EventTarget(), { offsetLeft: 0, offsetTop: 0, width: 390, height: 844, scale: 1 });
    Object.defineProperty(window, 'visualViewport', { configurable: true, get: () => fake });
    (window as unknown as { __setVisualViewport: (height: number) => void }).__setVisualViewport = (height) => {
      fake.width = window.innerWidth;
      fake.height = height;
      fake.dispatchEvent(new Event('resize'));
    };
  });
  await installTerminalFixture(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  const dashboard = page.getByRole('region', { name: 'Workspace Grid' }),
    tile = dashboard.locator('[data-terminal-key="terminal-feedback:nano"]');
  await expect(tile.locator('[data-display-mode="scaled-preview"]')).toHaveAttribute('data-geometry-ready', 'true');
  await tile.click();
  const magnified = dashboard.getByRole('dialog', { name: 'Magnified nano' }),
    viewport = magnified.locator('[data-display-mode="interactive"]'),
    footer = magnified.locator('.terminal-tile__footer'),
    close = magnified.getByRole('button', { name: 'Close nano' });
  await expect(magnified).toHaveAttribute('data-mobile', 'true');
  await expect(magnified).toHaveAttribute('data-keyboard-visible', 'false');
  await expect(viewport).toHaveAttribute('data-grid-size', '80x24');
  await expect(viewport).toHaveAttribute('data-pty-size', '80x24');

  // Full-bleed on the terminal background, toolbar above the terminal.
  const chrome = await magnified.evaluate((overlay) => {
    const box = overlay.getBoundingClientRect(),
      tileElement = overlay.querySelector<HTMLElement>('.terminal-tile')!,
      footerBox = overlay.querySelector<HTMLElement>('.terminal-tile__footer')!.getBoundingClientRect(),
      previewBox = overlay.querySelector<HTMLElement>('.terminal-tile__preview')!.getBoundingClientRect(),
      terminalBackground = getComputedStyle(
        overlay.querySelector<HTMLElement>('.terminal-tile__preview')!,
      ).backgroundColor;
    return {
      box: [box.left, box.top, box.width, box.height],
      overlayBackground: getComputedStyle(overlay).backgroundColor,
      tileBackground: getComputedStyle(tileElement).backgroundColor,
      terminalBackground,
      radius: getComputedStyle(tileElement).borderTopLeftRadius,
      toolbarAbove: footerBox.bottom <= previewBox.top + 1,
    };
  });
  expect(chrome.box).toEqual([0, 0, 390, 844]);
  expect(chrome.overlayBackground).toBe(chrome.terminalBackground);
  expect(chrome.tileBackground).toBe(chrome.terminalBackground);
  expect(chrome.radius).toBe('0px');
  expect(chrome.toolbarAbove).toBe(true);
  await expect(close).toBeVisible();
  await expect(magnified.getByRole('button', { name: /Text Size/ })).toHaveCount(0);
  await page.screenshot({ path: test.info().outputPath('hs2-wmn626-mobile-magnified-toolbar.png') });

  // The scaled xterm root is wider than its box in layout terms; the viewport must not pan sideways.
  const panned = await viewport.evaluate((element) => {
    element.scrollLeft = 400;
    element.scrollTop = 400;
    return [element.scrollLeft, element.scrollTop, getComputedStyle(element).overflowX];
  });
  expect(panned).toEqual([0, 0, 'clip']);

  // Presenting the keyboard shrinks the overlay to the visual viewport and hides the toolbar.
  await page.evaluate(() => {
    (window as unknown as { __setVisualViewport: (h: number) => void }).__setVisualViewport(500);
  });
  await expect(magnified).toHaveAttribute('data-keyboard-visible', 'true');
  await expect(footer).toBeHidden();
  await expect.poll(async () => (await magnified.boundingBox())?.height).toBe(500);
  await expect(viewport).toHaveAttribute('data-grid-size', '80x24');
  // The app must not show in the gap between the shrunken terminal and the keyboard: a full-viewport
  // terminal-colored backdrop covers it (HS2-SB1FSQ), and tapping it does not dismiss the terminal.
  const gapHit = await magnified.evaluate((overlay) => {
    const hit = document.elementFromPoint(195, 700);
    return Boolean(hit && (hit === overlay || overlay.contains(hit)));
  });
  expect(gapHit).toBe(true);
  expect(await magnified.evaluate((overlay) => getComputedStyle(overlay, '::before').backgroundColor)).toBe(
    chrome.terminalBackground,
  );
  await page.mouse.click(195, 700);
  await expect(magnified).toBeVisible();
  await page.screenshot({ path: test.info().outputPath('hs2-wmn626-mobile-magnified-keyboard.png') });

  // Dismissing the keyboard restores the full-height overlay and its toolbar.
  await page.evaluate(() => {
    (window as unknown as { __setVisualViewport: (h: number) => void }).__setVisualViewport(844);
  });
  await expect(magnified).toHaveAttribute('data-keyboard-visible', 'false');
  await expect(footer).toBeVisible();
  await expect.poll(async () => (await magnified.boundingBox())?.height).toBe(844);
  await expect(viewport).toHaveAttribute('data-grid-size', '80x24');

  // Close dismisses the magnified terminal; reopening keeps the fixed grid.
  await close.click();
  await expect(magnified).toBeHidden();
  await tile.click();
  await expect(magnified).toBeVisible();
  await expect(viewport).toHaveAttribute('data-grid-size', '80x24');

  // Widening past the phone breakpoint drops the phone-only chrome.
  await page.setViewportSize({ width: 1280, height: 844 });
  await expect(magnified).toHaveAttribute('data-mobile', 'false');
  await expect(close).toHaveCount(0);
  await expect(magnified.getByRole('button', { name: /Text Size/ })).toHaveCount(0);
});

// HS2-KFBRSB: a finger drag scrolls phone terminals like a wheel, while a tap still only focuses.
test('scrolls phone dedicated and magnified terminals with a finger drag (HS2-KFBRSB)', async ({ browser }) => {
  const context = await browser.newContext({
      viewport: { width: 390, height: 844 },
      isMobile: true,
      hasTouch: true,
      deviceScaleFactor: 2,
    }),
    page = await context.newPage(),
    // Chromium drives trusted touches through CDP; WebKit has neither CDP nor a Touch constructor, so
    // there the swipe dispatches the same touch sequence as page events (HS2-Y8KKWR).
    cdp = browser.browserType().name() === 'chromium' ? await context.newCDPSession(page) : undefined;
  await installTerminalFixture(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
  const drawer = page.locator('[data-component="terminal-drawer"]');
  await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
  await drawer.getByRole('menuitem', { name: 'Terminal' }).click();
  const dedicated = drawer.locator('[data-component="terminal-session"] [data-terminal-id="terminal-new"]');
  await expect(dedicated).toHaveAttribute('data-connection', 'connected');
  // A tap is what focuses a phone terminal and enters focus mode (HS2-YD7RZ7).
  await dedicated.tap();
  await expect(drawer).toHaveAttribute('data-focus-mode', 'true');
  await expect.poll(() => dedicated.locator('.xterm-rows').textContent()).toContain('GNU nano 8.4');
  await dedicated.evaluate(() => {
    const output = Array.from({ length: 200 }, (_, index) => `scrollback line ${index}\r\n`).join('');
    for (const socket of (
      window as unknown as { __terminalFeedbackSockets: Array<EventTarget & { url: string }> }
    ).__terminalFeedbackSockets.filter((item) => item.url.includes('/terminals/terminal-new/attach')))
      socket.dispatchEvent(new MessageEvent('message', { data: new TextEncoder().encode(output).buffer }));
  });
  const sliderTop = (viewport: import('@playwright/test').Locator) =>
    viewport.evaluate((node) =>
      Number.parseFloat(node.querySelector<HTMLElement>('.scrollbar.vertical .slider')?.style.top ?? 'NaN'),
    );
  // HS2-DPQA8N: touch momentum keeps scrolling after the gesture ends, so a baseline read as soon
  // as a poll passes is stale (locally it kept moving by up to 162 px). Read it once the slider has
  // held still for several frames.
  const settledSliderTop = (viewport: import('@playwright/test').Locator) =>
    viewport.evaluate(async (node) => {
      const read = () =>
        Number.parseFloat(node.querySelector<HTMLElement>('.scrollbar.vertical .slider')?.style.top ?? 'NaN');
      let previous = read(),
        stable = 0;
      for (let frame = 0; frame < 600 && stable < 10; frame += 1) {
        await new Promise((resolve) => requestAnimationFrame(resolve));
        const next = read();
        stable = next === previous ? stable + 1 : 0;
        previous = next;
      }
      return previous;
    });
  const swipe = async (viewport: import('@playwright/test').Locator, from: number, to: number) => {
    const box = (await viewport.boundingBox())!,
      x = box.x + box.width / 2;
    if (!cdp) {
      await viewport.evaluate(
        async (node, points) => {
          // macOS WebKit exposes no Touch constructor, so each event carries plain touch points.
          type Point = { identifier: number; target: Element; clientX: number; clientY: number };
          const target = node.querySelector('.xterm-screen') ?? node,
            touch = (y: number): Point => ({ identifier: 1, target, clientX: points.x, clientY: y }),
            send = (type: string, touches: Point[], changed: Point[]) => {
              const event = new Event(type, { bubbles: true, cancelable: true, composed: true });
              Object.defineProperties(event, {
                touches: { value: touches },
                targetTouches: { value: touches },
                changedTouches: { value: changed },
              });
              target.dispatchEvent(event);
            },
            frame = () => new Promise((resolve) => requestAnimationFrame(resolve));
          let current = touch(points.ys[0]!);
          send('touchstart', [current], [current]);
          for (const y of points.ys.slice(1)) {
            await frame();
            current = touch(y);
            send('touchmove', [current], [current]);
          }
          await frame();
          send('touchend', [], [current]);
        },
        { x, ys: Array.from({ length: 11 }, (_, step) => box.y + box.height * (from + ((to - from) * step) / 10)) },
      );
      return;
    }
    await cdp.send('Input.dispatchTouchEvent', {
      type: 'touchStart',
      touchPoints: [{ x, y: box.y + box.height * from }],
    });
    for (let step = 1; step <= 10; step += 1)
      await cdp.send('Input.dispatchTouchEvent', {
        type: 'touchMove',
        touchPoints: [{ x, y: box.y + box.height * (from + ((to - from) * step) / 10) }],
      });
    await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  };
  await expect.poll(() => sliderTop(dedicated)).toBeGreaterThan(0);
  const bottom = await settledSliderTop(dedicated);
  // A tap does not scroll.
  await swipe(dedicated, 0.5, 0.5);
  expect(await settledSliderTop(dedicated)).toBe(bottom);
  // Dragging down reveals older scrollback; dragging back up returns toward the newest output.
  await swipe(dedicated, 0.3, 0.8);
  await expect.poll(() => sliderTop(dedicated)).toBeLessThan(bottom - 50);
  await expect(dedicated.locator('.xterm-rows')).toContainText('scrollback line');
  const scrolledUp = await settledSliderTop(dedicated);
  await swipe(dedicated, 0.8, 0.3);
  await expect.poll(() => sliderTop(dedicated)).toBeGreaterThan(scrolledUp + 50);
  await page.screenshot({ path: test.info().outputPath('hs2-kfbrsb-dedicated-scrolled.png') });

  // The phone magnified terminal scrolls the same way.
  await page.getByRole('button', { name: 'Exit terminal focus' }).click();
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  const dashboard = page.getByRole('region', { name: 'Workspace Grid' }),
    tile = dashboard.locator('[data-terminal-key="terminal-feedback:terminal-new"]');
  await expect(tile).toBeVisible();
  await tile.locator('.terminal-tile__preview').click();
  const magnified = dashboard.getByRole('dialog', { name: /Magnified/ }),
    magnifiedViewport = magnified.locator('[data-display-mode="interactive"]');
  await expect(magnifiedViewport).toHaveAttribute('data-geometry-ready', 'true');
  await magnifiedViewport.evaluate(() => {
    const output = Array.from({ length: 200 }, (_, index) => `magnified line ${index}\r\n`).join('');
    for (const socket of (
      window as unknown as { __terminalFeedbackSockets: Array<EventTarget & { url: string }> }
    ).__terminalFeedbackSockets.filter((item) => item.url.includes('/terminals/terminal-new/attach')))
      socket.dispatchEvent(new MessageEvent('message', { data: new TextEncoder().encode(output).buffer }));
  });
  await expect.poll(() => sliderTop(magnifiedViewport)).toBeGreaterThan(0);
  const magnifiedBottom = await settledSliderTop(magnifiedViewport);
  const firstVisibleMagnifiedLine = () =>
    magnifiedViewport.evaluate((node) =>
      Number((node.querySelector('.xterm-rows')?.textContent ?? '').match(/magnified line (\d+)/)?.[1] ?? NaN),
    );
  await expect.poll(firstVisibleMagnifiedLine).toBeGreaterThanOrEqual(0);
  // HS2-D4DVG8: a heartbeat claims the unchanged 80×24 size every few seconds. Once landed between
  // the output and these reads, the fake PTY redrew nano over it; like a real PTY, it now redraws
  // only on a size change. Wait for the next claim, then read.
  const claimsSent = () =>
    magnifiedViewport.evaluate(
      () =>
        (
          window as unknown as { __terminalFeedbackSockets: Array<{ url: string; sent: unknown[] }> }
        ).__terminalFeedbackSockets
          .filter((item) => item.url.includes('/terminals/terminal-new/attach'))
          .flatMap((item) => item.sent)
          .filter((value) => typeof value === 'string' && value.includes('"resize"')).length,
    );
  const claimsBefore = await claimsSent();
  await expect.poll(claimsSent, { timeout: 15_000 }).toBeGreaterThan(claimsBefore);
  // The terminal renders on animation frames; read after the claim's reply could have drawn.
  await magnifiedViewport.evaluate(
    () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))),
  );
  expect(await firstVisibleMagnifiedLine()).toBeGreaterThanOrEqual(0);
  const firstLineAtBottom = await firstVisibleMagnifiedLine();
  await swipe(magnifiedViewport, 0.3, 0.8);
  await expect.poll(() => sliderTop(magnifiedViewport)).toBeLessThan(magnifiedBottom);
  await expect.poll(firstVisibleMagnifiedLine).toBeLessThan(firstLineAtBottom);
  await page.screenshot({ path: test.info().outputPath('hs2-kfbrsb-magnified-scrolled.png') });
  await context.close();
});

// HS2-CKS78M: the phone key bar sends special keys and sticky modifiers without dismissing the keyboard.
test('sends special keys and sticky modifiers from the phone terminal key bar (HS2-CKS78M)', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.addInitScript(() => {
    const fake = Object.assign(new EventTarget(), { offsetLeft: 0, offsetTop: 0, width: 390, height: 844, scale: 1 });
    Object.defineProperty(window, 'visualViewport', { configurable: true, get: () => fake });
    (window as unknown as { __setVisualViewport: (height: number) => void }).__setVisualViewport = (height) => {
      fake.height = height;
      fake.dispatchEvent(new Event('resize'));
    };
  });
  await installTerminalFixture(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
  const drawer = page.locator('[data-component="terminal-drawer"]');
  await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
  await drawer.getByRole('menuitem', { name: 'Terminal' }).click();
  const dedicated = drawer.locator('[data-component="terminal-session"] [data-terminal-id="terminal-new"]'),
    textarea = dedicated.locator('.xterm-helper-textarea');
  await expect(dedicated).toHaveAttribute('data-connection', 'connected');
  // A tap is what focuses a phone terminal and enters focus mode (HS2-YD7RZ7).
  await dedicated.click();
  await expect(drawer).toHaveAttribute('data-focus-mode', 'true');
  const keyBar = page.locator('[data-component="terminal-key-bar"]');
  // Hidden until the soft keyboard is presented.
  await expect(keyBar).toHaveCount(0);
  const setKeyboard = (height: number) =>
    page.evaluate((value) => {
      (window as unknown as { __setVisualViewport: (h: number) => void }).__setVisualViewport(value);
    }, height);
  await setKeyboard(420);
  await expect(keyBar).toBeVisible();
  await expect(keyBar.locator('.terminal-key-bar__group')).toHaveCount(3);
  await expect(keyBar.locator('[data-component="toolbar-control-group"]')).toHaveCount(3);
  await expect(keyBar.locator('.terminal-key-bar__group').first()).toHaveAttribute('aria-label', 'More Terminal Keys');
  expect(await keyBar.evaluate((node) => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
  const rightArrow = await keyBar.getByRole('button', { name: 'Right arrow' }).boundingBox();
  expect(rightArrow).not.toBeNull();
  expect(rightArrow!.x + rightArrow!.width).toBeLessThanOrEqual(390);
  const rightArrowGlyph = await keyBar
    .getByRole('button', { name: 'Right arrow' })
    .locator('[data-lucide]')
    .boundingBox();
  expect(rightArrowGlyph).not.toBeNull();
  expect(rightArrowGlyph!.x + rightArrowGlyph!.width).toBeLessThanOrEqual(382);
  const sent = () =>
    page.evaluate(() =>
      (
        window as unknown as { __terminalFeedbackSockets: Array<{ url: string; sent: unknown[] }> }
      ).__terminalFeedbackSockets
        .filter((socket) => socket.url.includes('/terminals/terminal-new/attach'))
        .flatMap((socket) => socket.sent)
        .filter((value): value is string => typeof value === 'string' && !value.startsWith('{')),
    );
  const sentSince = async (count: number) => (await sent()).slice(count);
  await textarea.focus();
  let before = (await sent()).length;
  await keyBar.getByRole('button', { name: 'Escape' }).click();
  await expect.poll(() => sentSince(before)).toEqual(['\u001b']);
  await expect(textarea).toBeFocused();
  // Ctrl once applies to the next typed character, then clears.
  const ctrl = keyBar.getByRole('button', { name: /^Ctrl/ });
  await ctrl.click();
  await expect(ctrl).toHaveAttribute('aria-pressed', 'true');
  before = (await sent()).length;
  await page.keyboard.type('c');
  await expect.poll(() => sentSince(before)).toEqual(['\u0003']);
  await expect(ctrl).toHaveAttribute('aria-pressed', 'false');
  await expect(textarea).toBeFocused();
  // Alt double-tapped locks and applies to arrows until released.
  const alt = keyBar.getByRole('button', { name: /^Alt/ });
  await alt.click();
  await alt.click();
  await expect(alt).toHaveAccessibleName('Alt (locked)');
  before = (await sent()).length;
  await keyBar.getByRole('button', { name: 'Up arrow' }).click();
  await keyBar.getByRole('button', { name: 'Left arrow' }).click();
  await expect.poll(() => sentSince(before)).toEqual(['\u001b[1;3A', '\u001b[1;3D']);
  await expect(alt).toHaveAttribute('aria-pressed', 'true');
  await page.screenshot({ path: test.info().outputPath('hs2-cks78m-drawer-key-bar.png') });
  // HS2-RS96EJ: More includes Shift as well as function, clipboard, and navigation keys.
  await keyBar.getByRole('button', { name: 'More Terminal Keys' }).click();
  await expect(keyBar.getByRole('button', { name: 'Up arrow' })).toHaveCount(0);
  await expect(keyBar.locator('.terminal-key-bar__group')).toHaveCount(5);
  const shift = keyBar.getByRole('button', { name: /^Shift/ });
  await expect(shift).toBeVisible();
  before = (await sent()).length;
  await keyBar.getByRole('button', { name: 'F5', exact: true }).click();
  await keyBar.getByRole('button', { name: 'Page down' }).click();
  await expect.poll(() => sentSince(before)).toEqual(['\u001b[15;3~', '\u001b[6;3~']);
  // Scrolled to the far keys, More stays pinned at the leading edge.
  const more = keyBar.getByRole('button', { name: 'More Terminal Keys' });
  expect(await keyBar.evaluate((node) => node.scrollLeft)).toBeGreaterThan(0);
  const [moreBox, barBox] = await Promise.all([more.boundingBox(), keyBar.boundingBox()]);
  expect(moreBox!.x - barBox!.x).toBeLessThanOrEqual(12);
  expect(
    await keyBar.evaluate((node) => {
      const group = node.querySelector('.terminal-key-bar__group')!;
      const box = group.getBoundingClientRect();
      return group.contains(document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2));
    }),
  ).toBe(true);
  await page.screenshot({ path: test.info().outputPath('hs2-cks78m-drawer-function-row.png') });
  await alt.click();
  await expect(alt).toHaveAttribute('aria-pressed', 'false');
  await shift.click();
  await expect(shift).toHaveAttribute('aria-pressed', 'true');
  before = (await sent()).length;
  await keyBar.getByRole('button', { name: 'Tab' }).click();
  await expect.poll(() => sentSince(before)).toEqual(['\u001b[Z']);
  await expect(shift).toHaveAttribute('aria-pressed', 'false');
  await more.click();
  await expect(textarea).toBeFocused();
  // Hiding the keyboard hides the bar again.
  await setKeyboard(844);
  await expect(keyBar).toHaveCount(0);
  // A modifier left locked is cleared when the phone terminal is left.
  await setKeyboard(420);
  await alt.click();
  await alt.click();
  await expect(alt).toHaveAccessibleName('Alt (locked)');
  await setKeyboard(844);
  await assertMagnifiedKeyBar(page, setKeyboard, sent);
  // HS2-RS96EJ: the bar is a phone keyboard affordance; resize through wider layouts and back.
  for (const [step, width] of [1280, 768, 390, 1280].entries()) {
    await page.setViewportSize({ width, height: 844 });
    await setKeyboard(width === 390 ? 420 : 844);
    await expect(page.locator('[data-component="terminal-key-bar"]')).toHaveCount(width === 390 ? 1 : 0);
    await page.screenshot({ path: test.info().outputPath(`hs2-rs96ej-terminal-${step}-${width}.png`) });
  }
});

async function assertMagnifiedKeyBar(
  page: import('@playwright/test').Page,
  setKeyboard: (height: number) => Promise<void>,
  sent: () => Promise<string[]>,
) {
  // The phone magnified terminal carries the same bar while its keyboard is up.
  await page.getByRole('button', { name: 'Exit terminal focus' }).click();
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  const dashboard = page.getByRole('region', { name: 'Workspace Grid' }),
    tile = dashboard.locator('[data-terminal-key="terminal-feedback:terminal-new"]');
  await tile.locator('.terminal-tile__preview').click();
  const magnified = dashboard.getByRole('dialog', { name: /Magnified/ });
  await expect(magnified).toBeVisible();
  await setKeyboard(420);
  const keyBar = magnified.locator('[data-component="terminal-key-bar"]');
  await expect(keyBar).toBeVisible();
  await expect(keyBar.getByRole('button', { name: /^Alt/ })).toHaveAttribute('aria-pressed', 'false');
  const before = (await sent()).length;
  await keyBar.getByRole('button', { name: 'Tab', exact: true }).click();
  await expect.poll(async () => (await sent()).slice(before)).toEqual(['\t']);
  // Settle the magnified overlay's entrance before capturing it. The focused cursor's blink never
  // finishes; a redraw used to move it away on every heartbeat claim (HS2-6657ED).
  await magnified.evaluate(async (node) => {
    await Promise.all(
      node
        .getAnimations({ subtree: true })
        .filter((animation) => animation.effect?.getComputedTiming().iterations !== Infinity)
        .map((animation) => animation.finished.catch(() => undefined)),
    );
  });
  await waitForSettledMotion(page);
  await page.screenshot({ path: test.info().outputPath('hs2-cks78m-magnified-key-bar.png') });
}

// HS2-A1R38J (runtime fix HS2-KRQRWH): a drawer terminal whose attach socket closed must not read as
// locked up until a reload. Clicking or typing into it, the page becoming visible again, and the
// network returning reconnect at once, even while the backoff timer would still be waiting.
test('recovers a drawer terminal whose socket closed on focus, typing, visibility, and online without a reload (HS2-A1R38J)', async ({
  page,
}) => {
  type FeedbackSocket = { url: string; sent: unknown[]; readyState: number; dispatchEvent: (event: Event) => boolean };
  type FeedbackWindow = { __terminalFeedbackSockets: FeedbackSocket[]; __terminalFeedbackRefuse?: boolean };
  await page.setViewportSize({ width: 1440, height: 900 });
  await installTerminalFixture(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
  const drawer = page.locator('[data-component="terminal-drawer"]');
  await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
  await drawer.getByRole('menuitem', { name: 'Terminal' }).click();
  const dedicated = drawer.locator('[data-component="terminal-session"] [data-terminal-id="terminal-new"]'),
    screenText = () => dedicated.locator('.xterm-rows').innerText();
  await expect(dedicated).toHaveAttribute('data-connection', 'connected');
  const resizeDrawer = async (delta: number) => {
    const handle = page.getByRole('separator', { name: 'Resize Terminal drawer' }),
      box = (await handle.boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2 + delta, { steps: 8 });
    await page.mouse.up();
  };
  // The review's drawer: about half the window height.
  const drawerHeight = (await drawer.boundingBox())!.height;
  await resizeDrawer(drawerHeight - 450);
  await expect.poll(async () => Math.abs((await drawer.boundingBox())!.height - 450)).toBeLessThan(40);
  await expect(dedicated).toHaveAttribute('data-connection', 'connected');
  const attachSockets = () =>
    page.evaluate(() =>
      (window as unknown as FeedbackWindow).__terminalFeedbackSockets
        .filter((socket) => socket.url.includes('/terminals/terminal-new/attach'))
        .map((socket) => ({
          readyState: socket.readyState,
          input: socket.sent.filter((value): value is string => typeof value === 'string' && !value.startsWith('{')),
          claims: socket.sent
            .filter((value): value is string => typeof value === 'string' && value.startsWith('{'))
            .map((value) => (JSON.parse(value) as { resize: { cols: number; rows: number } }).resize),
        })),
    );
  const openSocket = async () => (await attachSockets()).filter((socket) => socket.readyState === 1).at(-1);
  /**
   * Close the live attach socket upstream while the server refuses new attaches, until the backoff
   * has climbed past 2 s. The server accepts again only when the page sees the `trigger` event that
   * the step under test sends (window capture, before the terminal's own listeners). Lifting the
   * refusal from the test runner first raced the backoff timer under load: an attempt that fired
   * between the lift and the next check connected on its own, and the drop never read as
   * reconnecting (HS2-9FXW6X).
   */
  const breakSocket = async (trigger: 'pointerdown' | 'keydown' | 'visible' | 'online') => {
    const before = (await attachSockets()).length;
    await page.evaluate((type) => {
      const state = window as unknown as FeedbackWindow;
      const accept = () => {
        if (type === 'visible' && document.visibilityState === 'hidden') return;
        state.__terminalFeedbackRefuse = false;
        window.removeEventListener(type === 'visible' ? 'visibilitychange' : type, accept, true);
      };
      window.addEventListener(type === 'visible' ? 'visibilitychange' : type, accept, true);
      state.__terminalFeedbackRefuse = true;
      for (const socket of state.__terminalFeedbackSockets)
        if (socket.url.includes('/terminals/terminal-new/attach') && socket.readyState === 1) {
          // Output that only the dead session showed; the reconnect replay must replace it.
          socket.dispatchEvent(
            new MessageEvent('message', { data: new TextEncoder().encode('\r\nSTALE-OUTPUT-BEFORE-DROP').buffer }),
          );
          (socket as unknown as { close: () => void }).close();
        }
    }, trigger);
    await expect(dedicated).toHaveAttribute('data-connection', 'reconnecting');
    // Refused attempts back off 250 ms, 500 ms, 1 s, 2 s: the next one waits 4 s.
    await expect
      .poll(async () => (await attachSockets()).length, { timeout: 10_000 })
      .toBeGreaterThanOrEqual(before + 4);
    await expect(dedicated).toHaveAttribute('data-connection', 'reconnecting');
    await expect(dedicated.locator('.xterm-rows')).toContainText('STALE-OUTPUT-BEFORE-DROP');
  };
  /** Reconnected well inside the pending 4 s backoff, with the scrollback replayed over the stale screen. */
  const expectRecovered = async () => {
    await expect(dedicated).toHaveAttribute('data-connection', 'connected', { timeout: 1_500 });
    await expect.poll(screenText).toContain('GNU nano 8.4');
    await expect.poll(screenText).not.toContain('STALE-OUTPUT-BEFORE-DROP');
  };
  /** The rows still track the drawer: a resize claims the new grid on the reconnected socket. */
  const expectTracksDrawer = async (delta: number) => {
    const grid = await dedicated.getAttribute('data-grid-size');
    await resizeDrawer(delta);
    await expect.poll(() => dedicated.getAttribute('data-grid-size')).not.toBe(grid);
    const resized = (await dedicated.getAttribute('data-grid-size'))!;
    await expect
      .poll(async () => {
        const claim = (await openSocket())?.claims.at(-1);
        return claim && `${claim.cols}x${claim.rows}`;
      })
      .toBe(resized);
    await expect(dedicated).toHaveAttribute('data-pty-size', resized);
  };
  const typedOnLiveSocket = async () => (await openSocket())?.input.join('') ?? '';

  // 1. Clicking into the terminal reconnects at once; what is then typed reaches the PTY.
  await breakSocket('pointerdown');
  await page.screenshot({ path: 'target/visual-captures/hs2-a1r38j-drawer-socket-closed-before.png' });
  await dedicated.click();
  await expectRecovered();
  await page.keyboard.type('echo clicked');
  await expect.poll(typedOnLiveSocket).toContain('echo clicked');
  await expectTracksDrawer(-64);

  // 2. Typing into the still-focused terminal reconnects at once, and no keystroke is lost.
  await breakSocket('keydown');
  await page.keyboard.type('echo typed');
  await expectRecovered();
  await expect.poll(typedOnLiveSocket).toContain('echo typed');
  await expectTracksDrawer(64);
  await page.screenshot({ path: 'target/visual-captures/hs2-a1r38j-drawer-socket-recovered-after.png' });

  // 3. A hidden page stays put; becoming visible reconnects at once.
  await page.locator('body').evaluate(() => {
    (document.activeElement as HTMLElement | null)?.blur();
  });
  await breakSocket('visible');
  const setVisibility = (state: 'hidden' | 'visible') =>
    page.evaluate((value) => {
      Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => value });
      Object.defineProperty(document, 'hidden', { configurable: true, get: () => value === 'hidden' });
      document.dispatchEvent(new Event('visibilitychange'));
    }, state);
  const socketsWhileHidden = (await attachSockets()).length;
  await setVisibility('hidden');
  await page.waitForTimeout(300);
  await expect(dedicated).toHaveAttribute('data-connection', 'reconnecting');
  expect((await attachSockets()).length).toBe(socketsWhileHidden);
  await setVisibility('visible');
  await expectRecovered();
  await expectTracksDrawer(-64);

  // 4. The network returning reconnects at once.
  await breakSocket('online');
  await page.evaluate(() => window.dispatchEvent(new Event('online')));
  await expectRecovered();
  await expectTracksDrawer(64);
  await dedicated.click();
  await page.keyboard.type('echo online');
  await expect.poll(typedOnLiveSocket).toContain('echo online');
});

// HS2-JQCGQF: a Nano drawer terminal shown in the drawer project grid and the Workspace Grid
// redraws at a scaled 80×24 in each tile at wide, medium, and narrow widths, and reflows to the
// drawer's own size when it returns there. The captures are the ticket's after evidence.
test('shows a moved Nano terminal at scaled 80x24 in both grids across widths (HS2-JQCGQF)', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await installTerminalFixture(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
  const drawer = page.locator('[data-component="terminal-drawer"]');
  await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
  await drawer.getByRole('menuitem', { name: 'Terminal' }).click();
  const dedicated = drawer.locator('[data-component="terminal-session"] [data-terminal-id="terminal-new"]');
  await expect(dedicated).toHaveAttribute('data-connection', 'connected');
  await expect(dedicated).toHaveAttribute('data-geometry-ready', 'true');
  await expect
    .poll(
      async () => (await dedicated.getAttribute('data-pty-size')) === (await dedicated.getAttribute('data-grid-size')),
    )
    .toBe(true);
  const drawerGrid = (await dedicated.getAttribute('data-grid-size'))!;
  expect(drawerGrid).not.toBe('80x24');
  const expect80x24 = async (tile: import('@playwright/test').Locator) => {
    const viewport = tile.locator('[data-presentation="tile"]');
    await expect(viewport).toHaveAttribute('data-grid-size', '80x24');
    await expect(viewport).toHaveAttribute('data-pty-size', '80x24');
    await expect(viewport.locator('.xterm-rows')).toContainText('80 columns × 24 rows');
    await expect
      .poll(() =>
        viewport.evaluate((element) => {
          const frame = element.parentElement!.getBoundingClientRect(),
            screen = element.querySelector('.xterm-screen')!.getBoundingClientRect(),
            width = screen.width / frame.width,
            height = screen.height / frame.height;
          return width <= 1.01 && height <= 1.01 && Math.max(width, height) > 0.95;
        }),
      )
      .toBe(true);
  };
  const walkWidths = async (name: string, tile: import('@playwright/test').Locator) => {
    for (const [step, width] of [1440, 1024, 390, 1440].entries()) {
      await page.setViewportSize({ width, height: 900 });
      await expect80x24(tile);
      await page.screenshot({
        path: `target/visual-captures/hs2-jqcgqf-${name}-${String(step + 1)}-${String(width)}-after.png`,
        animations: 'disabled',
      });
    }
  };

  await drawer.getByRole('button', { name: 'Project Grid' }).click();
  const drawerTile = drawer.locator(
    '[data-component="terminal-tile"][data-terminal-key="terminal-feedback:terminal-new"]',
  );
  await walkWidths('drawer-grid', drawerTile);
  await drawer.getByRole('tab', { name: 'Terminal New', exact: true }).click();
  await expect(dedicated).toHaveAttribute('data-grid-size', drawerGrid);
  await expect(dedicated).toHaveAttribute('data-pty-size', drawerGrid);

  await drawer.getByRole('button', { name: 'Hide Terminal Drawer' }).click();
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  const workspace = page.getByRole('region', { name: 'Workspace Grid' }),
    workspaceTile = workspace.locator('[data-terminal-key="terminal-feedback:terminal-new"]');
  await walkWidths('workspace-grid', workspaceTile);
  await workspaceTile.dblclick();
  await expect(drawer).toHaveAttribute('data-mode', 'dedicated');
  await expect(dedicated).toHaveAttribute('data-grid-size', drawerGrid);
  await expect(dedicated).toHaveAttribute('data-pty-size', drawerGrid);
  await expect(dedicated.locator('.xterm-rows')).toContainText(`${drawerGrid.replace('x', ' columns × ')} rows`);
});

// HS2-85Y420: a fit reflows the whole scrollback and resizes the PTY, whose program redraws, so a
// drawer terminal refitting on every frame of a sidebar drag made that drag choppy. The terminal
// keeps its grid while the pointer drags a rail and refits once, with one PTY resize, on release.
test('holds drawer terminal geometry through a sidebar drag and refits once on release (HS2-85Y420)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await installTerminalFixture(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
  const drawer = page.locator('[data-component="terminal-drawer"]');
  await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
  await drawer.getByRole('menuitem', { name: 'Terminal' }).click();
  const viewport = drawer.locator('[data-component="terminal-session"] [data-terminal-id="terminal-new"]');
  await expect(viewport).toHaveAttribute('data-connection', 'connected');
  await expect(viewport).toHaveAttribute('data-geometry-ready', 'true');
  const resizes = () =>
    page.evaluate(() =>
      (
        window as unknown as { __terminalFeedbackSockets: Array<{ url: string; sent: unknown[] }> }
      ).__terminalFeedbackSockets
        .filter((socket) => socket.url.includes('terminal-new'))
        .flatMap((socket) => socket.sent)
        .filter((value): value is string => typeof value === 'string' && value.includes('"resize"'))
        .map((value) => (JSON.parse(value) as { resize: { cols: number } }).resize.cols),
    );
  const before = await viewport.getAttribute('data-grid-size'),
    claimed = (await resizes()).length,
    handle = page.locator('[data-kui-resize-handle][data-region-id="app-left-rail"]'),
    box = (await handle.boundingBox())!,
    x = box.x + box.width / 2,
    y = box.y + box.height / 2;
  await page.mouse.move(x, y);
  await page.mouse.down();
  await expect(page.locator('body')).toHaveAttribute('data-resizing-region', 'horizontal');
  for (let step = 1; step <= 12; step++) await page.mouse.move(x + step * 10, y);
  // Frames pass while the pointer is still down: the rail moved, the terminal kept its grid and claim.
  await expect.poll(async () => (await handle.boundingBox())!.x).toBeGreaterThan(box.x + 40);
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  await expect(viewport).toHaveAttribute('data-grid-size', before!);
  expect(await resizes()).toHaveLength(claimed);
  await page.mouse.up();
  await expect(page.locator('body')).not.toHaveAttribute('data-resizing-region');
  // Released: one refit to the narrower drawer, claimed once.
  await expect.poll(() => viewport.getAttribute('data-grid-size')).not.toBe(before);
  const [beforeCols] = before!.split('x').map(Number),
    [afterCols] = (await viewport.getAttribute('data-grid-size'))!.split('x').map(Number);
  expect(afterCols).toBeLessThan(defined(beforeCols));
  await expect.poll(async () => (await resizes()).slice(claimed)).toEqual([afterCols]);

  // A second drag back holds again and refits again, once.
  const again = (await handle.boundingBox())!;
  await page.mouse.move(again.x + again.width / 2, y);
  await page.mouse.down();
  for (let step = 1; step <= 12; step++) await page.mouse.move(again.x + again.width / 2 - step * 10, y);
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  await expect(viewport).toHaveAttribute('data-grid-size', `${afterCols}x${before!.split('x')[1]}`);
  await page.mouse.up();
  await expect
    .poll(async () => Number((await viewport.getAttribute('data-grid-size'))!.split('x')[0]))
    .toBeGreaterThan(defined(afterCols));
  const widened = Number((await viewport.getAttribute('data-grid-size'))!.split('x')[0]);
  await expect.poll(async () => (await resizes()).slice(claimed)).toEqual([afterCols, widened]);
});
