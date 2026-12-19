import { mkdirSync } from 'node:fs';
import { join } from 'node:path';

import { expect, type Locator, type Page, test } from '@playwright/test';

import type { RemoteChangeList } from '../src/remote-change-response-schema';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';

/**
 * HS2-9DHKTF: Project Settings › Remote changes on a real isolated server. Add Connection… writes the
 * machine's remote-change registry through the same workflow as
 * `hotsheet-cli remote-change connection add`, and its optional credential goes to the fixture
 * server's isolated credential vault; Bind Source… binds this checkout's Git ticket store; each
 * connection's menu tests it, replaces its credential and removes it (refused while bound); each
 * binding's menu unbinds it. The connection's
 * endpoint is a closed loopback port, so the hub's connection fails the same way on every run, and no
 * test reaches a real event service. No credential ever reaches the page.
 */
type Server = Awaited<ReturnType<typeof realTicketServer>>;
const captures = join('target', 'visual-captures', 'hs2-9dhktf');
mkdirSync(captures, { recursive: true });
const SYNTHETIC_CREDENTIAL = 'synthetic-app.synthetic-key:synthetic-secret-for-tests';
const REPLACEMENT_CREDENTIAL = 'synthetic-app.synthetic-key:replacement-secret-for-tests';
const CLOSED_ENDPOINT = 'ws://127.0.0.1:9';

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
    const path = incoming.pathname.slice(apiPath.length);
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
  await page.goto('/');
  await openMockedProject(page);
  await expect(page.locator('#app-loading-indicator')).toHaveCount(0);
}

async function pick(page: Page, scope: Locator, label: string, option: RegExp | string) {
  const select = scope.getByRole('combobox', { name: label, exact: true });
  await select.click();
  await page.getByRole('option', { name: option }).first().click();
}

