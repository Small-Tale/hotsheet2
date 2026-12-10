import { expect, type Locator, type Page, test } from '@playwright/test';

import { appRequests } from './app-requests';
import { openMockedProject } from './open-mocked-project';
import { waitForSettledMotion } from './settled-motion';
import { installTerminalFixture, project } from './terminal-feedback-fixture';

// HS2-MDJCV9: project tabs and terminal drawer tabs never ellipsize to make room. Each tab takes the width
// its name and icons need, and the strip scrolls (with its edge marks and whole-tab snap) instead.
// The drawer strip uses Kerf's content allocation (KF-NC70QT, HS2-RDF0YF): a drawer tab wider than its
// whole strip keeps its full width, the strip reveals its start and pans through it. Interim for the
// project strip, which keeps intrinsic allocation (HS2-JS47HP): a tab wider than its whole strip still
// takes the strip's width with Kerf's end ellipsis and keeps its full name as the accessible name
// (KF-0M3ZPT). Synthetic names only.
const projectName = 'Synthetic planning workspace';
const terminals = [
  { id: 'build', name: 'Build watcher' },
  { id: 'logs', name: 'Log tail' },
  { id: 'deploy', name: 'Deploy shell' },
];
const names = terminals.map((terminal) => terminal.name);

async function installNames(page: Page) {
  await installTerminalFixture(page);
  // Registered after the fixture, so these answers win for the paths they match.
  await page.route(appRequests, (route) => {
    const path = new URL(route.request().url()).pathname;
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path))
      return route.fulfill({ status: 201, json: { ...project, name: projectName } });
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
 * Every rendered tab in `scope`: its full name, whether its painted name is cut off, and whether the tab
 * is narrower than its own content (a shrunk tab).
 */
function tabNames(page: Page, scope: string) {
  return page.locator(scope).evaluateAll((items) =>
    items.map((item) => {
      const name = item.querySelector<HTMLElement>('.kui-tab-bar-item__name')!;
      return {
        name: name.textContent,
        truncated: name.scrollWidth > name.clientWidth,
        shrunk: item.scrollWidth > item.clientWidth,
      };
    }),
  );
}

/** Whether the tabs need more room than their strip, so the strip scrolls. */
function stripOverflows(page: Page, scope: string) {
  return page.locator(scope).evaluate((strip) => strip.scrollWidth > strip.clientWidth);
}

/**
 * Whether the tab sits wholly inside its scrolling strip's visible box, and whether at least its start
 * (leading icon and the start of its name) does (with geometry for a failure).
 */
function insideStrip(tab: Locator) {
  return tab.evaluate((element) => {
    const strip = element.closest<HTMLElement>('.kui-tab-bar__tabs')!,
      tabRect = element.getBoundingClientRect(),
      stripRect = strip.getBoundingClientRect();
    return {
      inside: tabRect.left >= stripRect.left - 1 && tabRect.right <= stripRect.right + 1,
      startInside: tabRect.left >= stripRect.left - 1 && tabRect.left < stripRect.right,
      tab: [Math.round(tabRect.left), Math.round(tabRect.right)],
      strip: [Math.round(stripRect.left), Math.round(stripRect.right)],
    };
  });
}

const projectTabs = '[data-component="project-tab-bar"] [data-tab-kind="project"]';
const drawerStrip = '[data-component="terminal-drawer"] .kui-tab-bar__tabs';
const drawerTabs = `${drawerStrip} > [data-component="tab-bar-item"]`;
const whole = (list: readonly string[]) => list.map((name) => ({ name, truncated: false, shrunk: false }));
/** Kerf's interim cut name for the intrinsic project strip: a tab wider than its whole strip (KF-0M3ZPT). */
const interimCut = (list: readonly string[]) => list.map((name) => ({ name, truncated: true, shrunk: false }));

for (const scheme of ['light', 'dark'] as const)
  test(`keeps project and drawer tabs at their full width wide to narrow and back in ${scheme} (HS2-MDJCV9)`, async ({
    page,
    browserName,
  }) => {
    await page.emulateMedia({ colorScheme: scheme });
    await page.setViewportSize({ width: 1440, height: 900 });
    await installNames(page);
    await page.goto('/');
    await openMockedProject(page);
    await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
    const drawer = page.locator('[data-component="terminal-drawer"]');
    await expect(drawer.locator('[data-tab-kind="terminal"]')).toHaveCount(terminals.length);
    for (const [label, width] of [
      ['wide', 1440],
      ['medium', 1024],
      ['narrow', 390],
      ['wide-again', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      await waitForSettledMotion(page);
      // The Project grid view: every drawer tab keeps its natural width at every size, in every engine.
      await expect.poll(() => tabNames(page, drawerTabs), `${label} drawer tabs`).toEqual(whole(names));
      // Below the widest layout the full-width tabs no longer fit together, so the strip scrolls instead
      // of any tab giving up width.
      expect(await stripOverflows(page, drawerStrip), `${label} drawer strip scrolls`).toBe(width < 1440);
      // The phone shell replaces project tabs with a project Select (HS2-4C5RM7). At 1024 px the project
      // strip is narrower than this one tab, so Kerf's interim fallback applies (KF-0M3ZPT, HS2-JS47HP).
      await expect
        .poll(() => tabNames(page, projectTabs), `${label} project tabs`)
        .toEqual(width < 640 ? [] : width < 1440 ? interimCut([projectName]) : whole([projectName]));
      await page.screenshot({ path: `target/visual-captures/hs2-mdjcv9-${browserName}-${scheme}-${label}-grid.png` });
      // Selecting the last drawer tab scrolls it into view; no tab shrinks to make room. The short-snap
      // reveal in wider overflowing strips is pinned in drawer-tab-reveal.spec.ts (HS2-R7ATJS).
      const last = drawer.locator('[data-tab-kind="terminal"][data-terminal-id="deploy"]');
      await last.getByRole('tab').click();
      await expect(last).toHaveAttribute('data-selected', 'true');
      await waitForSettledMotion(page);
      // With a terminal selected its rail actions take the `end` zone. At 1024 and 390 px the strip is then
      // narrower than each single tab: the selected tab keeps its full width with its start revealed, and
      // no tab is cut to the strip's width (HS2-RDF0YF, KF-NC70QT).
      await expect
        .poll(() => insideStrip(last), `${label} selected drawer tab inside its strip`)
        .toMatchObject(width < 1440 ? { startInside: true } : { inside: true });
      await expect
        .poll(() => tabNames(page, drawerTabs), `${label} drawer tabs with a terminal selected`)
        .toEqual(whole(names));
      await expect(last.getByRole('tab', { name: 'Deploy shell' })).toBeVisible();
      await page.screenshot({
        path: `target/visual-captures/hs2-mdjcv9-${browserName}-${scheme}-${label}-selected.png`,
      });
      await drawer.getByRole('button', { name: 'Project Grid' }).click();
    }
  });
