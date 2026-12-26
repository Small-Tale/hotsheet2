import { expect, type Page, type Route, test } from '@playwright/test';

import { settingsSelectionModifier } from './engine-input';
import { openDemoProject } from './mobile-project-fixture';
import { waitForSettledMotion } from './settled-motion';

/**
 * HS2-6348BN: App Settings › Devices rows select like any desktop list (HS2-JK2XD0). No row has its own
 * "…"; right-click, Shift+F10 and the workspace toolbar's "…" open one selection menu, whose batch verbs
 * act on several rows, and a row the host drops leaves the selection. Add Device… is the workspace
 * toolbar pill. All on the shipped parent, against a mocked host with the real list shape and a genuine
 * held long poll.
 */

const NOW = Math.floor(Date.UTC(2026, 11, 1) / 1000);
const device = (id: string, label: string) => ({
  id,
  label,
  role: 'read_write',
  admin: false,
  local: false,
  origin: 'https://synthetic.example',
  created_at: NOW - 86_400,
  last_used_at: NOW - 60,
  expires_at: NOW + 80 * 86_400,
  renewed_at: NOW - 86_400,
  idle_expires_at: NOW + 29 * 86_400,
  renewal_requested_at: null,
  reminder_day: null,
  expired: false,
});

interface Host {
  devices: ReturnType<typeof device>[];
  revision: number;
  writes: string[];
  wake: () => void;
}

async function openHost(page: Page): Promise<Host> {
  const held: (() => void)[] = [];
  const host: Host = {
    devices: [
      device('01SYNTHETICLAPTOP', 'Synthetic laptop'),
      device('01SYNTHETICPHONE', 'Synthetic phone'),
      device('01SYNTHETICTABLET', 'Synthetic tablet'),
    ],
    revision: 1,
    writes: [],
    wake: () => {
      for (const release of held.splice(0)) release();
    },
  };
  const list = () => ({
    server_id: 'synthetic-server',
    revision: host.revision,
    pair_ttl_seconds: 600,
    manager: { local: true },
    enrollment_hosts: ['localhost', '127.0.0.1'],
    devices: host.devices,
    pending: [
      {
        id: '01SYNTHETICREQUEST',
        label: 'Synthetic request',
        origin: 'https://synthetic.example',
        created_at: NOW - 60,
        expires_at: NOW + 540,
        approved: false,
      },
    ],
  });
  await openDemoProject(page, false, 1, undefined, undefined, {
    remoteAuthOwner: async (route: Route) => {
      const request = route.request(),
        url = new URL(request.url());
      if (request.method() !== 'GET') {
        host.writes.push(`${request.method()} ${url.pathname}`);
        return route.fulfill({ status: 204, body: '' });
      }
      if (url.pathname.endsWith('/changes')) {
        if (Number(url.searchParams.get('after')) === host.revision)
          await new Promise<void>((resolve) => held.push(resolve));
        return route.fulfill({ json: list() }).catch(() => undefined);
      }
      return route.fulfill({ json: list() });
    },
  });
  await expect(page.getByRole('tab', { name: /demo/ })).toBeVisible();
  await page.getByLabel('Settings View').click();
  await page.locator('[data-item-id="devices"]').click();
  await expect(page.locator('[data-component="remote-devices-settings"] [data-remote-device]')).toHaveCount(3);
  return host;
}

async function settled(page: Page) {
  await waitForSettledMotion(page);
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
}

