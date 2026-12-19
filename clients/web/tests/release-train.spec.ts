import { execFile } from 'node:child_process';
import { mkdir, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { promisify } from 'node:util';

import { expect, type Page, test } from '@playwright/test';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

const execute = promisify(execFile);

/** Scheduled departures default to the viewer's zone; pin it so the saved schedule is exact. */
test.use({ timezoneId: 'UTC' });

interface TrainView {
  train?: {
    scheduled: boolean;
    open_departure?: { id: string; source: string };
    next_departure_at?: number;
  };
}

interface StrategyReport {
  policy: {
    version: number;
    custom: Record<
      string,
      { release_train?: { schedule?: { local_time: string; recurrence: { weekdays?: number[] } } } }
    >;
  };
}

/**
 * A ci-staged project with a custom `nightly` strategy, with or without a command-only release train, served by a
 * real isolated server and opened in the real client through the project API proxy.
 */
async function trainProject(page: Page, train: boolean) {
  const server = await realTicketServer({
    seed: async ({ store, root, env, cli }) => {
      const cleanEnv = withoutGitRepositoryEnv(env),
        git = (...args: string[]) => execute('git', args, { cwd: root, env: cleanEnv }),
        pool = (...args: string[]) =>
          execute(cli, ['-C', store, 'coordination', '--project', root, ...args], { cwd: root, env: cleanEnv });
      await git('init', '-q', '-b', 'main');
      await git('commit', '-q', '--allow-empty', '-m', 'Synthetic base');
      await git('remote', 'add', 'origin', 'https://example.invalid/synthetic.git');
      await mkdir(join(root, '.github/workflows'), { recursive: true });
      await writeFile(join(root, '.github/workflows/ci.yml'), 'name: CI\non: push\n');
      await pool('setup');
      await pool(
        'strategy-allow',
        '--strategy',
        'ci-staged',
        '--reason',
        'synthetic release train',
        '--staging-branch',
        'integration',
      );
      const definition = join(root, '.git', 'synthetic-nightly.json');
      await writeFile(
        definition,
        JSON.stringify({
          integration: 'ci-staged',
          local_gate: 'targeted',
          minimum_tier: 'T1',
          test_plan_timing: 'before-work',
          ci_gate: 'CI',
          staging_branch: 'integration',
          red_ci_recovery: 'fallback-to-serial',
          ...(train ? { release_train: {} } : {}),
        }),
      );
      await pool('development-custom-set', '--name', 'nightly', '--file', definition, '--select-default');
    },
  });
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  await page.routeWebSocket(/.*/, (route) => {
    void route.close();
  });
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({
      status: 201,
      json: { id: server.checkoutId, root: server.root, name: 'Synthetic Train', stores: [server.store], apiPath },
    }),
  );
  await page.route(`**${apiPath}/**`, async (route) => {
    const incoming = new URL(route.request().url());
    try {
      const response = await proxyFetch(route, {
        url: `${server.url}${incoming.pathname.slice(apiPath.length)}${incoming.search}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      await route.fulfill({ response });
    } catch {
      await route.abort().catch(() => undefined);
    }
  });
  return server;
}

/** The element stays inside the viewport and the page never scrolls sideways. */
async function fitsViewport(page: Page, selector: string) {
  return page.evaluate((query) => {
    const rect = document.querySelector(query)?.getBoundingClientRect();
    return Boolean(
      rect &&
      window.scrollX === 0 &&
      document.documentElement.scrollWidth === window.innerWidth &&
      rect.left >= 0 &&
      rect.right <= window.innerWidth,
    );
  }, selector);
}

test('HS2-15VJSS Workers shows a command-only release train and Depart Now opens a departure', async ({ page }) => {
  test.setTimeout(180_000);
  const server = await trainProject(page, true);
  try {
    const view = () => server.request<TrainView>(`/checkouts/${server.checkoutId}/workers?wait_ms=0`);
    expect((await view()).train).toMatchObject({ scheduled: false });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await page.locator('[data-segment-value="workers"]').first().click();
    const block = page.locator('[data-train-source]');
    await expect(block).toContainText('Release Train');
    await expect(block).toContainText('Departs only on command');
    await expect(block).toContainText('No pending tickets');
    await expect(block).toHaveAttribute('data-train-open', 'false');
    await waitForSettledMotion(page);
    await page.screenshot({ path: test.info().outputPath('train-command-light-1440.png') });

    // Cancelling the confirmation records nothing.
    const depart = block.getByRole('button', { name: 'Depart Now…' });
    const confirm = page.getByRole('alertdialog', { name: 'Depart the release train now?' });
    await depart.click();
    await expect(confirm).toContainText('No staged work is pending');
    await waitForSettledMotion(page);
    await page.screenshot({ path: test.info().outputPath('train-confirm-light-1440.png') });
    await confirm.getByRole('button', { name: 'Cancel' }).click();
    await expect(confirm).toHaveCount(0);
    expect((await view()).train?.open_departure).toBeUndefined();

    await depart.click();
    await confirm.getByRole('button', { name: 'Depart Now', exact: true }).click();
    await expect(page.locator('[data-app-toast]').filter({ hasText: 'Release train departure open.' })).toBeVisible();
    await expect.poll(async () => (await view()).train?.open_departure?.source).toBe('command');
    // The long poll answers with the departure; Depart Now leaves with it.
    await expect(block).toHaveAttribute('data-train-open', 'true', { timeout: 30_000 });
    await expect(block).toContainText('Departure open since');
    await expect(block).toContainText('No staged work yet');
    await expect(depart).toHaveCount(0);
    await waitForSettledMotion(page);
    await page.screenshot({ path: test.info().outputPath('train-open-light-1440.png') });

    for (const [width, height, scheme, name] of [
      [960, 750, 'light', 'train-open-light-960'],
      [390, 760, 'light', 'train-open-light-390'],
      [390, 760, 'dark', 'train-open-dark-390'],
      [960, 750, 'dark', 'train-open-dark-960'],
      [1440, 900, 'dark', 'train-open-dark-1440-returned'],
    ] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await page.setViewportSize({ width, height });
      // 960 is below the desktop breakpoint, so only the ends of the range are pinned.
      if (width !== 960)
        await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute(
          'data-mobile',
          width < 600 ? 'true' : 'false',
        );
      await page.locator('[data-segment-value="workers"]').first().click();
      await block.scrollIntoViewIfNeeded();
      await waitForSettledMotion(page);
      expect(await fitsViewport(page, '[data-train-source]')).toBe(true);
      await page.screenshot({ path: test.info().outputPath(`${name}.png`) });
    }
  } finally {
    await server.stop(page);
  }
});

test('HS2-15VJSS schedules release train departures in Development workflow and keeps them after reload', async ({
  page,
}) => {
  test.setTimeout(180_000);
  const server = await trainProject(page, false);
  try {
    const strategy = () => server.request<StrategyReport>(`/checkouts/${server.checkoutId}/development-strategy`);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    const openDialog = async () => {
      await page.getByLabel('Settings View').click();
      await page.getByRole('button', { name: 'Development workflow' }).click();
      await settings.getByRole('button', { name: 'Edit Custom Strategy…' }).click();
      await expect(dialog.getByText('Edit Custom Strategy').first()).toBeVisible();
    };
    const settings = page.locator('[data-component="development-strategy-settings"]'),
      dialog = settings.locator('[data-dialog-component="development-custom-strategy"]');
    await openDialog();
    const trainBox = dialog.getByRole('checkbox', { name: 'Release Train' }),
      scheduledBox = dialog.getByRole('checkbox', { name: 'Scheduled Departures' });
    await expect(trainBox).not.toBeChecked();
    await expect(scheduledBox).toHaveCount(0);
    await trainBox.check();
    await expect(scheduledBox).not.toBeChecked();
    await scheduledBox.check();
    await expect(dialog.getByRole('combobox', { name: 'Repeats' })).toContainText('Weekly');
    await expect(dialog.getByRole('checkbox', { name: 'Friday' })).toBeChecked();
    await dialog.getByRole('checkbox', { name: 'Friday' }).uncheck();
    await dialog.getByText('Time Range', { exact: true }).click();
    const time = dialog.getByLabel('Start Time');
    await time.fill('25:00');
    await time.press('Tab');
    await dialog.getByRole('button', { name: 'Save Strategy' }).click();
    // A bad time stays in the open dialog with the edits kept.
    await expect(dialog.getByRole('alert')).toContainText('Departure time must be 24-hour HH:mm');
    await waitForSettledMotion(page);
    await page.screenshot({ path: test.info().outputPath('train-settings-refusal-light-1440.png') });
    await time.fill('18:30');
    await time.press('Tab');
    await dialog.getByRole('button', { name: 'Save Strategy' }).click();
    await expect(page.locator('[data-app-toast]').filter({ hasText: 'Development strategy saved.' })).toBeVisible();
    await expect(dialog).toHaveCount(0);
    await expect.poll(async () => (await strategy()).policy.version).toBe(3);
    expect((await strategy()).policy.custom.nightly?.release_train?.schedule).toMatchObject({
      local_time: '18:30',
      recurrence: { weekdays: [1, 2, 3, 4] },
    });
    await expect(settings.locator('[data-development-custom-summary="true"]')).toContainText('scheduled release train');

    await page.reload();
    await openDialog();
    await expect(dialog.getByRole('checkbox', { name: 'Release Train' })).toBeChecked();
    await expect(dialog.getByRole('checkbox', { name: 'Scheduled Departures' })).toBeChecked();
    await expect(dialog.getByRole('checkbox', { name: 'Friday' })).not.toBeChecked();
    await expect(dialog.getByRole('checkbox', { name: 'Thursday' })).toBeChecked();
    await dialog.getByText('Time Range', { exact: true }).click();
    await expect(dialog.getByLabel('Start Time')).toHaveValue('18:30');
    for (const [width, height, scheme, name] of [
      [1440, 900, 'light', 'train-settings-light-1440'],
      [960, 750, 'light', 'train-settings-light-960'],
      [390, 760, 'light', 'train-settings-light-390'],
      [390, 760, 'dark', 'train-settings-dark-390'],
      [1440, 900, 'dark', 'train-settings-dark-1440-returned'],
    ] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await page.setViewportSize({ width, height });
      await waitForSettledMotion(page);
      // Center the train's own controls in the dialog's scroll region.
      await dialog.getByRole('checkbox', { name: 'Scheduled Departures' }).evaluate((element) => {
        element.scrollIntoView({ block: 'center' });
      });
      await waitForSettledMotion(page);
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
      await page.screenshot({ path: test.info().outputPath(`${name}.png`) });
    }
    await page.keyboard.press('Escape');
    await expect(dialog).toHaveCount(0);

    // The Workers view counts down to the next scheduled departure.
    await page.emulateMedia({ colorScheme: 'light' });
    await page.locator('[data-segment-value="workers"]').first().click();
    const block = page.locator('[data-train-source]');
    await expect(block).toContainText('Next departure', { timeout: 30_000 });
    await expect(block.getByRole('button', { name: 'Depart Now…' })).toBeVisible();
    await waitForSettledMotion(page);
    await page.screenshot({ path: test.info().outputPath('train-scheduled-light-1440.png') });
    await page.emulateMedia({ colorScheme: 'dark' });
    await page.setViewportSize({ width: 390, height: 760 });
    await page.locator('[data-segment-value="workers"]').first().click();
    await block.scrollIntoViewIfNeeded();
    await waitForSettledMotion(page);
    expect(await fitsViewport(page, '[data-train-source]')).toBe(true);
    await page.screenshot({ path: test.info().outputPath('train-scheduled-dark-390.png') });
  } finally {
    await server.stop(page);
  }
});
