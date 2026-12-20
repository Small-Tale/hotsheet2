import { expect, type Locator, type Page, test } from '@playwright/test';

import type { FullTicket } from '../src/api';
import { openMockedProject } from './open-mocked-project';
import { backOnPhone } from './phone-stack';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';

type Server = Awaited<ReturnType<typeof realTicketServer>>;

async function openProject(page: Page, server: Server, bulkAssignmentReply: Promise<void>) {
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  const bulkPath = `${apiPath}/checkouts/${server.checkoutId}/batch`;
  await page.routeWebSocket(/.*/, (route) => void route.close());
  // HS2-SEZK6F: the project's change sockets reach the real server; every other socket stays closed.
  await routeProjectChangeSocket(page, server, server.checkoutId);
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({
      status: 201,
      json: { id: server.checkoutId, root: server.root, name: 'Release planning', stores: [server.store], apiPath },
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
      // Let the real server commit the bulk assignment before the browser sees its reply (HS2-GZRX94).
      if (incoming.pathname === bulkPath && route.request().method() === 'POST' && response.ok())
        await bulkAssignmentReply;
      await route.fulfill({ response });
    } catch {
      await route.abort().catch(() => undefined);
    }
  });
  await page.goto('/');
  await openMockedProject(page);
}

async function pick(page: Page, parent: Locator, choice: string) {
  await parent.getByRole('combobox', { name: 'Milestone' }).click();
  await page.getByRole('option', { name: choice, exact: true }).click();
}

