import { expect, type Page, test } from '@playwright/test';

import { appRequests } from './app-requests';
import { openGlobalDashboard } from './global-dashboards';
import { capabilities } from './mobile-project-fixture';
import { expectPhoneLayoutSettled, phoneTopView } from './phone-stack';
import { mockProjectChannels } from './project-channels-fixture';
import { waitForSettledMotion } from './settled-motion';

// HS2-2609BW: the workspace grid ticket rail's project switcher lists open projects directly and
// gathers minimized ones under a final Minimized Projects submenu. The shipped app restores four
// remembered projects; the test minimizes two through the tabs' own Minimize Tab action, then picks
// minimized projects from the rail by pointer and by keyboard.
const BINDING = '01ARZ3NDEKTSV4RRFFQ69G5FAV';
const REMOTE_ID = `remote:${BINDING}:launch-checkout`;
const projects = [
  { id: 'alpha-project', root: '/work/alpha', name: 'Alpha' },
  { id: 'beta-project', root: '/work/beta', name: 'Beta' },
  { id: 'gamma-project', root: '/work/gamma', name: 'Gamma' },
  { id: REMOTE_ID, root: REMOTE_ID, name: 'Build host · Launch', remoteHost: 'Build host' },
].map((item) => ({
  ...item,
  stores: item.remoteHost ? [] : [`${item.root}.hs2`],
  apiPath: `/__hotsheet/project-api/${encodeURIComponent(item.id)}`,
}));

const ticket = (id: string, title: string) => ({
  connection_id: 'git',
  native_id: id,
  qualified_id: `git:${id}`,
  id,
  slug: `HS2-${id}`,
  title,
  category: 'task',
  priority: 'default',
  status: 'not_started',
  up_next: true,
  feedback_needed: false,
  tags: [],
  blocked_by: [],
  claim_count: 0,
  created_at: '2026-11-01T00:00:00Z',
  updated_at: '2026-11-01T00:01:00Z',
});
const rows: Record<string, ReturnType<typeof ticket>[]> = {
  'alpha-project': [ticket('ALPHA1', 'Alpha work')],
  'beta-project': [ticket('BETA01', 'Beta work')],
  'gamma-project': [ticket('GAMMA1', 'Gamma work'), ticket('GAMMA2', 'More gamma work')],
  [REMOTE_ID]: [ticket('LAUNCH', 'Launch work')],
};

function ticketPage(items: ReturnType<typeof ticket>[]) {
  return {
    items,
    counts: {
      total: items.length,
      queued: items.length,
      backlog: 0,
      archive: 0,
      trash: 0,
      open: items.length,
      up_next: items.length,
      active: 0,
      started: 0,
      completed_today: 0,
      completion_trend: [],
    },
  };
}

async function installProjects(page: Page) {
  await page.addInitScript(
    ({ roots }) => {
      if (sessionStorage.getItem('hs2-2609bw-seeded')) return;
      sessionStorage.setItem('hs2-2609bw-seeded', 'true');
      localStorage.setItem('hotsheet.open-projects', JSON.stringify(roots));
      localStorage.removeItem('hotsheet.layout.minimized-projects.v1');
    },
    { roots: projects.map((item) => item.root) },
  );
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      path = decodeURIComponent(new URL(request.url()).pathname);
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) {
      const root = (request.postDataJSON() as { root: string }).root;
      const item = projects.find((candidate) => candidate.root === root);
      return item
        ? route.fulfill({ status: 201, json: item })
        : route.fulfill({ status: 404, json: { error: 'Unknown synthetic project' } });
    }
    if (path === '/__hotsheet/remotes') return route.fulfill({ json: [] });
    const item = projects.find((candidate) => path.startsWith(`/__hotsheet/project-api/${candidate.id}/`));
    if (!item) return path.startsWith('/__hotsheet/') ? route.fulfill({ status: 404, json: {} }) : route.continue();
    if (path.endsWith('/providers'))
      return route.fulfill({
        json: [
          {
            connection_id: 'git',
            provider: 'git',
            display_name: 'Hot Sheet Git',
            locator: `${item.root}.hs2`,
            default: true,
            capabilities,
          },
        ],
      });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (path.endsWith('/terminal-settings')) return route.fulfill({ json: { inherit_global_shell_history: false } });
    if (path.endsWith('/tickets') && request.method() === 'GET')
      return route.fulfill({ json: ticketPage(rows[item.id] ?? []) });
    if (
      /\/(?:provider-connections|corrupt-tickets|commands|command-runs|views|terminals|permissions|connections|sessions)$/.test(
        path,
      )
    )
      return route.fulfill({ json: [] });
    return route.fulfill({ status: 404, json: { error: `Unhandled ${request.method()} ${path}` } });
  });
  // HS2-SEZK6F: the project's change events arrive on its mocked channels.
  await mockProjectChannels(page, { project: 'alpha-project' });
  await mockProjectChannels(page, { project: 'beta-project' });
  await mockProjectChannels(page, { project: 'gamma-project' });
}

