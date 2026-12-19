import { execFile } from 'node:child_process';
import { mkdir, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { promisify } from 'node:util';

import { expect, test } from '@playwright/test';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, type RealTicketFixtureContext, realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

const execute = promisify(execFile);

test('HS2-NBDXPW saves presets and Custom through the real project API, shows the saved policy, and keeps live cadence visible', async ({
  page,
}) => {
  test.setTimeout(180_000);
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
      await pool('strategy-allow', '--strategy', 'ci-staged', '--reason', 'synthetic strategy editor');
    },
  });
  try {
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'Synthetic Strategy', stores: [server.store], apiPath },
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
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await page.getByLabel('Settings View').click();
    await page.getByRole('button', { name: 'Development workflow' }).click();
    const settings = page.locator('[data-component="development-strategy-settings"]');
    const choose = async (label: string, option: string) => {
      await settings.getByRole('combobox', { name: label }).click();
      await settings.getByRole('option', { name: option, exact: true }).click();
    };
    await expect(settings.getByRole('combobox', { name: 'Project Strategy' })).toBeVisible();
    await choose('Project Strategy', 'Steady Main');
    await settings.getByRole('button', { name: 'Save Strategy' }).click();
    await expect(page.locator('[data-app-toast]').filter({ hasText: 'Development strategy saved.' })).toBeVisible();
    await expect
      .poll(
        async () =>
          (
            await server.request<{ effective: { preset: string } }>(
              `/checkouts/${server.checkoutId}/development-strategy`,
            )
          ).effective.preset,
      )
      .toBe('steady-main');
    await expect(settings.locator('[data-cadence-source]')).toContainText('Last green main promotion');
    await page.screenshot({ path: test.info().outputPath('development-strategy-light-wide.png') });
    await page.setViewportSize({ width: 390, height: 760 });
    // HS2-A8HP69: wait for the resize to collapse the Settings Sidebar. The phone layout
    // omits the desktop ticket inspector (HS2-AZTESX) while the cadence remains in Settings.
    await expect(page.getByRole('button', { name: 'Show Settings Sidebar' })).toBeVisible();
    await expect(page.locator('#app-right-rail')).toHaveCount(0);
    const cadence = settings.locator('[data-cadence-source]');
    await cadence.scrollIntoViewIfNeeded();
    await expect(cadence).toBeInViewport();
    await page.screenshot({ path: test.info().outputPath('development-strategy-light-phone-cadence.png') });
    await page.setViewportSize({ width: 1440, height: 900 });

    // HS2-XKRY3K: New Custom… opens the custom strategy dialog; the page keeps no inline form.
    await choose('Project Strategy', 'New Custom…');
    const dialog = settings.locator('[data-dialog-component="development-custom-strategy"]');
    await expect(dialog.getByText('New Custom Strategy').first()).toBeVisible();
    await dialog.getByLabel('Custom Name').fill('abandoned');
    // Cancel restores the draft from before the dialog: the selection returns and nothing was saved.
    await dialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(dialog).toHaveCount(0);
    await expect(settings.getByRole('combobox', { name: 'Project Strategy' })).toContainText('Steady Main');
    await expect(settings.getByLabel('Custom Name')).toHaveCount(0);
    await choose('Project Strategy', 'New Custom…');
    await dialog.getByLabel('Custom Name').fill('reviewed-fast');
    await dialog.getByRole('combobox', { name: 'Minimum Risk Tier' }).click();
    await dialog.getByRole('option', { name: 'T2', exact: true }).click();
    await dialog.getByLabel('Local Budget (Minutes, Optional)').fill('5');
    await dialog.getByRole('button', { name: 'Save Strategy' }).click();
    // A refusal stays in the open dialog with the edits kept.
    await expect(dialog.getByRole('alert')).toContainText('T2 minimum cannot have a local time budget');
    await expect(dialog.getByLabel('Custom Name')).toHaveValue('reviewed-fast');
    await page.screenshot({ path: test.info().outputPath('development-strategy-custom-dialog-refusal-wide.png') });
    await dialog.getByRole('combobox', { name: 'Minimum Risk Tier' }).click();
    await dialog.getByRole('option', { name: 'T1', exact: true }).click();
    await dialog.getByRole('button', { name: 'Save Strategy' }).click();
    await expect(page.locator('[data-app-toast]').filter({ hasText: 'Development strategy saved.' })).toBeVisible();
    await expect(dialog).toHaveCount(0);
    // The saved custom shows as one line with Edit, which reopens the dialog on the saved values.
    await expect(settings.locator('[data-development-custom-summary="true"]')).toContainText('minimum T1');
    await settings.getByRole('button', { name: 'Edit Custom Strategy…' }).click();
    await expect(dialog.getByText('Edit Custom Strategy').first()).toBeVisible();
    await expect(dialog.getByRole('combobox', { name: 'Minimum Risk Tier' })).toContainText('T1');
    await expect(dialog.getByLabel('Custom Name')).toHaveCount(0);
    await page.screenshot({ path: test.info().outputPath('development-strategy-custom-dialog-edit-wide.png') });
    await page.keyboard.press('Escape');
    await expect(dialog).toHaveCount(0);
    await expect
      .poll(
        async () =>
          (
            await server.request<{ policy: { default_custom?: string } }>(
              `/checkouts/${server.checkoutId}/development-strategy`,
            )
          ).policy.default_custom,
      )
      .toBe('reviewed-fast');
    // HS2-MN0MXT: no hypothetical override preview; the summary describes the saved project policy.
    await expect(settings.getByLabel('Session Override (Optional)')).toHaveCount(0);
    await expect(settings.getByLabel('Ticket Override (Optional)')).toHaveCount(0);
    await expect(settings.getByRole('button', { name: 'Preview Effective Policy' })).toHaveCount(0);
    await expect(settings).not.toContainText('Effective policy');
    await expect(settings.getByText('Saved policy', { exact: true })).toBeVisible();
    await expect(settings).toContainText('· project');
    await settings.getByText('Saved policy', { exact: true }).scrollIntoViewIfNeeded();
    await page.screenshot({ path: test.info().outputPath('development-strategy-saved-policy-wide.png') });
    await page.reload();
    await page.getByLabel('Settings View').click();
    await page.getByRole('button', { name: 'Development workflow' }).click();
    await expect(settings.getByRole('combobox', { name: 'Project Strategy' })).toContainText('reviewed-fast');
    await expect(settings).toContainText('Selection: reviewed-fast · project');

    await page.setViewportSize({ width: 1024, height: 750 });
    await page.screenshot({ path: test.info().outputPath('development-strategy-light-medium.png') });
    await page.emulateMedia({ colorScheme: 'dark' });
    await page.setViewportSize({ width: 390, height: 760 });
    await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute('data-mobile', 'true');
    await waitForSettledMotion(page);
    await expect(settings).toBeVisible();
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    await page.screenshot({ path: test.info().outputPath('development-strategy-dark-phone.png') });
    await page.setViewportSize({ width: 1440, height: 900 });
    await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute('data-mobile', 'false');
    await waitForSettledMotion(page);
    await expect(settings).toBeVisible();
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    await page.mouse.move(720, 500);
    await page.mouse.wheel(0, -4000);
    await expect(settings.getByRole('combobox', { name: 'Project Strategy' })).toBeInViewport({ ratio: 1 });
    await waitForSettledMotion(page);
    await page.screenshot({ path: test.info().outputPath('development-strategy-dark-returned-wide.png') });
  } finally {
    await server.stop(page);
  }
});

