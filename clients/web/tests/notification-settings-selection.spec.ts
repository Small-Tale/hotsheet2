import { expect, type Page, test } from '@playwright/test';

import { settingsSelectionModifier } from './engine-input';
import { openMockedProject } from './open-mocked-project';
import { waitForSettledMotion } from './settled-motion';
import { installTerminalFixture } from './terminal-feedback-fixture';

/**
 * HS2-Q10YY2: App Settings › Notifications channels and rules select like any desktop list
 * (HS2-JK2XD0). No row has its own "…"; right-click, Shift+F10 and the workspace toolbar's "…" open one
 * selection menu whose batch verbs act on several rows, removed rows leave the selection, double-click
 * edits, and Add Channel… and Add Rule… are workspace toolbar pills. The notifier routes answer with
 * the real response shapes from an in-memory host.
 */

const capabilities = {
  formats: ['plain'],
  max_title_bytes: 250,
  max_body_bytes: 400,
  attachments: { max_count: 0, max_bytes: 0, max_total_bytes: 0, images_only: false },
  priority: true,
  click_url: true,
  audio: true,
};
const NOTIFIERS = {
  notifiers: [
    {
      id: 'speak',
      display_name: 'Speak Aloud',
      description: 'Reads notifications aloud.',
      capabilities,
      settings: [{ key: 'voice', label: 'Voice', type: 'string', required: false }],
      source: { kind: 'built_in' },
    },
  ],
  load_errors: [],
};

interface Host {
  channels: { id: string; notifier: string; label: string; enabled: boolean; settings: Record<string, unknown> }[];
  rules: { id: string; events: string[]; channels: string[]; enabled: boolean; cooldown_seconds: number }[];
  writes: string[];
}

const NOTIFIER_PATHS =
  /\/(notifiers|notification-config|notification-channels|notification-rules|notification-deliveries|notification-link-base|notification-project-timing)(\/|\?|$)/;

async function routeHost(page: Page): Promise<Host> {
  const host: Host = {
    channels: [
      { id: 'desk', notifier: 'speak', label: 'Desk Voice', enabled: true, settings: {} },
      { id: 'night', notifier: 'speak', label: 'Night Voice', enabled: true, settings: {} },
      { id: 'lab', notifier: 'speak', label: 'Lab Voice', enabled: false, settings: {} },
    ],
    rules: [
      { id: 'done', events: ['ticket.feedback_needed'], channels: ['desk'], enabled: true, cooldown_seconds: 0 },
      { id: 'blocked', events: ['ticket.blocked'], channels: ['night'], enabled: true, cooldown_seconds: 0 },
    ],
    writes: [],
  };
  await page.route(
    (url) => NOTIFIER_PATHS.test(url.pathname),
    async (route) => {
      const request = route.request(),
        url = new URL(request.url()),
        path = url.pathname.slice(url.pathname.search(NOTIFIER_PATHS));
      if (request.method() === 'GET') {
        if (path.startsWith('/notifiers')) return route.fulfill({ json: NOTIFIERS });
        if (path.startsWith('/notification-config'))
          return route.fulfill({ json: { version: 1, channels: host.channels, rules: host.rules } });
        if (path.startsWith('/notification-deliveries')) return route.fulfill({ json: [] });
      }
      host.writes.push(`${request.method()} ${path}`);
      const channel = /^\/notification-channels\/([^/]+)$/.exec(path)?.[1],
        rule = /^\/notification-rules\/([^/]+)$/.exec(path)?.[1];
      if (request.method() === 'DELETE' && channel) {
        host.channels = host.channels.filter((entry) => entry.id !== channel);
        return route.fulfill({ json: { removed_rules: [] } });
      }
      if (request.method() === 'DELETE' && rule) {
        host.rules = host.rules.filter((entry) => entry.id !== rule);
        return route.fulfill({ status: 204, body: '' });
      }
      if (request.method() === 'PUT' && channel) {
        const body = request.postDataJSON() as { enabled: boolean };
        host.channels = host.channels.map((entry) =>
          entry.id === channel ? { ...entry, enabled: body.enabled } : entry,
        );
        return route.fulfill({ json: { id: channel, ...body } });
      }
      return route.fulfill({ status: 204, body: '' });
    },
  );
  return host;
}

async function settled(page: Page) {
  await waitForSettledMotion(page);
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
}