test.use({ deviceScaleFactor: 2 });

test('HS2-2609BW the rail switcher gathers minimized projects under a Minimized Projects submenu', async ({
  page,
}, testInfo) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await installProjects(page);
  await page.goto('/');
  const strip = page.locator('.project-tab-bar:not(.project-tab-bar--mobile)'),
    tab = (id: string) => strip.locator(`[data-tab-kind="project"][data-project-id="${id}"]`);
  await expect(strip.locator('[data-tab-kind="project"]')).toHaveCount(4);

  const rail = page.locator('#app-right-rail'),
    switcher = rail.locator('[data-terminal-rail-project]'),
    trigger = switcher.locator('button[aria-haspopup="menu"]').first(),
    menu = switcher.locator('[role="menu"]').first(),
    group = menu.locator('[data-rail-minimized-projects="true"]'),
    railRow = (id: string) => menu.locator(`[data-project-id="${id}"]`);

  // With nothing minimized, every open project is a top-level choice and the group is absent. Four tabs
  // overflow the strip at this width, so its dashboards fold into one menu (HS2-B0RJBY, HS2-3VGYFG).
  await openGlobalDashboard(page, 'terminals');
  await expect(switcher).toBeVisible();
  await trigger.click();
  await expect(menu).toBeVisible();
  await expect(menu.locator(':scope > [role="menuitemcheckbox"]')).toHaveCount(4);
  await expect(group).toHaveCount(0);
  await page.keyboard.press('Escape');

  // Minimize Beta and the remote project through their tabs' Minimize Tab action.
  for (const id of ['beta-project', REMOTE_ID]) {
    await tab(id).first().click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Minimize Tab' }).click();
    await expect(tab(id)).toHaveCount(0);
  }
  await expect(strip.locator('[data-tab-kind="project"]')).toHaveCount(2);

  // The top level keeps the open projects; the minimized ones sit only in the final submenu.
  await trigger.click();
  await expect(menu).toBeVisible();
  // Kerf hosts a submenu parent in a role="none" wrapper beside its nested menu.
  const topLevel = menu.locator(':scope > [role^="menuitem"], :scope > [role="none"] > [role^="menuitem"]');
  await expect(topLevel).toHaveCount(3);
  await expect(topLevel.nth(0)).toHaveText('Alpha');
  await expect(topLevel.nth(1)).toHaveText('Gamma');
  await expect(topLevel.nth(2)).toContainText('Minimized Projects');
  await expect(menu.locator(':scope > [data-project-id="beta-project"]')).toHaveCount(0);
  await group.hover();
  const beta = railRow('beta-project'),
    launch = railRow(REMOTE_ID);
  await expect(beta).toBeVisible();
  await expect(launch).toBeVisible();
  // Submenu rows reuse the Restore Project presentation: folder or cloud icon, and the work badge.
  await expect(beta.locator('[data-lucide="folder"]')).toHaveCount(1);
  await expect(launch.locator('[data-lucide="cloud"]')).toBeVisible();
  await expect(beta.locator('.project-tab__work-count')).toHaveText('1');

  // HS2-7AGTRR: a rail redraw can restore the top-level popup without its pointer-opened
  // submenu. Each media/viewport scene establishes its own menu through the real controls.
  const closeSwitcher = async () => {
    if (await menu.isVisible()) await page.keyboard.press('Escape');
    if (await menu.isVisible()) await page.keyboard.press('Escape');
    await expect(menu).toBeHidden();
  };
  const prepareSubmenu = async () => {
    await expect(switcher).toBeVisible();
    await waitForSettledMotion(page);
    // Reacquire the entire gesture if a late responsive redraw replaces the menu between
    // hovering its parent and its child. Retrying only the child cannot reopen a closed submenu.
    await expect(async () => {
      // Sub-budget action cap (HS2-4DCFMG): bound each gesture attempt so toPass can reopen
      // a replaced nested popup within the full capture preparation budget.
      if (!(await menu.isVisible())) await trigger.click({ timeout: 2_000 });
      if (!(await beta.isVisible())) await group.hover({ timeout: 2_000 });
      await beta.hover({ timeout: 2_000 });
      await expect(group).toHaveAttribute('aria-expanded', 'true', { timeout: 2_000 });
      await expect(launch).toBeVisible({ timeout: 2_000 });
    }).toPass({ timeout: 20_000 });
  };
  const changeScheme = async (colorScheme: 'light' | 'dark') => {
    await closeSwitcher();
    await page.emulateMedia({ colorScheme });
    await expect
      .poll(() => page.evaluate((scheme) => matchMedia(`(prefers-color-scheme: ${scheme})`).matches, colorScheme))
      .toBe(true);
    await waitForSettledMotion(page);
  };
  const capture = async (name: string) => {
    await prepareSubmenu();
    await page.screenshot({
      path: testInfo.outputPath(`HS2-2609BW-rail-switcher-${name}.png`),
      animations: 'disabled',
    });
  };
  await capture('wide-light');
  await changeScheme('dark');
  await capture('wide-dark');
  await changeScheme('light');
  for (const [label, width] of [
    ['medium', 1100],
    ['phone', 900],
    ['wide-return', 1440],
  ] as const) {
    await closeSwitcher();
    await page.setViewportSize({ width, height: 900 });
    // The phone Workspace Grid omits its ticket rail (HS2-AZTESX).
    if (label === 'phone') {
      await expectPhoneLayoutSettled(page);
      await expect(phoneTopView(page)).toBeVisible();
      await expect(rail).toHaveCount(0);
      await page.screenshot({
        path: testInfo.outputPath('HS2-2609BW-workspace-grid-phone.png'),
        animations: 'disabled',
      });
      continue;
    }
    await expect(page.locator('.app-shell[data-mobile="false"]')).toBeVisible();
    await capture(label);
  }
  await changeScheme('dark');
  await capture('wide-return-dark');
  await changeScheme('light');
  await prepareSubmenu();

  // Pointer: picking a minimized project switches the rail to it without restoring its tab, as the
  // switcher always treated a minimized project.
  await beta.click();
  await expect(switcher).toHaveAttribute('data-terminal-rail-project', 'beta-project');
  await expect(trigger).toContainText('Beta');
  await expect(rail.getByText('Beta work')).toBeVisible();
  await expect(tab('beta-project')).toHaveCount(0);
  await expect(strip.getByRole('button', { name: 'Minimized Projects' })).toBeVisible();

  // The shown minimized project is checked in the submenu, and its group carries the check.
  await trigger.click();
  await expect(group).toHaveAttribute('aria-checked', 'true');
  await group.hover();
  await expect(beta).toHaveAttribute('aria-checked', 'true');
  await expect(launch).toHaveAttribute('aria-checked', 'false');
  await page.keyboard.press('Escape');
  await page.keyboard.press('Escape');

  // Keyboard: open the switcher, move to the group, open its submenu, and choose the remote project.
  await trigger.focus();
  await page.keyboard.press('Enter');
  await expect(menu).toBeVisible();
  await page.keyboard.press('End');
  await expect(group).toBeFocused();
  await page.keyboard.press('ArrowRight');
  await expect(beta).toBeFocused();
  await page.keyboard.press('ArrowDown');
  await expect(launch).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(switcher).toHaveAttribute('data-terminal-rail-project', REMOTE_ID);
  await expect(rail.getByText('Launch work')).toBeVisible();
  await expect(tab(REMOTE_ID)).toHaveCount(0);

  // An open project from the top level still switches the rail.
  await trigger.click();
  await railRow('gamma-project').click();
  await expect(switcher).toHaveAttribute('data-terminal-rail-project', 'gamma-project');
  await expect(rail.getByText('More gamma work')).toBeVisible();

  // Restoring every minimized project removes the group.
  for (const name of ['Beta', 'Build host · Launch']) {
    await page
      .locator('.project-tab-bar:not(.project-tab-bar--mobile)')
      .getByRole('button', { name: 'Minimized Projects' })
      .click();
    await page.locator('[data-minimized-projects="true"] [role="menu"]').getByRole('menuitem', { name }).click();
  }
  await expect(strip.locator('[data-tab-kind="project"]')).toHaveCount(4);
  await openGlobalDashboard(page, 'terminals');
  await trigger.click();
  await expect(menu.locator(':scope > [role="menuitemcheckbox"]')).toHaveCount(4);
  await expect(group).toHaveCount(0);
});

