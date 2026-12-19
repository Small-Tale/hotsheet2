import { mkdirSync } from 'node:fs';
import { join } from 'node:path';

import { expect, type Locator, type Page, test } from '@playwright/test';

import type { FullTicket } from '../src/api';
import { defined } from '../src/test-defined';
import { openMockedProject } from './open-mocked-project';
import { expectProjectSidebarLayout } from './project-sidebar-layout';
import { proxyFetch, realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';
import { expectTrailingSwitch } from './switch-geometry';
import { resizeToLayout } from './viewport-layout';

/**
 * HS2-1MSTXP: settings toggles that save the moment they change are Kerf switches, in the real app
 * against a private real server. App Settings › General (Show loading activity, Standby, host health
 * disks), Project Settings › General (Hide Verified column), Project Settings › Automation (the
 * built-in Group new tickets rule, HS2-Q60S9A) and
 * Project Settings › Terminals (Use my global shell history) each expose `role="switch"` and save at
 * once. Synthetic tickets only. The captures are the ticket's after images, named by page, width and
 * color scheme, across wide, medium, narrow and back to wide. At every width each switch track lines up
 * with the text column within 2px (HS2-9DY7Q8).
 */
type Server = Awaited<ReturnType<typeof realTicketServer>>;
const captures = join('target', 'visual-captures', 'hs2-1mstxp');
mkdirSync(captures, { recursive: true });

/** The project-owned settings paths this spec's views use that the project bridge scopes to the checkout. */
const PROJECT_SCOPED_PATHS = ['/terminal-settings', '/permission-automation', '/permission-automation/migrate'];

async function openProject(page: Page, server: Server) {
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  await page.routeWebSocket(/.*/, (route) => {
    void route.close();
  });

  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({
      status: 201,
      json: { id: server.checkoutId, root: server.root, name: 'Launchpad', stores: [server.store], apiPath },
    }),
  );
  await page.route(`**${apiPath}/**`, async (route) => {
    const incoming = new URL(route.request().url());
    const rest = incoming.pathname.slice(apiPath.length);
    // As the project bridge's `projectScopedServerPath`: project-owned settings go to the checkout routes.
    const scoped = PROJECT_SCOPED_PATHS.includes(rest) ? `/checkouts/${server.checkoutId}${rest}` : rest;
    try {
      const response = await proxyFetch(route, {
        url: `${server.url}${scoped}${incoming.search}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      // Captures name a synthetic machine, never the test host's own name (scope chips, HS2-BDW1BN).
      if (rest === '/host-health' && response.ok()) {
        const health = (await response.json()) as { host?: { name?: string } };
        if (health.host) health.host.name = 'studio-mac';
        await route.fulfill({ response, json: health });
        return;
      }
      await route.fulfill({ response });
    } catch {
      await route.abort().catch(() => undefined);
    }
  });
  await page.goto('/');
  await openMockedProject(page);
  await expect(page.locator('[data-component="ticket-list"] [data-ticket-slug]').first()).toBeVisible();
  await expect(page.locator('#app-loading-indicator')).toHaveCount(0);
}

/** Wait until finite layout animations (a rail settling after a resize) have finished. */
async function settle(page: Page): Promise<void> {
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  await waitForSettledMotion(page);
}

/** The left edge of an element's text, as a Range sees it. */
const textLeft = (target: Locator) =>
  target.evaluate((node) => {
    const range = document.createRange();
    range.selectNodeContents(node);
    return range.getBoundingClientRect().left;
  });

/**
 * HS2-9DY7Q8: each switch's label text (or tight copy) starts within 2px of the text it sits under,
 * like the Features page (HS2-3GJZGG); the switch trails its row, its track after the label
 * (HS2-MPWBX4). Returns the reference text's x for pages with no text of their own.
 */
async function expectAligned(reference: Locator | number, items: Locator[]): Promise<number> {
  const x = typeof reference === 'number' ? reference : await textLeft(reference);
  for (const item of items) {
    const left =
      (await item.getAttribute('role')) === 'switch'
        ? (await expectTrailingSwitch(item)).labelLeft
        : await textLeft(item);
    expect(
      Math.abs(left - x),
      `${await item.evaluate((node) => node.outerHTML.slice(0, 80))} at ${left}`,
    ).toBeLessThanOrEqual(2);
  }
  return x;
}

/** Wide, medium, narrow and back to wide; each width keeps the section unclipped and captured. */
async function acrossWidths(
  page: Page,
  section: Locator,
  name: string,
  scheme: string,
  engine: string,
  aligned: (width: number) => Promise<unknown>,
) {
  for (const [step, width] of [
    ['wide', 1440],
    ['medium', 1100],
    ['narrow', 390],
    ['wide-again', 1440],
  ] as const) {
    await resizeToLayout(page, { width, height: width === 390 ? 844 : 1000 });
    await section.scrollIntoViewIfNeeded();
    await expect(section).toBeVisible();
    expect(await section.evaluate((node) => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
    await settle(page);
    await aligned(width);
    // The host name is the test machine's own; mask it so a capture names no developer machine.
    await page.screenshot({
      path: join(captures, `hs2-1mstxp-${name}-${step}-${width}-${scheme}-${engine}.png`),
      mask: [page.locator('[data-component="host-disk-settings"] p').first()],
    });
  }
  await page.setViewportSize({ width: 1440, height: 1000 });
}

for (const scheme of ['light', 'dark'] as const)
  test(`HS2-1MSTXP instant-apply settings are switches that save at once (${scheme})`, async ({
    page,
    browserName,
  }) => {
    test.setTimeout(240_000);
    await page.emulateMedia({ colorScheme: scheme });
    await page.setViewportSize({ width: 1440, height: 1000 });
    const server = await realTicketServer();
    try {
      await server.request<FullTicket>(`/checkouts/${server.checkoutId}/tickets`, 'POST', {
        title: 'Persist column widths per view',
        category: 'task',
        tags: [],
      });
      await openProject(page, server);
      await page.getByLabel('Settings View').click();

      // App Settings › General.
      await page
        .getByRole('navigation', { name: 'App Settings' })
        .getByRole('button', { name: 'General', exact: true })
        .click();
      const general = page.locator('[data-settings-category="general"]');
      const loading = general.getByRole('switch', { name: 'Show loading activity' });
      const browserScopes = general.locator('[data-setting-scope="browser"]');
      await expect(loading).toBeVisible();
      await expect(browserScopes).toHaveText(['This browser', 'This browser']);
      await expect(general.getByRole('checkbox')).toHaveCount(0);
      const standby = general.getByRole('switch', { name: 'Enter standby when idle' });
      await expect(standby).toBeEnabled();
      const standbyBefore = await standby.isChecked();
      await standby.setChecked(!standbyBefore);
      await expect
        .poll(
          async () =>
            (await server.request<{ effective: { enabled: boolean } }>('/standby-settings')).effective.enabled,
        )
        .toBe(!standbyBefore);
      await standby.setChecked(standbyBefore);
      await expect
        .poll(
          async () =>
            (await server.request<{ effective: { enabled: boolean } }>('/standby-settings')).effective.enabled,
        )
        .toBe(standbyBefore);
      const loadingBefore = await loading.isChecked();
      await loading.setChecked(!loadingBefore);
      await expect(loading).toBeChecked({ checked: !loadingBefore });
      await loading.setChecked(loadingBefore);
      await general.getByRole('heading', { name: 'Standby' }).scrollIntoViewIfNeeded();
      // The text column at each width, for pages whose switches have no text above them.
      const textColumn = new Map<number, number>();
      await acrossWidths(page, general, 'app-general', scheme, browserName, async (width) => {
        await expect(browserScopes.first()).toBeVisible();
        await expect(browserScopes.last()).toBeVisible();
        const themeBadgeBottom = await browserScopes.first().evaluate((node) => node.getBoundingClientRect().bottom);
        const loadingSwitchTop = await loading.evaluate((node) => node.getBoundingClientRect().top);
        expect(loadingSwitchTop - themeBadgeBottom, 'The Theme badge stays with its own group').toBeGreaterThanOrEqual(
          15,
        );
        const heading = general.getByRole('heading', { name: 'Standby' });
        textColumn.set(width, await expectAligned(heading, [loading, standby]));
        await expectAligned(general.getByRole('heading', { name: 'Host health disks' }), [
          general.locator('[data-component="host-disk-settings"] p').first(),
        ]);
      });

      // Project Settings › General.
      const projectNav = page.getByRole('navigation', { name: 'Project Settings' });
      await projectNav.getByRole('button', { name: 'General', exact: true }).click();
      const project = page.getByRole('region', { name: 'General Settings' });
      // HS2-Q60S9A: Group new tickets moved to Automation as its built-in rule.
      await expect(project.getByRole('switch', { name: /Group new tickets/ })).toHaveCount(0);
      await expect(project.getByRole('checkbox')).toHaveCount(0);
      const verified = project.getByRole('switch', { name: 'Hide Verified column' });
      await verified.check();
      await expect(verified).toBeChecked();
      await acrossWidths(page, project, 'project-general', scheme, browserName, (width) =>
        expectAligned(project.getByText('Project Type', { exact: true }), [verified]).then((x) => {
          expect(Math.abs(x - textColumn.get(width)!)).toBeLessThanOrEqual(2);
        }),
      );
      await verified.uncheck();

      // Project Settings › Automation: the built-in Group new tickets rule (HS2-Q60S9A).
      await projectNav.getByRole('button', { name: 'Automation', exact: true }).click();
      const automation = page.getByRole('region', { name: 'Automation Settings' });
      const autoGroup = automation.getByRole('switch', { name: 'Group new tickets' });
      await expect(autoGroup).toBeChecked();
      await expect(automation.getByRole('checkbox')).toHaveCount(0);
      await autoGroup.uncheck();
      await expect
        .poll(
          async () =>
            (
              await server.request<{ auto_group_new_tickets: boolean }>(
                `/checkouts/${server.checkoutId}/ticket-creation-settings`,
              )
            ).auto_group_new_tickets,
        )
        .toBe(false);
      await autoGroup.check();
      await acrossWidths(page, automation, 'automation', scheme, browserName, async () => {
        await expect(autoGroup).toBeVisible();
        await expectTrailingSwitch(autoGroup);
      });

      // Project Settings › Terminals.
      await projectNav.getByRole('button', { name: 'Terminals', exact: true }).click();
      const terminals = page.locator('[data-settings-category="terminals"]');
      const history = terminals.getByRole('switch', { name: 'Use my global shell history' });
      await expect(history).toBeVisible();
      await acrossWidths(page, terminals, 'terminals', scheme, browserName, (width) =>
        expectAligned(textColumn.get(width)!, [history]),
      );
    } finally {
      await page.unrouteAll({ behavior: 'ignoreErrors' });
      await server.stop();
    }
  });

test('HS2-Q9PNG0 refused instant-apply Settings saves announce and restore the last value', async ({
  page,
  browserName,
}) => {
  test.setTimeout(180_000);
  const server = await realTicketServer();
  const feedbackCaptures = join('target', 'visual-captures', 'hs2-q9png0');
  mkdirSync(feedbackCaptures, { recursive: true });
  const readReason = 'The settings service is temporarily unavailable.';
  const saveReason = 'The server refused this settings change.';
  const toast = page.locator('wa-toast-item .app-toast');
  const apiBase = `/__hotsheet/project-api/${server.checkoutId}`;
  const settings = [
    {
      name: 'automatic-grouping',
      category: 'Automation',
      region: 'automation',
      label: 'Group new tickets',
      endpoint: `/checkouts/${server.checkoutId}/ticket-creation-settings`,
      field: 'auto_group_new_tickets',
      toast: 'Could not save automatic grouping.',
      // HS2-KGAA88: with its scope known, the switch writes through the registry route.
      scopedWrite: `/checkouts/${server.checkoutId}/settings/auto_group_new_tickets`,
    },
    {
      name: 'terminal-history',
      category: 'Terminals',
      region: 'terminals',
      label: 'Use my global shell history',
      endpoint: '/terminal-settings',
      // The project bridge scopes the client's `/terminal-settings` to the checkout route.
      serverEndpoint: `/checkouts/${server.checkoutId}/terminal-settings`,
      field: 'inherit_global_shell_history',
      toast: 'Could not save terminal history.',
      // HS2-BDW1BN: with its scope known, the switch writes through the registry route too.
      scopedWrite: `/checkouts/${server.checkoutId}/settings/terminal.inherit_global_shell_history`,
    },
  ];
  try {
    await server.request<FullTicket>(`/checkouts/${server.checkoutId}/tickets`, 'POST', {
      title: 'Verify the Settings switches',
      category: 'task',
      tags: [],
    });
    await page.setViewportSize({ width: 1440, height: 1000 });
    await openProject(page, server);
    await page.getByLabel('Settings View').click();
    const navigation = page.getByRole('navigation', { name: 'Project Settings' });
    for (const setting of settings) {
      const readValue = async () =>
        (await server.request<Record<string, boolean>>(setting.serverEndpoint ?? setting.endpoint))[setting.field];
      const startingValue = await readValue();
      const routeMatch = (url: URL) =>
        url.pathname === `${apiBase}${setting.endpoint}` || url.pathname === `${apiBase}${setting.scopedWrite}`;
      let refuseRead = true;
      let refuseSave = true;
      let writes = 0;
      await page.route(routeMatch, (route) => {
        const method = route.request().method();
        if (method === 'GET' && refuseRead) return route.fulfill({ status: 503, json: { error: readReason } });
        if (method === 'PUT') {
          writes++;
          if (refuseSave) return route.fulfill({ status: 409, json: { error: saveReason } });
        }
        return route.fallback();
      });

      const category = navigation.getByRole('button', { name: setting.category, exact: true });
      await category.click();
      const section = page.locator(`[data-settings-category="${setting.region}"]`);
      const control = section.getByRole('switch', { name: setting.label });
      await expect(section.getByText(readReason, { exact: true })).toHaveAttribute('role', 'alert');
      await expect(toast).toHaveCount(0);
      refuseRead = false;
      await category.click();
      await expect(section.getByText(readReason, { exact: true })).toHaveCount(0);
      await expect(control).toBeChecked({ checked: startingValue });

      await control.click();
      await expect(toast).toHaveText(`${setting.toast} ${saveReason}`);
      await expect(toast).toHaveCount(1);
      await expect(control).toBeChecked({ checked: startingValue });
      await expect(section.getByText(saveReason, { exact: true })).toBeVisible();
      expect(await readValue()).toBe(startingValue);

      for (const [step, width] of [1440, 900, 390, 1440].entries()) {
        await resizeToLayout(page, { width, height: width === 390 ? 844 : 1000 });
        await control.scrollIntoViewIfNeeded();
        await expect(control).toBeVisible();
        await expect(section.getByText(saveReason, { exact: true })).toBeVisible();
        expect(await section.evaluate((node) => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
        await settle(page);
        await page.screenshot({
          path: join(feedbackCaptures, `${setting.name}-${step}-${width}-${browserName}.png`),
        });
        if (step === 0)
          await page.locator('.app-toast-stack').getByRole('button', { name: 'Close', exact: true }).click();
      }
      await expect(toast).toHaveCount(0);

      refuseSave = false;
      await control.click();
      await expect.poll(readValue).toBe(!startingValue);
      await expect(control).toBeChecked({ checked: !startingValue });
      await expect(section.getByText(saveReason, { exact: true })).toHaveCount(0);
      expect(writes).toBe(2);
      await page.unroute(routeMatch);
    }

    await page.reload();
    await expect(page.getByLabel('Settings View')).toBeVisible();
    await page.getByLabel('Settings View').click();
    for (const setting of settings) {
      await page
        .getByRole('navigation', { name: 'Project Settings' })
        .getByRole('button', { name: setting.category, exact: true })
        .click();
      const saved = (await server.request<Record<string, boolean>>(setting.serverEndpoint ?? setting.endpoint))[
        setting.field
      ];
      await expect(page.getByRole('switch', { name: setting.label })).toBeChecked({ checked: saved });
      await expect(page.getByText(saveReason, { exact: true })).toHaveCount(0);
    }
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

/** Close the phone-width sidebar drawer so the settings page shows (HS2-KGAA88 captures). */
async function hideSidebarDrawer(page: Page) {
  const rail = page.locator('#app-left-rail');
  await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute('data-mobile', 'true');
  if ((await rail.getAttribute('data-collapsed')) !== 'true')
    await page
      .getByRole('button', { name: /^Hide .*Sidebar$/ })
      .first()
      .click();
  await expectProjectSidebarLayout(page, false);
}

test('HS2-KGAA88 Project Settings scope chips show where each value comes from, move it, and edit in place', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await server.request<FullTicket>(`/checkouts/${server.checkoutId}/tickets`, 'POST', {
      title: 'Scope chip fixture',
      category: 'task',
      tags: [],
    });
    await openProject(page, server);
    await page.getByLabel('Settings View').click();
    const projectNav = page.getByRole('navigation', { name: 'Project Settings' });
    await projectNav.getByRole('button', { name: 'General', exact: true }).click();
    const general = page.getByRole('region', { name: 'General Settings' });
    await expect(general.getByRole('button', { name: /^Time Zone Storage: / })).toHaveAccessibleName(
      'Time Zone Storage: Built-in default',
    );
    await expect(general.locator('[data-setting-scope="browser"]')).toContainText('This browser');
    await projectNav.getByRole('button', { name: 'Automation', exact: true }).click();
    // HS2-Q60S9A: the built-in Group new tickets rule keeps its scope chip in Automation.
    const project = page.getByRole('region', { name: 'Automation Settings' });
    const autoGroup = project.getByRole('switch', { name: 'Group new tickets' });
    const chip = project.getByRole('button', { name: /^Group new tickets Storage: / });
    const layers = async () =>
      (
        await server.request<{ settings: { source: string | null; layers: Record<string, unknown> }[] }>(
          `/checkouts/${server.checkoutId}/settings?keys=auto_group_new_tickets`,
        )
      ).settings[0];
    await expect(chip).toHaveAccessibleName('Group new tickets Storage: Built-in default');

    // An edit with no value writes the setting's default scope, the committed project settings.
    await autoGroup.uncheck();
    await expect(chip).toHaveAccessibleName('Group new tickets Storage: Shared with project');
    await expect(page.getByText(/Teammates get it after you commit and push/).first()).toBeVisible();
    expect((await layers())?.layers).toMatchObject({ shared: false, local: null });

    // Choose this machine by keyboard. Shared remains, overridden here.
    await chip.focus();
    await page.keyboard.press('Enter');
    const menu = page.getByRole('menu'),
      local = menu.getByRole('menuitemradio', { name: /^Only on / });
    await expect(menu.getByRole('menuitemradio', { checked: true })).toHaveAccessibleName('Shared with project');
    await expect(local).not.toBeChecked();
    await page.keyboard.press('o');
    await expect(local).toBeFocused();
    await settle(page);
    await page.screenshot({ path: test.info().outputPath('hs2-h6f4bv-automation-radio-menu.png') });
    await page.keyboard.press('Enter');
    await expect(menu).toHaveCount(0);
    await expect(chip).toHaveAccessibleName(/Storage: Only on /);
    await expect(project).toContainText('Overrides Shared with project (Off)');
    expect((await layers())?.layers).toMatchObject({ shared: false, local: false });
    await page.screenshot({ path: test.info().outputPath('hs2-kgaa88-automation-override-1280.png') });

    // Editing now writes the override, not the shared value.
    await autoGroup.check();
    await expect.poll(async () => defined(await layers()).layers).toMatchObject({ shared: false, local: true });
    await expect(autoGroup).toBeChecked();

    // Reset removes the override; the shared value applies again.
    await project.getByRole('button', { name: 'Reset Group new tickets to Shared with project' }).click();
    await expect(chip).toHaveAccessibleName('Group new tickets Storage: Shared with project');
    await expect(autoGroup).not.toBeChecked();
    expect((await layers())?.source).toBe('shared');

    // Lifecycle: the trash retention shows its scope too.
    await page
      .getByRole('navigation', { name: 'Project Settings' })
      .getByRole('button', { name: /Lifecycle|Trash/ })
      .first()
      .click();
    await expect(page.getByRole('button', { name: /^Trash retention Storage: / })).toHaveAccessibleName(
      'Trash retention Storage: Built-in default',
    );
    for (const width of [1024, 390]) {
      await page.setViewportSize({ width, height: 900 });
      // At phone width the settings navigation is a drawer; close it to see the page.
      if (width === 390) await hideSidebarDrawer(page);
      await page.screenshot({ path: test.info().outputPath(`hs2-kgaa88-lifecycle-${width}.png`) });
    }
    // Project › Automation again at phone width, with the drawer closed (HS2-Q60S9A).
    await page.setViewportSize({ width: 1280, height: 900 });
    await page
      .getByRole('navigation', { name: 'Project Settings' })
      .getByRole('button', { name: 'Automation', exact: true })
      .click();
    await expect(chip).toBeVisible();
    await page.screenshot({ path: test.info().outputPath('hs2-kgaa88-automation-1280.png') });
    await page.setViewportSize({ width: 390, height: 900 });
    await hideSidebarDrawer(page);
    await expect(chip).toBeVisible();
    await page.screenshot({ path: test.info().outputPath('hs2-kgaa88-automation-390.png') });
  } finally {
    await server.stop(page);
  }
});

test('HS2-BDW1BN Terminals and Permissions scope chips move, override, reset and edit again', async ({
  page,
  browserName,
}) => {
  test.setTimeout(150_000);
  const server = await realTicketServer();
  const shots = join('target', 'visual-captures', 'hs2-bdw1bn');
  mkdirSync(shots, { recursive: true });
  const key = 'terminal.inherit_global_shell_history';
  const layers = async (name: string) =>
    (
      await server.request<{
        settings: { source: string | null; effective: unknown; layers: Record<string, unknown> }[];
      }>(`/checkouts/${server.checkoutId}/settings?keys=${name}`)
    ).settings[0];
  try {
    await server.request<FullTicket>(`/checkouts/${server.checkoutId}/tickets`, 'POST', {
      title: 'Scope chip fixture',
      category: 'task',
      tags: [],
    });
    await page.setViewportSize({ width: 1440, height: 1000 });
    await openProject(page, server);
    await page.getByLabel('Settings View').click();
    const projectNav = page.getByRole('navigation', { name: 'Project Settings' });

    // Project › Terminals: personal, so this machine or all its projects, never Shared.
    await projectNav.getByRole('button', { name: 'Terminals', exact: true }).click();
    const terminals = page.getByRole('region', { name: 'Terminals Settings' });
    const history = terminals.getByRole('switch', { name: 'Use my global shell history' });
    const chip = terminals.getByRole('button', { name: /^Use my global shell history Storage: / });
    await expect(chip).toHaveAccessibleName('Use my global shell history Storage: Built-in default');
    await chip.click();
    const menu = page.getByRole('menu');
    await expect(menu.getByRole('menuitemradio')).toHaveText([/^All projects on /, /^Only on /]);
    await expect(menu.getByRole('menuitemradio', { checked: true })).toHaveCount(0);
    await expect(menu.getByText('Shared with project')).toHaveCount(0);
    // From the built-in default, the chosen scope stores the shown value (Off).
    await menu.getByRole('menuitemradio', { name: /^All projects on / }).click();
    await expect(chip).toHaveAccessibleName(/Storage: From All projects on /);
    expect((await layers(key))?.layers).toMatchObject({ global: false, local: null });
    await expect(history).not.toBeChecked();

    // An edit writes to the scope that supplies the value, so every project on this machine gets it.
    await history.check();
    await expect.poll(async () => defined(await layers(key)).layers).toMatchObject({ global: true, local: null });
    await expect(chip).toHaveAccessibleName(/Storage: From All projects on /);
    await expect(page.getByText(/Teammates get it after you commit and push/)).toHaveCount(0);
    const route = async () =>
      (
        await server.request<{ inherit_global_shell_history: boolean }>(
          `/checkouts/${server.checkoutId}/terminal-settings`,
        )
      ).inherit_global_shell_history;
    expect(await route()).toBe(true);

    // Keep a value only on this machine: it overrides the machine-wide one, and edits stay here.
    await chip.click();
    await expect(menu.getByRole('menuitemradio', { checked: true })).toHaveCount(0);
    await menu.getByRole('menuitemradio', { name: /^Only on / }).click();
    await expect(chip).toHaveAccessibleName(/Storage: Only on /);
    await expect(terminals).toContainText(/Overrides All projects on .* \(On\)/);
    await history.uncheck();
    await expect.poll(async () => defined(await layers(key)).layers).toMatchObject({ global: true, local: false });
    expect(await route()).toBe(false);
    await page.screenshot({ path: join(shots, `terminals-override-1440-${browserName}.png`) });

    // Reset removes the override; the machine-wide value applies again. Then edit again.
    await terminals.getByRole('button', { name: /^Reset Use my global shell history to All projects on / }).click();
    await expect(chip).toHaveAccessibleName(/Storage: From All projects on /);
    await expect(history).toBeChecked();
    expect(await route()).toBe(true);
    await history.uncheck();
    await expect.poll(async () => defined(await layers(key)).layers).toMatchObject({ global: false, local: null });

    // Project › Permissions: stored only on this machine; Reset returns to the built-in Off.
    await projectNav.getByRole('button', { name: 'Permissions', exact: true }).click();
    const permissions = page.getByRole('region', { name: 'Permissions Settings' });
    const decision = permissions.locator('kui-select[name="permission-automation-action"]');
    const automationChip = permissions.getByRole('button', { name: /^Automatic Decision Storage: / });
    await expect(automationChip).toHaveAccessibleName('Automatic Decision Storage: Built-in default');
    await decision.getByRole('combobox').click();
    await decision.getByRole('option', { name: 'Auto-Deny', exact: true }).click();
    await expect(automationChip).toHaveAccessibleName(/^Automatic Decision Storage: Only on /);
    await automationChip.click();
    await expect(menu.getByRole('menuitemradio')).toHaveText([/^Only on /]);
    await expect(menu.getByRole('menuitemradio', { checked: true })).toHaveText(/^Only on /);
    await menu.getByRole('menuitem', { name: 'Reset to Built-in default' }).click();
    await expect(automationChip).toHaveAccessibleName('Automatic Decision Storage: Built-in default');
    await expect(decision).toHaveJSProperty('value', 'off');
    const automation = await server.request<{ configured: boolean }>(
      `/checkouts/${server.checkoutId}/permission-automation`,
    );
    expect(automation.configured).toBe(false);
    // Edit again after the Reset.
    await decision.getByRole('combobox').click();
    await decision.getByRole('option', { name: 'Auto-Deny', exact: true }).click();
    await expect(automationChip).toHaveAccessibleName(/^Automatic Decision Storage: Only on /);

    // Wide, medium, narrow and back to wide, light and dark: each chip stays visible and unclipped.
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [name, label, region, target] of [
        ['terminals', 'Terminals', terminals, chip],
        ['permissions', 'Permissions', permissions, automationChip],
      ] as const) {
        await page.setViewportSize({ width: 1440, height: 1000 });
        await projectNav.getByRole('button', { name: label, exact: true }).click();
        for (const [step, width] of [
          ['wide', 1440],
          ['medium', 1024],
          ['narrow', 390],
          ['wide-again', 1440],
        ] as const) {
          await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
          if (width === 390) await hideSidebarDrawer(page);
          await target.scrollIntoViewIfNeeded();
          await expect(target).toBeVisible();
          expect(await region.evaluate((node) => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
          await settle(page);
          await page.screenshot({ path: join(shots, `${name}-${step}-${width}-${scheme}-${browserName}.png`) });
          if (name === 'permissions') {
            await target.click();
            await expect(menu.getByRole('menuitemradio', { checked: true })).toHaveText(/^Only on /);
            await settle(page);
            await page.screenshot({ path: join(shots, `scope-menu-${step}-${width}-${scheme}-${browserName}.png`) });
            await page.keyboard.press('Escape');
            await expect(menu).toHaveCount(0);
          }
        }
      }
    }
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop(page);
  }
});
