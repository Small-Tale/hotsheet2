import { expect, test } from '@playwright/test';

import { DEFAULT_TERMINALS, openDemoProject, project } from './mobile-project-fixture';

// HS2-RNR35H, HS2-A2CSNB: Kerf's public TabBar fit report compacts the strip's New ticket launcher while
// the project tabs overflow, and the full label returns only once it fits beside the tabs again.
test('HS2-A2CSNB compacts the strip launcher from the public TabBar fit and restores it when room returns', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await openDemoProject(page, false, 1, DEFAULT_TERMINALS);
  const strip = page.locator('.project-tab-bar:not(.project-tab-bar--mobile)'),
    tabs = strip.locator('[data-tab-kind="project"]'),
    launcher = strip.locator('[data-component="quick-ticket-composer-launcher"]');
  await expect(tabs).toHaveCount(1);
  for (const name of ['synthetic-alpha', 'synthetic-bravo', 'synthetic-charlie']) {
    // Each synthetic folder opens as its own project; the fixture's other project routes still answer.
    await page.route('**/__hotsheet/folders/choose', (route) => route.fulfill({ json: { path: `/work/${name}` } }));
    await page.route('**/__hotsheet/projects/open', (route) =>
      route.fulfill({
        status: 201,
        json: {
          ...project('demo-checkout', `/work/${name}`),
          id: name,
          apiPath: '/__hotsheet/project-api/demo-checkout',
        },
      }),
    );
    const count = await tabs.count();
    await strip.getByRole('button', { name: 'Add Project' }).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await expect(tabs).toHaveCount(count + 1);
  }
  await expect(launcher).toHaveText('New ticket…');
  await page.setViewportSize({ width: 1024, height: 800 });
  await expect(launcher).toHaveText('Ticket…');
  await strip.screenshot({ path: 'target/visual-captures/hs2-a2csnb-strip-compact-1024.png' });
  // Growing by less than the full label needs keeps the compact label: no oscillation.
  await page.setViewportSize({ width: 1040, height: 800 });
  await expect(launcher).toHaveText('Ticket…');
  await page.setViewportSize({ width: 1600, height: 900 });
  await expect(launcher).toHaveText('New ticket…');
  await strip.screenshot({ path: 'target/visual-captures/hs2-a2csnb-strip-full-1600.png' });
  await page.setViewportSize({ width: 1024, height: 800 });
  await expect(launcher).toHaveText('Ticket…');
  // Closing tabs frees strip room without the window growing.
  for (let index = 0; index < 3; index += 1) {
    await tabs.last().hover();
    await tabs.last().locator('.kui-tab-bar-item__close, [data-action="close-project-tab"]').first().click();
    const dialog = page.getByRole('dialog', { name: /^Close / });
    if (await dialog.count()) await dialog.getByRole('button', { name: 'Close Project' }).click();
  }
  await expect(tabs).toHaveCount(1);
  await expect(launcher).toHaveText('New ticket…');
});

