import { mkdirSync } from 'node:fs';
import { join } from 'node:path';

import { expect, type Locator, type Page, test } from '@playwright/test';

import type { ClaimBackendList } from '../src/claim-backends-response-schema';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';
import { resizeToLayout } from './viewport-layout';

/**
 * HS2-VXGJTD: Project Settings › Claim backends on a real isolated server. Add Backend… writes the
 * project or machine registry through the same workflow as `hotsheet-cli resource backend add`;
 * Bind Namespace… and Bind Source… bind; each backend's menu tests it, imports a key and removes it
 * (refused while bound); each binding's menu unbinds it. The fixture server keeps keys in its isolated
 * test vault, and no key ever reaches the page.
 */
type Server = Awaited<ReturnType<typeof realTicketServer>>;
const captures = join('target', 'visual-captures', 'hs2-vxgjtd');
mkdirSync(captures, { recursive: true });
const SYNTHETIC_KEY = 'A'.repeat(43);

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

/**
 * HS2-HYFS7V: the Bind Namespace… and Bind Source… buttons line up with the Claim Bindings card. The
 * card takes Kerf's 8px layout inline margin, and the buttons' Row takes the matching control inset, so
 * both bordered edges share one column at every width.
 */
async function expectBindButtonsOnCardEdge(region: Locator) {
  await expect(region.getByRole('group', { name: 'Claim Bindings', exact: true })).toBeVisible();
  await expect(region.getByRole('button', { name: 'Bind Namespace…', exact: true })).toBeVisible();
  await expect(region.getByRole('button', { name: 'Bind Source…', exact: true })).toBeVisible();
  // HS2-04NBK0: on desktop return the rails can restore a frame after data-mobile changes,
  // moving all three edges 32px together. Sample their geometry in the same layout frame.
  const { card, bind, source } = await region.evaluate((node) => {
    const box = (selector: string) => {
      const elements = node.querySelectorAll(selector);
      if (elements.length !== 1) return null;
      const rect = elements[0]!.getBoundingClientRect();
      return rect.width && rect.height ? { x: rect.x, width: rect.width } : null;
    };
    return {
      card: box('[role="group"][aria-label="Claim Bindings"]'),
      bind: box('button[data-action="bind-claim-namespace"]'),
      source: box('button[data-action="bind-claim-source"]'),
    };
  });
  expect(card && bind && source).toBeTruthy();
  if (!card || !bind || !source) return;
  expect(Math.abs(bind.x - card.x)).toBeLessThanOrEqual(0.5);
  expect(bind.x + bind.width).toBeLessThanOrEqual(card.x + card.width + 0.5);
  expect(source.x + source.width).toBeLessThanOrEqual(card.x + card.width + 0.5);
}

async function pick(page: Page, scope: Locator, label: string, option: string) {
  const select = scope.getByRole('combobox', { name: label, exact: true });
  await select.click();
  await page.getByRole('option', { name: option, exact: true }).click();
  await expect(select).toContainText(option);
}

