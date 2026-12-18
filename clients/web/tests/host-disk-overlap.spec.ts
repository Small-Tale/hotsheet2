import { expect, test } from '@playwright/test';

import { hostHealthFixture } from '../src/ux-demo/host-health-fixtures';
import { routeAllFeaturesOn } from './feature-areas-route';
import { openMockedProject } from './open-mocked-project';
import { installTerminalFixture } from './terminal-feedback-fixture';

test('HS2-SCD68P restores a refused disk and preserves a different disk choice in Settings', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 1100 });
  await installTerminalFixture(page);
  await routeAllFeaturesOn(page);
  let snapshot = hostHealthFixture('disks');
  const backupId = 'uuid:0A1B2C3D-0000-4000-8000-000000000001';
  let release!: () => void;
  const hold = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route('**/standby-settings', (route) =>
    route.fulfill({
      json: {
        defaults: { enabled: true, idle_minutes: 15 },
        configured: { enabled: null, idle_minutes: null },
        effective: { enabled: true, idle_minutes: 15 },
      },
    }),
  );
  await page.route('**/host-health', (route) => route.fulfill({ json: snapshot }));
  await page.route('**/host-health/disks', async (route) => {
    if (route.request().method() !== 'PUT') return route.fallback();
    const { id, monitor } = route.request().postDataJSON() as { id: string; monitor: boolean };
    if (id === backupId) {
      await hold;
      await route.fulfill({ status: 403, json: { error: 'Backup save refused' } });
      return;
    }
    snapshot = {
      ...snapshot,
      disks: (snapshot.disks ?? []).map((disk) =>
        disk.id === id ? { ...disk, decision: monitor ? 'included' : 'excluded' } : disk,
      ),
    };
    await route.fulfill({ json: snapshot });
  });
  try {
    await page.goto('/');
    await openMockedProject(page);
    await page.getByLabel('Settings View').click();
    await page
      .getByRole('navigation', { name: 'App Settings' })
      .getByRole('button', { name: 'General', exact: true })
      .click();
    const section = page.locator('[data-component="host-disk-settings"]');
    const backup = section.getByRole('switch', { name: 'Backup' });
    const scratch = section.getByRole('switch', { name: 'Scratch' });
    const toast = page.locator('[data-app-toast]');
    await expect(section.getByRole('switch', { name: 'Macintosh HD (store)' })).toBeDisabled();
    await expect(backup).toBeChecked();
    await expect(scratch).not.toBeChecked();
    await page.setViewportSize({ width: 820, height: 900 });
    const writing = page.waitForRequest(
      (request) =>
        request.url().endsWith('/host-health/disks') &&
        request.method() === 'PUT' &&
        request.postDataJSON().id === backupId,
    );
    await backup.uncheck();
    await writing;
    await scratch.check();
    await expect(toast).toHaveText('Disk monitoring enabled.');
    const refused = page.waitForResponse(
      (response) => response.url().endsWith('/host-health/disks') && response.status() === 403,
    );
    release();
    await refused;
    await expect(backup).toBeChecked();
    await expect(scratch).toBeChecked();
    await expect(toast).toHaveText('Disk monitoring enabled.');
    await expect(section.locator('[data-key="host-disk-settings-message"]')).toHaveCount(0);
    for (const [label, width] of [
      ['medium', 820],
      ['phone', 390],
      ['wide', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      await scratch.evaluate((node) => {
        node.scrollIntoView({ block: 'center' });
      });
      await expect(backup).toBeInViewport();
      await expect(scratch).toBeInViewport();
      await expect(backup).toBeChecked();
      await expect(scratch).toBeChecked();
      await page.screenshot({
        path: test.info().outputPath(`hs2-scd68p-restored-disks-${label}.png`),
        animations: 'disabled',
      });
    }
  } finally {
    release();
  }
});