test('HS2-6348BN selects devices, opens the selection menu from the keyboard and the toolbar, and revokes several @ci-webkit', async ({
  page,
  browserName,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  const host = await openHost(page);
  const settings = page.locator('[data-component="remote-devices-settings"]');
  const row = (label: string) =>
    settings
      .locator('[data-settings-page="devices"]')
      .filter({ has: page.getByText(label, { exact: true }) })
      .first();
  const more = page.getByRole('button', { name: 'More Actions for Selected Devices' });
  const capture = (name: string) =>
    page.screenshot({ path: test.info().outputPath(`hs2-6348bn-${browserName}-${name}.png`) });

  // No row carries its own "…", and nothing selected leaves the toolbar's "…" waiting.
  await expect(settings.getByRole('button', { name: /^Actions for / })).toHaveCount(0);
  await expect(more).toBeDisabled();

  // Plain click selects one; Shift extends across rows; Cmd/Ctrl toggles one back out.
  await row('Synthetic laptop').click();
  await expect(row('Synthetic laptop')).toHaveAttribute('aria-pressed', 'true');
  await expect(more).toBeEnabled();
  await row('Synthetic tablet').click({ modifiers: ['Shift'] });
  await expect(settings.locator('[data-settings-page="devices"][aria-pressed="true"]')).toHaveCount(3);
  await row('Synthetic phone').click({ modifiers: [await settingsSelectionModifier(page)] });
  await expect(row('Synthetic phone')).toHaveAttribute('aria-pressed', 'false');
  await settled(page);
  await capture('two-selected-wide');

  // Shift+F10 on a focused selected row keeps the selection and names it (WebKit sends no keyboard
  // contextmenu, so this is the shared keyboard route).
  await row('Synthetic tablet').focus();
  await page.keyboard.press('Shift+F10');
  const several = page.getByRole('menu', { name: 'Actions for 2 Selected Devices' });
  await expect(several.getByRole('menuitem', { name: 'Revoke 2 Devices' })).toBeVisible();
  await expect(several.getByRole('menuitem', { name: 'Administrator' })).toHaveCount(0);
  await page.keyboard.press('Escape');
  await expect(several).toBeHidden();

  // A right-click outside the selection selects just that row and opens its one-row menu.
  await row('Synthetic request').click({ button: 'right' });
  const request = page.getByRole('menu', { name: 'Actions for Synthetic request' });
  await expect(request.getByRole('menuitem', { name: 'Approve Read-Write' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(request).toBeHidden();
  await expect(settings.locator('[data-settings-page="devices"][aria-pressed="true"]')).toHaveCount(1);

  // Select the two devices again; the toolbar's "…" opens the same menu, and Revoke 2 Devices sends one
  // request per device.
  await row('Synthetic laptop').click();
  await row('Synthetic tablet').click({ modifiers: [await settingsSelectionModifier(page)] });
  await more.click();
  await expect(several).toBeVisible();
  await settled(page);
  await capture('toolbar-menu-wide');
  await several.getByRole('menuitem', { name: 'Revoke 2 Devices' }).click();
  await expect(several).toBeHidden();
  await expect
    .poll(() => host.writes)
    .toEqual([
      'DELETE /__hotsheet/remote-auth/owner/devices/01SYNTHETICLAPTOP',
      'DELETE /__hotsheet/remote-auth/owner/devices/01SYNTHETICTABLET',
    ]);
  // The held long poll answers with the host's new list: the revoked rows leave it and the selection.
  host.devices = host.devices.filter((entry) => entry.id === '01SYNTHETICPHONE');
  host.revision += 1;
  host.wake();
  await expect(settings.locator('[data-remote-device]')).toHaveCount(1);
  await expect(more).toBeDisabled();
  await expect(settings.locator('[data-settings-page="devices"][aria-pressed="true"]')).toHaveCount(0);

  // The toolbar's "+ Device…" pill opens Add Device.
  await page.getByRole('button', { name: 'Add Device…' }).click();
  const dialog = page.getByRole('dialog', { name: 'Add Device' });
  await expect(dialog).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);

  // Wide to narrow to wide keeps the rows inside the workspace, with the pill compact at narrow widths.
  await row('Synthetic phone').click();
  for (const width of [820, 390, 1280]) {
    await page.setViewportSize({ width, height: 860 });
    await settled(page);
    const fits = await settings.evaluate((node) => node.scrollWidth <= node.clientWidth + 1);
    expect(fits, `devices settings fits at ${String(width)}px`).toBe(true);
    await capture(`selected-${String(width)}`);
  }
  host.wake();
});

// HS2-6348BN: the catalog demo wires the production selection over the production component.
test('HS2-6348BN demos selectable Devices rows and their selection menu', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=remote-devices-settings');
  const interactive = page.locator('[data-component="remote-devices-settings"]').first();
  const row = interactive
    .locator('[data-settings-page="devices"]')
    .filter({ has: page.getByText('Safari on iPhone', { exact: true }) })
    .first();
  await row.click({ button: 'right' });
  await expect(row).toHaveAttribute('aria-pressed', 'true');
  const menu = page.getByRole('menu', { name: 'Actions for Safari on iPhone' });
  await expect(menu.getByRole('menuitem', { name: 'Approve Read-Write' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(menu).toBeHidden();
  await expect(page.getByRole('button', { name: 'Add Device…' }).first()).toBeEnabled();
});
