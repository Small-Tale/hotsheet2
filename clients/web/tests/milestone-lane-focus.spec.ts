import { expect, type Locator, type Page, test } from '@playwright/test';

import type { FullTicket } from '../src/api';
import { appCommandModifier } from './engine-input';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';

/**
 * HS2-Z974RD: milestone lanes (HS2-HC6CVE, HS2-P7VXRC) are separate lists, so a ticket that changes
 * milestone is drawn as a new row in its new lane. Focus and selection follow it there, whether the
 * change came from the row's own menu (pointer or keyboard) or from elsewhere, and Cmd/Ctrl+Z then
 * applies to it without focusing it again.
 */

type Server = Awaited<ReturnType<typeof realTicketServer>>;

async function openProject(page: Page, server: Server) {
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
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
      await route.fulfill({ response });
    } catch {
      await route.abort().catch(() => undefined);
    }
  });
  await page.goto('/');
  await openMockedProject(page);
}

async function laneFixture(page: Page) {
  const server = await realTicketServer(),
    checkout = `/checkouts/${server.checkoutId}`,
    createMilestone = (title: string, due: string) =>
      server
        .request<{ milestone: { id: string } }>(`${checkout}/milestones`, 'POST', { title, due_on: due })
        .then((response) => response.milestone.id),
    stable = await createMilestone('1.0 Stable', '2030-12-18'),
    beta = await createMilestone('Public Beta', '2030-11-29'),
    createTicket = (title: string, fields: Record<string, unknown> = {}) =>
      server.request<FullTicket>(`${checkout}/tickets`, 'POST', { title, category: 'task', ...fields }),
    planned = await createTicket('Check upgrade from the beta', { milestone: stable }),
    loose = await createTicket('Prepare migration notes'),
    readTicket = (ticket: FullTicket) =>
      server.request<FullTicket>(`${checkout}/tickets/${encodeURIComponent(ticket.qualified_id)}`),
    setMilestone = (ticket: FullTicket, milestone: string) =>
      server.request(`${checkout}/tickets/${encodeURIComponent(ticket.qualified_id)}`, 'PATCH', { milestone });
  await page.setViewportSize({ width: 1440, height: 900 });
  await openProject(page, server);
  return { server, stable, beta, planned, loose, readTicket, setMilestone };
}

/** The ticket's row in lane `lane` (a milestone id, or `other` for Other Milestones). */
const laneRow = (page: Page, lane: string, ticket: FullTicket) =>
  page.locator(
    `[data-column-id="${lane === 'other' ? 'milestone-other' : `milestone:${lane}`}"] [data-ticket-slug="${ticket.slug}"]`,
  );

async function expectFocusedAndSelected(row: Locator) {
  await expect(row).toBeFocused();
  await expect(row).toHaveAttribute('aria-selected', 'true');
}

async function chooseMilestoneAndSave(page: Page, keyboard: boolean) {
  const dialog = page.getByRole('dialog', { name: 'Set Milestone', exact: true }),
    milestone = dialog.getByRole('combobox', { name: 'Milestone' }),
    option = page.getByRole('option', { name: 'Public Beta', exact: true });
  if (keyboard) {
    await milestone.press('Enter');
    await expect(option).toBeVisible();
    await option.press('Enter');
    await expect(milestone).toContainText('Public Beta');
    await dialog.getByRole('button', { name: 'Save' }).press('Enter');
  } else {
    await milestone.click();
    await option.click();
    await dialog.getByRole('button', { name: 'Save' }).click();
  }
  await expect(dialog).toBeHidden();
}