test('HS2-9DHKTF Settings › Remote changes adds, binds, tests, refuses and removes through the server', async ({
  page,
  browserName,
}) => {
  test.setTimeout(240_000);
  const server = await realTicketServer();
  const listed = () => server.request<RemoteChangeList>(`/checkouts/${server.checkoutId}/remote-change`);
  const shot = (name: string) =>
    page.screenshot({ path: join(captures, `${name}-${browserName}.png`), animations: 'disabled' });
  try {
    await page.setViewportSize({ width: 1440, height: 1000 });
    await openProject(page, server);
    await page.getByLabel('Settings View').click();
    const nav = page.getByRole('navigation', { name: 'Project Settings' });
    const openCategory = async () => {
      await nav.getByRole('button', { name: 'Remote changes', exact: true }).click();
    };
    await openCategory();
    const region = page.getByRole('region', { name: 'Remote changes Settings' });
    await expect(region.getByText('No connections on this machine.', { exact: false })).toBeVisible();
    await expect(region.getByText('Nothing in this project is bound.', { exact: false })).toBeVisible();
    // The bindable sources come from the server: this checkout and its Git ticket store.
    const sources = (await listed()).sources_available;
    expect(sources[0]).toMatchObject({ kind: 'code', source: `checkout:${server.checkoutId}` });
    expect(sources.some((source) => source.kind === 'store' && source.source.startsWith('store:'))).toBe(true);
    await shot('empty-1440');

    // Add Connection… writes only on submit; the dialog's own check refuses a bad ID without a write.
    const dialog = page.locator('[data-dialog-component="remote-change-dialog"]');
    await page.getByRole('button', { name: 'Add Connection…' }).click();
    await expect(dialog.getByRole('heading', { name: 'Add Connection' })).toBeVisible();
    await dialog.getByRole('textbox', { name: 'ID' }).fill('Push Hints');
    await dialog.getByRole('button', { name: 'Add Connection' }).click();
    await expect(dialog.getByRole('alert')).toContainText('An ID');
    expect((await listed()).connections).toEqual([]);
    await dialog.getByRole('textbox', { name: 'ID' }).fill('push-hints');
    await dialog.getByRole('textbox', { name: 'Realtime endpoint' }).fill(CLOSED_ENDPOINT);
    await dialog.getByLabel('Credential').fill(SYNTHETIC_CREDENTIAL);
    await shot('add-dialog-1440');
    await dialog.getByRole('button', { name: 'Add Connection' }).click();
    await expect(dialog).toHaveCount(0);
    await expect
      .poll(async () => (await listed()).connections[0])
      .toMatchObject({
        id: 'push-hints',
        plugin: 'ably',
        settings: { endpoint: CLOSED_ENDPOINT },
        credential: 'stored',
      });
    const row = region.locator('[data-remote-change-row="push-hints"]');
    await expect(row).toContainText('Ably Realtime · credential stored · endpoint ws://127.0.0.1:9 · not bound');
    await expect(row.locator('[data-remote-change-state]')).toContainText('Not Connected');
    expect(await page.content()).not.toContain('synthetic-secret-for-tests');

    // Bind Source… offers the code checkout first; choosing the ticket store suggests its own repository.
    await region.getByRole('button', { name: 'Bind Source…' }).click();
    await expect(dialog.getByRole('heading', { name: 'Bind Source' })).toBeVisible();
    await pick(page, dialog, 'Source', /^Ticket store /);
    await dialog.getByRole('button', { name: 'Bind Source' }).click();
    await expect(dialog.getByRole('alert')).toContainText('channel');
    await dialog.getByRole('textbox', { name: 'Channel' }).fill('synthetic-tickets');
    await dialog.getByRole('textbox', { name: 'Repository', exact: true }).fill('synthetic-owner/synthetic-tickets');
    await dialog.getByRole('textbox', { name: 'Refs' }).fill('refs/heads/main');
    await dialog.getByRole('button', { name: 'Bind Source' }).click();
    await expect(dialog).toHaveCount(0);
    await expect
      .poll(async () => (await listed()).bindings[0])
      .toMatchObject({
        connection: 'push-hints',
        channel: 'synthetic-tickets',
        repository: { full_name: 'synthetic-owner/synthetic-tickets' },
        refs: ['refs/heads/main'],
      });
    const binding = region.locator('[data-remote-change-binding^="store:"]');
    await expect(binding).toContainText('push-hints · channel synthetic-tickets · synthetic-owner/synthetic-tickets');
    await expect(binding).toContainText('No hint yet');

    // The bound connection starts; a closed loopback endpoint leaves it retrying, which the page shows
    // when it reads the settings again.
    await expect
      .poll(async () => (await listed()).health.connections['push-hints']?.state, { timeout: 30_000 })
      .toMatch(/^(connecting|reconnecting)$/);
    await nav.getByRole('button', { name: 'Claim backends', exact: true }).click();
    await openCategory();
    await expect(row.locator('[data-remote-change-state]')).toContainText(/Connecting|Reconnecting/);
    await shot('bound-1440');

    const menu = async (name: string, item: string) => {
      await region.getByRole('button', { name }).click();
      await page.getByRole('menuitem', { name: item }).click();
    };
    // Test Connection reports the unreachable endpoint without the credential.
    await menu('push-hints Connection Actions', 'Test Connection');
    const report = region.locator('[data-remote-change-test="push-hints"]');
    await expect(report).toBeVisible({ timeout: 30_000 });
    await expect(report).not.toContainText('Ready');
    // Replace Credential… needs a value, stores the replacement, and the typed value never returns.
    await menu('push-hints Connection Actions', 'Replace Credential…');
    await expect(dialog.getByRole('heading', { name: 'Replace Credential for push-hints' })).toBeVisible();
    await dialog.getByRole('button', { name: 'Store Credential' }).click();
    await expect(dialog.getByRole('alert')).toContainText('Paste the credential.');
    await dialog.getByLabel('Credential').fill(REPLACEMENT_CREDENTIAL);
    await dialog.getByRole('button', { name: 'Store Credential' }).click();
    await expect(dialog).toHaveCount(0);
    expect(await page.content()).not.toContain('replacement-secret-for-tests');

    // A bound connection refuses removal; unbinding frees it.
    const confirm = page.locator('[data-confirmation-dialog="true"]');
    await menu('push-hints Connection Actions', 'Remove Connection…');
    await confirm.getByRole('button', { name: 'Remove Connection' }).click();
    await expect(region).toContainText('The change was not made');
    expect((await listed()).connections).toHaveLength(1);
    await binding.getByRole('button', { name: /on synthetic-tickets Actions$/ }).click();
    await page.getByRole('menuitem', { name: 'Unbind' }).click();
    await expect.poll(async () => (await listed()).bindings).toEqual([]);
    await expect(region.getByText('Nothing in this project is bound.', { exact: false })).toBeVisible();

    // Medium, then the narrow layout and the dark scheme with a dialog open, then back to wide.
    await page.setViewportSize({ width: 900, height: 900 });
    await expect(row).toBeVisible();
    await shot('medium-900');
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(row).toBeVisible();
    await shot('narrow-390');
    await page.emulateMedia({ colorScheme: 'dark' });
    await page.getByRole('button', { name: /Connection…/ }).click();
    await expect(dialog).toBeVisible();
    await shot('narrow-dialog-dark-390');
    await dialog.getByRole('button', { name: 'Cancel' }).click();
    await page.setViewportSize({ width: 1440, height: 1000 });
    await expect(row).toBeVisible();
    await shot('wide-dark-1440');

    await menu('push-hints Connection Actions', 'Remove Connection…');
    await confirm.getByRole('button', { name: 'Remove Connection' }).click();
    await expect.poll(async () => (await listed()).connections).toEqual([]);
    await expect(region.getByText('No connections on this machine.', { exact: false })).toBeVisible();
  } finally {
    await server.stop(page);
  }
});