test('HS2-NBDXPW project switching shows only the selected checkout policy and resets its draft', async ({ page }) => {
  test.setTimeout(120_000);
  const seedGit = async ({ root, store, cli, env }: RealTicketFixtureContext) => {
    const cleanEnv = withoutGitRepositoryEnv(env);
    await execute('git', ['init', '-q', '-b', 'main'], { cwd: root, env: cleanEnv });
    await execute('git', ['commit', '-q', '--allow-empty', '-m', 'Synthetic base'], { cwd: root, env: cleanEnv });
    await execute('git', ['remote', 'add', 'origin', 'https://example.invalid/synthetic.git'], {
      cwd: root,
      env: cleanEnv,
    });
    await mkdir(join(root, '.github/workflows'), { recursive: true });
    await writeFile(join(root, '.github/workflows/ci.yml'), 'name: CI\non: push\n');
    await execute(cli, ['-C', store, 'coordination', '--project', root, 'setup'], { cwd: root, env: cleanEnv });
    await execute(
      cli,
      [
        '-C',
        store,
        'coordination',
        '--project',
        root,
        'strategy-allow',
        '--strategy',
        'ci-staged',
        '--reason',
        'synthetic strategy switch',
      ],
      { cwd: root, env: cleanEnv },
    );
  };
  const first = await realTicketServer({ seed: seedGit }),
    second = await realTicketServer({ seed: seedGit });
  try {
    let opening = first;
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.route('**/__hotsheet/folders/choose', (route) => route.fulfill({ json: { path: second.root } }));
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: {
          id: opening.checkoutId,
          root: opening.root,
          name: opening === first ? 'Synthetic One' : 'Synthetic Two',
          stores: [opening.store],
          apiPath: `/__hotsheet/project-api/${opening.checkoutId}`,
        },
      }),
    );
    await page.route('**/__hotsheet/project-api/*/**', async (route) => {
      const incoming = new URL(route.request().url()),
        server = incoming.pathname.includes(first.checkoutId) ? first : second,
        prefix = `/__hotsheet/project-api/${server.checkoutId}`;
      try {
        const response = await proxyFetch(route, {
          url: `${server.url}${incoming.pathname.slice(prefix.length)}${incoming.search}`,
          headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
          timeout: 60_000,
        });
        await route.fulfill({ response });
      } catch {
        await route.abort().catch(() => undefined);
      }
    });
    await page.goto('/');
    await openMockedProject(page);
    await page.getByLabel('Settings View').click();
    await page.getByRole('button', { name: 'Development workflow' }).click();
    const settings = page.locator('[data-component="development-strategy-settings"]');
    await expect(settings.getByLabel('Green Main Goal (Minutes)')).toHaveValue('360');
    await settings.getByRole('combobox', { name: 'Project Strategy' }).click();
    await settings.getByRole('option', { name: 'Steady Main' }).click();
    await settings.getByLabel('Green Main Goal (Minutes)').fill('90');
    await settings.getByRole('button', { name: 'Save Strategy' }).click();
    await expect
      .poll(
        async () =>
          (
            await first.request<{ policy: { green_main_goal_minutes: number } }>(
              `/checkouts/${first.checkoutId}/development-strategy`,
            )
          ).policy.green_main_goal_minutes,
      )
      .toBe(90);
    await expect(settings.locator('[data-cadence-source]')).toHaveCount(1);
    const firstSource = await settings.locator('[data-cadence-source]').getAttribute('data-cadence-source');
    await settings.getByLabel('Green Main Goal (Minutes)').fill('120');
    await expect(settings.getByLabel('Green Main Goal (Minutes)')).toHaveValue('120');
    opening = second;
    await page.getByRole('button', { name: 'Add Project' }).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await expect(settings.getByLabel('Green Main Goal (Minutes)')).toHaveValue('360');
    await expect(settings).toContainText('unconfigured project');
    await expect(settings.locator(`[data-cadence-source="${firstSource}"]`)).toHaveCount(0);
    await page.locator('[data-component="tab-bar-item"]').filter({ hasText: 'Synthetic One' }).click();
    await expect(settings.getByLabel('Green Main Goal (Minutes)')).toHaveValue('90');
    await expect(settings.locator(`[data-cadence-source="${firstSource}"]`)).toHaveCount(1);
  } finally {
    await first.stop(page);
    await second.stop(page);
  }
});