test('HS2-Z974RD keeps focus on a row moved to another lane from its menu by pointer @ci-webkit', async ({
  page,
}, testInfo) => {
  test.setTimeout(120_000);
  const { server, beta, loose, readTicket } = await laneFixture(page);
  try {
    await laneRow(page, 'other', loose).click();
    await expectFocusedAndSelected(laneRow(page, 'other', loose));
    await laneRow(page, 'other', loose).click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Set Milestone…' }).click();
    await chooseMilestoneAndSave(page, false);
    await expect.poll(async () => (await readTicket(loose)).milestone).toBe(beta);
    await expect(laneRow(page, 'other', loose)).toHaveCount(0);
    await expectFocusedAndSelected(laneRow(page, beta, loose));

    // The focus ring stays on the moved row through wide, medium, narrow and back to wide, where a
    // phone's paged lanes draw the rows anew (HS2-Z974RD visual evidence).
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [label, width] of [
        ['wide', 1440],
        ['medium', 1100],
        ['narrow', 390],
        ['wide-return', 1440],
      ] as const) {
        await page.setViewportSize({ width, height: 900 });
        const moved = laneRow(page, beta, loose);
        await expectFocusedAndSelected(moved);
        await page.screenshot({
          path: testInfo.outputPath(`moved-row-${scheme}-${label}.png`),
          animations: 'disabled',
        });
        // A layout change can draw the lanes again after the capture; focus is still on the row.
        await expectFocusedAndSelected(moved);
      }
    }
    await page.emulateMedia({ colorScheme: 'light' });

    // Undo applies to the focused row without focusing it again, and focus follows it back.
    await page.keyboard.press(`${await appCommandModifier(page)}+z`);
    await expect.poll(async () => (await readTicket(loose)).milestone).toBeUndefined();
    await expectFocusedAndSelected(laneRow(page, 'other', loose));
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

test('HS2-Z974RD keeps focus on a row moved to another lane from its menu by keyboard', async ({
  page,
  browserName,
}, testInfo) => {
  // The context-menu key opens a focused element's context menu in Chromium; WebKit on macOS has no
  // keyboard context-menu event, so the pointer and remote-move cases cover it there.
  test.skip(browserName !== 'chromium', 'Chromium dispatches contextmenu for the context-menu key');
  test.setTimeout(120_000);
  const { server, stable, beta, planned, readTicket } = await laneFixture(page);
  try {
    // Rows fade in when the project opens and cannot take focus while hidden behind their copies.
    await expect(async () => {
      await laneRow(page, stable, planned).focus();
      await expect(laneRow(page, stable, planned)).toBeFocused({ timeout: 500 });
    }).toPass();
    await page.keyboard.press(' ');
    await expectFocusedAndSelected(laneRow(page, stable, planned));
    await page.keyboard.press('ContextMenu');
    await page.getByRole('menuitem', { name: 'Set Milestone…' }).press('Enter');
    await chooseMilestoneAndSave(page, true);
    await expect.poll(async () => (await readTicket(planned)).milestone).toBe(beta);
    await expectFocusedAndSelected(laneRow(page, beta, planned));
    await page.screenshot({ path: testInfo.outputPath('keyboard-moved-row-wide.png'), animations: 'disabled' });

    await page.keyboard.press(`${await appCommandModifier(page)}+z`);
    await expect.poll(async () => (await readTicket(planned)).milestone).toBe(stable);
    await expectFocusedAndSelected(laneRow(page, stable, planned));
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

test('HS2-Z974RD follows a focused row that another client moves, and not after focus moves on @ci-webkit', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const { server, stable, beta, planned, loose, setMilestone } = await laneFixture(page);
  try {
    await laneRow(page, stable, planned).click();
    await setMilestone(planned, beta);
    await expectFocusedAndSelected(laneRow(page, beta, planned));
    // Repeated and reversed moves keep following the same row.
    await setMilestone(planned, stable);
    await expectFocusedAndSelected(laneRow(page, stable, planned));

    // Once the person focuses something else, a later move never takes focus back.
    const search = page.getByRole('button', { name: 'Search tickets', exact: true });
    await search.focus();
    await setMilestone(planned, beta);
    await expect(laneRow(page, beta, planned)).toBeVisible();
    await expect(search).toBeFocused();

    // Another row's move leaves the focused row alone.
    await laneRow(page, beta, planned).click();
    await setMilestone(loose, stable);
    await expect(laneRow(page, stable, loose)).toBeVisible();
    await expectFocusedAndSelected(laneRow(page, beta, planned));
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

/** How far the phone's paged lane track sits from lane `column`'s start, in pixels (HS2-ZRP82Y). */
async function pageOffsetFrom(page: Page, column: string) {
  return page.locator('[data-key="ticket-board:paged"]').evaluate((board, id) => {
    const lane = board.querySelector<HTMLElement>(`[data-column-id="${id}"]`);
    if (!lane) return Number.POSITIVE_INFINITY;
    return Math.abs(lane.getBoundingClientRect().left - board.getBoundingClientRect().left);
  }, column);
}

/** Focus a row without opening it; rows fade in and cannot take focus while hidden. */
async function focusRow(page: Page, row: Locator) {
  await expect(async () => {
    await row.focus();
    await expect(row).toBeFocused({ timeout: 500 });
  }).toPass();
}

/** Swipe the phone board to lane `column`, as the person does. */
async function swipeTo(page: Page, column: string) {
  await page.locator(`[data-column-id="${column}"]`).evaluate((lane) => {
    lane.scrollIntoView({ inline: 'start', block: 'nearest', behavior: 'instant' });
  });
  await expect.poll(() => pageOffsetFrom(page, column)).toBeLessThan(40);
}

test('HS2-ZRP82Y turns a phone board to the lane of a row the person moved, and not for moves elsewhere @ci-webkit', async ({
  page,
}, testInfo) => {
  test.setTimeout(120_000);
  const { server, stable, beta, loose, planned, readTicket, setMilestone } = await laneFixture(page);
  try {
    await page.setViewportSize({ width: 390, height: 844 });
    const otherLane = 'milestone-other',
      betaLane = `milestone:${beta}`,
      stableLane = `milestone:${stable}`;
    // The person swipes to Other Milestones and moves its row to Public Beta from the row's menu.
    await swipeTo(page, otherLane);
    // A tap opens Ticket details on a phone; a long press opens the row's menu.
    await focusRow(page, laneRow(page, 'other', loose));
    await laneRow(page, 'other', loose).dispatchEvent('contextmenu', { button: 2 });
    await page.getByRole('menuitem', { name: 'Set Milestone…' }).click();
    await chooseMilestoneAndSave(page, false);
    await expect.poll(async () => (await readTicket(loose)).milestone).toBe(beta);
    await expectFocusedAndSelected(laneRow(page, beta, loose));
    await expect.poll(() => pageOffsetFrom(page, betaLane)).toBeLessThan(40);
    await expect(laneRow(page, beta, loose)).toBeInViewport();
    await page.screenshot({ path: testInfo.outputPath('own-move-turns-page.png'), animations: 'disabled' });

    // Undo is the person's own move too: the board turns back with the row.
    await page.keyboard.press(`${await appCommandModifier(page)}+z`);
    await expect.poll(async () => (await readTicket(loose)).milestone).toBeUndefined();
    await expectFocusedAndSelected(laneRow(page, 'other', loose));
    await expect.poll(() => pageOffsetFrom(page, otherLane)).toBeLessThan(40);

    // A move made elsewhere keeps focus on the row but leaves the page the person is reading.
    await swipeTo(page, stableLane);
    await focusRow(page, laneRow(page, stable, planned));
    await setMilestone(planned, beta);
    await expect(laneRow(page, beta, planned)).toBeFocused();
    await expect.poll(() => pageOffsetFrom(page, stableLane)).toBeLessThan(40);
    await page.screenshot({ path: testInfo.outputPath('remote-move-keeps-page.png'), animations: 'disabled' });
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});
