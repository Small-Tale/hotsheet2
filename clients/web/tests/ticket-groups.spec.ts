import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { isAbsolute, join } from 'node:path';

import { expect, type Locator, type Page, test } from '@playwright/test';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import type { FullTicket } from '../src/api';
import { projectScopedServerPath } from '../src/project-bridge';
import { defined } from '../src/test-defined';
import { appCommandModifier, focusTabKey, settingsSelectionModifier } from './engine-input';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, type RealTicketFixtureContext, realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

/**
 * Ticket groups in the real app against a private real server (HS2-3XNTSD): rendering in the list
 * and the columns, membership through the menu, the dialog, and drag and drop, group rename and
 * ungroup, and group search. Tickets store group ids whose names live in the project's group
 * registry (HS2-9KZSD4), so the spec seeds through checkout routes and finds groups by display
 * name. Every ticket is synthetic.
 */
type Server = Awaited<ReturnType<typeof realTicketServer>>;
const BOARD = 'Board drag & drop',
  SEARCH = 'Search syntax';
const captures = join('target', 'visual-captures', 'hs2-3xntsd');
mkdirSync(captures, { recursive: true });
const capture = (page: Page, name: string) =>
  page.screenshot({ path: join(captures, `${name}.png`), animations: 'disabled' });

interface Seed {
  title: string;
  category: string;
  status?: string;
  group?: string;
  up_next?: boolean;
}
const SEEDS: readonly Seed[] = [
  { title: 'Drag tickets between columns keeps order', category: 'bug', group: BOARD },
  { title: 'Persist column widths per view', category: 'feature', status: 'started', group: BOARD, up_next: true },
  { title: 'Fix flicker when board reconnects', category: 'bug', status: 'started', group: BOARD },
  { title: 'Terminal drawer remembers last tab', category: 'feature' },
  { title: 'Group headers collapse with keyboard', category: 'feature', up_next: true },
  { title: 'Document group: search syntax', category: 'task', group: SEARCH },
  { title: 'Search parser accepts quoted field values', category: 'task', status: 'started', group: SEARCH },
  { title: 'Onboarding checklist copy review', category: 'task' },
  { title: 'Inspector shows group membership', category: 'feature', status: 'completed' },
];

async function seed(server: Server) {
  const tickets: Record<string, FullTicket> = {},
    checkout = `/checkouts/${server.checkoutId}`;
  for (const item of SEEDS) {
    // A checkout route resolves a group name through the registry, creating its entry (HS2-9KZSD4).
    const created = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
      title: item.title,
      category: item.category,
      tags: [],
      group: item.group,
      up_next: item.up_next,
    });
    tickets[item.title] = item.status
      ? await server.request<FullTicket>(`${checkout}/tickets/${created.id}`, 'PATCH', { status: item.status })
      : created;
  }
  return tickets;
}

/** Wait until finite layout animations (such as a rail collapsing after a resize) have finished. */
async function settle(page: Page): Promise<void> {
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  await waitForSettledMotion(page);
}