test('HS2-VXGJTD Settings › Claim backends adds, binds, tests, refuses and removes through the server', async ({
  page,
  browserName,
}) => {
  test.setTimeout(240_000);
  const server = await realTicketServer();
  const listed = () => server.request<ClaimBackendList>(`/checkouts/${server.checkoutId}/resource-claim-backends`);
  const scope = async (name: 'machine' | 'project') => (await listed()).scopes.find((entry) => entry.scope === name);
  const shot = (name: string) =>
    page.screenshot({ path: join(captures, `${name}-${browserName}.png`), animations: 'disabled' });
  try {
    await page.setViewportSize({ width: 1440, height: 1000 });
    await openProject(page, server);
    await page.getByLabel('Settings View').click();
    const nav = page.getByRole('navigation', { name: 'Project Settings' });
    await nav.getByRole('button', { name: 'Claim backends', exact: true }).click();
    const region = page.getByRole('region', { name: 'Claim backends Settings' });
    await expect(region.getByText('No backends in this project.', { exact: false })).toBeVisible();
    await expect(region.getByText('Nothing is bound.', { exact: false })).toBeVisible();
    await shot('empty-1440');

    // Add Backend… writes only on submit; the dialog's own check refuses a bad ID without a write.
    const dialog = page.locator('[data-dialog-component="claim-backend-dialog"]');
    await page.getByRole('button', { name: 'Add Backend…' }).click();
    await expect(dialog.getByRole('heading', { name: 'Add Backend' })).toBeVisible();
    await dialog.getByRole('textbox', { name: 'ID' }).fill('Team Locks');
    await dialog.getByRole('button', { name: 'Add Backend' }).click();
    await expect(dialog.getByRole('alert')).toContainText('An ID is');
    expect((await scope('project'))?.configurations).toEqual([]);
    await dialog.getByRole('textbox', { name: 'ID' }).fill('team');
    // HS2-NYXQ3Y: When Unreachable is offered for Git Ref and External Plugin only.
    const unreachable = dialog.getByRole('combobox', { name: 'When Unreachable', exact: true });
    await expect(unreachable).toHaveCount(0);
    await pick(page, dialog, 'Kind', 'External Plugin');
    await expect(unreachable).toBeVisible();
    await pick(page, dialog, 'When Unreachable', 'Take Provisional Claims');
    await shot('add-dialog-external-1440');
    await pick(page, dialog, 'Kind', 'Upstash Redis');
    await expect(unreachable).toHaveCount(0);
    await pick(page, dialog, 'Kind', 'Git Ref');
    // Changing Kind keeps the typed ID and shows the kind's own settings.
    await expect(dialog.getByRole('textbox', { name: 'ID' })).toHaveValue('team');
    await dialog.getByRole('textbox', { name: 'Remote' }).fill('origin');
    await pick(page, dialog, 'When Unreachable', 'Take Provisional Claims');
    // HS2-5787EC: choices made after the last Kind change survive a re-render across the phone
    // breakpoint and back. These differ from the draft's values, so a stale draft would revert them.
    await pick(page, dialog, 'When Unreachable', 'Refuse Claims');
    await pick(page, dialog, 'Metadata Key', 'Keep a Key on This Machine');
    for (const [width, height] of [
      [960, 900],
      [390, 844],
      [1440, 1000],
    ] as const) {
      await page.setViewportSize({ width, height });
      await expect(dialog.getByRole('combobox', { name: 'When Unreachable', exact: true })).toContainText(
        'Refuse Claims',
      );
      await expect(dialog.getByRole('combobox', { name: 'Metadata Key', exact: true })).toContainText(
        'Keep a Key on This Machine',
      );
      await expect(dialog.getByRole('combobox', { name: 'Kind', exact: true })).toContainText('Git Ref');
      await expect(dialog.getByRole('textbox', { name: 'Remote' })).toHaveValue('origin');
      await shot(`add-dialog-after-${width}`);
    }
    await pick(page, dialog, 'Metadata Key', 'None');
    await pick(page, dialog, 'When Unreachable', 'Take Provisional Claims');
    await shot('add-dialog-1440');
    await dialog.getByRole('button', { name: 'Add Backend' }).click();
    await expect(dialog).toHaveCount(0);
    await expect
      .poll(async () => (await scope('project'))?.configurations[0])
      .toMatchObject({ id: 'team', kind: 'git_ref', settings: { remote: 'origin' }, offline: 'provisional' });
    await expect(region.locator('[data-claim-backend-row="team"]')).toContainText(
      'Git Ref · remote origin · provisional when offline · not bound',
    );

    // A machine backend with a key: the add creates the key and the page says how to copy it to
    // another machine.
    await page.getByRole('button', { name: 'Add Backend…' }).click();
    await pick(page, dialog, 'Scope', 'This Machine');
    await dialog.getByRole('textbox', { name: 'ID' }).fill('box');
    await pick(page, dialog, 'Metadata Key', 'Keep a Key on This Machine');
    await dialog.getByRole('button', { name: 'Add Backend' }).click();
    await expect(dialog).toHaveCount(0);
    await expect
      .poll(async () => (await scope('machine'))?.configurations[0])
      .toMatchObject({ id: 'box', kind: 'local', credential: 'resource-claims.box' });
    await expect(region.locator('[data-claim-backend-next-steps]')).toContainText('resource backend key box');

    // Bind Namespace… offers both scopes' backends to a project binding.
    await region.getByRole('button', { name: 'Bind Namespace…' }).click();
    await dialog.getByRole('textbox', { name: 'Namespace' }).fill('builds');
    await pick(page, dialog, 'Backend', 'team');
    await dialog.getByRole('button', { name: 'Bind Namespace' }).click();
    await expect(dialog).toHaveCount(0);
    await expect
      .poll(async () => (await scope('project'))?.namespaces)
      .toEqual([{ namespace: 'builds', configuration: 'team' }]);

    // Bind Source… offers the checkout's Git store by its shared identity first.
    await region.getByRole('button', { name: 'Bind Source…' }).click();
    await expect(dialog.getByRole('combobox', { name: 'Source', exact: true })).toContainText('every clone');
    await pick(page, dialog, 'Backend', 'team');
    await dialog.getByRole('button', { name: 'Bind Source' }).click();
    await expect(dialog).toHaveCount(0);
    await expect.poll(async () => (await scope('project'))?.sources[0]?.source).toMatch(/^store:/);
    await expect(region.locator('[data-claim-backend-row="team"]')).toContainText('bound to namespace builds, source');
    await shot('bound-1440');
    await test.step('HS2-HYFS7V Bind buttons sit on the Claim Bindings card edge, wide → narrow → wide', async () => {
      await expectBindButtonsOnCardEdge(region);
      await resizeToLayout(page, { width: 390, height: 844 });
      await expectBindButtonsOnCardEdge(region);
      await shot('bound-390');
      await resizeToLayout(page, { width: 1440, height: 1000 });
      await expectBindButtonsOnCardEdge(region);
      await shot('bound-return-1440');
    });

    const menu = async (name: string, item: string) => {
      await region.getByRole('button', { name }).click();
      await page.getByRole('menuitem', { name: item }).click();
    };
    // Test Backend reports readiness and key presence, never the key. The fixture server's isolated
    // credential vault holds the key the add generated. Import Key… refuses a malformed key in the
    // dialog, stores a well-formed one, and the typed key never appears again.
    await menu('box Backend Actions', 'Test Backend');
    await expect(region.locator('[data-claim-backend-test="box"]')).toContainText('Ready: reachable, key present.');
    await expect(region.locator('[data-claim-backend-row="box"]')).toContainText('Ready');
    await menu('box Backend Actions', 'Import Key…');
    await expect(dialog.getByRole('heading', { name: 'Import Key for box' })).toBeVisible();
    await dialog.getByLabel('Exported Key').fill('not-a-key');
    await dialog.getByRole('button', { name: 'Import Key' }).click();
    await expect(dialog.getByRole('alert')).toContainText('32 bytes');
    await dialog.getByLabel('Exported Key').fill(SYNTHETIC_KEY);
    await shot('import-key-1440');
    await dialog.getByRole('button', { name: 'Import Key' }).click();
    await expect(dialog).toHaveCount(0);
    expect(await page.content()).not.toContain(SYNTHETIC_KEY);
    await menu('box Backend Actions', 'Test Backend');
    await expect(region.locator('[data-claim-backend-test="box"]')).toContainText('key present');

    // A bound backend refuses removal; unbinding frees it.
    await menu('team Backend Actions', 'Remove Backend…');
    const confirm = page.locator('[data-confirmation-dialog="true"]');
    await confirm.getByRole('button', { name: 'Remove Backend' }).click();
    await expect(region).toContainText('The change was not made');
    await expect(region).toContainText('in_use');
    await menu('Namespace builds Actions', 'Unbind');
    await expect.poll(async () => (await scope('project'))?.namespaces).toEqual([]);
    const source = (await scope('project'))?.sources[0]?.source ?? '';
    await menu(`Source ${source} Actions`, 'Unbind');
    await expect.poll(async () => (await scope('project'))?.sources).toEqual([]);
    await menu('team Backend Actions', 'Remove Backend…');
    await confirm.getByRole('button', { name: 'Remove Backend' }).click();
    await expect.poll(async () => (await scope('project'))?.configurations).toEqual([]);
    await expect(region.getByText('No backends in this project.', { exact: false })).toBeVisible();

    // The narrow layout and the dark scheme with a dialog open, then back to wide.
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(region.locator('[data-claim-backend-row="box"]')).toBeVisible();
    await shot('narrow-390');
    await page.emulateMedia({ colorScheme: 'dark' });
    await page.getByRole('button', { name: /Backend…/ }).click();
    await expect(dialog).toBeVisible();
    await shot('narrow-dialog-dark-390');
    await dialog.getByRole('button', { name: 'Cancel' }).click();
    await page.setViewportSize({ width: 1440, height: 1000 });
    await expect(region.locator('[data-claim-backend-row="box"]')).toBeVisible();
    await shot('wide-dark-1440');
  } finally {
    await server.stop(page);
  }
});