test('HS2-Q10YY2 selects channels and rules, opens the selection menu from the keyboard and the toolbar, and removes several @ci-webkit', async ({
  page,
  browserName,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await installTerminalFixture(page);
  const host = await routeHost(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByLabel('Settings View').click();
  await page.getByRole('button', { name: 'Notifications', exact: true }).click();
  const settings = page.locator('[data-component="notification-settings"]');
  await expect(settings.locator('[data-notification-channel]')).toHaveCount(3);
  const row = (label: string) =>
    settings
      .locator('[data-settings-page="notifications"]')
      .filter({ has: page.getByText(label, { exact: true }) })
      .first();
  const more = page.getByRole('button', { name: 'More Actions for Selected Channels and Rules' }),
    toast = page.locator('[data-app-toast]');
  const capture = (name: string) =>
    page.screenshot({ path: test.info().outputPath(`hs2-q10yy2-${browserName}-${name}.png`) });

  await expect(settings.getByRole('button', { name: /^Actions for / })).toHaveCount(0);
  await expect(settings.getByRole('button', { name: 'Add Channel…' })).toHaveCount(0);
  await expect(more).toBeDisabled();

  // Plain, Shift and Cmd/Ctrl selection across the two lists.
  await row('Night Voice').click();
  await expect(row('Night Voice')).toHaveAttribute('aria-pressed', 'true');
  await row('Blocked').click({ modifiers: ['Shift'] });
  await expect(settings.locator('[data-settings-page="notifications"][aria-pressed="true"]')).toHaveCount(4);
  await row('Lab Voice').click({ modifiers: [await settingsSelectionModifier(page)] });
  await expect(row('Lab Voice')).toHaveAttribute('aria-pressed', 'false');
  await settled(page);
  await capture('three-selected-wide');

  // Shift+F10 on a selected row keeps the selection: batch verbs for each kind.
  await row('Night Voice').focus();
  await page.keyboard.press('Shift+F10');
  const several = page.getByRole('menu', { name: 'Actions for 3 Selected Channels and Rules' });
  await expect(several.getByRole('menuitem', { name: 'Remove 1 Channel' })).toBeVisible();
  await expect(several.getByRole('menuitem', { name: 'Remove 2 Rules' })).toBeVisible();
  await expect(several.getByRole('menuitem', { name: 'Edit…' })).toHaveCount(0);
  await page.keyboard.press('Escape');
  await expect(several).toBeHidden();

  // The toolbar's "…" opens the same menu; Remove 2 Rules removes both with one toast, and the removed
  // rules leave the selection.
  await more.click();
  await expect(several).toBeVisible();
  await settled(page);
  await capture('toolbar-menu-wide');
  await several.getByRole('menuitem', { name: 'Remove 2 Rules' }).click();
  await expect(toast.filter({ hasText: '2 rules removed.' })).toBeVisible();
  await expect(settings.locator('[data-notification-rule]')).toHaveCount(0);
  expect(host.writes).toEqual(['DELETE /notification-rules/done', 'DELETE /notification-rules/blocked']);
  await expect(settings.locator('[data-settings-page="notifications"][aria-pressed="true"]')).toHaveCount(1);

  // A right-click outside the selection selects that row and offers its one-row commands.
  await row('Lab Voice').click({ button: 'right' });
  const lab = page.getByRole('menu', { name: 'Actions for Lab Voice' });
  await expect(lab.getByRole('menuitem', { name: 'Enable' })).toBeVisible();
  await page.keyboard.press('Escape');

  // Double-click edits a channel.
  await row('Desk Voice').dblclick();
  await expect(page.getByRole('dialog', { name: 'Edit Channel' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.getByRole('dialog', { name: 'Edit Channel' })).toHaveCount(0);

  // The toolbar's Add Channel… and Add Rule… pills open their dialogs.
  await page.getByRole('button', { name: 'Add Channel…' }).click();
  await expect(page.getByRole('dialog', { name: 'Add Channel' })).toBeVisible();
  await page.keyboard.press('Escape');
  await page.getByRole('button', { name: 'Add Rule…' }).click();
  await expect(page.getByRole('dialog', { name: 'Add Rule' })).toBeVisible();
  await page.keyboard.press('Escape');

  // Wide to narrow to wide keeps the lists inside the workspace.
  for (const width of [820, 390, 1280]) {
    await page.setViewportSize({ width, height: 860 });
    await settled(page);
    const fits = await settings.evaluate((node) => node.scrollWidth <= node.clientWidth + 1);
    expect(fits, `notification settings fit at ${String(width)}px`).toBe(true);
    await capture(`selected-${String(width)}`);
  }
});

// HS2-Q10YY2: the catalog demo wires the production selection over the production component.
test('HS2-Q10YY2 demos selectable channels and rules and their selection menu', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=notification-settings');
  const interactive = page.locator('[data-component="notification-settings"]').first();
  const first = interactive.locator('[data-settings-page="notifications"]').first();
  await first.click({ button: 'right' });
  await expect(first).toHaveAttribute('aria-pressed', 'true');
  await expect(page.locator('[data-notification-settings-menu]').getByRole('menuitem').first()).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.getByRole('button', { name: 'Add Channel…' }).first()).toBeEnabled();
});