// HS2-B0RJBY: the Global Dashboards buttons fold into one menu before the launcher gives up its label,
// Systems stays reachable from that menu, and the buttons return once the strip has room for them.
test('HS2-B0RJBY folds the dashboards before the launcher compacts and keeps Systems reachable', async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await openDemoProject(page, false, 1, DEFAULT_TERMINALS);
  const strip = page.locator('.project-tab-bar:not(.project-tab-bar--mobile)'),
    tabs = strip.locator('[data-tab-kind="project"]'),
    launcher = strip.locator('[data-component="quick-ticket-composer-launcher"]'),
    systemsButton = strip.getByRole('button', { name: 'Systems', exact: true }),
    menu = strip.locator('[data-dashboard-menu]');
  // A second project gives the strip a fold width well above the phone breakpoint.
  await page.route('**/__hotsheet/folders/choose', (route) =>
    route.fulfill({ json: { path: '/work/synthetic-alpha' } }),
  );
  await page.route('**/__hotsheet/projects/open', (route) =>
    route.fulfill({
      status: 201,
      json: {
        ...project('demo-checkout', '/work/synthetic-alpha'),
        id: 'synthetic-alpha',
        apiPath: '/__hotsheet/project-api/demo-checkout',
      },
    }),
  );
  await strip.getByRole('button', { name: 'Add Project' }).click();
  await page.getByRole('button', { name: 'Local Project' }).click();
  await expect(tabs).toHaveCount(2);
  // Kerf reports the fit on the next frame after a resize, and the strip re-renders on the frame after.
  const settle = () =>
    page.evaluate(
      () =>
        new Promise<void>((resolve) => {
          let frames = 4;
          const tick = () => {
            frames -= 1;
            if (frames === 0) resolve();
            else requestAnimationFrame(tick);
          };
          requestAnimationFrame(tick);
        }),
    );
  await expect(systemsButton).toBeVisible();
  await expect(menu).toHaveCount(0);
  await expect(launcher).toHaveText('New ticket…');
  for (const pass of ['first', 'second']) {
    // Narrow until the dashboards fold while the launcher still has its full label.
    let width = 1600;
    // 10px steps stay well under the room folding frees, so the launcher keeps its label at the fold.
    while ((await menu.count()) === 0 && width > 1000) {
      width -= 10;
      await page.setViewportSize({ width, height: 900 });
      await settle();
    }
    await expect(menu, pass).toBeVisible();
    await expect(systemsButton).toHaveCount(0);
    await expect(launcher).toHaveText('New ticket…');
    if (pass === 'first') {
      await strip.screenshot({ path: 'target/visual-captures/hs2-b0rjby-strip-folded.png' });
      // Systems is one menu choice away, and choosing it switches the shell like the button.
      await menu.getByRole('button', { name: 'Global Dashboards' }).click();
      await page.locator('[data-action="set-shell-mode"][data-shell-mode="systems"]').click();
      await expect(page.locator('.project-tab-bar').first()).toHaveAttribute('data-mode', 'systems');
      await tabs.first().click();
      await expect(page.locator('.project-tab-bar').first()).toHaveAttribute('data-mode', 'project');
    }
    await page.setViewportSize({ width: 1600, height: 900 });
    await expect(systemsButton).toBeVisible();
    await expect(menu).toHaveCount(0);
    await expect(launcher).toHaveText('New ticket…');
  }
});

// HS2-3PKQM2: an overflowing project strip settles at whole-tab starts (Kerf `snapTabs`), so selecting a
// later tab never leaves an earlier one clipped at the strip's start edge (its name and close control cut
// away, only its Up Next badge showing), across desktop resizes (narrower widths use the mobile project Select).
// Kerf keeps a partial tab at the trailing edge as its documented overflow cue; its opt-in whole-tab mode
// (KF-77PCKT) is a separate decision (HS2-3PKQM2 follow-up).
test('HS2-3PKQM2 never clips a project tab at the strip start after selecting a later tab', async ({
  page,
}, testInfo) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await openDemoProject(page, false, 1, DEFAULT_TERMINALS);
  const strip = page.locator('.project-tab-bar:not(.project-tab-bar--mobile)'),
    tabStrip = strip.locator('.kui-tab-bar__tabs'),
    tabs = strip.locator('[data-tab-kind="project"]');
  for (const name of ['synthetic-alpha', 'synthetic-bravo', 'synthetic-charlie', 'synthetic-delta']) {
    await page.route('**/__hotsheet/folders/choose', (route) => route.fulfill({ json: { path: `/work/${name}` } }));
    await page.route('**/__hotsheet/projects/open', (route) =>
      route.fulfill({
        status: 201,
        json: {
          ...project('demo-checkout', `/work/${name}`),
          id: name,
          apiPath: '/__hotsheet/project-api/demo-checkout',
        },
      }),
    );
    const count = await tabs.count();
    await strip.getByRole('button', { name: 'Add Project' }).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await expect(tabs).toHaveCount(count + 1);
  }
  /**
   * How far the strip's start edge cuts into a tab: 0 when every tab is either wholly inside the strip
   * from that edge or wholly scrolled out past it.
   */
  const startClip = () =>
    tabStrip.evaluate((element) => {
      const edge = element.getBoundingClientRect().left;
      let clip = 0;
      for (const tab of element.querySelectorAll<HTMLElement>('[data-tab-kind="project"]')) {
        const box = tab.getBoundingClientRect();
        if (box.left < edge - 0.5 && box.right > edge + 0.5) clip = Math.max(clip, box.right - edge);
      }
      return Math.round(clip);
    });
  for (const [width, label] of [
    [1024, 'medium'],
    [1280, 'medium-wide'],
    [1600, 'wide'],
    [1024, 'medium-again'],
  ] as const) {
    await page.setViewportSize({ width, height: 768 });
    for (const index of [1, 2, 3]) {
      await tabs.nth(index).click();
      await expect(tabs.nth(index)).toHaveAttribute('data-selected', 'true');
      await expect.poll(startClip, `${label} tab ${index}`).toBe(0);
      // The selected tab itself settles wholly inside the strip.
      await expect
        .poll(
          () =>
            tabStrip.evaluate((element) => {
              const strip = element.getBoundingClientRect(),
                selected = element.querySelector('[data-selected="true"]')!.getBoundingClientRect();
              return Math.round(Math.max(0, strip.left - selected.left, selected.right - strip.right));
            }),
          `${label} tab ${index} selected tab inside the strip`,
        )
        .toBe(0);
    }
    await strip.screenshot({ path: testInfo.outputPath(`hs2-3pkqm2-strip-${label}.png`) });
  }
});

