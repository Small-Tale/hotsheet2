import { expect, type Locator, type Page, test } from '@playwright/test';

import { defined } from '../src/test-defined';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';
import { installTerminalFixture } from './terminal-feedback-fixture';

interface Config {
  link_base?: string;
  channels: { id: string; notifier: string; label?: string; enabled: boolean; settings: Record<string, unknown> }[];
  rules: { id: string; events: string[]; channels: string[] }[];
}

const NOTIFIER_PATHS =
  /\/(notifiers|notification-config|notification-channels|notification-rules|notification-deliveries|notification-link-base|notification-project-timing)(\/|\?|$)/;

/** Forward only the notifier routes to the real server; the project itself stays a fixture. */
async function routeNotifierApi(page: Page, server: Awaited<ReturnType<typeof realTicketServer>>) {
  await page.route(
    (url) => NOTIFIER_PATHS.test(url.pathname),
    async (route) => {
      const url = new URL(route.request().url()),
        at = url.pathname.search(NOTIFIER_PATHS),
        path = `${url.pathname.slice(at)}${url.search}`;
      const response = await proxyFetch(route, {
        url: `${server.url}${path}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
      });
      await route.fulfill({ response });
    },
  );
}

async function choose(page: Page, name: string, value: string) {
  const select = page.locator(`kui-select[name="${name}"]`);
  await select.locator('.kui-select__trigger').click();
  await expect(select).toHaveAttribute('open', '');
  await select.locator(`.kui-select__option[data-value="${value}"]`).click();
  await expect(select).toHaveJSProperty('value', value);
}

/** Let layout transitions and dialog motion finish so a capture shows the settled state. */
async function settled(page: Page) {
  await waitForSettledMotion(page);
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
}

/** HS2-Q10YY2: right-clicking a channel or rule selects it and opens the selection menu; choose `item`. */
async function rowMenu(page: Page, label: string, item: string) {
  await page
    .locator('[data-settings-page="notifications"]')
    .filter({ has: page.getByText(label, { exact: true }) })
    .first()
    .click({ button: 'right' });
  await page.getByRole('menuitem', { name: item }).click();
}

// HS2-DPBJJA: App Settings → Notifications adds, tests, routes, disables, and removes a channel against
// the real server's notifier administration, at wide, medium, and narrow widths.
test('manages notifier channels and rules through App Settings → Notifications', async ({ page }) => {
  const server = await realTicketServer();
  try {
    await page.setViewportSize({ width: 1280, height: 860 });
    await installTerminalFixture(page);
    await routeNotifierApi(page, server);
    await page.goto('/');
    await openMockedProject(page);
    await page.getByLabel('Settings View').click();
    await page.getByRole('button', { name: 'Notifications', exact: true }).click();
    const settings = page.locator('[data-component="notification-settings"]');
    await expect(settings.getByRole('heading', { name: 'Notifications' })).toBeVisible();
    await expect(settings.getByText('No channels yet.')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Add Rule…' })).toBeDisabled();

    // Add a speech channel whose command is `true`, so the test send succeeds offline.
    await page.getByRole('button', { name: 'Add Channel…' }).click();
    const channelDialog = page.getByRole('dialog', { name: 'Add Channel' });
    await expect(channelDialog).toBeVisible();
    await expect(page.locator('kui-select[name="notification-channel-notifier"]')).toHaveJSProperty('value', 'speak');
    await channelDialog.getByLabel('Name').fill('Desk Voice');
    await channelDialog.getByLabel('Custom Command').fill('true');
    await channelDialog.getByRole('button', { name: 'Add Channel' }).click();
    await expect(channelDialog).toBeHidden();
    await expect
      .poll(async () => (await server.request<Config>('/notification-config')).channels)
      .toEqual([expect.objectContaining({ id: 'desk-voice', notifier: 'speak', label: 'Desk Voice', enabled: true })]);
    const saved = defined((await server.request<Config>('/notification-config')).channels[0]);
    expect(saved.settings.command).toEqual(['true']);
    await expect(page.locator('[data-app-toast]').filter({ hasText: 'Channel added.' })).toBeVisible();

    // A credential field is a write-only password input that never shows a stored value.
    await page.getByRole('button', { name: 'Add Channel…' }).click();
    await choose(page, 'notification-channel-notifier', 'ntfy');
    const token = page.getByRole('dialog', { name: 'Add Channel' }).getByLabel('Access Token');
    await expect(token).toHaveAttribute('type', 'password');
    await expect(token).toHaveValue('');
    await page.getByRole('dialog', { name: 'Add Channel' }).getByRole('button', { name: 'Cancel' }).click();
    await expect(page.getByRole('dialog', { name: 'Add Channel' })).toBeHidden();

    await rowMenu(page, 'Desk Voice', 'Send Test');
    await expect(page.locator('[data-app-toast]').filter({ hasText: 'Test notification sent.' })).toBeVisible();
    await expect(settings.getByText(/Delivered to desk-voice/)).toBeVisible();

    // A rule that sends project.stopped to the new channel.
    await page.getByRole('button', { name: 'Add Rule…' }).click();
    const ruleDialog = page.getByRole('dialog', { name: 'Add Rule' });
    await ruleDialog.getByLabel('Name').fill('Stopped');
    await ruleDialog.getByRole('checkbox', { name: 'Project Stopped or Stuck' }).check();
    await ruleDialog.getByRole('checkbox', { name: 'Desk Voice' }).check();
    await ruleDialog.getByRole('button', { name: 'Add Rule' }).click();
    await expect(ruleDialog).toBeHidden();
    await expect
      .poll(async () => (await server.request<Config>('/notification-config')).rules)
      .toEqual([expect.objectContaining({ id: 'stopped', events: ['project.stopped'], channels: ['desk-voice'] })]);
    await expect(settings.getByText('To Desk Voice')).toBeVisible();

    // The link origin saves on change.
    const origin = settings.getByLabel('Link Origin');
    await origin.fill('https://hotsheet.example.net');
    await origin.press('Tab');
    await expect
      .poll(async () => (await server.request<Config>('/notification-config')).link_base)
      .toBe('https://hotsheet.example.net');

    await rowMenu(page, 'Desk Voice', 'Disable');
    await expect
      .poll(async () => (await server.request<Config>('/notification-config')).channels[0]?.enabled)
      .toBe(false);
    await expect(settings.getByText('Disabled', { exact: true })).toBeVisible();

    for (const [label, width] of [
      ['wide', 1280],
      ['medium', 900],
      ['narrow', 420],
    ] as const) {
      await page.setViewportSize({ width, height: 860 });
      await expect(settings).toBeVisible();
      await settled(page);
      const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
      expect(overflow, `${label}: no horizontal page scroll`).toBeLessThanOrEqual(0);
      await page.screenshot({ path: `target/visual-captures/hs2-dpbjja-notifications-${label}.png`, fullPage: true });
      await settings.getByRole('heading', { name: 'Recent Deliveries' }).scrollIntoViewIfNeeded();
      await settled(page);
      await page.screenshot({ path: `target/visual-captures/hs2-dpbjja-notifications-${label}-lower.png` });
      await settings.getByRole('heading', { name: 'Notifications' }).scrollIntoViewIfNeeded();
    }
    await page.setViewportSize({ width: 1280, height: 860 });
    await page.getByRole('button', { name: 'Add Channel…' }).click();
    await settled(page);
    await page.screenshot({ path: 'target/visual-captures/hs2-dpbjja-channel-dialog-wide.png' });
    await page.setViewportSize({ width: 420, height: 860 });
    await settled(page);
    await page.screenshot({ path: 'target/visual-captures/hs2-dpbjja-channel-dialog-narrow.png' });
    await page.getByRole('dialog', { name: 'Add Channel' }).getByRole('button', { name: 'Cancel' }).click();
    await page.setViewportSize({ width: 1280, height: 860 });

    // Removing the channel also removes the rule that used only it.
    await rowMenu(page, 'Desk Voice', 'Remove');
    await expect
      .poll(async () => await server.request<Config>('/notification-config'))
      .toMatchObject({
        channels: [],
        rules: [],
      });
    await expect(
      page.locator('[data-app-toast]').filter({ hasText: 'Channel removed with 1 rule that used only it.' }),
    ).toBeVisible();
    await expect(settings.getByText('No channels yet.')).toBeVisible();
  } finally {
    await server.stop(page);
  }
});

interface RuleFilter {
  categories?: string[];
  priorities?: string[];
  views?: { checkout: string; view: string }[];
}

// HS2-DNQFB8: the rule dialog names open projects' saved views and filters by category and priority;
// editing a rule changes or clears them, and a view no open project offers stays listed by its id.
// HS2-FCBYC8: Job outcomes are rule events; the real server stores the chosen kind.
test('adds a rule for Job outcomes from the rule dialog', async ({ page }) => {
  const server = await realTicketServer();
  try {
    await page.setViewportSize({ width: 1280, height: 860 });
    await installTerminalFixture(page);
    await routeNotifierApi(page, server);
    await server.request('/notification-channels/desk-voice', 'PUT', {
      notifier: 'speak',
      label: 'Desk Voice',
      settings: { command: ['true'] },
    });
    await page.goto('/');
    await openMockedProject(page);
    await page.getByLabel('Settings View').click();
    await page.getByRole('button', { name: 'Notifications', exact: true }).click();
    const settings = page.locator('[data-component="notification-settings"]');
    await expect(settings.getByText('Desk Voice').first()).toBeVisible();
    await page.getByRole('button', { name: 'Add Rule…' }).click();
    const add = page.getByRole('dialog', { name: 'Add Rule' });
    await add.getByLabel('Name').fill('Job failures');
    const finished = add.getByRole('checkbox', { name: 'Job Finished' }),
      failed = add.getByRole('checkbox', { name: 'Job Failed' });
    await expect(finished).toBeVisible();
    await failed.check();
    await expect(failed).toBeChecked();
    await expect(finished).not.toBeChecked();
    await add.getByRole('checkbox', { name: 'Desk Voice' }).check();
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [label, width] of [
        ['wide', 1280],
        ['medium', 900],
        ['narrow', 420],
        ['wide-again', 1280],
      ] as const) {
        await page.setViewportSize({ width, height: 860 });
        await settled(page);
        await failed.scrollIntoViewIfNeeded();
        const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
        expect(overflow, `${label}: no horizontal page scroll`).toBeLessThanOrEqual(0);
        await page.screenshot({ path: `target/visual-captures/hs2-fcbyc8-rule-dialog-${scheme}-${label}.png` });
      }
    }
    await add.getByRole('button', { name: 'Add Rule' }).click();
    await expect(add).toBeHidden();
    await expect
      .poll(async () => (await server.request<Config>('/notification-config')).rules)
      .toEqual([expect.objectContaining({ events: ['job.failed'], channels: ['desk-voice'] })]);
    await expect(settings.getByText(/Job Failed/).first()).toBeVisible();
  } finally {
    await server.stop(page);
  }
});

test('chooses saved views, categories, and priorities in the rule dialog', async ({ page }) => {
  const server = await realTicketServer();
  try {
    await page.setViewportSize({ width: 1280, height: 860 });
    await installTerminalFixture(page);
    await routeNotifierApi(page, server);
    await page.route(
      (url) => url.pathname.endsWith('/project-api/terminal-feedback/views'),
      (route) =>
        route.fulfill({
          json: [
            { id: 'release', name: 'Release', query: 'tag:release' },
            { id: 'needs-docs', name: 'Needs Docs', query: 'tag:docs AND is:open' },
          ],
        }),
    );
    await server.request('/notification-channels/desk-voice', 'PUT', {
      notifier: 'speak',
      label: 'Desk Voice',
      settings: { command: ['true'] },
    });
    await page.goto('/');
    await openMockedProject(page);
    await page.getByLabel('Settings View').click();
    await page.getByRole('button', { name: 'Notifications', exact: true }).click();
    const settings = page.locator('[data-component="notification-settings"]');
    await expect(settings.getByText('Desk Voice').first()).toBeVisible();

    await page.getByRole('button', { name: 'Add Rule…' }).click();
    const add = page.getByRole('dialog', { name: 'Add Rule' });
    await add.getByLabel('Name').fill('Release blockers');
    await add.getByRole('checkbox', { name: 'Blocked' }).check();
    await add.getByRole('checkbox', { name: 'Desk Voice' }).check();
    const views = add.getByRole('group', { name: 'In Saved Views' });
    await expect(views.getByRole('checkbox')).toHaveCount(2);
    await views.getByRole('checkbox', { name: 'Terminal feedback · Release' }).check();
    await add.getByLabel('Categories').fill('bug, feature');
    await add.getByLabel('Priorities').fill('high');
    for (const [label, width] of [
      ['wide', 1280],
      ['medium', 900],
      ['narrow', 420],
    ] as const) {
      await page.setViewportSize({ width, height: 860 });
      await settled(page);
      const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
      expect(overflow, `${label}: no horizontal page scroll`).toBeLessThanOrEqual(0);
      await page.screenshot({ path: `target/visual-captures/hs2-dnqfb8-rule-dialog-${label}.png` });
    }
    await page.setViewportSize({ width: 1280, height: 860 });
    await settled(page);
    await add.getByRole('button', { name: 'Add Rule' }).click();
    await expect(add).toBeHidden();
    const filter = async () =>
      (await server.request<{ rules: { id: string; filter?: RuleFilter }[] }>('/notification-config')).rules[0]?.filter;
    await expect.poll(filter).toEqual({
      categories: ['bug', 'feature'],
      priorities: ['high'],
      views: [{ checkout: 'terminal-feedback', view: 'release' }],
    });
    await expect(
      settings.getByText('To Desk Voice · category bug, feature · priority high · view terminal-feedback/release'),
    ).toBeVisible();

    // A view no open project offers (from the CLI, say) stays listed and checked by its id.
    await server.request('/notification-rules/release-blockers', 'PUT', {
      events: ['ticket.blocked'],
      channels: ['desk-voice'],
      filter: {
        categories: ['bug'],
        views: [
          { checkout: 'terminal-feedback', view: 'release' },
          { checkout: 'elsewhere-9z', view: 'ops' },
        ],
      },
    });
    // The category re-reads the server when it opens.
    await page.getByRole('button', { name: 'Keyboard', exact: true }).click();
    await page.getByRole('button', { name: 'Notifications', exact: true }).click();
    await expect(settings.getByText(/view terminal-feedback\/release, elsewhere-9z\/ops/)).toBeVisible();
    await rowMenu(page, 'Blocked', 'Edit…');
    const edit = page.getByRole('dialog', { name: 'Edit Rule' });
    const editViews = edit.getByRole('group', { name: 'In Saved Views' });
    await expect(editViews.getByRole('checkbox', { name: 'elsewhere-9z/ops' })).toBeChecked();
    await expect(editViews.getByRole('checkbox', { name: 'Terminal feedback · Release' })).toBeChecked();
    await expect(edit.getByLabel('Categories')).toHaveValue('bug');
    // Unchecking every view and clearing categories removes those filters.
    await editViews.getByRole('checkbox', { name: 'elsewhere-9z/ops' }).uncheck();
    await editViews.getByRole('checkbox', { name: 'Terminal feedback · Release' }).uncheck();
    await edit.getByLabel('Categories').fill('');
    await edit.getByLabel('Priorities').fill('highest');
    await edit.getByRole('button', { name: 'Save Rule' }).click();
    await expect(edit).toBeHidden();
    await expect.poll(filter).toEqual({ priorities: ['highest'] });
  } finally {
    await server.stop(page);
  }
});

// HS2-HKVVQQ: a rule made disabled headless (`notify rule add … --disabled`) stays disabled when its filter
// is edited in App Settings → Notifications; saving the edit never turns it back on.
test('editing a disabled rule keeps it disabled', async ({ page }) => {
  const server = await realTicketServer();
  try {
    await page.setViewportSize({ width: 1280, height: 860 });
    await installTerminalFixture(page);
    await routeNotifierApi(page, server);
    await server.request('/notification-channels/desk-voice', 'PUT', {
      notifier: 'speak',
      label: 'Desk Voice',
      settings: { command: ['true'] },
    });
    await server.request('/notification-rules/quiet-builds', 'PUT', {
      events: ['ticket.blocked'],
      channels: ['desk-voice'],
      enabled: false,
    });
    const rule = async () =>
      (
        await server.request<{ rules: { id: string; enabled: boolean; filter?: RuleFilter }[] }>('/notification-config')
      ).rules.find((item) => item.id === 'quiet-builds');
    expect((await rule())?.enabled).toBe(false);
    await page.goto('/');
    await openMockedProject(page);
    await page.getByLabel('Settings View').click();
    await page.getByRole('button', { name: 'Notifications', exact: true }).click();
    const settings = page.locator('[data-component="notification-settings"]');
    await expect(settings.getByText('Desk Voice').first()).toBeVisible();
    await rowMenu(page, 'Blocked', 'Edit…');
    const edit = page.getByRole('dialog', { name: 'Edit Rule' });
    await edit.getByLabel('Categories').fill('bug');
    await edit.getByRole('button', { name: 'Save Rule' }).click();
    await expect(edit).toBeHidden();
    await expect.poll(async () => (await rule())?.filter).toEqual({ categories: ['bug'] });
    expect((await rule())?.enabled).toBe(false);
  } finally {
    await server.stop(page);
  }
});

interface QuietConfig {
  channels: { id: string; quiet_hours?: Record<string, unknown> }[];
}

/** Capture the channel dialog's quiet-hours section at wide, medium, and narrow widths, then return wide. */
async function captureQuietHours(page: Page, name: string, anchor = 'Max per Hour') {
  for (const [label, width] of [
    ['wide', 1280],
    ['medium', 900],
    ['narrow', 420],
  ] as const) {
    await page.setViewportSize({ width, height: 860 });
    await page
      .getByRole('dialog', { name: /Channel$/ })
      .getByText(anchor, { exact: true })
      .scrollIntoViewIfNeeded();
    await settled(page);
    await page.screenshot({ path: `target/visual-captures/${name}-${label}.png` });
  }
  await page.setViewportSize({ width: 1280, height: 860 });
  await settled(page);
}

test.describe('quiet hours follow the device', () => {
  test.use({ timezoneId: 'America/New_York', locale: 'en-US' });

  // HS2-9T27WQ: a new channel's quiet hours default to the device's named zone, which the server stores.
  // HS2-NNC8BG: its times are picked in the device's clock format. HS2-WVJNYM: "No quiet time" is explicit.
  test('defaults the quiet-hours zone to the device time zone', async ({ page }) => {
    const server = await realTicketServer();
    try {
      await page.setViewportSize({ width: 1280, height: 860 });
      await installTerminalFixture(page);
      await routeNotifierApi(page, server);
      await page.goto('/');
      await openMockedProject(page);
      await page.getByLabel('Settings View').click();
      await page.getByRole('button', { name: 'Notifications', exact: true }).click();
      await expect(page.locator('[data-component="notification-settings"]')).toBeVisible();
      await page.getByRole('button', { name: 'Add Channel…' }).click();
      const dialog = page.getByRole('dialog', { name: 'Add Channel' });
      const mode = page.locator('kui-select[name="notification-channel-quiet-mode"]');
      const zone = page.locator('kui-select[name="notification-channel-quiet-zone"]');
      // HS2-WVJNYM: a new channel starts with an explicit "No quiet time"; choosing a daily window reveals it.
      await expect(mode).toHaveJSProperty('value', 'none');
      await expect(mode).toContainText('No quiet time');
      await expect(zone).toHaveCount(0);
      await captureQuietHours(page, 'hs2-wvjnym-no-quiet-time');
      await choose(page, 'notification-channel-quiet-mode', 'daily');
      await expect(page.locator('kui-select[name="notification-channel-quiet-start"]')).toHaveJSProperty(
        'value',
        '22:00',
      );
      await expect(zone).toHaveJSProperty('value', 'America/New_York');
      await expect(zone).toContainText('Local time zone (America/New York)');
      await dialog.getByLabel('Name').fill('Night Voice');
      await dialog.getByLabel('Custom Command').fill('true');
      // HS2-NNC8BG: times are chosen, valued HH:MM, and shown in the device's 12-hour format.
      await choose(page, 'notification-channel-quiet-start', '22:00');
      await choose(page, 'notification-channel-quiet-end', '07:15');
      await expect(page.locator('kui-select[name="notification-channel-quiet-start"]')).toContainText('10:00 PM');
      await expect(page.locator('kui-select[name="notification-channel-quiet-end"]')).toContainText('7:15 AM');
      await captureQuietHours(page, 'hs2-nnc8bg-quiet-times');
      // The wide-narrow-wide re-renders keep the chosen times (controlled selects, HS2-NNC8BG).
      await expect(page.locator('kui-select[name="notification-channel-quiet-start"]')).toHaveJSProperty(
        'value',
        '22:00',
      );
      await expect(page.locator('kui-select[name="notification-channel-quiet-end"]')).toHaveJSProperty(
        'value',
        '07:15',
      );
      await dialog.getByRole('button', { name: 'Add Channel' }).click();
      await expect(dialog).toBeHidden();
      await expect
        .poll(async () => (await server.request<QuietConfig>('/notification-config')).channels[0]?.quiet_hours)
        .toEqual({
          start: '22:00',
          end: '07:15',
          time_zone: 'America/New_York',
          utc_offset: '+00:00',
          allow_errors: true,
        });

      // HS2-WVJNYM: choosing "No quiet time" on an edited channel removes its stored window.
      await rowMenu(page, 'Night Voice', 'Edit…');
      const edit = page.getByRole('dialog', { name: 'Edit Channel' });
      await expect(mode).toHaveJSProperty('value', 'daily');
      await expect(page.locator('kui-select[name="notification-channel-quiet-end"]')).toHaveJSProperty(
        'value',
        '07:15',
      );
      await choose(page, 'notification-channel-quiet-mode', 'none');
      await expect(zone).toHaveCount(0);
      await edit.getByRole('button', { name: 'Save Channel' }).click();
      await expect(edit).toBeHidden();
      await expect
        .poll(async () => (await server.request<QuietConfig>('/notification-config')).channels[0])
        .not.toHaveProperty('quiet_hours');
    } finally {
      await server.stop(page);
    }
  });
});

// HS2-XCZY10: a schema-generated choice setting (ntfy Priority) is a controlled Kerf Select, so the dialog's
// wide-narrow-wide re-renders must keep the person's choice rather than the stored or default value.
test('keeps a notifier choice setting across wide-narrow-wide re-renders', async ({ page }) => {
  const server = await realTicketServer();
  try {
    await page.setViewportSize({ width: 1280, height: 860 });
    await installTerminalFixture(page);
    await routeNotifierApi(page, server);
    await page.goto('/');
    await openMockedProject(page);
    await page.getByLabel('Settings View').click();
    await page.getByRole('button', { name: 'Notifications', exact: true }).click();
    await expect(page.locator('[data-component="notification-settings"]')).toBeVisible();
    await page.getByRole('button', { name: 'Add Channel…' }).click();
    const dialog = page.getByRole('dialog', { name: 'Add Channel' });
    await choose(page, 'notification-channel-notifier', 'ntfy');
    const priority = page.locator('kui-select[name="setting:priority"]');
    await expect(priority).toHaveJSProperty('value', 'auto');
    await dialog.getByLabel('Name').fill('Pocket Push');
    await dialog.getByLabel('Topic').fill('hs-browser-choice');
    await choose(page, 'setting:priority', 'urgent');
    for (const width of [1280, 420, 1280]) {
      await page.setViewportSize({ width, height: 860 });
      await settled(page);
      await expect(priority).toHaveJSProperty('value', 'urgent');
      await expect(priority).toContainText('urgent');
    }
    await dialog.getByRole('button', { name: 'Add Channel' }).click();
    await expect(dialog).toBeHidden();
    await expect
      .poll(async () => (await server.request<Config>('/notification-config')).channels[0]?.settings.priority)
      .toBe('urgent');

    // Editing starts from the saved choice and keeps a new one through the same re-renders.
    await rowMenu(page, 'Pocket Push', 'Edit…');
    const edit = page.getByRole('dialog', { name: 'Edit Channel' });
    await expect(priority).toHaveJSProperty('value', 'urgent');
    await choose(page, 'setting:priority', 'low');
    for (const width of [1280, 420, 1280]) {
      await page.setViewportSize({ width, height: 860 });
      await settled(page);
      await expect(priority).toHaveJSProperty('value', 'low');
    }
    await edit.getByRole('button', { name: 'Save Channel' }).click();
    await expect(edit).toBeHidden();
    await expect
      .poll(async () => (await server.request<Config>('/notification-config')).channels[0]?.settings.priority)
      .toBe('low');
  } finally {
    await server.stop(page);
  }
});

/** A request the test answers later: `release` forwards it to the real server, `fail` refuses it. */
interface HeldRequest {
  release: () => Promise<void>;
  fail: (status: number, error: string) => Promise<void>;
}

/**
 * Hold every request matching `method` and `path` (after the notifier routes' prefix) until the test
 * answers it, in arrival order. Registered after `routeNotifierApi`, so it runs first and falls back
 * to that proxy on release (HS2-98K3F2).
 */
async function holdNotifierRequests(page: Page, method: string, path: RegExp) {
  const held: HeldRequest[] = [];
  await page.route(
    (url) => NOTIFIER_PATHS.test(url.pathname) && path.test(url.pathname.slice(url.pathname.search(NOTIFIER_PATHS))),
    async (route) => {
      if (route.request().method() !== method) return route.fallback();
      await new Promise<void>((settle) => {
        held.push({
          release: async () => {
            await route.fallback();
            settle();
          },
          fail: async (status, error) => {
            await route.fulfill({ status, json: { error } });
            settle();
          },
        });
      });
    },
  );
  return held;
}

async function openNotifications(page: Page, server: Awaited<ReturnType<typeof realTicketServer>>) {
  await page.setViewportSize({ width: 1280, height: 860 });
  await installTerminalFixture(page);
  await routeNotifierApi(page, server);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByLabel('Settings View').click();
  await page.getByRole('button', { name: 'Notifications', exact: true }).click();
  const settings = page.locator('[data-component="notification-settings"]');
  await expect(settings.getByRole('heading', { name: 'Notifications' })).toBeVisible();
  return settings;
}

async function fillSpeechChannel(page: Page, settings: Locator, name: string) {
  await page.getByRole('button', { name: 'Add Channel…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Add Channel' });
  await expect(dialog).toBeVisible();
  await settled(page);
  await dialog.getByLabel('Name').fill(name);
  await dialog.getByLabel('Custom Command').fill('true');
  return dialog;
}

// HS2-98K3F2 (HS2-YAME3D): a rapid second Save while the first is in flight sends nothing.
test('a rapid double Save on the channel dialog writes the channel once', async ({ page }) => {
  const server = await realTicketServer();
  try {
    const settings = await openNotifications(page, server);
    const puts = await holdNotifierRequests(page, 'PUT', /^\/notification-channels\/[^/]+$/);
    const dialog = await fillSpeechChannel(page, settings, 'Desk Voice');
    // Two activations in the same task. In the shipped dialog the busy state renders synchronously and
    // disables Save before the second; the controller's own busy guard is pinned in
    // `src/features/notification-settings.test.ts`.
    const save = dialog.getByRole('button', { name: 'Add Channel' });
    await save.evaluate((button: HTMLElement) => {
      button.click();
      button.click();
    });
    await expect.poll(() => puts.length).toBe(1);
    await expect(save).toBeDisabled();
    // Enter in a field while the write is held sends nothing either.
    await dialog.getByLabel('Name').press('Enter');
    await expect(dialog).toBeVisible();
    await defined(puts[0]).release();
    await expect(dialog).toBeHidden();
    await expect(page.locator('[data-app-toast]').filter({ hasText: 'Channel added.' })).toBeVisible();
    await expect(settings.locator('[data-notification-channel="desk-voice"]')).toBeVisible();
    expect(puts).toHaveLength(1);
    expect((await server.request<Config>('/notification-config')).channels).toEqual([
      expect.objectContaining({ id: 'desk-voice', label: 'Desk Voice' }),
    ]);
  } finally {
    await server.stop(page);
  }
});

// HS2-98K3F2 (HS2-YAME3D): a save that fails after its dialog was dismissed, or replaced by a new one,
// is announced as a toast; the dismissed dialog stays closed and the new one is left alone.
test('a channel save failing after its dialog was dismissed or replaced shows a toast', async ({ page }) => {
  const server = await realTicketServer();
  try {
    const settings = await openNotifications(page, server);
    const puts = await holdNotifierRequests(page, 'PUT', /^\/notification-channels\/[^/]+$/);
    let dialog = await fillSpeechChannel(page, settings, 'Desk Voice');
    await dialog.getByRole('button', { name: 'Add Channel' }).click();
    await expect.poll(() => puts.length).toBe(1);
    await page.keyboard.press('Escape');
    await expect(dialog).toBeHidden();
    await defined(puts[0]).fail(500, 'The notifier store is read-only.');
    await expect(
      page.locator('[data-app-toast]').filter({ hasText: 'The notifier store is read-only.' }),
    ).toBeVisible();
    await expect(dialog).toBeHidden();
    await expect(settings.getByText('No channels yet.')).toBeVisible();

    // Replaced: the person opens a new dialog while the first save is in flight.
    dialog = await fillSpeechChannel(page, settings, 'Desk Voice');
    await dialog.getByRole('button', { name: 'Add Channel' }).click();
    await expect.poll(() => puts.length).toBe(2);
    await page.keyboard.press('Escape');
    await expect(dialog).toBeHidden();
    dialog = await fillSpeechChannel(page, settings, 'Pager');
    await defined(puts[1]).fail(500, 'The second write was refused.');
    await expect(page.locator('[data-app-toast]').filter({ hasText: 'The second write was refused.' })).toBeVisible();
    await expect(dialog).toBeVisible();
    await expect(dialog.getByLabel('Name')).toHaveValue('Pager');
    await expect(dialog.getByText('The second write was refused.')).toHaveCount(0);
    await expect(dialog.getByRole('button', { name: 'Add Channel' })).toBeEnabled();
    await settled(page);
    await page.screenshot({ path: 'target/visual-captures/hs2-98k3f2-replaced-dialog-toast.png' });

    // The dialog now shown still saves normally.
    await dialog.getByRole('button', { name: 'Add Channel' }).click();
    await expect.poll(() => puts.length).toBe(3);
    await defined(puts[2]).release();
    await expect(dialog).toBeHidden();
    await expect
      .poll(async () => (await server.request<Config>('/notification-config')).channels)
      .toEqual([expect.objectContaining({ id: 'pager', label: 'Pager' })]);
  } finally {
    await server.stop(page);
  }
});

// HS2-98K3F2 (HS2-YAME3D): a channel with two actions in flight stays busy until the last finishes.
test('a channel stays busy until the last of two overlapping actions finishes', async ({ page }) => {
  const server = await realTicketServer();
  try {
    await server.request('/notification-channels/desk-voice', 'PUT', {
      notifier: 'speak',
      label: 'Desk Voice',
      enabled: true,
      settings: { command: ['true'] },
    });
    const settings = await openNotifications(page, server);
    const row = settings.locator('[data-notification-channel="desk-voice"]');
    await expect(row).toBeVisible();
    const tests = await holdNotifierRequests(page, 'POST', /^\/notification-channels\/desk-voice\/test$/),
      puts = await holdNotifierRequests(page, 'PUT', /^\/notification-channels\/desk-voice$/);
    await rowMenu(page, 'Desk Voice', 'Send Test');
    await expect.poll(() => tests.length).toBe(1);
    await expect(row).toHaveAttribute('aria-busy', 'true');
    await rowMenu(page, 'Desk Voice', 'Disable');
    await expect.poll(() => puts.length).toBe(1);
    // The first action finishes; the second is still in flight, so the row stays busy.
    await defined(tests[0]).release();
    await expect(page.locator('[data-app-toast]').filter({ hasText: 'Test notification sent.' })).toBeVisible();
    await expect(row).toHaveAttribute('aria-busy', 'true');
    await defined(puts[0]).release();
    await expect(page.locator('[data-app-toast]').filter({ hasText: 'Channel disabled.' })).toBeVisible();
    await expect(row).not.toHaveAttribute('aria-busy', 'true');
    await expect(settings.getByText('Disabled', { exact: true })).toBeVisible();
    expect((await server.request<Config>('/notification-config')).channels[0]?.enabled).toBe(false);
  } finally {
    await server.stop(page);
  }
});