test('HS2-Y9V4NB assigns milestones and edits due dates through Timeline, selection, and Create ticket', async ({
  page,
}, testInfo) => {
  test.setTimeout(150_000);
  const server = await realTicketServer();
  let releaseBulkAssignmentReply: () => void = () => undefined;
  const bulkAssignmentReply = new Promise<void>((resolve) => {
    releaseBulkAssignmentReply = resolve;
  });
  try {
    const checkout = `/checkouts/${server.checkoutId}`;
    const createMilestone = (title: string, due: string) =>
      server
        .request<{ milestone: { id: string } }>(`${checkout}/milestones`, 'POST', { title, due_on: due })
        .then((response) => response.milestone.id);
    const stable = await createMilestone('1.0 Stable', '2030-12-18');
    const beta = await createMilestone('Public Beta', '2030-11-29');
    const createTicket = (title: string, fields: Record<string, unknown> = {}) =>
      server.request<FullTicket>(`${checkout}/tickets`, 'POST', { title, category: 'task', ...fields });
    const first = await createTicket('Check upgrade from the beta', { milestone: stable });
    const second = await createTicket('Prepare migration notes');
    const readTicket = (ticket: FullTicket) =>
      server.request<FullTicket>(`${checkout}/tickets/${encodeURIComponent(ticket.qualified_id)}`);

    await page.setViewportSize({ width: 1440, height: 900 });
    await openProject(page, server, bulkAssignmentReply);
    const row = (ticket: FullTicket) =>
      page.locator(
        `:is([data-component="ticket-list"], [data-component="ticket-board"]) [data-ticket-slug="${ticket.slug}"]`,
      );
    await row(first).click();
    await page.getByRole('tab', { name: 'Timeline' }).click();
    const timeline = page.locator('[data-component="ticket-timeline"]');
    await expect(timeline.getByText('1.0 Stable', { exact: true })).toBeVisible();
    await expect(timeline.getByText('From the milestone')).toBeVisible();

    await server.request(`${checkout}/milestones/${stable}`, 'PATCH', { title: '1.0 Stable Release' });
    await expect(timeline.getByText('1.0 Stable Release', { exact: true })).toBeVisible();
    await server.request(`${checkout}/milestones/${stable}`, 'PATCH', { title: '1.0 Stable' });
    await expect(timeline.getByText('1.0 Stable', { exact: true })).toBeVisible();

    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [label, width] of [
        ['wide', 1440],
        ['medium', 1100],
        ['narrow', 390],
        ['wide-return', 1440],
      ] as const) {
        await page.setViewportSize({ width, height: 900 });
        if (width === 390) {
          await row(first).click();
          await page.getByRole('tab', { name: 'Timeline' }).click();
        }
        await expect(timeline.getByText('1.0 Stable', { exact: true })).toBeVisible();
        await page.screenshot({
          path: testInfo.outputPath(`timeline-${scheme}-${label}.png`),
          animations: 'disabled',
        });
        if (width === 390) await backOnPhone(page);
      }
    }

    const assign = page.getByRole('dialog', { name: 'Set Milestone', exact: true });
    const dateEditor = page.getByRole('dialog', { name: 'Edit Due Date', exact: true });
    await timeline.getByRole('button', { name: 'Edit Due Date…', exact: true }).click();
    await dateEditor.getByLabel('Ticket Due Date', { exact: true }).fill('2030-10-19');
    await dateEditor.getByRole('button', { name: 'Save' }).click();
    await expect.poll(async () => (await readTicket(first)).due_on).toBe('2030-10-19');
    await expect(timeline.getByText(/Due Sat, Oct 19, 2030/)).toBeVisible();
    await timeline.getByRole('button', { name: 'Edit Due Date…', exact: true }).click();
    await dateEditor.getByLabel('Ticket Due Date', { exact: true }).fill('');
    await dateEditor.getByRole('button', { name: 'Save' }).click();
    await expect.poll(async () => (await readTicket(first)).due_on).toBeUndefined();
    await expect(timeline.getByText('From the milestone')).toBeVisible();
    await timeline.getByRole('button', { name: 'Clear milestone' }).click();
    await expect.poll(async () => (await readTicket(first)).milestone).toBeUndefined();
    await expect(timeline.getByText('No milestone', { exact: true })).toBeVisible();
    await timeline.getByRole('button', { name: 'Set Milestone…' }).click();
    await pick(page, assign, '1.0 Stable');
    await assign.getByRole('button', { name: 'Save' }).click();
    await expect.poll(async () => (await readTicket(first)).milestone).toBe(stable);

    await row(second).click({ modifiers: ['ControlOrMeta'] });
    await row(second).click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Set Milestone…' }).click();
    await pick(page, assign, 'Public Beta');
    await assign.getByRole('button', { name: 'Save' }).click();
    await expect
      .poll(async () => [(await readTicket(first)).milestone, (await readTicket(second)).milestone])
      .toEqual([beta, beta]);

    // Both server reads can win the race with the client's history registration.
    await expect(assign).toBeVisible();
    releaseBulkAssignmentReply();
    await expect(assign).toBeHidden();
    // The reassigned row moves into the Public Beta milestone lane (HS2-P7VXRC), which draws it anew;
    // focus follows it there, so undo applies without focusing it again (HS2-Z974RD).
    await expect(
      page.locator(`[data-column-id="milestone:${beta}"] [data-ticket-slug="${second.slug}"]`),
    ).toBeFocused();
    await page.keyboard.press('ControlOrMeta+z');
    await expect
      .poll(async () => [(await readTicket(first)).milestone, (await readTicket(second)).milestone])
      .toEqual([stable, undefined]);

    const newTicket = page.getByRole('button', { name: 'New ticket…', exact: true });
    await newTicket.click();
    const composer = page.getByRole('dialog', { name: 'Create ticket', exact: true });
    await composer.getByLabel('Ticket Title').fill('Write release announcement');
    await pick(page, composer, '1.0 Stable');
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const width of [1440, 1100, 390, 1440]) {
        await page.setViewportSize({ width, height: 900 });
        const priority = await composer.getByRole('combobox', { name: 'Priority' }).boundingBox();
        const milestone = await composer.getByRole('combobox', { name: 'Milestone' }).boundingBox();
        expect(priority).not.toBeNull();
        expect(milestone).not.toBeNull();
        if (width >= 1100) expect(Math.abs(priority!.y - milestone!.y)).toBeLessThan(3);
        else expect(milestone!.y).toBeGreaterThan(priority!.y);
        await page.screenshot({
          path: testInfo.outputPath(`composer-${scheme}-${width}.png`),
          animations: 'disabled',
        });
      }
    }
    await expect
      .poll(() =>
        page.evaluate((id) => {
          const session = localStorage.getItem(`hotsheet.workspace.project-session.v1.${id}`);
          return session ? JSON.parse(session).composer?.milestone : undefined;
        }, server.checkoutId),
      )
      .toBe(stable);
    await composer.getByRole('button', { name: 'Minimize New Ticket' }).click();
    await expect(composer).toBeHidden();
    await page.reload();
    await expect(row(first)).toBeVisible();
    await newTicket.click();
    await expect(composer.getByRole('combobox', { name: 'Milestone' })).toContainText('1.0 Stable');
    await composer.getByRole('button', { name: 'Create ticket', exact: true }).click();
    await expect(composer).toBeHidden();
    const rows = await server.request<FullTicket[]>(`${checkout}/tickets`);
    expect(rows.find((ticket) => ticket.title === 'Write release announcement')?.milestone).toBe(stable);
  } finally {
    releaseBulkAssignmentReply();
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});