// HS2-19VRFW: tabs scrolled out of the project strip are announced by Kerf's rail overflow dividers on the
// edge they are hidden beyond; the dividers follow the scroll position and leave once every tab fits.
test('HS2-19VRFW marks each strip edge that hides project tabs and clears the marks when they fit', async ({
  page,
}) => {
  await page.setViewportSize({ width: 2560, height: 900 });
  await openDemoProject(page, false, 1, DEFAULT_TERMINALS);
  const strip = page.locator('.project-tab-bar:not(.project-tab-bar--mobile)'),
    bar = strip.locator('.kui-tab-bar'),
    tabStrip = bar.locator('.kui-tab-bar__tabs'),
    tabs = strip.locator('[data-tab-kind="project"]');
  for (const name of ['synthetic-alpha', 'synthetic-bravo', 'synthetic-charlie', 'synthetic-delta', 'synthetic-echo']) {
    await page.route('**/__hotsheet/folders/choose', (route) => route.fulfill({ json: { path: `/work/${name}` } }));
    await page.route('**/__hotsheet/projects/open', (route) =>
      route.fulfill({
        status: 201,
        json: {
          ...project('demo-checkout', `/work/${name}`),
          id: name,
          apiPath: '/__hotsheet/project-api/demo-checkout',
        },
      }),
    );
    const count = await tabs.count();
    await strip.getByRole('button', { name: 'Add Project' }).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await expect(tabs).toHaveCount(count + 1);
  }
  await expect(bar).toHaveAttribute('data-presentation', 'rail');
  /** Whether the divider on the strip's start (`::before`) or end (`::after`) edge is drawn. */
  const divider = (edge: '::before' | '::after') =>
    bar.evaluate((element, pseudo) => getComputedStyle(element, pseudo).backgroundColor, edge);
  const transparent = 'rgba(0, 0, 0, 0)';
  const scrollTo = (where: 'start' | 'end') =>
    tabStrip.evaluate((element, position) => {
      element.scrollLeft = position === 'start' ? 0 : element.scrollWidth;
    }, where);
  // Wide: every full-width tab fits (tabs keep their natural width since HS2-MDJCV9, so this needs a wider
  // window than the shrinking tabs did), so neither edge is marked.
  await expect(tabStrip).not.toHaveAttribute('data-scroll-overflow', /./);
  expect(await divider('::before')).toBe(transparent);
  expect(await divider('::after')).toBe(transparent);
  for (const pass of ['first', 'second']) {
    // Narrow: tabs hide past one edge, and only that edge is marked, following the scroll position.
    await page.setViewportSize({ width: 1024, height: 800 });
    // Under content allocation Kerf keeps the selected (last) tab revealed while the strip's stages settle
    // after the resize (HS2-JS47HP), so scroll to the start until that reveal is over.
    await expect
      .poll(async () => {
        await scrollTo('start');
        // Two frames let the scroll dividers follow the new position before reading them.
        await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
        return {
          overflow: await tabStrip.getAttribute('data-scroll-overflow'),
          start: (await divider('::before')) === transparent,
          end: (await divider('::after')) === transparent,
        };
      }, pass)
      .toEqual({ overflow: 'r', start: true, end: false });
    if (pass === 'first') await strip.screenshot({ path: 'target/visual-captures/hs2-19vrfw-strip-overflow-end.png' });
    await scrollTo('end');
    await expect(tabStrip, pass).toHaveAttribute('data-scroll-overflow', 'l');
    await expect.poll(() => divider('::before'), pass).not.toBe(transparent);
    expect(await divider('::after'), pass).toBe(transparent);
    if (pass === 'first')
      await strip.screenshot({ path: 'target/visual-captures/hs2-19vrfw-strip-overflow-start.png' });
    // Wide again: the marks leave once every tab fits.
    await page.setViewportSize({ width: 2560, height: 900 });
    await expect(tabStrip, pass).not.toHaveAttribute('data-scroll-overflow', /./);
    await expect.poll(() => divider('::before'), pass).toBe(transparent);
    expect(await divider('::after'), pass).toBe(transparent);
  }
  await strip.screenshot({ path: 'target/visual-captures/hs2-19vrfw-strip-fits-2560.png' });
});