// HS2-RNW1YT: the workspace grid's left sidebar keeps the open projects' summaries in tab order and
// gathers minimized projects after them under a collapsed Minimized Projects header, sharing the
// switcher's grouping (HS2-2609BW). All projects still counts every open project.
test('HS2-RNW1YT the grid sidebar groups minimized projects after the open ones', async ({ page }, testInfo) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await installProjects(page);
  await page.goto('/');
  const strip = page.locator('.project-tab-bar:not(.project-tab-bar--mobile)'),
    tab = (id: string) => strip.locator(`[data-tab-kind="project"][data-project-id="${id}"]`);
  await expect(strip.locator('[data-tab-kind="project"]')).toHaveCount(4);
  await openGlobalDashboard(page, 'terminals');
  const sidebar = page.locator('#app-left-rail'),
    panel = sidebar.locator('#grid-sidebar-pages [role="tabpanel"]:not([inert])'),
    header = panel.locator('[data-grid-sidebar-minimized]'),
    toggle = header.getByRole('button', { name: /Minimized Projects/ }),
    order = () =>
      panel
        .locator('[data-grid-sidebar-group]')
        .evaluateAll((groups) => groups.map((group) => group.getAttribute('data-project-id')));
  await expect(panel.locator('[data-grid-sidebar-group]')).toHaveCount(5);
  await expect.poll(order).toEqual(['all', 'alpha-project', 'beta-project', 'gamma-project', REMOTE_ID]);
  await expect(header).toHaveCount(0);

  for (const id of ['beta-project', REMOTE_ID]) {
    await tab(id).first().click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Minimize Tab' }).click();
    await expect(tab(id)).toHaveCount(0);
  }
  await openGlobalDashboard(page, 'terminals');
  // Collapsed by default: the open projects stay in tab order and All projects still leads.
  await expect.poll(order).toEqual(['all', 'alpha-project', 'gamma-project']);
  await expect(toggle).toHaveAttribute('aria-expanded', 'false');
  await expect(header).toContainText('2');
  await expect(panel.locator('[data-project-id="all"] [data-component="project-summary"]')).toBeVisible();

  const capture = async (name: string) => {
    await page.screenshot({ path: testInfo.outputPath(`HS2-RNW1YT-grid-sidebar-${name}.png`), animations: 'disabled' });
  };
  await capture('wide-collapsed');
  await toggle.click();
  await expect(toggle).toHaveAttribute('aria-expanded', 'true');
  await expect.poll(order).toEqual(['all', 'alpha-project', 'gamma-project', 'beta-project', REMOTE_ID]);
  await capture('wide-expanded');
  await page.emulateMedia({ colorScheme: 'dark' });
  await capture('wide-expanded-dark');
  await page.emulateMedia({ colorScheme: 'light' });
  // The other pages share the open state and the grouping.
  await sidebar.getByRole('tab', { name: 'Triage' }).click();
  await expect.poll(order).toEqual(['all', 'alpha-project', 'gamma-project', 'beta-project', REMOTE_ID]);
  await sidebar.getByRole('tab', { name: 'Completion' }).click();
  for (const [label, width] of [
    ['medium', 1100],
    ['wide-return', 1440],
  ] as const) {
    await page.setViewportSize({ width, height: 900 });
    await expect(toggle).toBeVisible();
    await expect(toggle).toHaveAttribute('aria-expanded', 'true');
    await capture(label);
  }
  // Keyboard: the header is one button that Enter collapses.
  await toggle.focus();
  await page.keyboard.press('Enter');
  await expect(toggle).toHaveAttribute('aria-expanded', 'false');
  await expect.poll(order).toEqual(['all', 'alpha-project', 'gamma-project']);

  // Restoring every minimized project removes the header and returns tab order.
  for (const name of ['Beta', 'Build host · Launch']) {
    await strip.getByRole('button', { name: 'Minimized Projects' }).click();
    await page.locator('[data-minimized-projects="true"] [role="menu"]').getByRole('menuitem', { name }).click();
  }
  await expect(strip.locator('[data-tab-kind="project"]')).toHaveCount(4);
  await openGlobalDashboard(page, 'terminals');
  await expect(header).toHaveCount(0);
  await expect.poll(order).toEqual(['all', 'alpha-project', 'beta-project', 'gamma-project', REMOTE_ID]);
});