async function open(
  page: Page,
  server: Server,
  {
    rewrite,
    beforeFirstBatchReply,
    holdReply,
    holdRequest,
    legacyStream = true,
  }: {
    rewrite?: (path: string, body: string) => string | undefined;
    beforeFirstBatchReply?: () => Promise<void>;
    /** Hold a reply the server already answered until the returned promise settles (HS2-55RC78). */
    holdReply?: (method: string, path: string, body: string) => Promise<void> | undefined;
    /** Hold a request before it reaches the server until the returned promise settles (HS2-TRRA7H). */
    holdRequest?: (method: string, path: string) => Promise<void> | undefined;
    /** Run the project's legacy change stream (the default until HS2-S17XGB) or only its channels. */
    legacyStream?: boolean;
  } = {},
) {
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  if (!legacyStream)
    await page.addInitScript(() => {
      localStorage.setItem('hotsheet.legacy-change-stream', 'false');
    });
  await page.routeWebSocket(/.*/, (route) => {
    void route.close();
  });
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({
      status: 201,
      json: { id: server.checkoutId, root: server.root, name: 'synthetic', stores: [server.store], apiPath },
    }),
  );
  await page.route(`**${apiPath}/**`, async (route) => {
    const incoming = new URL(route.request().url());
    try {
      const before = holdRequest?.(route.request().method(), incoming.pathname.slice(apiPath.length));
      if (before) await before;
      const forwarded = `${incoming.pathname.slice(apiPath.length)}${incoming.search}`;
      const response = await proxyFetch(route, {
        // A channel poll is scoped to the checkout as the project bridge sends it (HS2-SEZK6F).
        url: `${server.url}${forwarded.startsWith('/rt/') ? projectScopedServerPath(server.checkoutId, forwarded) : forwarded}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      const path = incoming.pathname.slice(apiPath.length),
        body = rewrite && response.ok() ? rewrite(path, await response.text()) : undefined;
      if (
        beforeFirstBatchReply &&
        path === `/checkouts/${encodeURIComponent(server.checkoutId)}/batch` &&
        route.request().method() === 'POST' &&
        response.ok()
      ) {
        const beforeReply = beforeFirstBatchReply;
        beforeFirstBatchReply = undefined;
        await beforeReply();
      }
      const held = holdReply?.(route.request().method(), path, route.request().postData() ?? '');
      if (held) await held;
      await route.fulfill(body === undefined ? { response } : { response, body });
    } catch {
      await route.abort().catch(() => undefined);
    }
  });
  await page.setViewportSize({ width: 1440, height: 900 });
  // HS2-4HHYHR: wait on the project's ready state, not on whatever budget the next action has left.
  // The open is done when the first ticket row renders and the corner loading status is gone; a view
  // switch clicked while the project still loads could otherwise be lost and only fail at the test timeout.
  await test.step('open the project and wait until it is ready', async () => {
    await page.goto('/');
    await openMockedProject(page);
    await expect(page.locator('[data-component="ticket-list"] [data-ticket-slug]').first()).toBeVisible();
    await expect(page.locator('#app-loading-indicator')).toHaveCount(0);
  });
}

/** Switch views and wait until the toolbar reports the switch, so a lost click fails here (HS2-4HHYHR). */
async function showView(page: Page, name: 'Columns View' | 'List View') {
  await test.step(`switch to ${name}`, async () => {
    const control = page.getByRole('button', { name, exact: true });
    await control.click();
    await expect(control).toHaveAttribute('data-selected', 'true');
  });
}

const list = (page: Page) => page.locator('[data-component="ticket-list"]');
const board = (page: Page) => page.locator('[data-component="ticket-board"]');
/** A group container by its display name; its `data-ticket-group` is the group's id (HS2-9KZSD4). */
const group = (scope: Locator, name: string, column?: string) =>
  scope.locator(
    `[data-component="ticket-group"][aria-label="${name} group"]${column ? `[data-ticket-group-scope="${column}"]` : ''}`,
  );
const rowOf = (scope: Locator, slug: string) => scope.locator(`[data-ticket-slug="${slug}"]`);
const slugsIn = (scope: Locator) =>
  scope.locator('[data-ticket-slug]').evaluateAll((rows) => rows.map((row) => (row as HTMLElement).dataset.ticketSlug));
interface GroupSummary {
  id: string;
  name: string;
  count: number;
}
const groupsOf = (server: Server) =>
  server.request<{ groups: GroupSummary[] }>(`/checkouts/${server.checkoutId}/groups`).then((result) => result.groups);
/** The project's groups as `[name, count]` pairs, sorted by name. */
const groupCounts = (server: Server) =>
  groupsOf(server).then((groups) => groups.map((item) => [item.name, item.count] as const));
/** The id the registry gives a group name. */
const groupIdOf = (server: Server, name: string) =>
  groupsOf(server).then((groups) => groups.find((item) => item.name === name)?.id);
/** A ticket's group display name, resolved through the registry, or null when ungrouped. */
async function groupOf(server: Server, id: string): Promise<string | null> {
  const ticket = await server.request<FullTicket>(`/tickets/${id}`);
  if (!ticket.group) return null;
  return (await groupsOf(server)).find((item) => item.id === ticket.group)?.name ?? ticket.group;
}
/** A ticket's status and group display name. */
const statusAndGroupOf = async (server: Server, id: string) =>
  [(await server.request<FullTicket>(`/tickets/${id}`)).status, await groupOf(server, id)] as const;

/** The x of a group title's first glyph and of the first ticket type icon below it. */
async function titleAndIconLeft(container: Locator) {
  const title = await container.locator('[data-action="toggle-ticket-group"]').evaluate((node) => {
    const walker = document.createTreeWalker(node, NodeFilter.SHOW_TEXT);
    let text = walker.nextNode();
    while (text && !text.textContent?.trim()) text = walker.nextNode();
    const range = document.createRange();
    range.selectNodeContents(text!);
    return range.getBoundingClientRect().left;
  });
  const icon = await container
    .locator('.ticket-list-row__category')
    .first()
    .evaluate((node) => node.getBoundingClientRect().left);
  return { title, icon };
}

async function withServer(run: (server: Server, tickets: Record<string, FullTicket>) => Promise<void>, page: Page) {
  const server = await realTicketServer();
  try {
    await run(server, await seed(server));
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
}

test('HS2-WZ3JGZ renders list groups as segments, aligned and collapsible', async ({ page }) => {
  test.setTimeout(180_000);
  await withServer(async (server, tickets) => {
    await open(page, server);
    const view = list(page),
      boardGroup = group(view, BOARD),
      searchGroup = group(view, SEARCH);
    await expect(boardGroup).toBeVisible();
    await expect(searchGroup).toBeVisible();
    // Each group gathers its members; ungrouped runs are separate cards.
    await expect(boardGroup.locator('[data-ticket-slug]')).toHaveCount(3);
    await expect(searchGroup.locator('[data-ticket-slug]')).toHaveCount(2);
    await expect(boardGroup.getByRole('button', { name: `${BOARD}, 3 tickets` })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
    // Rows appear in one visual order with every group contiguous.
    const order = await slugsIn(view);
    const boardId = await groupIdOf(server, BOARD);
    // The group carries its registry id, not its name (HS2-9KZSD4).
    expect(boardId).toMatch(/^[0-9A-HJKMNP-TV-Z]{10}$/);
    await expect(boardGroup).toHaveAttribute('data-ticket-group', boardId!);
    const members = Object.values(tickets)
      .filter((ticket) => ticket.group === boardId)
      .map((ticket) => ticket.slug);
    const positions = members.map((slug) => order.indexOf(slug)).sort((a, b) => a - b);
    expect(defined(positions[2]) - defined(positions[0])).toBe(2);
    // No list surface is drawn behind a group; each segment carries its own.
    expect(await view.evaluate((node) => getComputedStyle(node).backgroundColor)).toBe('rgba(0, 0, 0, 0)');
    const segment = view.locator('.ticket-list__segment').first();
    expect(await segment.evaluate((node) => getComputedStyle(node).backgroundColor)).not.toBe('rgba(0, 0, 0, 0)');
    // Groups keep clear space above and below.
    const gap = await view.evaluate((node) => {
      const groupBox = node.querySelector('[data-component="ticket-group"]')!.getBoundingClientRect(),
        next = node.querySelector('[data-component="ticket-group"]')!.nextElementSibling!.getBoundingClientRect();
      return next.top - groupBox.bottom;
    });
    expect(gap).toBeGreaterThanOrEqual(12);
    // Edge rows of each segment round with their own card.
    await expect(boardGroup.locator('[data-ticket-slug]').first()).toHaveAttribute('data-list-edge', 'start');
    await expect(boardGroup.locator('[data-ticket-slug]').last()).toHaveAttribute('data-list-edge', 'end');

    for (const theme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: theme });
      // Kerf's summary-row leading edge keeps the title on the icons through 384px (HS2-HKXSB1).
      for (const width of [1440, 900, 768, 390, 384, 1440]) {
        await page.setViewportSize({ width, height: 900 });
        await settle(page);
        await expect(boardGroup).toBeVisible();
        const { title, icon } = await titleAndIconLeft(boardGroup);
        expect(Math.abs(title - icon), `title/icon alignment at ${width}px ${theme}`).toBeLessThanOrEqual(1);
        // The group never overflows the list horizontally.
        const fits = await boardGroup.evaluate((node) => {
          const box = node.getBoundingClientRect(),
            parent = node.closest('[data-component="ticket-list"]')!.getBoundingClientRect();
          return box.left >= parent.left - 0.5 && box.right <= parent.right + 0.5 && box.width > 200;
        });
        expect(fits, `group fits the list at ${width}px`).toBe(true);
        if (width !== 900) await capture(page, `list-groups-${theme}-${width}`);
      }
    }
    await page.emulateMedia({ colorScheme: 'light' });

    // Collapse with the keyboard: the header and count stay, the rows go, and focus stays put.
    const toggle = boardGroup.locator('[data-action="toggle-ticket-group"]');
    await toggle.focus();
    await page.keyboard.press('Enter');
    await expect(toggle).toHaveAttribute('aria-expanded', 'false');
    await expect(boardGroup.locator('[data-ticket-slug]')).toHaveCount(0);
    await expect(boardGroup.getByRole('button', { name: `${BOARD}, 3 tickets` })).toBeFocused();
    await capture(page, 'list-collapsed-group-light-1440');
    // Arrow keys skip the hidden members.
    const visible = await slugsIn(view);
    expect(visible).toHaveLength(SEEDS.length - 3);
    await rowOf(view, visible[0]!).click();
    for (let index = 1; index < visible.length; index += 1) {
      await page.keyboard.press('ArrowDown');
      await expect(rowOf(view, visible[index]!)).toBeFocused();
    }
    // The preference survives a reload and is per view.
    // The reloaded page restores the open project by itself.
    await page.reload();
    await expect(group(list(page), BOARD).locator('[data-action="toggle-ticket-group"]')).toHaveAttribute(
      'aria-expanded',
      'false',
    );
    await group(list(page), BOARD).locator('[data-action="toggle-ticket-group"]').click();
    await expect(group(list(page), BOARD).locator('[data-ticket-slug]')).toHaveCount(3);
  }, page);
});

test('HS2-HV8S4Y shows each column’s members of a group and collapses it everywhere', async ({ page }) => {
  test.setTimeout(180_000);
  await withServer(async (server) => {
    await open(page, server);
    await showView(page, 'Columns View');
    const view = board(page);
    await expect(group(view, BOARD, 'not-started').locator('[data-ticket-slug]')).toHaveCount(1);
    await expect(group(view, BOARD, 'started').locator('[data-ticket-slug]')).toHaveCount(2);
    await expect(group(view, SEARCH, 'not-started').locator('[data-ticket-slug]')).toHaveCount(1);
    await expect(group(view, SEARCH, 'started').locator('[data-ticket-slug]')).toHaveCount(1);
    await expect(group(view, BOARD, 'completed')).toHaveCount(0);
    await expect(group(view, BOARD, 'started').getByRole('button', { name: `${BOARD}, 2 tickets` })).toBeVisible();
    for (const theme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: theme });
      for (const width of [1440, 1100]) {
        await page.setViewportSize({ width, height: 900 });
        await settle(page);
        for (const column of ['not-started', 'started']) {
          const container = group(view, BOARD, column);
          await expect(container).toBeVisible();
          const { title, icon } = await titleAndIconLeft(container);
          expect(Math.abs(title - icon), `${column} title/icon alignment at ${width}px`).toBeLessThanOrEqual(1);
          const fits = await container.evaluate((node) => {
            const box = node.getBoundingClientRect(),
              column = node.closest('[data-component="ticket-board-column"]')!.getBoundingClientRect();
            return box.left >= column.left - 0.5 && box.right <= column.right + 0.5 && box.width > 150;
          });
          expect(fits, `${column} group fits its column at ${width}px`).toBe(true);
        }
        await capture(page, `columns-groups-${theme}-${width}`);
      }
    }
    // Collapsing in one column collapses the group in every column.
    await group(view, SEARCH, 'started').locator('[data-action="toggle-ticket-group"]').click();
    await expect(group(view, SEARCH, 'not-started').locator('[data-action="toggle-ticket-group"]')).toHaveAttribute(
      'aria-expanded',
      'false',
    );
    await expect(group(view, SEARCH, 'not-started').locator('[data-ticket-slug]')).toHaveCount(0);
    await expect(group(view, SEARCH, 'started').locator('[data-ticket-slug]')).toHaveCount(0);
    await expect(group(view, BOARD, 'started').locator('[data-ticket-slug]')).toHaveCount(2);
    await capture(page, 'columns-collapsed-group-dark-1100');
    await page.emulateMedia({ colorScheme: 'light' });
    // The list view shares the same preference.
    await showView(page, 'List View');
    await expect(group(list(page), SEARCH).locator('[data-action="toggle-ticket-group"]')).toHaveAttribute(
      'aria-expanded',
      'false',
    );
  }, page);
});

test('HS2-TX17CM adds tickets to a new or existing group and removes them', async ({ page }) => {
  test.setTimeout(180_000);
  await withServer(async (server, tickets) => {
    await open(page, server);
    const view = list(page),
      terminal = defined(tickets['Terminal drawer remembers last tab']),
      keyboard = defined(tickets['Group headers collapse with keyboard']),
      onboarding = defined(tickets['Onboarding checklist copy review']);
    const menu = page.locator('[data-context-menu="ticket"]');
    const openGroupSubmenu = async () => {
      const item = menu.getByRole('menuitem', { name: 'Add to Group' });
      await expect(item).toBeVisible();
      await item.hover();
      await expect(menu.getByRole('menuitem', { name: 'New Group…' })).toBeVisible();
    };
    // Multi-select two ungrouped tickets, then New Group… from the context menu.
    await rowOf(view, terminal.slug).click();
    await rowOf(view, keyboard.slug).click({ modifiers: [await appCommandModifier(page)] });
    await rowOf(view, keyboard.slug).click({ button: 'right' });
    await openGroupSubmenu();
    // New Group… and Automatic (HS2-4C32A0) come first, then the existing groups.
    // Each existing group is offered by its id, labeled with its name (HS2-9KZSD4). Polled: the existing
    // groups can render after the submenu itself under load (HS2-ZNEJ9K).
    const expectedChoices = ['', ' automatic', await groupIdOf(server, BOARD), await groupIdOf(server, SEARCH)];
    await expect
      .poll(() =>
        menu
          .locator('[data-context-group]')
          .evaluateAll((items) => items.map((item) => (item as HTMLElement).dataset.contextGroup)),
      )
      .toEqual(expectedChoices);
    await expect(menu.locator('[data-context-group]').filter({ hasText: BOARD })).toBeVisible();
    await expect(menu.getByRole('menuitem', { name: 'Remove from Group' })).toHaveCount(0);
    await capture(page, 'context-add-to-group-light-1440');
    await menu.getByRole('menuitem', { name: 'New Group…' }).click();
    const dialog = page.locator('[data-dialog-component="ticket-group-dialog"]'),
      field = dialog.getByLabel('Group Name'),
      create = dialog.getByRole('button', { name: 'Create Group' });
    await expect(dialog).toBeVisible();
    await expect(field).toBeFocused();
    await expect(create).toBeDisabled();
    await capture(page, 'new-group-dialog-light-1440');
    // A duplicate name, compared case-insensitively, shows an inline error and blocks creation.
    await field.fill('board drag & drop');
    await expect(dialog.getByText('A group named “board drag & drop” already exists.')).toBeVisible();
    await expect(create).toBeDisabled();
    await expect(field).toHaveValue('board drag & drop');
    await capture(page, 'new-group-duplicate-light-1440');
    await field.fill('Terminal polish');
    await expect(create).toBeEnabled();
    await create.click();
    await expect(dialog).toBeHidden();
    const created = group(view, 'Terminal polish');
    await expect(created.locator('[data-ticket-slug]')).toHaveCount(2);
    await expect.poll(() => groupOf(server, terminal.id)).toBe('Terminal polish');
    await expect.poll(() => groupOf(server, keyboard.id)).toBe('Terminal polish');

    // A single ticket joins an existing group from the toolbar's More Actions menu.
    await rowOf(view, onboarding.slug).click();
    await page.getByRole('button', { name: 'More Actions for Selected Tickets' }).click();
    await openGroupSubmenu();
    const searchId = (await groupIdOf(server, SEARCH))!;
    await menu.locator(`[data-context-group="${searchId}"]`).click();
    await expect(group(view, SEARCH).locator('[data-ticket-slug]')).toHaveCount(3);
    await expect.poll(() => groupOf(server, onboarding.id)).toBe(SEARCH);

    // Moving a grouped ticket to another group replaces its membership; its current group is checked.
    await rowOf(view, onboarding.slug).click({ button: 'right' });
    await openGroupSubmenu();
    await expect(menu.locator(`[data-context-group="${searchId}"]`)).toHaveAttribute('aria-checked', 'true');
    await menu.locator(`[data-context-group="${await groupIdOf(server, 'Terminal polish')}"]`).click();
    await expect(created.locator('[data-ticket-slug]')).toHaveCount(3);
    await expect(group(view, SEARCH).locator('[data-ticket-slug]')).toHaveCount(2);
    await expect.poll(() => groupOf(server, onboarding.id)).toBe('Terminal polish');

    // Remove from Group undoes a grouping; removing the last members ends the group.
    await rowOf(view, onboarding.slug).click({ button: 'right' });
    await menu.getByRole('menuitem', { name: 'Remove from Group' }).click();
    await expect(created.locator('[data-ticket-slug]')).toHaveCount(2);
    await expect.poll(() => groupOf(server, onboarding.id)).toBeNull();
    await rowOf(view, terminal.slug).click();
    await rowOf(view, keyboard.slug).click({ modifiers: [await appCommandModifier(page)] });
    await rowOf(view, keyboard.slug).click({ button: 'right' });
    await menu.getByRole('menuitem', { name: 'Remove from Group' }).click();
    await expect(created).toHaveCount(0);
    await expect
      .poll(() => groupCounts(server))
      .toEqual([
        [BOARD, 3],
        [SEARCH, 2],
      ]);

    // The standard Undo shortcut restores the removed membership.
    await rowOf(view, keyboard.slug).focus();
    await page.keyboard.press(`${await appCommandModifier(page)}+z`);
    await expect(group(view, 'Terminal polish').locator('[data-ticket-slug]')).toHaveCount(2);
  }, page);
});

test('HS2-TX17CM disables grouping with a reason when a provider cannot group', async ({ page }) => {
  test.setTimeout(120_000);
  await withServer(async (server, tickets) => {
    // The same real server, reporting a provider without the groups capability.
    let rewritten = 0;
    await open(page, server, {
      rewrite: (path, body) => {
        if (!path.endsWith('/providers') || !body.includes('"groups":true')) return undefined;
        rewritten += 1;
        return body.replaceAll('"groups":true', '"groups":false');
      },
    });
    expect(rewritten).toBeGreaterThan(0);
    const view = list(page),
      target = defined(tickets['Terminal drawer remembers last tab']),
      menu = page.locator('[data-context-menu="ticket"]');
    await rowOf(view, target.slug).click({ button: 'right' });
    const item = menu.locator('[data-context-submenu="group"]');
    await expect(item).toBeVisible();
    await expect(item).toHaveAttribute('aria-disabled', 'true');
    await expect(item).toHaveAttribute('title', 'One or more selected ticket providers do not support groups.');
    await capture(page, 'context-group-unsupported-light-1440');
  }, page);
});

/** Drag `source` onto `target` with real pointer events, pausing over the target for `over`. */
async function drag(page: Page, source: Locator, target: Locator, over?: () => Promise<void>) {
  // Let the previous change's motion finish, so the rows are at rest when the drag starts.
  await settle(page);
  const from = (await source.boundingBox())!,
    to = (await target.boundingBox())!;
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  await page.mouse.move(from.x + from.width / 2 + 12, from.y + from.height / 2 + 12, { steps: 4 });
  await page.mouse.move(to.x + to.width / 2, to.y + Math.min(to.height / 2, 24), { steps: 12 });
  // A real pointer keeps reporting dragover while it rests on the target.
  await page.mouse.move(to.x + to.width / 2 + 2, to.y + Math.min(to.height / 2, 24) + 1, { steps: 2 });
  await over?.();
  await page.mouse.up();
}

test('HS2-4AYKJK drags a board group to another column, collapsed members included, and moves it from the menu', async ({
  page,
}) => {
  test.setTimeout(180_000);
  await withServer(async (server, tickets) => {
    let batchCommitted = false;
    let releaseBatchReply!: () => void;
    const batchReply = new Promise<void>((resolve) => {
      releaseBatchReply = resolve;
    });
    await open(page, server, {
      beforeFirstBatchReply() {
        batchCommitted = true;
        return batchReply;
      },
    });
    await showView(page, 'Columns View');
    const columns = board(page),
      completed = columns.locator('[data-column-id="completed"]'),
      notStarted = columns.locator('[data-column-id="not-started"]'),
      menu = page.locator('[data-ticket-group-menu="true"]'),
      persist = defined(tickets['Persist column widths per view']),
      flicker = defined(tickets['Fix flicker when board reconnects']),
      drag_ = defined(tickets['Drag tickets between columns keeps order']);
    const started = group(columns, BOARD, 'started');
    await expect(started.locator('[data-ticket-slug]')).toHaveCount(2);
    await expect(started).toHaveAttribute('draggable', 'true');

    try {
      // The drop is visible and persisted before the server reply reaches the browser.
      await drag(page, started.locator('[data-component="list-header"]'), completed, async () => {
        await expect(completed).toHaveAttribute('data-dragging-ticket', 'true');
        await capture(page, 'hs2-4aykjk-drag-group-over-column-light-1440');
      });
      await expect.poll(() => batchCommitted).toBe(true);
      await expect.poll(() => statusAndGroupOf(server, persist.id)).toEqual(['completed', BOARD]);
      await expect.poll(() => statusAndGroupOf(server, flicker.id)).toEqual(['completed', BOARD]);
      await expect(group(columns, BOARD, 'completed').locator('[data-ticket-slug]')).toHaveCount(2);
      await expect.poll(() => statusAndGroupOf(server, drag_.id)).toEqual(['not_started', BOARD]);
      await capture(page, 'hs2-4aykjk-group-moved-light-1440');

      // HS2-T2NN73: one Undo restores both members even while the drop's reply is held.
      const moved = rowOf(completed, persist.slug);
      await moved.focus();
      await expect(moved).toBeFocused();
      await page.keyboard.press(`${await appCommandModifier(page)}+z`);
    } finally {
      releaseBatchReply();
    }
    await expect.poll(() => statusAndGroupOf(server, persist.id)).toEqual(['started', BOARD]);
    await expect.poll(() => statusAndGroupOf(server, flicker.id)).toEqual(['started', BOARD]);
    await expect(started.locator('[data-ticket-slug]')).toHaveCount(2);

    await rowOf(started, persist.slug).focus();
    await page.keyboard.press(`${await appCommandModifier(page)}+Shift+z`);
    await expect.poll(() => statusAndGroupOf(server, persist.id)).toEqual(['completed', BOARD]);
    await expect.poll(() => statusAndGroupOf(server, flicker.id)).toEqual(['completed', BOARD]);
    await expect(group(columns, BOARD, 'completed').locator('[data-ticket-slug]')).toHaveCount(2);

    await rowOf(completed, persist.slug).focus();
    await page.keyboard.press(`${await appCommandModifier(page)}+z`);
    await expect(started.locator('[data-ticket-slug]')).toHaveCount(2);

    // A collapsed group drags as a whole: its hidden member moves too.
    const searchNotStarted = group(columns, SEARCH, 'not-started'),
      hidden = defined(tickets['Document group: search syntax']);
    await searchNotStarted.locator('[data-action="toggle-ticket-group"]').click();
    await expect(searchNotStarted.locator('[data-ticket-slug]')).toHaveCount(0);
    await drag(page, searchNotStarted.locator('[data-component="list-header"]'), completed);
    await expect.poll(() => statusAndGroupOf(server, hidden.id)).toEqual(['completed', SEARCH]);
    await expect(group(columns, SEARCH, 'not-started')).toHaveCount(0);

    // Dragging a group onto its own column changes nothing.
    await drag(page, started.locator('[data-component="list-header"]'), columns.locator('[data-column-id="started"]'));
    await expect.poll(() => statusAndGroupOf(server, persist.id)).toEqual(['started', BOARD]);

    // The keyboard path: the group menu's Move Group to › Not Started.
    await started.locator('[data-component="list-header"]').click({ button: 'right' });
    await menu.getByRole('menuitem', { name: 'Move Group to' }).click();
    await expect(menu.getByRole('menuitem', { name: 'Started', exact: true })).toHaveCount(0);
    await capture(page, 'hs2-4aykjk-move-group-menu-light-1440');
    await menu.getByRole('menuitem', { name: 'Not Started' }).click();
    await expect.poll(() => statusAndGroupOf(server, persist.id)).toEqual(['not_started', BOARD]);
    await expect.poll(() => statusAndGroupOf(server, flicker.id)).toEqual(['not_started', BOARD]);
    await expect(group(columns, BOARD, 'not-started').locator('[data-ticket-slug]')).toHaveCount(3);
    await expect(notStarted).toBeVisible();
  }, page);
});

test('HS2-PRXD39 drags tickets into and out of groups @ci-webkit', async ({ page }) => {
  test.setTimeout(180_000);
  await withServer(async (server, tickets) => {
    await open(page, server);
    const view = list(page),
      terminal = defined(tickets['Terminal drawer remembers last tab']),
      keyboard = defined(tickets['Group headers collapse with keyboard']),
      target = group(view, SEARCH);
    // Dragging over a group outlines the whole group; there is no insertion line.
    await drag(page, rowOf(view, terminal.slug), target.locator('[data-component="list-header"]'), async () => {
      await expect(target).toHaveAttribute('data-drop-target', 'true');
      await expect(target.locator('[data-component="sunken-panel"]')).toHaveAttribute('data-outlined', 'true');
      await expect(group(view, BOARD)).not.toHaveAttribute('data-drop-target', 'true');
      await capture(page, 'drag-into-group-light-1440');
    });
    await expect(target.locator('[data-ticket-slug]')).toHaveCount(3);
    await expect(target).not.toHaveAttribute('data-drop-target', 'true');
    await expect.poll(() => groupOf(server, terminal.id)).toBe(SEARCH);

    // Dropping a grouped ticket on the list outside every group removes its group.
    await drag(page, rowOf(view, terminal.slug), rowOf(view, keyboard.slug));
    await expect(target.locator('[data-ticket-slug]')).toHaveCount(2);
    await expect.poll(() => groupOf(server, terminal.id)).toBeNull();

    // A multi-selection drags together.
    await rowOf(view, terminal.slug).click();
    await rowOf(view, keyboard.slug).click({ modifiers: [await appCommandModifier(page)] });
    await drag(page, rowOf(view, keyboard.slug), group(view, BOARD).locator('[data-component="list-header"]'));
    await expect(group(view, BOARD).locator('[data-ticket-slug]')).toHaveCount(5);
    await expect.poll(() => groupOf(server, keyboard.id)).toBe(BOARD);
    await expect.poll(() => groupOf(server, terminal.id)).toBe(BOARD);
    // A group drop moves tickets; it never copies them.
    await expect(view.locator('[data-ticket-slug]')).toHaveCount(SEEDS.length);

    // Columns (HS2-K2QA1J): from another column the whole column is the target, even over a group,
    // so the drop changes only the status.
    await showView(page, 'Columns View');
    const columns = board(page),
      onboarding = defined(tickets['Onboarding checklist copy review']),
      startedColumn = columns.locator('[data-column-id="started"]'),
      startedSearch = group(columns, SEARCH, 'started');
    await drag(
      page,
      rowOf(columns, onboarding.slug),
      startedSearch.locator('[data-component="list-header"]'),
      async () => {
        await expect(startedColumn).toHaveAttribute('data-dragging-ticket', 'true');
        await expect(startedSearch).not.toHaveAttribute('data-drop-target', 'true');
        await expect(startedSearch.locator('[data-component="sunken-panel"]')).not.toHaveAttribute(
          'data-outlined',
          'true',
        );
        await capture(page, 'drag-across-columns-over-group-light-1440');
      },
    );
    await expect.poll(() => statusAndGroupOf(server, onboarding.id)).toEqual(['started', null]);
    await expect(startedSearch.locator(`[data-ticket-slug="${onboarding.slug}"]`)).toHaveCount(0);
    await expect(startedColumn).not.toHaveAttribute('data-dragging-ticket', 'true');

    // Within its own column, dropping on a group sets the group and only the group outlines.
    await drag(
      page,
      rowOf(columns, onboarding.slug),
      startedSearch.locator('[data-component="list-header"]'),
      async () => {
        await expect(startedSearch).toHaveAttribute('data-drop-target', 'true');
        await expect(group(columns, SEARCH, 'not-started')).not.toHaveAttribute('data-drop-target', 'true');
        // The column itself is not also highlighted.
        await expect(startedColumn).not.toHaveAttribute('data-dragging-ticket', 'true');
        await capture(page, 'drag-into-column-group-light-1440');
      },
    );
    await expect(startedSearch.locator(`[data-ticket-slug="${onboarding.slug}"]`)).toBeVisible();
    await expect.poll(() => statusAndGroupOf(server, onboarding.id)).toEqual(['started', SEARCH]);

    // From another column over a different group, a grouped ticket keeps its own group.
    await drag(
      page,
      rowOf(columns, onboarding.slug),
      group(columns, BOARD, 'not-started').locator('[data-component="list-header"]'),
    );
    await expect.poll(() => statusAndGroupOf(server, onboarding.id)).toEqual(['not_started', SEARCH]);
    await drag(page, rowOf(columns, onboarding.slug), startedColumn.locator(':scope > header'));
    await expect.poll(() => statusAndGroupOf(server, onboarding.id)).toEqual(['started', SEARCH]);

    // Dropped in another column outside a group, a grouped ticket keeps its group and changes status.
    await drag(page, rowOf(columns, onboarding.slug), columns.locator('[data-column-id="completed"] > header'));
    await expect.poll(() => statusAndGroupOf(server, onboarding.id)).toEqual(['completed', SEARCH]);
    await expect(group(columns, SEARCH, 'completed').locator('[data-ticket-slug]')).toHaveCount(1);

    // Dropped in its own column outside every group, it leaves the group.
    await drag(page, rowOf(columns, onboarding.slug), columns.locator('[data-column-id="completed"] > header'));
    await expect.poll(() => statusAndGroupOf(server, onboarding.id)).toEqual(['completed', null]);
    await expect(group(columns, SEARCH, 'completed')).toHaveCount(0);
  }, page);
});

// HS2-55RC78: a drop into a column changes the ticket's status; a drop into one of that column's
// groups right after it must not race that write. Here the server has applied the status change but
// its reply is held, which is the window the load-dependent flake of HS2-PRXD39 hit: the group write
// read the ticket's concurrency token before the status reply and was refused as stale.
test('HS2-55RC78 a group drop while the status drop is still answering keeps both changes @ci-webkit', async ({
  page,
}) => {
  test.setTimeout(120_000);
  await withServer(async (server, tickets) => {
    let releaseStatus!: () => void,
      holding = false;
    const statusReply = new Promise<void>((resolve) => {
      releaseStatus = resolve;
    });
    await open(page, server, {
      holdReply(method, _path, body) {
        if (holding || method !== 'PATCH' || !body.includes('"status"')) return undefined;
        holding = true;
        return statusReply;
      },
    });
    await showView(page, 'Columns View');
    const columns = board(page),
      onboarding = defined(tickets['Onboarding checklist copy review']),
      startedColumn = columns.locator('[data-column-id="started"]'),
      startedSearch = group(columns, SEARCH, 'started');
    await drag(page, rowOf(columns, onboarding.slug), startedColumn.locator(':scope > header'));
    // The server applied the status change; its reply is held before it reaches the page.
    await expect.poll(() => holding).toBe(true);
    await expect.poll(() => statusAndGroupOf(server, onboarding.id)).toEqual(['started', null]);
    await drag(page, rowOf(columns, onboarding.slug), startedSearch.locator('[data-component="list-header"]'));
    await expect(startedSearch.locator(`[data-ticket-slug="${onboarding.slug}"]`)).toBeVisible();
    releaseStatus();
    await expect.poll(() => statusAndGroupOf(server, onboarding.id)).toEqual(['started', SEARCH]);
    await expect(startedSearch.locator(`[data-ticket-slug="${onboarding.slug}"]`)).toBeVisible();
  }, page);
});

test('HS2-1BBXER keeps a column’s drop highlight while the pointer crosses its children @ci-webkit', async ({
  page,
}) => {
  test.setTimeout(120_000);
  await withServer(async (server, tickets) => {
    await open(page, server);
    await page.getByLabel('Columns View').click();
    const columns = board(page),
      onboarding = defined(tickets['Onboarding checklist copy review']),
      persist = defined(tickets['Persist column widths per view']),
      startedColumn = columns.locator('[data-column-id="started"]'),
      completedColumn = columns.locator('[data-column-id="completed"]'),
      header = group(columns, BOARD, 'started').locator('[data-component="list-header"]'),
      toggle = header.locator('[data-action="toggle-ticket-group"]'),
      center = async (target: Locator) => {
        const box = (await target.boundingBox())!;
        return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
      };
    await settle(page);
    // Every point is resolved before the drag, so the pointer moves only between them.
    const label = await center(toggle.getByText(BOARD, { exact: true })),
      toggleBox = (await toggle.boundingBox())!,
      columnHeader = await center(startedColumn.locator(':scope > header')),
      stops: readonly (readonly [string, { x: number; y: number }])[] = [
        ['group label', label],
        // The toggle's own padding, left of its label: the move HS2-HKXSB1 found clearing the column.
        ['toggle padding', { x: toggleBox.x + 2, y: toggleBox.y + toggleBox.height / 2 }],
        ['group label again', label],
        ['overflow button', await center(header.getByRole('button', { name: `${BOARD} Group Actions` }))],
        ['grouped row', await center(rowOf(startedColumn, persist.slug))],
        ['group label from a row', label],
        ['column header', columnHeader],
      ],
      outside = await center(completedColumn.locator(':scope > header'));
    // Count every time the started column loses its highlight.
    await startedColumn.evaluate((column) => {
      const record = window as unknown as { columnHighlightCleared: number };
      record.columnHighlightCleared = 0;
      new MutationObserver(() => {
        if ((column as HTMLElement).dataset.draggingTicket !== 'true') record.columnHighlightCleared += 1;
      }).observe(column, { attributes: true, attributeFilter: ['data-dragging-ticket'] });
    });
    const cleared = () =>
      page.evaluate(() => (window as unknown as { columnHighlightCleared: number }).columnHighlightCleared);

    const from = await center(rowOf(columns, onboarding.slug));
    await page.mouse.move(from.x, from.y);
    await page.mouse.down();
    await page.mouse.move(from.x + 12, from.y + 12, { steps: 4 });
    await page.mouse.move(columnHeader.x, columnHeader.y, { steps: 12 });
    await page.mouse.move(columnHeader.x + 2, columnHeader.y + 1);
    await expect(startedColumn).toHaveAttribute('data-dragging-ticket', 'true');
    // One step per stop: each move crosses straight onto the next child with no resting dragover after it.
    for (const [name, point] of stops) {
      await page.mouse.move(point.x, point.y);
      await expect(startedColumn, name).toHaveAttribute('data-dragging-ticket', 'true');
      expect(await cleared(), name).toBe(0);
    }
    await capture(page, 'drag-across-column-children-light-1440');

    // Leaving the column clears it, and the column now under the pointer takes the highlight.
    await page.mouse.move(outside.x, outside.y, { steps: 6 });
    await expect(startedColumn).not.toHaveAttribute('data-dragging-ticket', 'true');
    await expect(completedColumn).toHaveAttribute('data-dragging-ticket', 'true');

    // Back across the started column's children, a drop there clears every highlight.
    await page.mouse.move(columnHeader.x, columnHeader.y, { steps: 6 });
    await page.mouse.move(label.x, label.y);
    await expect(startedColumn).toHaveAttribute('data-dragging-ticket', 'true');
    await expect(completedColumn).not.toHaveAttribute('data-dragging-ticket', 'true');
    await page.mouse.up();
    await expect.poll(() => statusAndGroupOf(server, onboarding.id)).toEqual(['started', null]);
    await expect(columns.locator('[data-dragging-ticket="true"]')).toHaveCount(0);

    // Within its own column, entering a group hands the highlight to the group at once, and back
    // out on the column header the column takes it again.
    await settle(page);
    const search = group(columns, SEARCH, 'started'),
      searchLabel = await center(
        search.locator('[data-action="toggle-ticket-group"]').getByText(SEARCH, { exact: true }),
      ),
      own = await center(rowOf(startedColumn, onboarding.slug));
    await page.mouse.move(own.x, own.y);
    await page.mouse.down();
    await page.mouse.move(own.x + 12, own.y + 12, { steps: 4 });
    await page.mouse.move(columnHeader.x, columnHeader.y, { steps: 12 });
    await page.mouse.move(columnHeader.x + 2, columnHeader.y + 1);
    await expect(startedColumn).toHaveAttribute('data-dragging-ticket', 'true');
    await page.mouse.move(searchLabel.x, searchLabel.y);
    await expect(search).toHaveAttribute('data-drop-target', 'true');
    await expect(startedColumn).not.toHaveAttribute('data-dragging-ticket', 'true');
    await page.mouse.move(columnHeader.x, columnHeader.y);
    await expect(search).not.toHaveAttribute('data-drop-target', 'true');
    // The column marks itself on dragover, which a real pointer repeats while it rests.
    await page.mouse.move(columnHeader.x + 2, columnHeader.y + 1);
    await expect(startedColumn).toHaveAttribute('data-dragging-ticket', 'true');
    await page.mouse.move(searchLabel.x, searchLabel.y);
    await expect(search).toHaveAttribute('data-drop-target', 'true');
    await page.mouse.up();
    await expect.poll(() => statusAndGroupOf(server, onboarding.id)).toEqual(['started', SEARCH]);
    await expect(search).not.toHaveAttribute('data-drop-target', 'true');
    await expect(columns.locator('[data-dragging-ticket="true"]')).toHaveCount(0);
  }, page);
});

test('HS2-8CDFKR renames and ungroups a group from its header menu', async ({ page }) => {
  test.setTimeout(120_000);
  await withServer(async (server, tickets) => {
    await open(page, server);
    const view = list(page),
      boardId = (await groupIdOf(server, BOARD))!,
      menu = page.locator('[data-ticket-group-menu="true"]'),
      dialog = page.locator('[data-dialog-component="ticket-group-dialog"]');
    await group(view, BOARD).locator('[data-component="list-header"]').click({ button: 'right' });
    await expect(menu.getByRole('menuitem', { name: 'Rename Group…' })).toBeVisible();
    await expect(menu.getByRole('menuitem', { name: 'Ungroup' })).toBeVisible();
    // Only a duplicate name offers a merge (HS2-9KZSD4).
    await expect(menu.getByRole('menuitem', { name: 'Merge Duplicate Groups' })).toHaveCount(0);
    await capture(page, 'group-header-menu-light-1440');
    await menu.getByRole('menuitem', { name: 'Rename Group…' }).click();
    const field = dialog.getByLabel('Group Name'),
      rename = dialog.getByRole('button', { name: 'Rename' });
    await expect(field).toHaveValue(BOARD);
    await expect(rename).toBeEnabled();
    // Another group's name is refused; the group's own name in another casing is not.
    await field.fill('search SYNTAX');
    await expect(dialog.getByText('already exists')).toBeVisible();
    await expect(rename).toBeDisabled();
    await capture(page, 'rename-group-duplicate-light-1440');
    await field.fill('Board polish');
    await rename.click();
    await expect(dialog).toBeHidden();
    // A rename is a registry edit: the same id keeps its members and its header (HS2-9KZSD4).
    const polished = group(view, 'Board polish');
    await expect(polished.locator('[data-ticket-slug]')).toHaveCount(3);
    await expect(polished).toHaveAttribute('data-ticket-group', boardId);
    await expect(polished.getByRole('button', { name: 'Board polish, 3 tickets' })).toBeVisible();
    await expect(group(view, BOARD)).toHaveCount(0);
    // Server reads are polled: the header can show the new name before the registry write is read back
    // under load (HS2-ZNEJ9K).
    await expect
      .poll(() => groupCounts(server))
      .toEqual([
        ['Board polish', 3],
        [SEARCH, 2],
      ]);
    await expect.poll(() => groupIdOf(server, 'Board polish')).toBe(boardId);
    const boardTicket = Object.values(tickets).find((ticket) => ticket.group === boardId)!;
    await expect.poll(async () => (await server.request<FullTicket>(`/tickets/${boardTicket.id}`)).group).toBe(boardId);

    // The keyboard context-menu request opens the same menu.
    await group(view, SEARCH).locator('[data-action="toggle-ticket-group"]').focus();
    await group(view, SEARCH).locator('[data-action="toggle-ticket-group"]').dispatchEvent('contextmenu', {
      bubbles: true,
      cancelable: true,
      clientX: 0,
      clientY: 0,
    });
    await menu.getByRole('menuitem', { name: 'Ungroup' }).click();
    await expect(group(view, SEARCH)).toHaveCount(0);
    await expect(group(view, 'Board polish')).toBeVisible();
    await expect.poll(() => groupCounts(server)).toEqual([['Board polish', 3]]);
    await expect(view.locator('[data-ticket-slug]')).toHaveCount(SEEDS.length);
  }, page);
});

test('HS2-70JS8B shows a group renamed by another client without a reload', async ({ page }) => {
  test.setTimeout(120_000);
  await withServer(async (server) => {
    await open(page, server);
    const view = list(page),
      boardId = (await groupIdOf(server, BOARD))!;
    await expect(group(view, BOARD)).toBeVisible();
    let groupReads = 0;
    page.on('request', (request) => {
      if (request.method() === 'GET' && new URL(request.url()).pathname.endsWith('/groups')) groupReads += 1;
    });
    // Another client (here the API directly) renames the group; this page made no request.
    await server.request(`/checkouts/${server.checkoutId}/groups/rename`, 'POST', {
      group: boardId,
      to: 'Board polish',
    });
    // The registry change arrives on the change stream (long poll here) and the list rereads groups.
    await expect(group(view, 'Board polish')).toBeVisible({ timeout: 30_000 });
    await expect(group(view, 'Board polish')).toHaveAttribute('data-ticket-group', boardId);
    await expect(group(view, BOARD)).toHaveCount(0);
    expect(groupReads).toBeGreaterThan(0);
    await capture(page, 'hs2-70js8b-renamed-elsewhere-light-1440');
  }, page);
});

test('HS2-TRRA7H applies a group rename made before the tickets channel handshake, without the legacy stream', async ({
  page,
}) => {
  test.setTimeout(120_000);
  await withServer(async (server) => {
    const boardId = (await groupIdOf(server, BOARD))!;
    // The project reads its tickets and groups, then another client renames the group before the
    // tickets channel's first poll reaches the server. That handshake's change-ring watermark covers
    // the rename, which no later delivery carries: only the handshake-gap replay can bring it.
    let reachedHandshake!: () => void, releaseHandshake!: () => void;
    const reached = new Promise<void>((resolve) => (reachedHandshake = resolve)),
      released = new Promise<void>((resolve) => (releaseHandshake = resolve));
    let held = false;
    const channelRequests: string[] = [];
    page.on('request', (request) => {
      const url = new URL(request.url());
      if (url.pathname.includes('/ws/')) channelRequests.push(url.pathname);
    });
    await open(page, server, {
      legacyStream: false,
      holdRequest: (method, path) => {
        if (held || method !== 'GET' || path !== '/rt/tickets/poll') return undefined;
        held = true;
        reachedHandshake();
        return released;
      },
    });
    const view = list(page);
    await expect(group(view, BOARD)).toBeVisible();
    await reached;
    let groupReads = 0;
    page.on('request', (request) => {
      if (request.method() === 'GET' && new URL(request.url()).pathname.endsWith('/groups')) groupReads += 1;
    });
    await server.request(`/checkouts/${server.checkoutId}/groups/rename`, 'POST', {
      group: boardId,
      to: 'Board polish',
    });
    releaseHandshake();
    await expect(group(view, 'Board polish')).toBeVisible({ timeout: 30_000 });
    await expect(group(view, 'Board polish')).toHaveAttribute('data-ticket-group', boardId);
    await expect(group(view, BOARD)).toHaveCount(0);
    expect(groupReads).toBe(1);
    // Only the channels carried it: the page opened no legacy change stream.
    expect(channelRequests).toEqual([]);
  }, page);
});

test('HS2-EYEGDQ selects all of a group’s tickets in the list or one column from its header menu', async ({ page }) => {
  test.setTimeout(180_000);
  await withServer(async (server) => {
    await open(page, server);
    const view = list(page),
      menu = page.locator('[data-ticket-group-menu="true"]'),
      selectedIn = (scope: Locator) =>
        scope
          .locator('[data-row-selected="true"]')
          .evaluateAll((rows) =>
            rows.map((row) => row.querySelector<HTMLElement>('[data-ticket-slug]')?.dataset.ticketSlug),
          ),
      boardGroup = group(view, BOARD);
    // List view: every member of the group, in drawn order, and nothing outside it.
    await boardGroup.locator('[data-component="list-header"]').click({ button: 'right' });
    const item = menu.getByRole('menuitem', { name: 'Select All in Group' });
    await expect(item).toBeVisible();
    for (const width of [1440, 760]) {
      await page.setViewportSize({ width, height: 900 });
      await settle(page);
      await expect(item).toBeInViewport();
      await capture(page, `select-all-in-group-menu-light-${width}`);
    }
    await page.setViewportSize({ width: 1440, height: 900 });
    await item.click();
    await expect(menu).toHaveCount(0);
    const members = await slugsIn(boardGroup);
    expect(members).toHaveLength(3);
    await expect.poll(() => selectedIn(view)).toEqual(members);
    await capture(page, 'select-all-in-group-list-light-1440');

    // A collapsed group stays collapsed and its hidden members are selected in place (HS2-3GHMPB),
    // as a column Select All takes them (HS2-3SJ5G8).
    await group(view, SEARCH).locator('[data-action="toggle-ticket-group"]').click();
    await expect(group(view, SEARCH).locator('[data-ticket-slug]')).toHaveCount(0);
    await group(view, SEARCH).locator('[data-component="list-header"]').click({ button: 'right' });
    await menu.getByRole('menuitem', { name: 'Select All in Group' }).click();
    await expect(group(view, SEARCH).locator('[data-action="toggle-ticket-group"]')).toHaveAttribute(
      'aria-expanded',
      'false',
    );
    await expect(page.locator('#app-right-rail')).toContainText('2 items selected');
    await expect.poll(() => selectedIn(view)).toEqual([]);
    await group(view, SEARCH).locator('[data-action="toggle-ticket-group"]').click();
    const searchMembers = await slugsIn(group(view, SEARCH));
    expect(searchMembers).toHaveLength(2);
    await expect.poll(() => selectedIn(view)).toEqual(searchMembers);

    // Column view: only that column's share of the group.
    await showView(page, 'Columns View');
    const columns = board(page),
      started = group(columns, BOARD, 'started');
    await expect(started.locator('[data-ticket-slug]')).toHaveCount(2);
    await started.locator('[data-component="list-header"]').click({ button: 'right' });
    await menu.getByRole('menuitem', { name: 'Select All in Group' }).click();
    const startedMembers = await slugsIn(started);
    await expect.poll(() => selectedIn(columns)).toEqual(startedMembers);
    await capture(page, 'select-all-in-group-column-light-1440');

    // A group with one ticket in a column is an ordinary single selection.
    const notStarted = group(columns, BOARD, 'not-started');
    await notStarted.locator('[data-component="list-header"]').click({ button: 'right' });
    await menu.getByRole('menuitem', { name: 'Select All in Group' }).click();
    await expect.poll(() => selectedIn(columns)).toEqual(await slugsIn(notStarted));
  }, page);
});

/**
 * Click a group's frame: a point inside the group's lowered panel that is no ticket row and no control,
 * found from the rendered page rather than a guessed offset (HS2-3GHMPB).
 */
async function clickFrame(target: Locator, modifiers: ('Shift' | 'Meta' | 'Control')[] = []) {
  const point = await target.evaluate((frame) => {
    const box = frame.getBoundingClientRect();
    for (const [x, y] of [
      [box.left + 3, box.bottom - 3],
      [box.right - 3, box.bottom - 3],
      [box.left + 3, box.top + 3],
      [box.right - 3, box.top + 3],
    ]) {
      const hit = document.elementFromPoint(x!, y!);
      if (
        hit &&
        hit.closest('[data-component="ticket-group"]') === frame &&
        !hit.closest('[data-action], button, a, input, [role="button"]')
      )
        return { x: x! - box.left, y: y! - box.top };
    }
    return undefined;
  });
  expect(point, 'a frame point outside rows and controls').toBeDefined();
  await target.click({ position: point!, modifiers });
}

test('HS2-3GHMPB selects a group from its frame, with Cmd/Ctrl toggle and Shift range, collapsed included', async ({
  page,
}) => {
  test.setTimeout(180_000);
  await withServer(async (server, tickets) => {
    await open(page, server);
    const view = list(page),
      inspector = page.locator('#app-right-rail'),
      selectedIn = (scope: Locator) =>
        scope
          .locator('[data-row-selected="true"]')
          .evaluateAll((rows) =>
            rows.map((row) => row.querySelector<HTMLElement>('[data-ticket-slug]')?.dataset.ticketSlug),
          ),
      boardGroup = group(view, BOARD),
      searchGroup = group(view, SEARCH);
    const boardMembers = await slugsIn(boardGroup),
      searchMembers = await slugsIn(searchGroup);
    expect(boardMembers).toHaveLength(3);

    // No modifier: exactly the group's members, nothing else, and the group keeps its state.
    await rowOf(view, defined(tickets['Terminal drawer remembers last tab']).slug).click();
    await clickFrame(boardGroup);
    await expect.poll(() => selectedIn(view)).toEqual(boardMembers);
    await expect(boardGroup.locator('[data-action="toggle-ticket-group"]')).toHaveAttribute('aria-expanded', 'true');
    await capture(page, 'hs2-3ghmpb-frame-select-list-light-1440');

    // Cmd/Ctrl adds another group, then removes it again; the first group stays selected.
    await clickFrame(searchGroup, [await appCommandModifier(page)]);
    await expect.poll(async () => (await selectedIn(view)).sort()).toEqual([...boardMembers, ...searchMembers].sort());
    await clickFrame(searchGroup, [await appCommandModifier(page)]);
    await expect.poll(() => selectedIn(view)).toEqual(boardMembers);

    // Shift extends from the anchor (a plain row click) through the group's members, in drawn order.
    const drawn = await slugsIn(view),
      anchor = defined(tickets['Terminal drawer remembers last tab']).slug;
    await rowOf(view, anchor).click();
    await clickFrame(searchGroup, ['Shift']);
    const positions = [anchor, ...searchMembers].map((slug) => drawn.indexOf(slug));
    const expected = drawn.slice(Math.min(...positions), Math.max(...positions) + 1);
    await expect.poll(async () => (await selectedIn(view)).sort()).toEqual([...expected].sort());

    // A collapsed group is selected in place: it stays collapsed and its hidden members count.
    await searchGroup.locator('[data-action="toggle-ticket-group"]').click();
    await expect(searchGroup.locator('[data-ticket-slug]')).toHaveCount(0);
    await clickFrame(searchGroup);
    await expect(inspector).toContainText('2 items selected');
    await expect(searchGroup.locator('[data-action="toggle-ticket-group"]')).toHaveAttribute('aria-expanded', 'false');
    await capture(page, 'hs2-3ghmpb-frame-select-collapsed-light-1440');
    await searchGroup.locator('[data-action="toggle-ticket-group"]').click();
    await expect.poll(() => selectedIn(view)).toEqual(searchMembers);

    // Clicking the header label still toggles and does not select; the overflow still opens the menu.
    await rowOf(view, anchor).click();
    await boardGroup.locator('[data-action="toggle-ticket-group"]').click();
    await expect(boardGroup.locator('[data-action="toggle-ticket-group"]')).toHaveAttribute('aria-expanded', 'false');
    await expect.poll(() => selectedIn(view)).toEqual([anchor]);
    await boardGroup.locator('[data-action="toggle-ticket-group"]').click();

    // Phone width: the same frame selection in the list.
    await page.setViewportSize({ width: 390, height: 844 });
    await settle(page);
    await clickFrame(boardGroup);
    await expect.poll(() => selectedIn(view)).toEqual(boardMembers);
    await capture(page, 'hs2-3ghmpb-frame-select-list-light-390');
    await page.setViewportSize({ width: 1440, height: 900 });
    await settle(page);

    // A board column: only that column's share of the group.
    await showView(page, 'Columns View');
    const columns = board(page),
      started = group(columns, BOARD, 'started');
    await expect(started.locator('[data-ticket-slug]')).toHaveCount(2);
    await clickFrame(started);
    await expect.poll(() => selectedIn(columns)).toEqual(await slugsIn(started));
    await capture(page, 'hs2-3ghmpb-frame-select-column-light-1440');
  }, page);
});

test('HS2-CZ3723 paints group selection while leaving selected ticket options accessible', async ({
  page,
  browserName,
}) => {
  test.setTimeout(180_000);
  await withServer(async (server, tickets) => {
    await open(page, server);
    const view = list(page),
      frame = group(view, SEARCH),
      panel = frame.locator('[data-component="sunken-panel"]'),
      toggle = frame.getByRole('button', { name: /Search syntax, 2 tickets/ }),
      member = rowOf(frame, defined(tickets['Search parser accepts quoted field values']).slug);

    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      // Selecting one row paints that row until the containing group is collapsed.
      await member.click();
      await expect(frame).toHaveAccessibleDescription('1 of 2 tickets selected');
      await expect(frame.getByRole('option', { selected: true })).toHaveCount(1);
      await expect(member).toHaveAttribute('data-selected', 'true');
      await expect(member).not.toHaveAttribute('data-selection-presentation', 'group');
      await expect(panel).not.toHaveAttribute('data-selection', /.+/);
      await toggle.click();
      await expect(toggle).toHaveAttribute('aria-expanded', 'false');
      await expect(frame.getByRole('option')).toHaveCount(0);
      // Keep the frame in view after each resize, allowing for subpixel scroll rounding.
      for (const width of [1440, 1100, 390, 1440]) {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
        await settle(page);
        await expect(frame).toHaveAccessibleDescription('1 of 2 tickets selected');
        await expect(panel).toHaveAttribute('data-selection', 'some');
        expect(await panel.evaluate((node) => getComputedStyle(node, '::before').borderTopStyle)).toBe('dashed');
        await frame.scrollIntoViewIfNeeded();
        await expect(frame).toBeInViewport({ ratio: 0.995 });
        await capture(page, `hs2-cz3723-${browserName}-partial-${scheme}-${width}`);
      }

      // Selecting the collapsed frame also counts all of its hidden members.
      await clickFrame(frame);
      await expect(toggle).toHaveAttribute('aria-expanded', 'false');
      await expect(frame).toHaveAccessibleDescription('All tickets selected');
      await expect(panel).toHaveAttribute('data-selection', 'all');
      expect(await panel.evaluate((node) => getComputedStyle(node, '::before').borderTopStyle)).toBe('solid');
      await toggle.press('Enter');
      await expect(toggle).toHaveAttribute('aria-expanded', 'true');
      await expect(frame.getByRole('option', { selected: true })).toHaveCount(2);
      await expect(frame.locator('[data-selection-presentation="group"][aria-selected="true"]')).toHaveCount(2);
      await frame.scrollIntoViewIfNeeded();
      await expect(frame).toBeInViewport({ ratio: 0.995 });
      await capture(page, `hs2-cz3723-${browserName}-full-list-${scheme}-1440`);
    }

    await showView(page, 'Columns View');
    const columns = board(page),
      started = group(columns, BOARD, 'started'),
      notStarted = group(columns, BOARD, 'not-started');
    await expect(started.getByRole('option')).toHaveCount(2);
    await clickFrame(started);
    await expect(started).toHaveAccessibleDescription('All tickets selected');
    await expect(started.locator('[data-component="sunken-panel"]')).toHaveAttribute('data-selection', 'all');
    await expect(started.getByRole('option', { selected: true })).toHaveCount(2);
    await expect(started.locator('[data-selection-presentation="group"][aria-selected="true"]')).toHaveCount(2);
    await expect(notStarted.getByRole('option', { selected: true })).toHaveCount(0);
    await expect(notStarted.locator('[data-component="sunken-panel"]')).not.toHaveAttribute('data-selection', /.+/);
    await capture(page, `hs2-cz3723-${browserName}-full-board-dark-1440`);
  }, page);
});

test('HS2-XX6HHA a Shift range across a collapsed group takes its hidden members, in the list and a column', async ({
  page,
}) => {
  test.setTimeout(180_000);
  await withServer(async (server, tickets) => {
    await open(page, server);
    const view = list(page),
      inspector = page.locator('#app-right-rail'),
      searchGroup = group(view, SEARCH),
      toggleSearch = searchGroup.locator('[data-action="toggle-ticket-group"]');
    const searchMembers = await slugsIn(searchGroup);
    expect(searchMembers).toHaveLength(2);
    // The list draws Onboarding, then the Search group, then Group headers and Terminal drawer.
    await toggleSearch.click();
    await expect(searchGroup.locator('[data-ticket-slug]')).toHaveCount(0);
    const from = defined(tickets['Onboarding checklist copy review']).slug,
      to = defined(tickets['Terminal drawer remembers last tab']).slug;
    // HS2-EH1Y35: collapsing the group slides every row below it up (ticket motion). A row is held at
    // its first keyframe until its animation starts, so a click can aim at `to` there and land in the
    // space it has just left. Click once the rows are at rest.
    await settle(page);
    await rowOf(view, from).click();
    await rowOf(view, to).click({ modifiers: ['Shift'] });
    // Three drawn rows plus the two hidden members.
    await expect(inspector).toContainText('5 items selected');
    await capture(page, 'hs2-xx6hha-range-collapsed-list-light-1440');
    await toggleSearch.click();
    const selected = await view
      .locator('[data-row-selected="true"] [data-ticket-slug]')
      .evaluateAll((rows) => rows.map((row) => (row as HTMLElement).dataset.ticketSlug));
    expect(selected).toEqual(expect.arrayContaining([from, ...searchMembers, to]));
    expect(selected).toHaveLength(5);

    // The keyboard range does the same: Shift+Down from the row above the collapsed group.
    await toggleSearch.click();
    await settle(page);
    await rowOf(view, from).click();
    await page.keyboard.press('Shift+ArrowDown');
    await expect(inspector).toContainText('4 items selected');

    // A board column: a range across the collapsed group's share of that column.
    await showView(page, 'Columns View');
    const columns = board(page),
      notStarted = columns.locator('[data-column-id="not-started"]');
    await expect(group(columns, SEARCH, 'not-started').locator('[data-ticket-slug]')).toHaveCount(0);
    const expected = await notStarted.evaluate((column) => {
      const entries = [
        ...column.querySelectorAll('[data-action="select-ticket-row"], [data-ticket-group-hidden-keys]'),
      ];
      const order = entries.flatMap((entry) =>
        entry.matches('[data-action="select-ticket-row"]')
          ? [(entry as HTMLElement).dataset.ticketKey!]
          : (JSON.parse(entry.getAttribute('data-ticket-group-hidden-keys') ?? '[]') as string[]),
      );
      // Order is by selection key (HS2-0SB96H); the rows are clicked by slug.
      const rows = [...column.querySelectorAll<HTMLElement>('[data-action="select-ticket-row"]')],
        firstRow = rows[0]!,
        lastRow = rows.at(-1)!;
      return {
        first: firstRow.dataset.ticketSlug!,
        last: lastRow.dataset.ticketSlug!,
        count: order.indexOf(lastRow.dataset.ticketKey!) - order.indexOf(firstRow.dataset.ticketKey!) + 1,
        hidden: order.length - rows.length,
      };
    });
    expect(expected.hidden).toBeGreaterThan(0);
    await settle(page);
    await rowOf(notStarted, expected.first).click();
    await rowOf(notStarted, expected.last).click({ modifiers: ['Shift'] });
    await expect(inspector).toContainText(`${expected.count} items selected`);
    await capture(page, 'hs2-xx6hha-range-collapsed-column-light-1440');
  }, page);
});

test('HS2-3SJ5G8 a column header’s Select All and ⌘A include tickets in collapsed groups', async ({ page }) => {
  test.setTimeout(180_000);
  await withServer(async (server, tickets) => {
    await open(page, server);
    await showView(page, 'Columns View');
    const columns = board(page),
      inspector = page.locator('#app-right-rail'),
      notStarted = columns.locator('[data-column-id="not-started"]'),
      started = columns.locator('[data-column-id="started"]'),
      selectedIn = (scope: Locator) =>
        scope
          .locator('[data-row-selected="true"]')
          .evaluateAll((rows) =>
            rows.map((row) => row.querySelector<HTMLElement>('[data-ticket-slug]')?.dataset.ticketSlug),
          ),
      slugOf = (title: string) => defined(tickets[title]).slug,
      toggle = (column: string, name: string) =>
        group(columns, name, column).locator('[data-action="toggle-ticket-group"]'),
      notStartedSlugs = SEEDS.filter((item) => !item.status).map((item) => slugOf(item.title)),
      hiddenSearch = slugOf('Document group: search syntax');

    // Collapse the search group (it collapses in every column); its Not Started member draws no row.
    await toggle('not-started', SEARCH).click();
    await expect(toggle('not-started', SEARCH)).toHaveAttribute('aria-expanded', 'false');
    await expect(rowOf(notStarted, hiddenSearch)).toHaveCount(0);
    await expect(notStarted.locator('[data-ticket-slug]')).toHaveCount(notStartedSlugs.length - 1);

    // Select All takes every ticket in the column, the hidden one included, and the count says so.
    await notStarted.getByRole('button', { name: 'Select all Not Started tickets' }).click();
    await expect(inspector).toContainText(`${notStartedSlugs.length} items selected`);
    await expect.poll(async () => (await selectedIn(notStarted)).length).toBe(notStartedSlugs.length - 1);
    await expect.poll(() => selectedIn(started)).toEqual([]);
    for (const width of [1440, 1100, 760, 1440]) {
      await page.setViewportSize({ width, height: 900 });
      await settle(page);
      await capture(page, `hs2-3sj5g8-column-select-all-collapsed-light-${width}`);
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await settle(page);
    await capture(page, 'hs2-3sj5g8-column-select-all-collapsed-dark-1440');
    await page.emulateMedia({ colorScheme: 'light' });

    // Expanding the group shows its member already selected, and the selection is unchanged.
    await toggle('not-started', SEARCH).click();
    await expect(rowOf(notStarted, hiddenSearch)).toHaveCount(1);
    await expect.poll(async () => [...(await selectedIn(notStarted))].sort()).toEqual([...notStartedSlugs].sort());
    await expect(inspector).toContainText(`${notStartedSlugs.length} items selected`);
    await capture(page, 'hs2-3sj5g8-column-select-all-expanded-light-1440');

    // An all-collapsed column: every member is selected though no row is drawn, and a bulk action
    // reaches the hidden tickets.
    await toggle('started', BOARD).click();
    await toggle('started', SEARCH).click();
    await expect(started.locator('[data-ticket-slug]')).toHaveCount(0);
    await started.getByRole('button', { name: 'Select all Started tickets' }).click();
    await expect(inspector).toContainText('3 items selected');
    await expect.poll(() => selectedIn(notStarted)).toEqual([]);
    // Change Priority from a visible row's menu after adding it with ⌘-click, so the hidden three get it too.
    const visible = rowOf(notStarted, slugOf('Terminal drawer remembers last tab'));
    await visible.click({ modifiers: [process.platform === 'darwin' ? 'Meta' : 'Control'] });
    await expect(inspector).toContainText('4 items selected');
    await visible.click({ button: 'right' });
    const menu = page.locator('[data-context-menu="ticket"]');
    await menu.locator('.kui-popup-menu__item', { hasText: 'Change priority' }).hover();
    await menu.locator('[data-context-field="priority"][data-context-value="high"]').click();
    const startedTitles = SEEDS.filter((item) => item.status === 'started').map((item) => item.title);
    for (const title of [...startedTitles, 'Terminal drawer remembers last tab'])
      await expect
        .poll(async () => (await server.request<FullTicket>(`/tickets/${defined(tickets[title]).id}`)).priority)
        .toBe('high');
    // A plain click deselects everything else, hidden tickets included.
    await visible.click();
    await expect.poll(() => selectedIn(notStarted)).toEqual([slugOf('Terminal drawer remembers last tab')]);
    await toggle('started', BOARD).click();
    await toggle('started', SEARCH).click();
    await expect(started.locator('[data-ticket-slug]')).toHaveCount(3);
    await expect.poll(() => selectedIn(started)).toEqual([]);

    // ⌘A in the list view takes a collapsed group's members too.
    await showView(page, 'List View');
    const view = list(page),
      listed = (await slugsIn(view)).length;
    await group(view, BOARD).locator('[data-action="toggle-ticket-group"]').click();
    await expect(group(view, BOARD).locator('[data-ticket-slug]')).toHaveCount(0);
    await rowOf(view, slugOf('Terminal drawer remembers last tab')).click();
    await page.keyboard.press(process.platform === 'darwin' ? 'Meta+a' : 'Control+a');
    await expect(inspector).toContainText(`${listed} items selected`);
    await capture(page, 'hs2-3sj5g8-list-select-all-collapsed-light-1440');
    await group(view, BOARD).locator('[data-action="toggle-ticket-group"]').click();
    await expect.poll(async () => (await selectedIn(view)).length).toBe(listed);
  }, page);
});

test('HS2-HKXSB1 opens the group menu from the header overflow button without toggling, in the list and columns', async ({
  page,
  browserName,
}) => {
  // HS2-PS318D: WebKit on macOS moves Tab focus between buttons only with Option held.
  const tab = browserName === 'webkit' ? 'Alt+Tab' : 'Tab';
  test.setTimeout(180_000);
  await withServer(async (server) => {
    await open(page, server);
    const menu = page.locator('[data-ticket-group-menu="true"]'),
      selectedIn = (scope: Locator) =>
        scope
          .locator('[data-row-selected="true"]')
          .evaluateAll((rows) =>
            rows.map((row) => row.querySelector<HTMLElement>('[data-ticket-slug]')?.dataset.ticketSlug),
          );
    /** Exercise one group container's overflow button, keyboard route, and context menu. */
    const exercise = async (container: Locator, view: Locator, label: string) => {
      const toggle = container.locator('[data-action="toggle-ticket-group"]'),
        overflow = container.getByRole('button', { name: `${BOARD} Group Actions` }),
        members = await slugsIn(container);
      await expect(overflow).toHaveAttribute('data-action', 'open-ticket-group-menu');
      await expect(overflow).toHaveAttribute('aria-haspopup', 'menu');
      // One trailing button, outside the disclosure toggle and after it.
      expect(await overflow.evaluate((node) => node.closest('[data-action="toggle-ticket-group"]'))).toBeNull();
      const [toggleBox, overflowBox] = [(await toggle.boundingBox())!, (await overflow.boundingBox())!];
      expect(overflowBox.x, `${label} overflow trails the toggle`).toBeGreaterThanOrEqual(
        toggleBox.x + toggleBox.width - 1,
      );

      // A pointer click opens the group menu and leaves the group expanded.
      await overflow.click();
      await expect(menu.getByRole('menuitem', { name: 'Rename Group…' })).toBeVisible();
      await expect(menu.getByRole('menuitem', { name: 'Select All in Group' })).toBeInViewport();
      await expect(toggle).toHaveAttribute('aria-expanded', 'true');
      await expect(container.locator('[data-ticket-slug]')).toHaveCount(members.length);
      await capture(page, `group-overflow-menu-${label}-light-1440`);
      await page.keyboard.press('Escape');
      await expect(menu).toHaveCount(0);
      await expect(toggle).toHaveAttribute('aria-expanded', 'true');

      // The keyboard reaches the button as its own stop after the toggle, and opens the same menu.
      await toggle.focus();
      await page.keyboard.press(tab);
      await expect(overflow).toBeFocused();
      await page.keyboard.press('Enter');
      const selectAll = menu.getByRole('menuitem', { name: 'Select All in Group' });
      await expect(selectAll).toBeVisible();
      await expect(toggle).toHaveAttribute('aria-expanded', 'true');
      // Escape closes it and gives focus back to the button, which opens it again.
      await page.keyboard.press('Escape');
      await expect(menu).toHaveCount(0);
      await expect(overflow).toBeFocused();
      await page.keyboard.press('Enter');
      await expect(selectAll).toBeVisible();
      // Its commands act on the container it was opened from.
      await selectAll.click();
      await expect(menu).toHaveCount(0);
      await expect.poll(() => selectedIn(view)).toEqual(members);

      // The context menu remains a route to the same commands.
      await container.locator('[data-component="list-header"]').click({ button: 'right' });
      await expect(menu.getByRole('menuitem', { name: 'Ungroup' })).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(menu).toHaveCount(0);

      // A collapsed group keeps its overflow button, and opening it does not expand the group.
      await toggle.click();
      await expect(toggle).toHaveAttribute('aria-expanded', 'false');
      await overflow.click();
      await expect(menu.getByRole('menuitem', { name: 'Rename Group…' })).toBeVisible();
      await expect(toggle).toHaveAttribute('aria-expanded', 'false');
      await page.keyboard.press('Escape');
      await toggle.click();
      await expect(toggle).toHaveAttribute('aria-expanded', 'true');
    };

    await exercise(group(list(page), BOARD), list(page), 'list');
    await showView(page, 'Columns View');
    await expect(group(board(page), BOARD, 'started').locator('[data-ticket-slug]')).toHaveCount(2);
    await exercise(group(board(page), BOARD, 'started'), board(page), 'column');
  }, page);
});

test('HS2-52JZA3 anchors the group menu below its overflow button, above it only near the bottom', async ({ page }) => {
  test.setTimeout(180_000);
  await withServer(async (server) => {
    await open(page, server);
    const overflow = group(list(page), BOARD).getByRole('button', { name: `${BOARD} Group Actions` }),
      menu = page.locator('[data-ticket-group-menu="true"]').getByRole('menu'),
      browser = page.context().browser()?.browserType().name() ?? 'browser';
    let menuHeight = 0;
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const width of [1440, 1024, 390]) {
        for (const viewport of ['tall', 'short'] as const) {
          // A tall viewport leaves room below the button; a short one ends less than the menu's height
          // under it.
          await page.setViewportSize({ width, height: 900 });
          await settle(page);
          await overflow.evaluate((node) => {
            node.scrollIntoView({ block: 'start' });
          });
          if (viewport === 'short') {
            const box = (await overflow.boundingBox())!;
            await page.setViewportSize({
              width,
              height: Math.round(box.y + box.height + Math.min(96, menuHeight - 24)),
            });
            await settle(page);
            await overflow.evaluate((node) => {
              node.scrollIntoView({ block: 'nearest' });
            });
          }
          await settle(page);
          const opener = (await overflow.boundingBox())!,
            height = page.viewportSize()!.height,
            center = { x: opener.x + opener.width / 2, y: opener.y + opener.height / 2 };
          // Press it where it is: an actionability scroll would move it away from the edge.
          expect(
            await overflow.evaluate(
              (node, point) => node.contains(document.elementFromPoint(point.x, point.y)),
              center,
            ),
            `${scheme} ${width}px ${viewport} viewport: the button is uncovered`,
          ).toBe(true);
          await page.mouse.click(center.x, center.y);
          await expect(menu).toBeVisible();
          await expect(menu).toBeInViewport({ ratio: 1 });
          await settle(page);
          const box = (await menu.boundingBox())!,
            label = `${scheme} ${width}px ${viewport} viewport`,
            roomBelow = height - (opener.y + opener.height);
          if (viewport === 'tall') {
            // Below first: the menu's top edge meets the button's bottom edge.
            expect(roomBelow, `${label}: room below`).toBeGreaterThanOrEqual(box.height);
            expect(Math.abs(box.y - (opener.y + opener.height)), `${label}: below the button`).toBeLessThanOrEqual(2);
            menuHeight = box.height;
          } else {
            // No room below: Kerf flips it above, its bottom edge meeting the button's top edge.
            expect(roomBelow, `${label}: no room below`).toBeLessThan(box.height);
            expect(Math.abs(opener.y - (box.y + box.height)), `${label}: above the button`).toBeLessThanOrEqual(2);
          }
          // Its trailing edge lines up with the button's unless the viewport edge shifts it inward.
          if (opener.x + opener.width - box.width >= 10)
            expect(
              Math.abs(box.x + box.width - (opener.x + opener.width)),
              `${label}: trailing edges`,
            ).toBeLessThanOrEqual(2);
          await page.screenshot({
            path: join(captures, `hs2-52jza3-group-menu-${browser}-${viewport}-${width}-${scheme}.png`),
            animations: 'disabled',
          });
          await page.keyboard.press('Escape');
          await expect(menu).toBeHidden();
        }
      }
    }
    await page.emulateMedia({ colorScheme: 'light' });
  }, page);
});

test('HS2-0267SC keeps the phone list still when a render lands as the group menu opens @ci-webkit', async ({
  page,
}) => {
  test.setTimeout(120_000);
  await withServer(async (server) => {
    await open(page, server);
    const overflow = group(list(page), BOARD).getByRole('button', { name: `${BOARD} Group Actions` }),
      menu = page.locator('[data-ticket-group-menu="true"]').getByRole('menu'),
      workspace = page.locator('[data-ticket-scroll-owner="workspace"]');
    await page.setViewportSize({ width: 390, height: 900 });
    await settle(page);
    // Scrolled so the restore corner's clearance at the list's end is part of the scroll range.
    await overflow.evaluate((node) => {
      node.scrollIntoView({ block: 'start' });
    });
    await settle(page);
    for (const attempt of [1, 2]) {
      const before = await workspace.evaluate((node) => node.scrollTop);
      expect(before, `attempt ${attempt}: the list is scrolled`).toBeGreaterThan(0);
      // A render that re-diffs the Workbench, such as a live update, drops the runtime clearance Kerf
      // publishes on its main region until the next frame (KF-DS79PK). Land one in the opening click's
      // render and lay out at once, as the menu's focus does: the browser clamps the list's offset.
      await page.evaluate(() => {
        document.addEventListener(
          'click',
          () => {
            queueMicrotask(() => {
              const main = document.querySelector<HTMLElement>('[data-workbench-main]'),
                owner = document.querySelector<HTMLElement>('[data-ticket-scroll-owner="workspace"]');
              main?.removeAttribute('style');
              if (owner) Reflect.get(owner, 'scrollHeight');
            });
          },
          { capture: true, once: true },
        );
      });
      const opener = (await overflow.boundingBox())!;
      await page.mouse.click(opener.x + opener.width / 2, opener.y + opener.height / 2);
      await expect(menu).toBeVisible();
      await settle(page);
      // The list did not move under the person, and the menu still meets its button.
      expect(await workspace.evaluate((node) => node.scrollTop), `attempt ${attempt}: list offset`).toBe(before);
      const button = (await overflow.boundingBox())!,
        box = (await menu.boundingBox())!;
      expect(Math.abs(button.y - opener.y), `attempt ${attempt}: the button stayed`).toBeLessThanOrEqual(1);
      expect(Math.abs(box.y - (button.y + button.height)), `attempt ${attempt}: below the button`).toBeLessThanOrEqual(
        2,
      );
      await page.keyboard.press('Escape');
      await expect(menu).toBeHidden();
      await settle(page);
      // HS2-M8K44J: closing the menu leaves the list where it was. WebKit once lost the offset when the
      // close render moved the keyed work area (KF-N0WRW8) or refocused the button (KF-VFJ5FZ).
      expect(await workspace.evaluate((node) => node.scrollTop), `attempt ${attempt}: list offset after Escape`).toBe(
        before,
      );
      // The person's own scroll still wins: the guard never pulls the list back after input.
      const placed = await workspace.evaluate((node) => node.scrollTop);
      await workspace.hover();
      // HS2-K78T73: A wheel can move the native scroll owner over several frames.
      // Capture the offset when the browser ends that wheel scroll, before checking that it stays put.
      const completedScroll = await workspace.evaluateHandle((node) => {
        const state = { top: null as number | null };
        node.addEventListener(
          'wheel',
          () => {
            node.addEventListener(
              'scrollend',
              () => {
                state.top = node.scrollTop;
              },
              { once: true },
            );
          },
          { once: true, passive: true },
        );
        return state;
      });
      await page.mouse.wheel(0, -40);
      const completedOffset = () => completedScroll.evaluate(({ top }) => top);
      await expect.poll(completedOffset).not.toBeNull();
      const scrolled = await completedOffset();
      await completedScroll.dispose();
      expect(scrolled, `attempt ${attempt}: the wheel scroll moved`).toBeLessThan(placed);
      await settle(page);
      expect(await workspace.evaluate((node) => node.scrollTop), `attempt ${attempt}: the wheel scroll stays`).toBe(
        scrolled,
      );
      await overflow.evaluate((node) => {
        node.scrollIntoView({ block: 'start' });
      });
      await settle(page);
    }
  }, page);
});

test('HS2-44W3TP searches by group and keeps results grouped', async ({ page }) => {
  test.setTimeout(120_000);
  await withServer(async (server, tickets) => {
    await open(page, server);
    const view = list(page);
    await page.getByRole('button', { name: 'Search tickets' }).click();
    const search = page.getByRole('searchbox', { name: 'Search tickets' });
    // `group:` completes existing group names.
    await search.pressSequentially('group:');
    const suggestion = page.locator('[data-search-field-suggestion]').filter({ hasText: BOARD });
    await expect(suggestion).toBeVisible();
    await suggestion.click();
    const boardId = await groupIdOf(server, BOARD),
      searchId = await groupIdOf(server, SEARCH);
    const boardSlugs = Object.values(tickets)
      .filter((ticket) => ticket.group === boardId)
      .map((ticket) => ticket.slug)
      .sort();
    await expect.poll(async () => (await slugsIn(view)).sort()).toEqual(boardSlugs);
    // The matching tickets stay inside their group container.
    await expect(group(view, BOARD).locator('[data-ticket-slug]')).toHaveCount(3);
    await capture(page, 'search-group-filter-light-1440');

    const run = async (query: string) => {
      await page.getByRole('button', { name: 'Clear search' }).click();
      await search.pressSequentially(query);
      await search.press('Enter');
    };
    const expectSlugs = (expected: FullTicket[]) =>
      expect.poll(async () => (await slugsIn(view)).sort()).toEqual(expected.map((ticket) => ticket.slug).sort());
    const all = Object.values(tickets);
    await run('group:"search syntax"');
    await expectSlugs(all.filter((ticket) => ticket.group === searchId));
    // A group id is also a search term (HS2-9KZSD4).
    await run(`group:${searchId}`);
    await expectSlugs(all.filter((ticket) => ticket.group === searchId));
    await run('has:group');
    await expectSlugs(all.filter((ticket) => ticket.group));
    await run('NOT has:group');
    await expectSlugs(all.filter((ticket) => !ticket.group));
    await expect(view.locator('[data-component="ticket-group"]')).toHaveCount(0);
    await run('group:"Search syntax" OR group:"board drag & drop"');
    await expectSlugs(all.filter((ticket) => ticket.group));
    await run('group:missing');
    await expect(view.locator('[data-ticket-slug]')).toHaveCount(0);
  }, page);
});

/** A Git work tree for the code checkout whose pre-commit hook refuses every commit (HS2-VFYSQK). */
function refusingCheckout({ root, env }: RealTicketFixtureContext): Promise<void> {
  const git = (...args: string[]) =>
    execFileSync('git', ['-C', root, ...args], { env: withoutGitRepositoryEnv(env), stdio: 'pipe' });
  git('init', '-q', '-b', 'main');
  const hooks = join(root, '.git', 'hooks');
  mkdirSync(hooks, { recursive: true });
  // Pin the hooks path so a developer's global core.hooksPath cannot bypass the refusing hook.
  git('config', 'core.hooksPath', hooks);
  writeFileSync(join(hooks, 'pre-commit'), '#!/bin/sh\necho "synthetic hook refused the commit" >&2\nexit 1\n', {
    mode: 0o755,
  });
  return Promise.resolve();
}

const registrySyncState = (server: Server) =>
  server
    .request<{ registry_sync?: { state: string } }>(`/checkouts/${server.checkoutId}/groups`)
    .then((body) => body.registry_sync?.state ?? 'none');

test('HS2-VFYSQK HS2-1CWD0H warns in the project shell while the group registry cannot publish, and follows server changes live', async ({
  page,
}) => {
  test.setTimeout(180_000);
  const server = await realTicketServer({ autoCommit: true, seed: refusingCheckout });
  try {
    // Seeding names groups in the registry; the server's background commit is refused by the hook.
    await seed(server);
    await expect.poll(() => registrySyncState(server), { timeout: 30_000 }).toBe('failed');
    await open(page, server);
    // The real shell renders it in its header banner slot, beside the other application banners.
    const banner = page.locator('.app-shell__banner [data-component="group-registry-sync-banner"]');
    await expect(banner).toBeVisible();
    await expect(banner).toHaveAttribute('data-tone', 'warning');
    await expect(banner).toContainText('Ticket groups are not publishing changes');
    await expect(banner).toContainText('Could not commit the group registry');
    await expect(banner).toContainText('synthetic hook refused the commit');
    await expect(banner).toContainText('other clones do not see new or renamed groups');
    await expect(banner).toContainText('Hot Sheet tries again on its next sync.');
    const shots = join('target', 'visual-captures', 'hs2-vfysqk');
    mkdirSync(shots, { recursive: true });
    for (const [label, width] of [
      ['wide', 1440],
      ['medium', 900],
      ['narrow', 420],
      ['wide-again', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      await settle(page);
      await expect(banner, label).toBeVisible();
      const box = await banner.evaluate((node) => {
        const rect = node.getBoundingClientRect();
        return { left: rect.left, right: window.innerWidth - rect.right };
      });
      expect(box.left, `${label}: inside the viewport`).toBeGreaterThanOrEqual(0);
      expect(box.right, `${label}: inside the viewport`).toBeGreaterThanOrEqual(0);
      const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
      expect(overflow, `${label}: no horizontal page scroll`).toBeLessThanOrEqual(0);
      await page.screenshot({ path: join(shots, `group-registry-sync-banner-${label}-${width}.png`) });
    }

    // Once the hook stops refusing, another client's registry write commits in the server's
    // background burst (no upstream: local_only). This page makes no group operation and has no
    // timer: the server's `group_registry_sync` change event makes it reread, so the banner
    // clears (HS2-1CWD0H).
    const hook = join(server.root, '.git', 'hooks', 'pre-commit');
    const groupReads: string[] = [];
    page.on('request', (request) => {
      if (request.method() === 'GET' && new URL(request.url()).pathname.endsWith('/groups'))
        groupReads.push(request.url());
    });
    // HS2-8XFPC1: each change-stream response that announces this checkout's group registry
    // asks for one reread. A server-side registry write is announced once (HS2-D4QM8V), but
    // its publication state changes arrive as separate `group_registry_sync` events whose
    // timing depends on the background committer, so reads are counted against announcements.
    // HS2-SEZK6F: the change long polls are the project's channels (each event's payload under
    // `data`) and, while the client still runs it, its legacy stream (the event itself). The page
    // applies each change once by its ring cursor, so a response announces only cursors not seen.
    let groupAnnouncements = 0;
    const announced = new Set<number>();
    page.on('response', (response) => {
      if (!new URL(response.url()).pathname.endsWith('/poll')) return;
      void response
        .json()
        .then((body: { events?: { kind?: string; id?: string; cursor?: number; data?: unknown }[] }) => {
          const fresh = (body.events ?? [])
            .map((event) => (event.data ?? event) as { kind?: string; id?: string; cursor?: number })
            .filter(
              (event) =>
                (event.kind === 'group_registry_sync' || event.kind === 'group_registry_changed') &&
                event.id === server.checkoutId &&
                typeof event.cursor === 'number' &&
                !announced.has(event.cursor),
            );
          for (const event of fresh) announced.add(event.cursor!);
          if (fresh.length) groupAnnouncements++;
        })
        .catch(() => undefined);
    });
    rmSync(hook);
    await server.request(`/checkouts/${server.checkoutId}/groups`, 'POST', { name: 'Recovered' });
    await expect(banner).toHaveCount(0, { timeout: 30_000 });
    expect(await registrySyncState(server)).toBe('local_only');
    // The banner returns the same way when a later background commit is refused again.
    writeFileSync(hook, '#!/bin/sh\necho "synthetic hook refused the commit" >&2\nexit 1\n', { mode: 0o755 });
    await server.request(`/checkouts/${server.checkoutId}/groups`, 'POST', { name: 'Refused again' });
    await expect(banner).toBeVisible({ timeout: 30_000 });
    await expect(banner).toContainText('synthetic hook refused the commit');
    // One reread per announcement, not a polling loop: once the stream is quiet, every read
    // answers exactly one announcing response.
    expect(groupReads.length, 'a reread per state change').toBeGreaterThanOrEqual(2);
    await settle(page);
    await expect
      .poll(() => groupReads.length - groupAnnouncements, { message: 'no reads beyond announced changes' })
      .toBe(0);
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

test('HS2-HPP3GV clears the group warning after a group-only publish over unpublished code', async ({ page }) => {
  test.setTimeout(180_000);
  let git!: (...args: string[]) => string;
  let remote = '';
  let localHead = '';
  let staged = '';
  const server = await realTicketServer({
    autoCommit: true,
    seed({ root, env }) {
      git = (...args) =>
        execFileSync('git', ['-C', root, ...args], {
          encoding: 'utf8',
          env: withoutGitRepositoryEnv(env),
          stdio: 'pipe',
        }).trim();
      git('init', '-q', '-b', 'main');
      git('config', 'user.name', 'Synthetic author');
      git('config', 'user.email', 'synthetic@example.test');
      git('config', 'core.hooksPath', join(root, '.git', 'hooks'));
      remote = join(root, '.git', 'registry-remote.git');
      git('init', '-q', '--bare', '-b', 'main', remote);
      writeFileSync(join(root, 'README.md'), 'Published fixture\n');
      git('add', '--', 'README.md');
      git('commit', '-qm', 'Published fixture');
      git('remote', 'add', 'origin', remote);
      git('push', '-qu', 'origin', 'main');
      writeFileSync(join(root, 'README.md'), 'Unpublished code\n');
      git('commit', '-qam', 'Unpublished code');
      localHead = git('rev-parse', 'HEAD');
      writeFileSync(join(root, 'README.md'), 'An unrelated staged edit\n');
      git('add', '--', 'README.md');
      staged = git('diff', '--cached');
      writeFileSync(join(root, 'README.md'), 'An additional worktree edit\n');
      git('remote', 'set-url', 'origin', join(root, '.git', 'offline.git'));
      return Promise.resolve();
    },
  });
  try {
    await seed(server);
    await expect.poll(() => registrySyncState(server), { timeout: 30_000 }).toBe('failed');
    await open(page, server);
    const banner = page.locator('.app-shell__banner [data-component="group-registry-sync-banner"]');
    await expect(banner).toContainText('Could not fetch the upstream branch');
    await showView(page, 'Columns View');
    const shots = join('target', 'visual-captures', 'hs2-hpp3gv');
    mkdirSync(shots, { recursive: true });
    await page.screenshot({ path: join(shots, 'offline-wide-1440.png'), animations: 'disabled' });

    git('remote', 'set-url', 'origin', remote);
    const recovered = await server.request<{ id: string }>(`/checkouts/${server.checkoutId}/groups`, 'POST', {
      name: 'Recovered online',
    });
    await expect(banner).toHaveCount(0, { timeout: 30_000 });
    // HS2-X6QMF4: the cleared warning can precede the background publication.
    await expect
      .poll(() => registrySyncState(server), { timeout: 30_000, message: 'the group registry finished publishing' })
      .toBe('synced');
    expect(git('rev-parse', 'HEAD')).toBe(localHead);
    expect(git('diff', '--cached')).toBe(staged);
    expect(git('--git-dir', remote, 'show', 'refs/heads/main:README.md')).toBe('Published fixture');
    expect(git('--git-dir', remote, 'show', `refs/heads/main:.hotsheet2/groups/${recovered.id}.json`)).toContain(
      'Recovered online',
    );

    for (const [label, width] of [
      ['wide', 1440],
      ['medium', 900],
      ['narrow', 420],
      ['wide-again', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      await settle(page);
      await expect(banner, label).toHaveCount(0);
      await expect(board(page).locator('[data-ticket-slug]').first()).toBeVisible();
      await page.screenshot({ path: join(shots, `published-${label}-${width}.png`), animations: 'disabled' });
    }
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

test('HS2-GXKX1Q manages every group from Project Settings: new, rename, view, merge into, and delete', async ({
  page,
}) => {
  test.setTimeout(240_000);
  await withServer(async (server) => {
    await open(page, server);
    const checkout = `/checkouts/${server.checkoutId}`,
      boardId = (await groupIdOf(server, BOARD))!,
      searchId = (await groupIdOf(server, SEARCH))!;
    await page.getByLabel('Settings View').click();
    await page
      .getByRole('navigation', { name: 'Project Settings' })
      .getByRole('button', { name: 'Ticket groups' })
      .click();
    const settings = page.locator('[data-component="ticket-group-settings"]'),
      row = (name: string) => settings.locator('[data-group-row]').filter({ hasText: name }),
      count = (name: string) => row(name).locator('[data-group-count]');
    await expect(row(BOARD)).toBeVisible();
    await expect(count(BOARD)).toHaveText('3');
    await expect(count(SEARCH)).toHaveText('2');
    await capture(page, 'hs2-gxkx1q-list-light-1440');

    // New group, in the toolbar, names an empty group, which only this page lists.
    await page.getByRole('button', { name: 'New Group' }).click();
    const nameDialog = page.locator('[data-dialog-component="ticket-group-dialog"]');
    await nameDialog.getByRole('textbox', { name: 'Group Name' }).fill('Future work');
    await nameDialog.getByRole('button', { name: 'Create Group' }).click();
    await expect(count('Future work')).toHaveText('0');
    const all = await server.request<{ groups: { id: string; name: string }[] }>(`${checkout}/groups?all=true`);
    const futureId = all.groups.find((group) => group.name === 'Future work')!.id;

    // HS2-CK4088: rows have no "…" button; a right-click opens the selection menu, selecting the row.
    await expect(settings.getByRole('button', { name: /Group Actions/ })).toHaveCount(0);
    const menu = async (name: string, item: string) => {
      await row(name).click({ button: 'right' });
      await expect(row(name)).toHaveAttribute('aria-pressed', 'true');
      await page.getByRole('menuitem', { name: item }).click();
    };
    await menu('Future work', 'Rename…');
    await nameDialog.getByRole('textbox', { name: 'Group Name' }).fill('Later');
    await nameDialog.getByRole('button', { name: 'Rename' }).click();
    await expect(row('Later')).toBeVisible();
    await expect(row('Future work')).toHaveCount(0);

    // View tickets (double-click) leaves Settings for the group's tickets.
    await row(SEARCH).dblclick();
    await expect(page.locator('[data-component="ticket-group-settings"]')).toHaveCount(0);
    await expect(group(list(page), SEARCH).locator('[data-ticket-slug]')).toHaveCount(2);
    await expect(group(list(page), BOARD)).toHaveCount(0);
    await page.getByLabel('Settings View').click();

    // Merge into…: the source's tickets move and the source group is removed.
    await menu(SEARCH, 'Merge into…');
    const mergeDialog = page.locator('[data-dialog-component="ticket-group-merge-dialog"]');
    await expect(mergeDialog).toContainText(`Move 2 tickets from ${SEARCH} into another group.`);
    await mergeDialog.getByRole('combobox', { name: 'Destination Group' }).click();
    await page.getByRole('option', { name: BOARD }).click();
    await capture(page, 'hs2-gxkx1q-merge-light-1440');
    await mergeDialog.getByRole('button', { name: 'Merge Groups' }).click();
    await expect(mergeDialog).toHaveCount(0);
    await expect(row(SEARCH)).toHaveCount(0);
    await expect(count(BOARD)).toHaveText('5');
    expect(
      (await server.request<{ groups: { id: string }[] }>(`${checkout}/groups?all=true`)).groups.map((g) => g.id),
    ).not.toContain(searchId);

    // Delete group… asks first; its tickets stay without a group and the registry entry goes.
    await menu('Later', 'Delete group…');
    const confirm = page.locator('[data-confirmation-dialog="true"]');
    await expect(confirm).toContainText('Delete “Later”?');
    await expect(confirm).toContainText('No tickets are in this group.');
    await confirm.getByRole('button', { name: 'Cancel' }).click();
    await expect(row('Later')).toBeVisible();
    await menu(BOARD, 'Delete group…');
    await expect(confirm).toContainText('5 tickets will stay in their sources without a group.');
    await capture(page, 'hs2-gxkx1q-delete-light-1440');
    await confirm.getByRole('button', { name: 'Delete group' }).click();
    await expect(row(BOARD)).toHaveCount(0);
    const remaining = await server.request<{ groups: { id: string }[] }>(`${checkout}/groups?all=true`);
    expect(remaining.groups.map((g) => g.id)).toEqual([futureId]);
    expect(remaining.groups.map((g) => g.id)).not.toContain(boardId);

    // Wide, narrow, and wide again in the dark scheme: the rows and their menus stay inside the page.
    await page.emulateMedia({ colorScheme: 'dark' });
    for (const width of [1440, 600, 1440]) {
      await page.setViewportSize({ width, height: 900 });
      await settle(page);
      const box = (await row('Later').boundingBox())!;
      expect(box.width).toBeGreaterThan(0);
      expect(box.x + box.width).toBeLessThanOrEqual(width);
      await capture(page, `hs2-gxkx1q-list-dark-${width}`);
    }
  }, page);
});

test('HS2-BR75V8 HS2-D66S3D HS2-4RBNTY selects groups and merges or deletes several from the toolbar "…"', async ({
  page,
}) => {
  test.setTimeout(240_000);
  await withServer(async (server) => {
    await open(page, server);
    const checkout = `/checkouts/${server.checkoutId}`;
    const ids: Record<string, string> = {};
    for (const name of ['Zeta one', 'Zeta two', 'Zeta three', 'Zeta four'])
      ids[name] = (await server.request<{ id: string }>(`${checkout}/groups`, 'POST', { name })).id;
    await page.getByLabel('Settings View').click();
    await page
      .getByRole('navigation', { name: 'Project Settings' })
      .getByRole('button', { name: 'Ticket groups' })
      .click();
    const settings = page.locator('[data-component="ticket-group-settings"]'),
      row = (name: string) => settings.locator('[data-group-row]').filter({ hasText: name }),
      pressed = async () =>
        settings
          .locator('[data-group-row][aria-pressed="true"]')
          .evaluateAll((rows) => rows.map((element) => element.textContent.replace(/\d+$/, '').trim())),
      more = page.getByRole('button', { name: 'More Actions for Selected Groups' });
    await expect(row('Zeta four')).toBeVisible();
    // HS2-MM4VN2: one white framed list holds every row.
    await expect(settings.locator('.settings-item-list [data-group-row]')).toHaveCount(6);
    // HS2-D66S3D: the toolbar "…" names the groups and waits for a selection.
    await expect(more).toBeDisabled();
    await row('Zeta one').click();
    expect(await pressed()).toEqual(['Zeta one']);
    await expect(more).toBeEnabled();
    await more.click();
    await expect(page.getByRole('menu', { name: 'Zeta one Group Actions' })).toBeVisible();
    await expect(page.getByRole('menuitem', { name: 'Rename…' })).toBeVisible();
    await capture(page, 'hs2-d66s3d-toolbar-menu-light-1440');
    await page.keyboard.press('Escape');
    await expect(page.getByRole('menu', { name: 'Zeta one Group Actions' })).toBeHidden();
    // HS2-BR75V8: Cmd (macOS) or Ctrl toggles; Shift extends from the last toggled row.
    const toggle = await settingsSelectionModifier(page);
    await row('Zeta three').click({ modifiers: [toggle] });
    expect(await pressed()).toEqual(['Zeta one', 'Zeta three']);
    await row('Zeta one').click({ modifiers: [toggle] });
    expect(await pressed()).toEqual(['Zeta three']);
    // Rows sort by name (four, one, three, two); the anchor is Zeta one, the last toggled row.
    await row('Zeta four').click({ modifiers: ['Shift'] });
    expect(await pressed()).toEqual(['Zeta four', 'Zeta one']);
    // A right-click on an unselected row selects just it; on a selected row it keeps the selection.
    await row('Zeta two').click({ button: 'right' });
    expect(await pressed()).toEqual(['Zeta two']);
    await page.keyboard.press('Escape');
    await row('Zeta one').click();
    await row('Zeta two').click({ modifiers: [toggle] });
    await row('Zeta three').click({ modifiers: [toggle] });
    await row('Zeta two').click({ button: 'right' });
    expect((await pressed()).length).toBe(3);
    await expect(page.getByRole('menu', { name: 'Actions for 3 Selected Groups' })).toBeVisible();
    await page.keyboard.press('Escape');
    // The keyboard menu key opens the same menu from the focused row.
    await row('Zeta two').focus();
    await page.keyboard.press('Shift+F10');
    await expect(page.getByRole('menu', { name: 'Actions for 3 Selected Groups' })).toBeVisible();
    await capture(page, 'hs2-ck4088-selection-menu-light-1440');
    await page.keyboard.press('Escape');

    // HS2-4RBNTY: Merge Groups… merges the selection into the group chosen among them.
    await more.click();
    await page.getByRole('menuitem', { name: 'Merge Groups…' }).click();
    const mergeDialog = page.locator('[data-dialog-component="ticket-group-merge-dialog"]');
    await expect(mergeDialog).toContainText('The other 2 selected groups have no tickets. They will be removed.');
    await mergeDialog.getByRole('combobox', { name: 'Merge Into' }).click();
    await page.getByRole('option', { name: 'Zeta two' }).click();
    await capture(page, 'hs2-4rbnty-merge-light-1440');
    await mergeDialog.getByRole('button', { name: 'Merge Groups' }).click();
    await expect(mergeDialog).toHaveCount(0);
    await expect(row('Zeta one')).toHaveCount(0);
    await expect(row('Zeta three')).toHaveCount(0);
    await expect(row('Zeta two')).toBeVisible();
    // The removed groups leave the selection.
    expect(await pressed()).toEqual(['Zeta two']);
    const listed = async () =>
      (await server.request<{ groups: { id: string }[] }>(`${checkout}/groups?all=true`)).groups.map((g) => g.id);
    expect(await listed()).not.toContain(ids['Zeta one']);
    expect(await listed()).not.toContain(ids['Zeta three']);

    // Delete Groups… asks once, then deletes every selected group; at narrow widths the toolbar's
    // overflow menu carries the same entry.
    await row('Zeta four').click({ modifiers: [toggle] });
    await page.setViewportSize({ width: 460, height: 900 });
    await settle(page);
    await page.getByRole('button', { name: 'More Workspace Controls' }).click();
    await page.getByRole('menuitem', { name: 'Show Selected Groups Actions…' }).click();
    await page.getByRole('menuitem', { name: 'Delete Groups…' }).click();
    const confirm = page.locator('[data-confirmation-dialog="true"]');
    await expect(confirm).toContainText('Delete 2 groups?');
    await capture(page, 'hs2-4rbnty-delete-light-460');
    await confirm.getByRole('button', { name: 'Delete groups' }).click();
    await expect(row('Zeta two')).toHaveCount(0);
    await expect(row('Zeta four')).toHaveCount(0);
    expect(await listed()).not.toContain(ids['Zeta two']);

    // Wide, medium, narrow, and wide again, both schemes: the list stays inside the page.
    await row(BOARD).click();
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const width of [1440, 900, 420, 1440]) {
        await page.setViewportSize({ width, height: 900 });
        await settle(page);
        const box = (await settings.locator('.settings-item-list').boundingBox())!;
        expect(box.x).toBeGreaterThanOrEqual(0);
        expect(box.x + box.width).toBeLessThanOrEqual(width);
        await capture(page, `hs2-mm4vn2-list-${scheme}-${width}`);
      }
    }
  }, page);
});

/**
 * HS2-0J112R: a group title's line boxes, its header, the header's overflow button, and the first
 * ticket card below it, in viewport coordinates.
 */
async function groupHeaderGeometry(container: Locator) {
  return container.evaluate((node) => {
    const header = node.querySelector('[data-component="list-header"]')!,
      toggle = header.querySelector('[data-action="toggle-ticket-group"]')!,
      overflow = header.querySelector('[data-list-header-overflow]')!,
      card = node.querySelector('[data-ticket-slug]'),
      walker = document.createTreeWalker(toggle, NodeFilter.SHOW_TEXT);
    let text = walker.nextNode();
    while (text && !text.textContent?.trim()) text = walker.nextNode();
    const range = document.createRange();
    range.selectNodeContents(text!);
    // One rect per line; inline fragments on the same line share a top.
    const lines = [...range.getClientRects()]
      .map((rect) => ({ top: rect.top, bottom: rect.bottom }))
      .filter((rect, index, all) => all.findIndex((other) => Math.abs(other.top - rect.top) < 2) === index);
    const box = (element: Element) => {
      const rect = element.getBoundingClientRect();
      return { top: rect.top, bottom: rect.bottom };
    };
    return { lines, header: box(header), overflow: box(overflow), card: card ? box(card) : null };
  });
}

/**
 * Legacy group names (HS2-9KZSD4) as a project from before the group registry stores them: the ticket
 * file's `group` holds the display name. The fixture CLI creates each ticket, then its file gets that
 * name, before the server starts. Every ticket is synthetic.
 */
const LEGACY_SEEDS: readonly { title: string; group?: string }[] = [
  { title: 'Drag a card between columns', group: 'Board drag' },
  { title: 'Keep column widths per view', group: 'Board drag' },
  { title: 'Parse quoted search values', group: 'Search syntax' },
  { title: 'Review onboarding copy' },
];
async function legacyGroupServer() {
  return realTicketServer({
    seed: ({ store, root, env, cli }) => {
      for (const item of LEGACY_SEEDS) {
        const output = execFileSync(cli, ['-C', store, 'new', item.title, '--category', 'task'], {
          cwd: root,
          env,
          encoding: 'utf8',
        });
        const path = /\(([^)]+\.md)\)/.exec(output)?.[1];
        if (!path) throw new Error('The fixture CLI did not name the ticket file it wrote.');
        if (!item.group) continue;
        const file = isAbsolute(path) ? path : join(root, path),
          text = readFileSync(file, 'utf8');
        if (!/^status: .*$/m.test(text)) throw new Error('The seeded ticket has no status line.');
        writeFileSync(file, text.replace(/^(status: .*)$/m, `$1\ngroup: ${item.group}`));
      }
      return Promise.resolve();
    },
  });
}

test('HS2-9MDX5N offers Migrate Groups… in Project Settings only while legacy group names remain', async ({ page }) => {
  test.setTimeout(300_000);
  const server = await legacyGroupServer();
  try {
    await open(page, server);
    const checkout = `/checkouts/${server.checkoutId}`,
      all = () =>
        server.request<{ groups: { id: string; name: string; count: number; legacy: boolean }[] }>(
          `${checkout}/groups?all=true`,
        );
    expect((await all()).groups.map(({ name, count, legacy }) => [name, count, legacy])).toEqual([
      ['Board drag', 2, true],
      ['Search syntax', 1, true],
    ]);
    await page.getByLabel('Settings View').click();
    await page
      .getByRole('navigation', { name: 'Project Settings' })
      .getByRole('button', { name: 'Ticket groups' })
      .click();
    const settings = page.locator('[data-component="ticket-group-settings"]'),
      notice = settings.locator('[data-legacy-group-notice]'),
      migrate = notice.getByRole('button', { name: 'Migrate Groups…' }),
      confirm = page.locator('[data-confirmation-dialog="true"]'),
      row = (name: string) => settings.locator('[data-group-row]').filter({ hasText: name });
    await expect(notice).toContainText('2 groups still use stored names');
    await expect(row('Board drag')).toBeVisible();
    await expect(migrate).toBeEnabled();

    // Visual QA (HS2-9MDX5N): wide, medium, and narrow, then wide again, in light and dark.
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of [1440, 900, 600, 1440].entries()) {
        await page.setViewportSize({ width, height: 900 });
        await settle(page);
        const box = (await notice.boundingBox())!,
          button = (await migrate.boundingBox())!;
        expect(box.x + box.width).toBeLessThanOrEqual(width);
        expect(button.x + button.width).toBeLessThanOrEqual(box.x + box.width);
        await capture(page, `hs2-9mdx5n-notice-${scheme}-${step + 1}-${width}`);
      }
    }
    await page.emulateMedia({ colorScheme: 'light' });
    await page.setViewportSize({ width: 1440, height: 900 });
    await settle(page);

    // Cancel changes nothing.
    await migrate.click();
    await expect(confirm).toContainText('Migrate 2 groups?');
    await expect(confirm).toContainText(
      '“Board drag”, “Search syntax” get group ids, and 3 tickets are updated to use them. Tickets keep their groups.',
    );
    await capture(page, 'hs2-9mdx5n-confirm-light-1440');
    await confirm.getByRole('button', { name: 'Cancel' }).click();
    await expect(confirm).toHaveCount(0);
    expect((await all()).groups.every((group) => group.legacy)).toBe(true);

    // A refused migration stays beside the notice, which keeps offering the action.
    await page.route('**/groups/migrate', (route) =>
      route.fulfill({ status: 409, json: { error: 'The ticket store is locked by another writer.' } }),
    );
    await migrate.click();
    await confirm.getByRole('button', { name: 'Migrate Groups' }).click();
    const failure = settings.getByRole('alert').filter({ hasText: 'Migrating groups failed' });
    await expect(failure).toContainText('The ticket store is locked by another writer.');
    await expect(notice).toBeVisible();
    await expect(migrate).toBeEnabled();
    expect((await all()).groups.every((group) => group.legacy)).toBe(true);
    await capture(page, 'hs2-9mdx5n-failed-light-1440');
    await page.unroute('**/groups/migrate');

    // Migrate: the real server gives both names registry ids, and the notice and failure go.
    await migrate.click();
    await confirm.getByRole('button', { name: 'Migrate Groups' }).click();
    await expect(notice).toHaveCount(0);
    await expect(failure).toHaveCount(0);
    await expect(row('Board drag').locator('[data-group-count]')).toHaveText('2');
    await expect(row('Search syntax').locator('[data-group-count]')).toHaveText('1');
    const migrated = (await all()).groups;
    expect(migrated.map(({ name, count, legacy }) => [name, count, legacy])).toEqual([
      ['Board drag', 2, false],
      ['Search syntax', 1, false],
    ]);
    await capture(page, 'hs2-9mdx5n-migrated-light-1440');
    // A migrated group is now an ordinary merge destination.
    await row('Search syntax').click({ button: 'right' });
    await expect(page.getByRole('menuitem', { name: 'Merge into…' })).toBeEnabled();
    await page.keyboard.press('Escape');
  } finally {
    await server.stop(page);
  }
});

test('HS2-9MDX5N shows no migration notice for a project whose groups all have ids', async ({ page }) => {
  test.setTimeout(240_000);
  await withServer(async (server) => {
    await open(page, server);
    await page.getByLabel('Settings View').click();
    await page
      .getByRole('navigation', { name: 'Project Settings' })
      .getByRole('button', { name: 'Ticket groups' })
      .click();
    const settings = page.locator('[data-component="ticket-group-settings"]');
    await expect(settings.locator('[data-group-row]').filter({ hasText: BOARD })).toBeVisible();
    await expect(settings.locator('[data-legacy-group-notice]')).toHaveCount(0);
    await expect(page.getByRole('button', { name: 'Migrate Groups…' })).toHaveCount(0);
  }, page);
});

test('HS2-0J112R keeps a long group title inside its header in Columns and List', async ({ page }) => {
  test.setTimeout(240_000);
  await withServer(async (server) => {
    // The reported title shape: a long name with a colon and a comma-separated list (synthetic).
    const LONG = 'Platforms: Windows, macOS, Linux, and every other supported desktop',
      checkout = `/checkouts/${server.checkoutId}`;
    for (const title of ['Package the desktop installer', 'Sign the desktop builds'])
      await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
        title,
        category: 'task',
        tags: [],
        group: LONG,
      });
    await open(page, server);
    const check = async (container: Locator, label: string) => {
      await container.scrollIntoViewIfNeeded();
      const geometry = await groupHeaderGeometry(container),
        first = defined(geometry.lines[0]),
        last = geometry.lines.at(-1)!;
      expect(geometry.card, `${label} has a first ticket card`).not.toBeNull();
      // The whole title is inside the header, and the header ends above the first card.
      expect(last.bottom, `${label} title ends inside its header`).toBeLessThanOrEqual(geometry.header.bottom + 0.5);
      expect(first.top, `${label} title starts inside its header`).toBeGreaterThanOrEqual(geometry.header.top - 0.5);
      expect(geometry.header.bottom, `${label} header ends above the first card`).toBeLessThanOrEqual(
        geometry.card!.top + 0.5,
      );
      // The overflow button stays on the title's first line.
      const overflowCenter = (geometry.overflow.top + geometry.overflow.bottom) / 2;
      expect(overflowCenter, `${label} overflow button is on the first line`).toBeGreaterThanOrEqual(first.top - 4);
      expect(overflowCenter, `${label} overflow button is on the first line`).toBeLessThanOrEqual(first.bottom + 4);
      return geometry.lines.length;
    };

    await showView(page, 'Columns View');
    let wrapped = 0;
    for (const theme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: theme });
      for (const width of [1440, 1100, 768, 390, 1440]) {
        await page.setViewportSize({ width, height: 900 });
        await settle(page);
        const container = group(board(page), LONG, 'not-started');
        await expect(container.locator('[data-ticket-slug]')).toHaveCount(2);
        wrapped = Math.max(wrapped, await check(container, `column ${theme} ${width}px`));
        await capture(page, `hs2-0j112r-columns-${theme}-${width}`);
      }
    }
    // The case is meaningful only if the title wrapped onto several lines somewhere.
    expect(wrapped).toBeGreaterThanOrEqual(2);

    await page.emulateMedia({ colorScheme: 'light' });
    await page.setViewportSize({ width: 1440, height: 900 });
    await showView(page, 'List View');
    wrapped = 0;
    for (const theme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: theme });
      for (const width of [1440, 768, 390, 320, 1440]) {
        await page.setViewportSize({ width, height: 900 });
        await settle(page);
        const container = group(list(page), LONG);
        await expect(container.locator('[data-ticket-slug]')).toHaveCount(2);
        wrapped = Math.max(wrapped, await check(container, `list ${theme} ${width}px`));
        await capture(page, `hs2-0j112r-list-${theme}-${width}`);
      }
    }
    expect(wrapped).toBeGreaterThanOrEqual(2);
    await page.emulateMedia({ colorScheme: 'light' });
  }, page);
});

test('HS2-EP5X1D uses the page platform for Settings row gestures', async ({ page }) => {
  await page.evaluate(() => {
    Object.defineProperties(navigator, {
      platform: { value: 'X11' },
      userAgent: { value: 'Mozilla/5.0 (Macintosh fixture)' },
      userAgentData: { value: undefined },
    });
  });
  expect(await appCommandModifier(page)).toBe('Meta');
  expect(await settingsSelectionModifier(page)).toBe('Control');
});

test('HS2-S6DZTY moves focus to the nearest remaining group row after a delete or merge @ci-webkit', async ({
  page,
}) => {
  test.setTimeout(240_000);
  await withServer(async (server) => {
    await open(page, server);
    const checkout = `/checkouts/${server.checkoutId}`;
    for (const name of ['Zeta 1', 'Zeta 2', 'Zeta 3', 'Zeta 4', 'Zeta 5'])
      await server.request<{ id: string }>(`${checkout}/groups`, 'POST', { name });
    await page.getByLabel('Settings View').click();
    await page
      .getByRole('navigation', { name: 'Project Settings' })
      .getByRole('button', { name: 'Ticket groups' })
      .click();
    const settings = page.locator('[data-component="ticket-group-settings"]'),
      row = (name: string) => settings.locator('[data-group-row]').filter({ hasText: name }),
      confirm = page.locator('[data-confirmation-dialog="true"]'),
      workArea = page.locator('.app-shell__work-area'),
      shots = join('target', 'visual-captures', 'hs2-s6dzty');
    mkdirSync(shots, { recursive: true });
    // Rows sort by name: Board drag & drop, Search syntax, Zeta 1 … Zeta 5.
    await expect(row('Zeta 5')).toBeVisible();
    // The page's selection menu from the keyboard, on the focused row.
    const keyboardMenu = async (name: string, item: string) => {
      await row(name).focus();
      await page.keyboard.press('Shift+F10');
      await page.getByRole('menuitem', { name: item }).click();
    };
    // Focus on a row, never the pane: the work area itself is not the active element.
    const expectFocusOn = async (name: string) => {
      await expect(row(name)).toBeFocused();
      await expect(workArea).not.toBeFocused();
    };

    await test.step('delete a middle row from the keyboard: focus moves to the next row', async () => {
      // Keyboard only, so the restored row shows its own focus ring in the capture.
      await row('Zeta 2').focus();
      await page.keyboard.press('Shift+F10');
      await page.getByRole('menuitem', { name: 'Delete group…' }).press('Enter');
      await confirm.getByRole('button', { name: 'Delete group' }).press('Enter');
      await expect(row('Zeta 2')).toHaveCount(0);
      await expectFocusOn('Zeta 3');
      expect(await row('Zeta 3').evaluate((element) => element.matches(':focus-visible'))).toBe(true);
      await settle(page);
      await page.screenshot({ path: join(shots, 'after-delete-light-1440.png'), animations: 'disabled' });
      // Medium and narrow widths, then wide again: the restored row keeps its ring and focus.
      for (const width of [900, 420, 1440]) {
        await page.setViewportSize({ width, height: 900 });
        await settle(page);
        await page.screenshot({ path: join(shots, `after-delete-light-${width}-resized.png`), animations: 'disabled' });
      }
      await expectFocusOn('Zeta 3');
    });

    await test.step('delete the last row from the pointer: focus moves to the previous row', async () => {
      // A right-click tracks the row even where a click never focuses it (WebKit).
      await row('Zeta 5').click({ button: 'right' });
      await page.getByRole('menuitem', { name: 'Delete group…' }).click();
      await confirm.getByRole('button', { name: 'Delete group' }).click();
      await expect(row('Zeta 5')).toHaveCount(0);
      await expectFocusOn('Zeta 4');
    });

    await test.step('delete a multi-selection: focus skips every removed row', async () => {
      await row('Zeta 1').click();
      await row('Zeta 3').click({ modifiers: [await settingsSelectionModifier(page)] });
      await expect(row('Zeta 1')).toHaveAttribute('aria-pressed', 'true');
      await expect(row('Zeta 3')).toHaveAttribute('aria-pressed', 'true');
      await keyboardMenu('Zeta 1', 'Delete Groups…');
      await expect(confirm).toContainText('Delete 2 groups?');
      await confirm.getByRole('button', { name: 'Delete groups' }).click();
      await expect(row('Zeta 1')).toHaveCount(0);
      await expect(row('Zeta 3')).toHaveCount(0);
      await expectFocusOn('Zeta 4');
    });

    await test.step('merge a multi-selection: focus moves to the remaining destination', async () => {
      await row(SEARCH).click();
      await row('Zeta 4').click({ modifiers: [await settingsSelectionModifier(page)] });
      await expect(row(SEARCH)).toHaveAttribute('aria-pressed', 'true');
      await expect(row('Zeta 4')).toHaveAttribute('aria-pressed', 'true');
      await keyboardMenu('Zeta 4', 'Merge Groups…');
      const mergeDialog = page.locator('[data-dialog-component="ticket-group-merge-dialog"]');
      await expect(mergeDialog.getByRole('combobox', { name: 'Merge Into' })).toContainText(SEARCH);
      await mergeDialog.getByRole('button', { name: 'Merge Groups' }).click();
      await expect(row('Zeta 4')).toHaveCount(0);
      // Zeta 4 was last, so its nearest remaining row is the previous one, the merge destination.
      await expectFocusOn(SEARCH);
      await page.emulateMedia({ colorScheme: 'dark' });
      await settle(page);
      await page.screenshot({ path: join(shots, 'after-merge-dark-1440.png'), animations: 'disabled' });
      await page.emulateMedia({ colorScheme: 'light' });
    });

    await test.step('merge one row into another: focus moves to the next row', async () => {
      await keyboardMenu(BOARD, 'Merge into…');
      const mergeDialog = page.locator('[data-dialog-component="ticket-group-merge-dialog"]');
      await mergeDialog.getByRole('button', { name: 'Merge Groups' }).click();
      await expect(row(BOARD)).toHaveCount(0);
      await expectFocusOn(SEARCH);
    });

    await test.step('delete the only row: no row is left and the pane takes no focus', async () => {
      await keyboardMenu(SEARCH, 'Delete group…');
      await confirm.getByRole('button', { name: 'Delete group' }).click();
      await expect(settings.getByText('No Ticket Groups Yet')).toBeVisible();
      await expect(workArea).not.toBeFocused();
      await expect(page.locator('[data-work-area-focus-owner]')).not.toBeFocused();
      expect(await page.evaluate(() => document.activeElement === document.body)).toBe(true);
      await page.screenshot({ path: join(shots, 'after-last-light-1440.png'), animations: 'disabled' });
    });
  }, page);
});

/**
 * HS2-XAVQH2: the focused element's outline box (its border box grown by outline offset plus
 * width) and every ancestor that clips it whose padding box does not hold that box whole.
 */
async function focusRingClips(page: Page) {
  return page.evaluate(() => {
    const focused = document.activeElement as HTMLElement | null;
    if (!focused || focused === document.body) return { ring: null, clips: ['nothing is focused'] };
    const style = getComputedStyle(focused);
    if (style.outlineStyle === 'none') return { ring: null, clips: ['the focused row draws no outline'] };
    const reach = parseFloat(style.outlineOffset) + parseFloat(style.outlineWidth),
      rect = focused.getBoundingClientRect(),
      ring = {
        left: rect.left - reach,
        top: rect.top - reach,
        right: rect.right + reach,
        bottom: rect.bottom + reach,
      },
      clips: string[] = [];
    for (let node = focused.parentElement; node && node !== document.documentElement; node = node.parentElement) {
      const nodeStyle = getComputedStyle(node);
      const clipsX = nodeStyle.overflowX !== 'visible',
        clipsY = nodeStyle.overflowY !== 'visible';
      if (!clipsX && !clipsY) continue;
      const box = node.getBoundingClientRect(),
        padding = {
          left: box.left + parseFloat(nodeStyle.borderLeftWidth),
          top: box.top + parseFloat(nodeStyle.borderTopWidth),
          right: box.right - parseFloat(nodeStyle.borderRightWidth),
          bottom: box.bottom - parseFloat(nodeStyle.borderBottomWidth),
        };
      // Half a pixel of slack for subpixel layout.
      const outside =
        (clipsX && (ring.left < padding.left - 0.5 || ring.right > padding.right + 0.5)) ||
        (clipsY && (ring.top < padding.top - 0.5 || ring.bottom > padding.bottom + 0.5));
      if (outside)
        clips.push(
          `${node.tagName.toLowerCase()}.${[...node.classList].join('.')} clips ring ${JSON.stringify(ring)} at ${JSON.stringify(padding)}`,
        );
    }
    return { ring, clips };
  });
}

test('HS2-XAVQH2 shows a focused settings list row’s whole focus ring @ci-webkit', async ({ page, browserName }) => {
  test.setTimeout(240_000);
  await withServer(async (server) => {
    await open(page, server);
    await page.getByLabel('Settings View').click();
    await page
      .getByRole('navigation', { name: 'Project Settings' })
      .getByRole('button', { name: 'Ticket groups' })
      .click();
    const settings = page.locator('[data-component="ticket-group-settings"]'),
      row = (name: string) => settings.locator('[data-group-row]').filter({ hasText: name }),
      shots = join('target', 'visual-captures', 'hs2-xavqh2');
    mkdirSync(shots, { recursive: true });
    // Rows sort by name: Board drag & drop, then Search syntax.
    await expect(row(SEARCH)).toBeVisible();
    await expect(settings.locator('.settings-item-list [data-presentation="grouped"] [data-group-row]')).toHaveCount(2);
    const expectWholeRing = async (name: string) => {
      await expect(row(name)).toBeFocused();
      expect(await row(name).evaluate((element) => element.matches(':focus-visible'))).toBe(true);
      const { ring, clips } = await focusRingClips(page);
      expect(ring).not.toBeNull();
      expect(clips).toEqual([]);
    };
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const width of [1440, 900, 420, 1440]) {
        await page.setViewportSize({ width, height: 900 });
        await settle(page);
        // Keyboard only: Tab forward onto the second row, Shift+Tab back onto the first (Option+Tab in
        // macOS WebKit, whose plain Tab skips non-text controls).
        await row(BOARD).focus();
        await page.keyboard.press(focusTabKey(browserName));
        await expectWholeRing(SEARCH);
        await page.keyboard.press(focusTabKey(browserName, { back: true }));
        await expectWholeRing(BOARD);
        await settle(page);
        await page.screenshot({
          path: join(shots, `hs2-xavqh2-focus-${scheme}-${width}-${browserName}.png`),
          animations: 'disabled',
        });
      }
    }
  }, page);
});

test('HS2-Z5Y2DS drops in the merged Completed column never rewrite verified tickets', async ({ page }) => {
  test.setTimeout(180_000);
  await withServer(async (server) => {
    const checkout = `/checkouts/${server.checkoutId}`,
      RELEASE = 'Release checklist';
    const make = async (title: string, status: string, groupName?: string) => {
      const created = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
        title,
        category: 'task',
        tags: [],
        group: groupName,
      });
      return server.request<FullTicket>(`${checkout}/tickets/${created.id}`, 'PATCH', { status });
    };
    const shipped = await make('Ship the release notes', 'verified', RELEASE),
      tagged = await make('Tag the release build', 'completed', RELEASE),
      loose = await make('Archive the old installers', 'verified');
    // Hide Verified column merges Verified into Completed for this project (a per-viewer setting).
    await page.addInitScript((id) => {
      localStorage.setItem(`hotsheet.project.${id}.hide-verified-column`, 'true');
    }, server.checkoutId);
    await open(page, server);
    await showView(page, 'Columns View');
    const columns = board(page),
      completed = columns.locator('[data-column-id="completed"]'),
      release = group(columns, RELEASE, 'completed');
    await expect(columns.locator('[data-column-id="verified"]')).toHaveCount(0);
    await expect(completed).toHaveAttribute('data-ticket-column-statuses', 'completed verified');
    await expect(release.locator('[data-ticket-slug]')).toHaveCount(2);
    await expect(rowOf(completed, loose.slug)).toBeVisible();

    // A verified ticket dropped on a group in its own column joins the group and stays verified.
    await drag(page, rowOf(completed, loose.slug), release.locator('[data-component="list-header"]'), async () => {
      await expect(release).toHaveAttribute('data-drop-target', 'true');
    });
    await expect.poll(() => statusAndGroupOf(server, loose.id)).toEqual(['verified', RELEASE]);
    await expect(release.locator('[data-ticket-slug]')).toHaveCount(3);

    // Dropped back in its own column outside every group, it leaves the group and stays verified.
    await drag(page, rowOf(completed, loose.slug), completed.locator('.ticket-board-column__header'));
    await expect.poll(() => statusAndGroupOf(server, loose.id)).toEqual(['verified', null]);
    await expect(release.locator('[data-ticket-slug]')).toHaveCount(2);

    // A whole group dropped on its own column changes nothing, for its verified and completed members.
    await drag(
      page,
      release.locator('[data-component="list-header"]'),
      completed.locator('.ticket-board-column__header'),
    );
    await expect.poll(() => statusAndGroupOf(server, shipped.id)).toEqual(['verified', RELEASE]);
    await expect.poll(() => statusAndGroupOf(server, tagged.id)).toEqual(['completed', RELEASE]);
    await expect(release.locator('[data-ticket-slug]')).toHaveCount(2);

    // A drop on another column still changes the status (and keeps the group).
    await drag(page, rowOf(completed, shipped.slug), columns.locator('[data-column-id="started"]'));
    await expect.poll(() => statusAndGroupOf(server, shipped.id)).toEqual(['started', RELEASE]);
  }, page);
});
