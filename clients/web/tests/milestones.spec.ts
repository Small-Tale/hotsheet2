import { expect, test } from '@playwright/test';

import type { FullTicket, MilestoneListing, MilestoneWrite } from '../src/api';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';

const day = (offset: number) => new Date(Date.now() + offset * 86_400_000).toISOString().slice(0, 10);

for (const colorScheme of ['light', 'dark'] as const) {
  test(`manages milestones through the real checkout workspace (${colorScheme}) (HS2-NSVKGE)`, async ({
    page,
    browserName,
  }, testInfo) => {
    test.setTimeout(150_000);
    const server = await realTicketServer(),
      checkout = `/checkouts/${server.checkoutId}`,
      apiPath = `/__hotsheet/project-api/${server.checkoutId}`,
      milestonePath = `${checkout}/milestones`;
    const createMilestone = (title: string, dueOn?: string) =>
      server.request<MilestoneWrite>(milestonePath, 'POST', { title, due_on: dueOn });
    const createTicket = (title: string, milestone?: string) =>
      server.request<FullTicket>(`${checkout}/tickets`, 'POST', { title, milestone });
    const findMilestone = async (id: string) =>
      (await server.request<MilestoneListing>(`${milestonePath}?all=true`)).milestones.find((entry) => entry.id === id);
    try {
      const beta = (await createMilestone('Public Beta', day(-2))).milestone,
        stable = (await createMilestone('Stable Release', day(10))).milestone;
      await createMilestone('Documentation Refresh');
      const open = await createTicket('Sign the release installer', beta.id);
      const done = await createTicket('Publish the preview', beta.id);
      const untouched = await createTicket('Unrelated ticket');
      await server.request(`${checkout}/tickets/${done.id}`, 'PATCH', { status: 'completed' });

      await page.emulateMedia({ colorScheme });
      await page.setViewportSize({ width: 1440, height: 900 });
      if (browserName === 'webkit') {
        // Use the real replaying long poll in WebKit. Stub the bridge's WebSocket
        // rather than asking it to open a mock project as a host session.
        await page.routeWebSocket(/.*/, (route) => {
          void route.close();
        });
      } else {
        await routeProjectChangeSocket(page, server, server.checkoutId);
      }
      await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/u, (route) =>
        route.fulfill({
          status: 201,
          json: { id: server.checkoutId, root: server.root, name: 'Launchpad', stores: [server.store], apiPath },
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
      await page.goto('/', { waitUntil: 'domcontentloaded' });
      await test.step('open the isolated checkout', () => openMockedProject(page), { timeout: 35_000 });
      await expect(page.locator(`[data-ticket-slug="${untouched.slug}"]`).first()).toBeVisible();
      await expect(page.locator('#app-loading-indicator')).toHaveCount(0);

      const enter = () => page.getByRole('button', { name: 'Milestones', exact: true }).click(),
        card = (id: string) => page.locator(`[data-milestone-id="${id}"]`),
        capture = (name: string) =>
          page.screenshot({
            path: testInfo.outputPath(`milestones-${name}-${colorScheme}.png`),
            animations: 'disabled',
          });
      await enter();
      await expect(card(beta.id)).toContainText('1 of 2 finished');
      expect(
        await page
          .locator('[data-milestone-id]')
          .evaluateAll((cards) => cards.map((item) => item.getAttribute('data-milestone-id'))),
      ).toEqual([beta.id, stable.id, expect.any(String)]);
      await card(beta.id).click();
      await expect(page.getByRole('heading', { name: beta.title, exact: true })).toBeVisible();
      await expect(page.locator('[data-key="Completed"]')).toContainText('1');
      await expect(page.locator('[data-key="Verified"]')).toContainText('0');
      await capture('inspector-1440');
      await page.setViewportSize({ width: 1100, height: 900 });
      await expect(card(beta.id)).toBeVisible();
      await capture('inspector-1100');
      await page.setViewportSize({ width: 390, height: 844 });
      await expect(card(beta.id)).toBeVisible();
      await capture('workspace-390');
      await card(beta.id).click();
      await expect(page.getByRole('heading', { name: beta.title, exact: true })).toBeVisible();
      await capture('inspector-390');
      await page.setViewportSize({ width: 1440, height: 900 });
      await expect(card(beta.id)).toBeVisible();
      await expect(page.getByRole('heading', { name: beta.title, exact: true })).toBeVisible();

      // The registry and roll-up reflect external writes through the replayable change stream.
      await server.request(`${milestonePath}/${beta.id}`, 'PATCH', { title: 'Preview Release' });
      await expect(card(beta.id)).toContainText('Preview Release');
      await server.request(`${checkout}/tickets/${done.id}`, 'PATCH', { status: 'started' });
      await expect(card(beta.id)).toContainText('0 of 2 finished');
      await server.request(`${checkout}/tickets/${done.id}`, 'PATCH', { status: 'completed' });
      await expect(card(beta.id)).toContainText('1 of 2 finished');

      await page.getByRole('button', { name: 'New Milestone…' }).click();
      let dialog = page.getByRole('dialog', { name: 'New Milestone' });
      await dialog.getByLabel('Title').fill('Future Work');
      await dialog.getByLabel('Due Date', { exact: true }).fill(day(15));
      await dialog.getByLabel('Description').fill('Prepare the future update.');
      await dialog.getByRole('button', { name: 'Create Milestone' }).click();
      await expect(dialog).toHaveCount(0);
      await expect(page.getByText('Future Work', { exact: true }).first()).toBeVisible();

      await card(beta.id).click();
      await card(beta.id).click({ button: 'right' });
      await page.getByRole('menu', { name: 'Milestone Actions' }).getByRole('menuitem', { name: 'Edit…' }).click();
      dialog = page.getByRole('dialog', { name: 'Edit Milestone' });
      await expect(dialog.getByLabel('Title')).toHaveValue('Preview Release');
      await capture('edit-1440');
      await dialog.getByRole('button', { name: 'Clear Due Date' }).click();
      await expect(dialog.getByLabel('Due Date', { exact: true })).toHaveValue('');
      await dialog.getByRole('button', { name: 'Save Changes' }).click();
      await expect(dialog).toHaveCount(0);
      await expect(card(beta.id)).toContainText('No due date');

      await page.getByRole('button', { name: 'Edit Milestone…', exact: true }).click();
      await dialog.getByRole('button', { name: 'Close Milestone…' }).click();
      const close = page.getByRole('dialog', { name: 'Close Milestone' });
      await expect(close.getByText(open.title)).toBeVisible();
      await close.getByRole('button', { name: 'Close Milestone', exact: true }).click();
      const move = page.getByRole('dialog', { name: 'Move Open Tickets' });
      await move.getByRole('combobox', { name: 'Destination Milestone' }).click();
      await page.getByRole('option', { name: stable.title, exact: true }).click();
      await move.getByRole('button', { name: 'Move Tickets' }).click();
      await expect(move).toHaveCount(0);
      await expect
        .poll(async () => (await findMilestone(stable.id))?.rollup.open_members.map(({ id }) => id))
        .toEqual([open.id]);
      await expect(card(beta.id)).toHaveCount(0);

      await page.getByRole('button', { name: /Closed Milestones/u }).click();
      await card(beta.id).click({ button: 'right' });
      await page
        .getByRole('menu', { name: 'Milestone Actions' })
        .getByRole('menuitem', { name: 'Reopen Milestone' })
        .click();
      await expect.poll(async () => (await findMilestone(beta.id))?.state).toBe('open');
      await card(beta.id).dblclick();
      await expect(page.locator(`[data-ticket-slug="${done.slug}"]`).first()).toBeVisible();
      await expect(page.locator(`[data-ticket-slug="${untouched.slug}"]`)).toHaveCount(0);

      await enter();
      await card(beta.id).click();
      await page.getByRole('button', { name: 'More Milestone Actions' }).click();
      await page.getByRole('menuitem', { name: 'Delete Milestone…', exact: true }).click();
      const deleting = page.getByRole('alertdialog', { name: 'Delete Milestone' });
      await deleting.getByRole('button', { name: 'Delete Milestone', exact: true }).click();
      await expect(card(beta.id)).toHaveCount(0);
      await expect.poll(async () => (await server.request<FullTicket>(`/tickets/${done.id}`)).milestone).toBeFalsy();
    } finally {
      await server.stop(page);
    }
  });
}