test('HS2-N0KNHK explains, confirms, and allows CI Staged before saving Risk Guided through the real project API', async ({
  page,
}) => {
  test.setTimeout(180_000);
  // No strategy-allow in the seed: the project allows only serial integration, as in the report.
  const server = await realTicketServer({
    seed: async ({ store, root, env, cli }) => {
      const cleanEnv = withoutGitRepositoryEnv(env),
        git = (...args: string[]) => execute('git', args, { cwd: root, env: cleanEnv });
      await git('init', '-q', '-b', 'main');
      await git('commit', '-q', '--allow-empty', '-m', 'Synthetic base');
      await git('remote', 'add', 'origin', 'https://example.invalid/synthetic.git');
      await mkdir(join(root, '.github/workflows'), { recursive: true });
      await writeFile(join(root, '.github/workflows/ci.yml'), 'name: CI\non: push\n');
      await execute(cli, ['-C', store, 'coordination', '--project', root, 'setup'], { cwd: root, env: cleanEnv });
    },
  });
  try {
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`,
      integrationPath = `/checkouts/${server.checkoutId}/integration-strategies`,
      developmentPath = `/checkouts/${server.checkoutId}/development-strategy`;
    const writes: string[] = [];
    // One-shot failures injected into the proxied real server; every other request reaches it unchanged.
    const fail: { integration?: string; development?: string } = {};
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'Synthetic Strategy', stores: [server.store], apiPath },
      }),
    );
    await page.route(`**${apiPath}/**`, async (route) => {
      const incoming = new URL(route.request().url()),
        path = incoming.pathname.slice(apiPath.length),
        method = route.request().method();
      if (method === 'PUT') {
        writes.push(path);
        const injected = path === integrationPath ? fail.integration : path === developmentPath ? fail.development : '';
        if (injected) {
          if (path === integrationPath) fail.integration = undefined;
          else fail.development = undefined;
          return route.fulfill({ status: 400, json: { error: injected } });
        }
      }
      try {
        const response = await proxyFetch(route, {
          url: `${server.url}${path}${incoming.search}`,
          headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
          timeout: 60_000,
        });
        await route.fulfill({ response });
      } catch {
        await route.abort().catch(() => undefined);
      }
    });
    const integration = () =>
      server.request<{ policy: { default: string; allowed: Array<{ strategy: string; reason: string }> } }>(
        integrationPath,
      );
    const preset = async () => (await server.request<{ policy: { default: string } }>(developmentPath)).policy.default;
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await page.getByLabel('Settings View').click();
    await page.getByRole('button', { name: 'Development workflow' }).click();
    const settings = page.locator('[data-component="development-strategy-settings"]'),
      banner = settings.locator('[data-integration-allowance="required"]'),
      reason = settings.getByLabel('Reason for Allowing CI Staged'),
      allowAndSave = settings.getByRole('button', { name: 'Allow and Save…' }),
      dialog = page.getByRole('alertdialog', { name: 'Allow CI Staged integration for this project?' });
    const choose = async (option: string) => {
      await settings.getByRole('combobox', { name: 'Project Strategy' }).click();
      await settings.getByRole('option', { name: option, exact: true }).click();
    };
    await expect(settings.getByRole('combobox', { name: 'Project Strategy' })).toBeVisible();
    // A serial preset needs no allowance.
    await expect(banner).toHaveCount(0);
    await expect(settings.getByRole('button', { name: 'Save Strategy' })).toBeVisible();

    // 1. Choosing Risk Guided says upfront that it integrates through CI Staged, which needs approval.
    await choose('Risk Guided');
    await expect(banner).toContainText('CI Staged Integration Not Allowed Yet');
    await expect(banner).toContainText('The integration default stays Serial');
    await expect(allowAndSave).toBeVisible();
    for (const [label, width, height] of [
      ['wide', 1440, 900],
      ['medium', 1024, 750],
      ['narrow', 390, 760],
      ['wide-again', 1440, 900],
    ] as const) {
      await page.setViewportSize({ width, height });
      await reason.scrollIntoViewIfNeeded();
      await expect(banner).toBeInViewport();
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
      await waitForSettledMotion(page);
      await page.screenshot({ path: `target/visual-captures/hs2-n0knhk-allowance-${label}.png` });
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await expect(banner).toBeInViewport();
    await waitForSettledMotion(page);
    await page.screenshot({ path: 'target/visual-captures/hs2-n0knhk-allowance-dark-wide.png' });
    await page.emulateMedia({ colorScheme: 'light' });

    // 2. Without a reason nothing is written and the form says what is missing.
    await allowAndSave.click();
    await expect(settings.getByRole('alert')).toContainText('Give a reason for allowing this integration mode.');
    await expect(dialog).toHaveCount(0);
    expect(writes).toEqual([]);

    // 3. Cancelling the confirmation leaves both policies unchanged.
    await reason.fill('Synthetic staged CI review');
    await allowAndSave.click();
    await expect(dialog).toBeVisible();
    await expect(dialog).toContainText('a running integrator keeps its strategy');
    await waitForSettledMotion(page);
    await page.screenshot({ path: 'target/visual-captures/hs2-n0knhk-confirm-wide.png' });
    await dialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(dialog).toHaveCount(0);
    expect(writes).toEqual([]);
    expect((await integration()).policy.allowed).toEqual([]);
    expect(await preset()).toBe('ticket-assured');
    await expect(reason).toHaveValue('Synthetic staged CI review');

    // 4. A rejected allowance writes no strategy.
    fail.integration = 'Synthetic policy rejection';
    await allowAndSave.click();
    await dialog.getByRole('button', { name: 'Allow and Save' }).click();
    await expect(settings.getByRole('alert')).toContainText('Synthetic policy rejection');
    expect(writes).toEqual([integrationPath]);
    expect(await preset()).toBe('ticket-assured');

    // 5. A strategy save that fails after the allowance says the mode is now allowed; saving again
    //    saves directly, without asking a second time.
    fail.development = 'Synthetic strategy rejection';
    await allowAndSave.click();
    await dialog.getByRole('button', { name: 'Allow and Save' }).click();
    await expect(settings.getByRole('alert')).toContainText(
      'CI Staged integration is now allowed for this project, but the strategy was not saved. Synthetic strategy rejection',
    );
    expect((await integration()).policy).toEqual({
      default: 'serial',
      allowed: [{ strategy: 'ci-staged', reason: 'Synthetic staged CI review' }],
    });
    expect(await preset()).toBe('ticket-assured');
    await expect(banner).toHaveCount(0);
    await settings.getByRole('button', { name: 'Save Strategy' }).click();
    await expect(page.locator('[data-app-toast]').filter({ hasText: 'Development strategy saved.' })).toBeVisible();
    await expect(dialog).toHaveCount(0);
    await expect.poll(preset).toBe('risk-guided');
    await expect(settings).toContainText('integration: ci-staged');

    // 6. Stale policy: another client withdraws CI Staged after this page read it. Saving Steady Main reads
    //    the policy again and asks before allowing it, instead of failing on the server conflict.
    await server.request(developmentPath, 'PUT', {
      version: 2,
      default: 'ticket-assured',
      green_main_goal_minutes: 360,
      custom: {},
    });
    await server.request(integrationPath, 'PUT', { default: 'serial', allowed: [] });
    await choose('Steady Main');
    await expect(banner).toHaveCount(0);
    writes.length = 0;
    await settings.getByRole('button', { name: 'Save Strategy' }).click();
    await expect(settings.getByRole('alert')).toContainText('Give a reason for allowing this integration mode.');
    expect(writes).toEqual([]);
    await expect(banner).toBeVisible();
    await reason.fill('Synthetic staged CI again');
    await allowAndSave.click();
    await dialog.getByRole('button', { name: 'Allow and Save' }).click();
    await expect(
      page
        .locator('[data-app-toast]')
        .filter({ hasText: 'CI Staged integration allowed and development strategy saved.' }),
    ).toBeVisible();
    expect(writes).toEqual([integrationPath, developmentPath]);
    await expect.poll(preset).toBe('steady-main');
    expect((await integration()).policy.allowed).toEqual([
      { strategy: 'ci-staged', reason: 'Synthetic staged CI again' },
    ]);
    await expect(banner).toHaveCount(0);
    await page.screenshot({ path: 'target/visual-captures/hs2-n0knhk-saved-wide.png' });
  } finally {
    await server.stop(page);
  }
});

test('HS2-NJZ495 allows, defaults and withdraws integration modes from Development workflow through the real project API', async ({
  page,
}) => {
  test.setTimeout(180_000);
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
      await pool('strategy-allow', '--strategy', 'ci-staged', '--reason', 'Synthetic staged review');
    },
  });
  try {
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`,
      integrationPath = `/checkouts/${server.checkoutId}/integration-strategies`;
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'Synthetic Strategy', stores: [server.store], apiPath },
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
    const policy = async () =>
      (
        await server.request<{ policy: { default: string; allowed: Array<{ strategy: string; reason: string }> } }>(
          integrationPath,
        )
      ).policy;
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await page.getByLabel('Settings View').click();
    await page.getByRole('button', { name: 'Development workflow' }).click();
    const section = page.locator('[data-integration-policy]'),
      row = (mode: string) => section.locator(`[data-integration-mode="${mode}"]`),
      toast = (text: string) => page.locator('[data-app-toast]').filter({ hasText: text }),
      labels = { serial: 'Serial', batch: 'Batch', 'ci-staged': 'CI Staged', 'pr-review': 'PR Review' } as const,
      // Each mode's commands live in its row's "…" menu.
      act = async (mode: keyof typeof labels, item: string) => {
        await row(mode)
          .getByRole('button', { name: `Actions for ${labels[mode]}` })
          .click();
        await page.getByRole('menuitem', { name: item }).click();
      },
      offers = async (mode: keyof typeof labels) => {
        await row(mode)
          .getByRole('button', { name: `Actions for ${labels[mode]}` })
          .click();
        const items = await page.getByRole('menuitem').allTextContents();
        await page.keyboard.press('Escape');
        return items.map((item) => item.trim());
      };
    await expect(section.getByText('Integration policy', { exact: true })).toBeVisible();
    await expect(row('serial')).toHaveAttribute('data-integration-status', 'default');
    await expect(row('ci-staged')).toContainText('Reason: Synthetic staged review.');
    await expect(row('batch')).toContainText('Not allowed');

    // Allow… opens the dialog; a missing reason is refused in place and writes nothing.
    await act('batch', 'Allow…');
    const allow = page.locator('[data-dialog-component="integration-allow"]');
    await expect(allow.getByText('Allow Batch Integration').first()).toBeVisible();
    await allow.getByRole('button', { name: 'Allow Batch' }).click();
    await expect(allow.getByRole('alert')).toContainText('Give a reason for allowing this integration mode.');
    expect((await policy()).allowed.map((entry) => entry.strategy)).toEqual(['ci-staged']);
    await allow.getByLabel('Reason').fill('Synthetic throughput');
    await allow.getByLabel('Reason').press('Tab');
    await waitForSettledMotion(page);
    await page.screenshot({ path: test.info().outputPath('integration-policy-allow-dialog-wide.png') });
    await allow.getByRole('button', { name: 'Allow Batch' }).click();
    await expect(toast('Batch integration allowed.')).toBeVisible();
    await expect(allow).toHaveCount(0);
    await expect(row('batch')).toContainText('Reason: Synthetic throughput.');
    expect(await policy()).toEqual({
      default: 'serial',
      allowed: expect.arrayContaining([
        expect.objectContaining({ strategy: 'ci-staged' }),
        { strategy: 'batch', reason: 'Synthetic throughput' },
      ]) as unknown,
    });

    // Make Default changes only the default; the default is never offered Withdraw.
    await act('batch', 'Make Default');
    await expect(toast("Batch is now the project's default integration.")).toBeVisible();
    await expect(row('batch')).toHaveAttribute('data-integration-status', 'default');
    // The default has no commands at all, so its row shows no menu.
    await expect(row('batch').getByRole('button', { name: 'Actions for Batch' })).toHaveCount(0);
    expect(await offers('serial')).toEqual(['Make Default']);
    await expect.poll(async () => (await policy()).default).toBe('batch');

    // Withdraw… asks first; Cancel keeps the mode, Withdraw removes it.
    await act('ci-staged', 'Withdraw…');
    const confirm = page.getByRole('alertdialog', { name: 'Withdraw CI Staged integration?' });
    await expect(confirm).toContainText('A running integrator keeps its strategy');
    await confirm.getByRole('button', { name: 'Cancel' }).click();
    expect((await policy()).allowed.map((entry) => entry.strategy)).toContain('ci-staged');
    await act('ci-staged', 'Withdraw…');
    await confirm.getByRole('button', { name: 'Withdraw' }).click();
    await expect(toast('CI Staged integration withdrawn.')).toBeVisible();
    await expect(row('ci-staged')).toContainText('Not allowed');
    await expect.poll(async () => (await policy()).allowed.map((entry) => entry.strategy)).toEqual(['batch']);

    // HS2-SHA5NM: PR Review is allowed with a reason alone; it has no staging branch or circuit breaker.
    await expect(row('pr-review')).toContainText('Not allowed');
    await act('pr-review', 'Allow…');
    await expect(allow.getByText('Allow PR Review Integration').first()).toBeVisible();
    await expect(allow.getByLabel('Staging Branch (Optional)')).toHaveCount(0);
    await expect(allow.getByLabel('Stop After Red Batches (Optional)')).toHaveCount(0);
    await allow.getByLabel('Reason').fill('Synthetic review requirement');
    await allow.getByLabel('Reason').press('Tab');
    await allow.getByRole('button', { name: 'Allow PR Review' }).click();
    await expect(toast('PR Review integration allowed.')).toBeVisible();
    await expect(row('pr-review')).toContainText('Reason: Synthetic review requirement.');
    await expect
      .poll(async () => (await policy()).allowed)
      .toEqual([
        { strategy: 'batch', reason: 'Synthetic throughput' },
        { strategy: 'pr-review', reason: 'Synthetic review requirement' },
      ]);

    // A concurrent change elsewhere is refused by revision, shown in place, and re-read.
    await server.request(integrationPath, 'PUT', { default: 'serial', allowed: [{ strategy: 'batch', reason: 'r' }] });
    await act('serial', 'Make Default');
    await expect(section.getByRole('alert')).toBeVisible();
    await expect(row('serial')).toHaveAttribute('data-integration-status', 'default');
    await waitForSettledMotion(page);
    await page.screenshot({ path: test.info().outputPath('integration-policy-wide.png') });

    for (const [width, height, name] of [
      [1024, 750, 'medium'],
      [390, 760, 'phone'],
      [1440, 900, 'returned-wide'],
    ] as const) {
      await page.setViewportSize({ width, height });
      await waitForSettledMotion(page);
      await section.scrollIntoViewIfNeeded();
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
      await page.screenshot({ path: test.info().outputPath(`integration-policy-${name}.png`) });
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await page.setViewportSize({ width: 390, height: 760 });
    await waitForSettledMotion(page);
    await section.scrollIntoViewIfNeeded();
    await page.screenshot({ path: test.info().outputPath('integration-policy-dark-phone.png') });
  } finally {
    await server.stop(page);
  }
});
