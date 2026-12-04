import { expect, test } from '@playwright/test';

import type { FullTicket } from '../src/api';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';

test('searches ticket types and active claims through a real checkout index (HS2-Q5RDD1, HS2-M9F08J, HS2-PGFFR4)', async ({
  page,
}, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const create = (title: string, category: string) =>
      server.request<FullTicket>('/tickets', 'POST', { title, category });
    const bug = await create('Synthetic login bug', 'bug');
    const startedBug = await create('Synthetic started bug', 'bug');
    await server.request(`/tickets/${startedBug.id}`, 'PATCH', { status: 'started' });
    const feature = await create('Synthetic search feature', 'feature');
    const change = await create('Synthetic requirement change', 'requirement_change');
    // HS2-M9F08J: a live claim makes the started bug active in the index.
    await server.request(`/tickets/${startedBug.id}/claim`, 'POST', { worker: 'fixture-worker', lease_minutes: 30 });
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    const ticketRequests: string[] = [];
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
      if (incoming.pathname.endsWith('/tickets')) ticketRequests.push(incoming.search);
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
    await page.getByRole('button', { name: 'Search tickets' }).click();
    const search = page.getByRole('searchbox', { name: 'Search tickets' });
    const result = (slug: string) => page.locator(`[data-component="ticket-list"] [data-ticket-slug="${slug}"]`);

    // A typed `type:` becomes a chip and filters in the server index.
    ticketRequests.length = 0;
    await search.fill('type:bug ');
    await expect(page.locator('[data-component="search-field-token"][data-token-value="type:bug"]')).toBeVisible();
    await expect(result(bug.slug)).toBeVisible();
    await expect(result(startedBug.slug)).toBeVisible();
    await expect(result(feature.slug)).toHaveCount(0);
    await expect(result(change.slug)).toHaveCount(0);
    expect(ticketRequests.some((query) => new URLSearchParams(query).get('category') === 'bug')).toBe(true);
    await page.screenshot({ path: testInfo.outputPath('hs2-q5rdd1-type-wide.png'), animations: 'disabled' });

    // Composed with a lifecycle state, both reach the index in one conjunction.
    await page.getByRole('button', { name: 'Clear search' }).click();
    ticketRequests.length = 0;
    await search.fill('type:bug is:started');
    await search.press('Enter');
    await expect(result(startedBug.slug)).toBeVisible();
    await expect(result(bug.slug)).toHaveCount(0);
    expect(
      ticketRequests.some((query) => {
        const params = new URLSearchParams(query);
        return params.get('category') === 'bug' && params.get('is') === 'started';
      }),
    ).toBe(true);

    // `is:active` filters claim leases in the index too (HS2-M9F08J).
    await page.getByRole('button', { name: 'Clear search' }).click();
    ticketRequests.length = 0;
    await search.fill('type:bug is:active');
    await search.press('Enter');
    await expect(result(startedBug.slug)).toBeVisible();
    await expect(result(bug.slug)).toHaveCount(0);
    expect(ticketRequests.some((query) => new URLSearchParams(query).get('is') === 'active')).toBe(true);

    // The `category:` alias and a hyphenated id name the same stored category.
    await page.getByRole('button', { name: 'Clear search' }).click();
    await search.fill('category:requirement-change ');
    // The alias commits the canonical chip label.
    await expect(page.getByRole('button', { name: 'Remove type:requirement_change' })).toBeVisible();
    await expect(result(change.slug)).toBeVisible();
    await expect(result(bug.slug)).toHaveCount(0);

    // HS2-PGFFR4: an unknown type commits a chip and lists nothing, through the index.
    await page.getByRole('button', { name: 'Clear search' }).click();
    ticketRequests.length = 0;
    await search.fill('type:nosuch ');
    await expect(page.locator('[data-component="search-field-token"][data-token-value="type:nosuch"]')).toBeVisible();
    // Wait for the indexed request first so the empty list is its answer, not a transition.
    await expect
      .poll(() => ticketRequests.some((query) => new URLSearchParams(query).get('category') === 'nosuch'))
      .toBe(true);
    await expect(page.locator('[data-component="ticket-list"] [data-ticket-slug]')).toHaveCount(0);
    await page.screenshot({ path: testInfo.outputPath('hs2-pgffr4-unknown-type-wide.png'), animations: 'disabled' });

    // An unknown branch of a Boolean expression drops out without hiding the known one.
    await page.getByRole('button', { name: 'Clear search' }).click();
    await search.fill('type:nosuch OR type:feature');
    await expect(result(feature.slug)).toBeVisible();
    await expect(result(bug.slug)).toHaveCount(0);
    await expect(result(change.slug)).toHaveCount(0);

    // A Boolean expression with a type term.
    await page.getByRole('button', { name: 'Clear search' }).click();
    ticketRequests.length = 0;
    await search.fill('type:feature OR type:requirement_change');
    await expect(result(feature.slug)).toBeVisible();
    await expect(result(change.slug)).toBeVisible();
    await expect(result(bug.slug)).toHaveCount(0);
    // HS2-27QCGC: the real server evaluates the whole Boolean expression in its index.
    expect(
      ticketRequests.some(
        (query) => new URLSearchParams(query).get('expr') === 'type:feature OR type:requirement_change',
      ),
    ).toBe(true);
    expect(ticketRequests.every((query) => !new URLSearchParams(query).has('cursor'))).toBe(true);
    await page.screenshot({ path: testInfo.outputPath('hs2-q5rdd1-boolean-wide.png'), animations: 'disabled' });

    for (const [label, width, height] of [
      ['medium', 800, 900],
      ['phone', 390, 844],
      ['returned-wide', 1440, 900],
    ] as const) {
      await page.setViewportSize({ width, height });
      await expect(result(feature.slug)).toBeVisible();
      await page.screenshot({ path: testInfo.outputPath(`hs2-q5rdd1-boolean-${label}.png`), animations: 'disabled' });
    }
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

test('HS2-APWTGW combines lifecycle, group and tag chips in one indexed real-checkout page', async ({
  page,
}, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const checkout = `/checkouts/${server.checkoutId}`;
    // Each decoy fails exactly one predicate of `is:needs-review is:started group:orchestration tag:synthetic-search`.
    const seed = async (
      title: string,
      { started = true, feedback = true, group = 'orchestration', tag = 'synthetic-search' } = {},
    ) => {
      // A checkout route resolves the group name through the registry, creating its entry (HS2-9KZSD4).
      const created = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
        title,
        tags: tag ? [tag] : [],
        group,
      });
      if (started) await server.request(`${checkout}/tickets/${created.id}`, 'PATCH', { status: 'started' });
      if (feedback)
        await server.request(`${checkout}/tickets/${created.id}`, 'PATCH', {
          note: 'FEEDBACK NEEDED: choose a synthetic option.',
        });
      return created;
    };
    const match = await seed('Synthetic combined match');
    const decoys = [
      await seed('Synthetic decoy not started', { started: false }),
      await seed('Synthetic decoy without feedback', { feedback: false }),
      await seed('Synthetic decoy in another group', { group: 'other-work' }),
      await seed('Synthetic decoy without the tag', { tag: '' }),
    ];
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    const pages: Array<{ query: URLSearchParams; slugs: string[]; nextCursor?: string }> = [];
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
        const response = await proxyFetch(route, {
          url: `${server.url}${incoming.pathname.slice(apiPath.length)}${incoming.search}`,
          headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
          timeout: 60_000,
        });
        if (incoming.pathname.endsWith('/tickets') && response.ok()) {
          const body = (await response.json()) as { items?: Array<{ slug: string }>; next_cursor?: string };
          pages.push({
            query: incoming.searchParams,
            slugs: (body.items ?? []).map((item) => item.slug),
            nextCursor: body.next_cursor,
          });
        }
        await route.fulfill({ response });
      } catch {
        await route.abort().catch(() => undefined);
      }
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    const rows = page.locator('[data-component="ticket-list"] [data-ticket-slug]');
    await expect(page.locator(`[data-component="ticket-list"] [data-ticket-slug="${match.slug}"]`)).toBeVisible();

    await page.getByRole('button', { name: 'Search tickets' }).click();
    const search = page.getByRole('searchbox', { name: 'Search tickets' });
    pages.length = 0;
    await search.fill('is:needs-review is:started group:orchestration tag:synthetic-search');
    await search.press('Enter');

    // The whole conjunction reaches the index as structured filters in one bounded page.
    const isCombined = ({ query }: { query: URLSearchParams }) =>
      (query.get('is') ?? '').split(',').sort().join(',') === 'needs-review,started' &&
      query.get('group') === 'orchestration' &&
      query.get('tags') === 'synthetic-search';
    // The Backlog and Archive sidebar counts send the same filters scoped to their views
    // (`status=backlog`, `collection=archive`); the primary list page is the Queue's.
    const isSidebarCount = ({ query }: { query: URLSearchParams }) =>
      query.get('status') === 'backlog' || ['backlog', 'archive'].includes(query.get('collection') ?? '');
    const primaries = () => pages.filter((answered) => isCombined(answered) && !isSidebarCount(answered));
    await expect.poll(() => primaries().length).toBeGreaterThan(0);
    // Every primary answer is the whole result in one page: no next cursor and no follow-up page.
    for (const primary of primaries()) {
      expect(primary.nextCursor).toBeFalsy();
      expect(primary.slugs, primary.query.toString()).toEqual([match.slug]);
    }
    for (const counted of pages.filter((answered) => isCombined(answered) && isSidebarCount(answered)))
      expect(counted.slugs, counted.query.toString()).toEqual([]);
    expect(pages.some(({ query }) => query.has('cursor'))).toBe(false);

    await expect(rows).toHaveCount(1);
    await expect(rows.first()).toHaveAttribute('data-ticket-slug', match.slug);
    for (const decoy of decoys)
      await expect(page.locator(`[data-component="ticket-list"] [data-ticket-slug="${decoy.slug}"]`)).toHaveCount(0);
    await page.screenshot({ path: testInfo.outputPath('hs2-apwtgw-combined-wide.png'), animations: 'disabled' });
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});
