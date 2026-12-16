import { expect, type Locator, type Page, test } from '@playwright/test';

import type { FullTicket, MilestoneWrite } from '../src/api';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

/**
 * HS2-HC6CVE: milestones focus ticket views. List View gives each ticket view one lane per shown
 * milestone (latest due date first) and Other Milestones; both layouts get a focus strip, and each
 * view remembers its own choice (HS2-FTX6RC). The shown milestones are the three open milestones due
 * soonest plus the viewer's pins (HS2-P7VXRC). All data is synthetic.
 */
type Server = Awaited<ReturnType<typeof realTicketServer>>;

async function connectProject(page: Page, browserName: string, server: Server) {
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  if (browserName === 'webkit') {
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
  } else {
    await routeProjectChangeSocket(page, server, server.checkoutId);
  }
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/u, (route) =>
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
  await page.goto('/', { waitUntil: 'domcontentloaded' });
  await test.step('open the isolated checkout', () => openMockedProject(page), { timeout: 35_000 });
}

const laneIds = (page: Page) =>
  page
    .locator('[data-component="ticket-board-column"]')
    .evaluateAll((columns) => columns.map((column) => (column as HTMLElement).dataset.columnId));
const inColumn = (page: Page, columnId: string, slug: string) =>
  page.locator(`[data-component="ticket-board-column"][data-column-id="${columnId}"] [data-ticket-slug="${slug}"]`);
const selectView = (page: Page, view: string) =>
  page.locator(`[data-action="select-view"][data-item-id="${view}"]`).click();

async function settings(page: Page) {
  const navigation = page.getByRole('navigation', { name: 'Project Settings' });
  if (!(await navigation.isVisible())) await page.getByLabel('Settings View').click();
  await navigation.getByRole('button', { name: 'Milestones', exact: true }).click();
  return page.getByRole('region', { name: 'Milestones Settings' });
}

/** The strip's horizontal geometry against the board it sits above. */
const stripGeometry = (group: Locator) =>
  group.evaluate((node) => {
    const board = node.closest('[data-component="ticket-board"]')!.getBoundingClientRect(),
      strip = node.getBoundingClientRect(),
      first = node.querySelector('label')!.getBoundingClientRect();
    return {
      centerOffset: Math.abs(strip.left + strip.width / 2 - (board.left + board.width / 2)),
      firstChipInset: first.left - board.left,
      scrollLeft: node.scrollLeft,
      overflows: node.scrollWidth > node.clientWidth + 1,
      rightEdge: strip.right,
    };
  });

/** The focus strip's chips against the board's top edge and the first column header below them (HS2-PNQX7K). */
const stripSpacing = (group: Locator) =>
  group.evaluate((node) => {
    const board = node.closest('[data-component="ticket-board"]')!,
      chips = node.querySelector('label')!.getBoundingClientRect(),
      header = board.querySelector('.ticket-board-column__header')!.getBoundingClientRect(),
      top = board.getBoundingClientRect().top;
    return { above: Math.round(chips.top - top), below: Math.round(header.top - chips.bottom) };
  });

test('HS2-HC6CVE pinned milestones focus every ticket view in List and Columns View', async ({
  page,
  browserName,
}, testInfo) => {
  test.setTimeout(240_000);
  const server = await realTicketServer();
  const checkout = `/checkouts/${server.checkoutId}`;
  const capture = (name: string) =>
    page.screenshot({ path: testInfo.outputPath(`milestone-focus-${name}.png`), animations: 'disabled' });
  try {
    const milestone = async (title: string, due_on?: string) =>
      (await server.request<MilestoneWrite>(`${checkout}/milestones`, 'POST', { title, due_on })).milestone;
    const later = await milestone('1.2', '2030-09-01');
    const next = await milestone('1.1', '2030-06-01');
    const localization = await milestone('Localization for launch markets', '2030-04-01');
    const stable = await milestone('1.0 Stable', '2030-03-01');
    const accessibility = await milestone('Accessibility audit and fixes', '2030-02-01');
    const beta = await milestone('Public Beta', '2029-12-01');
    const docs = await milestone('Docs refresh');
    const ticket = async (title: string, milestoneId?: string, status?: string) => {
      const created = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
        title,
        milestone: milestoneId,
      });
      if (status) await server.request(`${checkout}/tickets/${created.id}`, 'PATCH', { status });
      return created;
    };
    const laterWork = await ticket('Ship the 1.2 installer', later.id);
    const nextWork = await ticket('Review the 1.1 notes', next.id, 'started');
    const stableWork = await ticket('Sign the 1.0 build', stable.id);
    const docsWork = await ticket('Refresh the API docs', docs.id);
    const loose = await ticket('Triage incoming reports');
    const parked = await ticket('Plan the 1.1 follow-up', next.id, 'backlog');
    const archived = await ticket('Publish the beta recap', beta.id, 'archive');
    const trashed = await ticket('Drop the old 1.2 installer', later.id, 'deleted');
    // HS2-FTX6RC: a custom view of the release tickets.
    await server.request(`/views`, 'PUT', [{ id: 'release', name: 'Release work', query: 'the' }]);
    await server.request(`${checkout}/milestones/${beta.id}/close`, 'POST', { reason: 'completed' });
    // Pins are personal to this viewer; the closed Public Beta stays pinned.
    for (const pinned of [later, next, localization, accessibility, beta])
      await server.request(`${checkout}/milestone-settings/${pinned.id}/pin`, 'PUT', { pinned: true });

    await page.setViewportSize({ width: 1440, height: 900 });
    await connectProject(page, browserName, server);
    const lanes = page.getByRole('group', { name: 'Milestone lanes' });
    const lane = (id: string) => `milestone:${id}`;

    await test.step('Queue in List View shows open pinned and default lanes, latest due first, then Other Milestones', async () => {
      await page.getByLabel('List View').click();
      await selectView(page, 'all');
      await expect(lanes).toBeVisible();
      // 1.0 Stable is unpinned but among the three open milestones due soonest (HS2-P7VXRC).
      await expect
        .poll(() => laneIds(page))
        .toEqual([
          lane(later.id),
          lane(next.id),
          lane(localization.id),
          lane(stable.id),
          lane(accessibility.id),
          'milestone-other',
        ]);
      await expect(inColumn(page, lane(later.id), laterWork.slug)).toBeVisible();
      await expect(inColumn(page, lane(next.id), nextWork.slug)).toBeVisible();
      await expect(inColumn(page, lane(stable.id), stableWork.slug)).toBeVisible();
      for (const other of [docsWork, loose]) await expect(inColumn(page, 'milestone-other', other.slug)).toBeVisible();
      await expect(
        page.locator('[data-column-id="milestone-other"]').getByRole('button', {
          name: 'Select all Other Milestones tickets',
        }),
      ).toBeVisible();
      // HS2-FTX6RC: List View has the focus strip above the lanes too.
      await expect(page.getByRole('radiogroup', { name: 'Milestone focus' })).toBeVisible();
      await expect(
        page.getByRole('radiogroup', { name: 'Milestone focus' }).getByRole('radio', { name: 'All', exact: true }),
      ).toBeChecked();
      await capture('queue-list-1440');
    });

    await test.step('Backlog hides the closed pin and Archive shows its lane', async () => {
      await selectView(page, 'backlog');
      await expect
        .poll(() => laneIds(page))
        .toEqual([
          lane(later.id),
          lane(next.id),
          lane(localization.id),
          lane(stable.id),
          lane(accessibility.id),
          'milestone-other',
        ]);
      await expect(inColumn(page, lane(next.id), parked.slug)).toBeVisible();
      await selectView(page, 'archive');
      await expect
        .poll(() => laneIds(page))
        .toEqual([
          lane(later.id),
          lane(next.id),
          lane(localization.id),
          lane(stable.id),
          lane(accessibility.id),
          lane(beta.id),
          'milestone-other',
        ]);
      await expect(inColumn(page, lane(beta.id), archived.slug)).toBeVisible();
      await capture('archive-list-1440');
    });

    await test.step('Changing pins in Settings regroups the Queue lanes', async () => {
      const region = await settings(page);
      const pin = (title: string) => region.getByRole('button', { name: `Pin ${title}`, exact: true });
      await expect(pin(next.title)).toHaveAttribute('aria-pressed', 'true');
      await pin(stable.title).click();
      await pin(next.title).click();
      await expect(pin(stable.title)).toHaveAttribute('aria-pressed', 'true');
      await expect(pin(next.title)).toHaveAttribute('aria-pressed', 'false');
      await expect
        .poll(async () =>
          [...(await server.request<{ pinned_ids: string[] }>(`${checkout}/milestone-settings`)).pinned_ids].sort(),
        )
        .toEqual([later.id, localization.id, stable.id, accessibility.id, beta.id].sort());
      await page.getByLabel('List View').click();
      await selectView(page, 'all');
      await expect
        .poll(() => laneIds(page))
        .toEqual([lane(later.id), lane(localization.id), lane(stable.id), lane(accessibility.id), 'milestone-other']);
      await expect(inColumn(page, lane(stable.id), stableWork.slug)).toBeVisible();
      await expect(inColumn(page, 'milestone-other', nextWork.slug)).toBeVisible();
    });

    const strip = page.getByRole('radiogroup', { name: 'Milestone focus' });
    const radio = (name: string) => strip.getByRole('radio', { name, exact: true });

    await test.step('Queue in Columns View offers All, Pinned, and each open pin, centered while it fits', async () => {
      await page.getByLabel('Columns View').click();
      await expect(strip).toBeVisible();
      await expect
        .poll(() =>
          strip.getByRole('radio').evaluateAll((inputs) => inputs.map((input) => input.parentElement?.textContent)),
        )
        .toEqual(['All', 'Pinned', '1.2', localization.title, stable.title, accessibility.title]);
      await expect(radio('All')).toBeChecked();
      const wide = await stripGeometry(strip);
      expect(wide.overflows).toBe(false);
      expect(wide.centerOffset).toBeLessThanOrEqual(4);
      await expect(lanes).toHaveCount(0);
      await expect(inColumn(page, 'not-started', docsWork.slug)).toBeVisible();
      await capture('queue-columns-centered-1440');
    });

    await test.step('The strip sits near the board top with more room below it than above (HS2-PNQX7K)', async () => {
      for (const width of [1440, 1024, 1700, 1440]) {
        await page.setViewportSize({ width, height: 900 });
        const space = await stripSpacing(strip);
        expect(space).toEqual({ above: 0, below: 8 });
        await capture(`hs2-pnqx7k-strip-${width}`);
      }
    });

    await test.step('Pinned shows the union of the strip milestones and one chip shows one milestone', async () => {
      await radio('Pinned').check();
      await expect(inColumn(page, 'not-started', laterWork.slug)).toBeVisible();
      await expect(inColumn(page, 'not-started', stableWork.slug)).toBeVisible();
      for (const hidden of [docsWork, loose, nextWork])
        await expect(page.locator(`[data-ticket-slug="${hidden.slug}"]`)).toHaveCount(0);
      await radio(stable.title).check();
      await expect(inColumn(page, 'not-started', stableWork.slug)).toBeVisible();
      await expect(page.locator(`[data-ticket-slug="${laterWork.slug}"]`)).toHaveCount(0);
      // A focused column counts its matches.
      await expect(page.locator('[data-column-id="not-started"] [aria-label="1 tickets"]')).toBeVisible();
    });

    await test.step('Reload keeps the pins and the chosen focus', async () => {
      await page.reload();
      await expect(strip).toBeVisible({ timeout: 30_000 });
      await expect(radio(stable.title)).toBeChecked();
      await expect(inColumn(page, 'not-started', stableWork.slug)).toBeVisible();
      await expect(page.locator(`[data-ticket-slug="${laterWork.slug}"]`)).toHaveCount(0);
      await radio('All').check();
      await expect(inColumn(page, 'not-started', laterWork.slug)).toBeVisible();
      await expect(inColumn(page, 'started', nextWork.slug)).toBeVisible();
    });

    await test.step('Archive in Columns View focuses its column and remembers its own choice (HS2-FTX6RC)', async () => {
      await selectView(page, 'archive');
      await expect(page.locator('[data-component="ticket-board-column"][data-column-id="archive"]')).toBeVisible();
      await expect(strip).toBeVisible();
      // Archive keeps the closed pinned Public Beta, which Queue leaves out.
      await expect(radio(beta.title)).toBeVisible();
      await radio(beta.title).check();
      await expect(inColumn(page, 'archive', archived.slug)).toBeVisible();
      await capture('hs2-ftx6rc-archive-columns-1440');
      await selectView(page, 'all');
      await expect(radio('All')).toBeChecked();
      await expect(radio(beta.title)).toHaveCount(0);
      await expect(inColumn(page, 'not-started', laterWork.slug)).toBeVisible();
      await selectView(page, 'archive');
      await expect(radio(beta.title)).toBeChecked();
    });

    await test.step('List View: a choice keeps its lanes in Archive, Backlog, Trash, and a custom view (HS2-FTX6RC)', async () => {
      await page.getByLabel('List View').click();
      // Archive's remembered Public Beta carries over to its lanes: one lane, no Other Milestones.
      await expect.poll(() => laneIds(page)).toEqual([lane(beta.id)]);
      await expect(inColumn(page, lane(beta.id), archived.slug)).toBeVisible();
      await radio('All').check();
      await selectView(page, 'backlog');
      await expect(radio('All')).toBeChecked();
      await radio('1.2').check();
      await expect.poll(() => laneIds(page)).toEqual([lane(later.id)]);
      await radio('Pinned').check();
      // Backlog leaves the closed Public Beta pin out; Other Milestones shows only under All.
      await expect
        .poll(() => laneIds(page))
        .toEqual([lane(later.id), lane(localization.id), lane(stable.id), lane(accessibility.id)]);
      await capture('hs2-ftx6rc-backlog-list-pinned-1440');
      await selectView(page, 'custom:release');
      await expect(strip).toBeVisible();
      await radio(stable.title).check();
      await expect.poll(() => laneIds(page)).toEqual([lane(stable.id)]);
      await expect(inColumn(page, lane(stable.id), stableWork.slug)).toBeVisible();
      await capture('hs2-ftx6rc-custom-list-1440');
      await selectView(page, 'trash');
      await expect(strip).toBeVisible();
      await expect(radio('All')).toBeChecked();
      await expect
        .poll(() => laneIds(page))
        .toEqual([
          lane(later.id),
          lane(localization.id),
          lane(stable.id),
          lane(accessibility.id),
          lane(beta.id),
          'milestone-other',
        ]);
      await expect(inColumn(page, lane(later.id), trashed.slug)).toBeVisible();
      await capture('hs2-ftx6rc-trash-list-1440');
    });

    await test.step('Reload keeps each view its own choice (HS2-FTX6RC)', async () => {
      await page.reload();
      await expect(strip).toBeVisible({ timeout: 30_000 });
      // Trash lists only itself in the sidebar; leave it through Queue, whose choice stayed All.
      await selectView(page, 'all');
      await expect(radio('All')).toBeChecked();
      await selectView(page, 'custom:release');
      await expect(radio(stable.title)).toBeChecked();
      await expect.poll(() => laneIds(page)).toEqual([lane(stable.id)]);
      await selectView(page, 'backlog');
      await expect(radio('Pinned')).toBeChecked();
      await radio('All').check();
      await selectView(page, 'custom:release');
      await radio('All').check();
      await selectView(page, 'all');
      await expect(radio('All')).toBeChecked();
      await page.getByLabel('Columns View').click();
      await expect(inColumn(page, 'not-started', laterWork.slug)).toBeVisible();
    });

    await test.step('Wide to medium to 390 to wide: the strip scrolls from its leading edge when it must', async () => {
      for (const [step, width] of [1100, 390, 1440].entries()) {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
        // HS2-TQCRFJ: the shell enters and leaves the phone layout on the window's resize event, which
        // WebKit delivers after the viewport change returns. Until then the desktop shell (1024px
        // minimum, open sidebar) still lays out inside the clipping app root, so the document's scroll
        // width already reads the new width while the strip sits 272px to the right. Measure the
        // settled layout instead: the shell's breakpoint state matches the width and rail motion has stopped.
        await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute('data-mobile', String(width < 1024));
        await waitForSettledMotion(page);
        await expect(strip).toBeVisible();
        await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth)).toBe(width);
        const geometry = await stripGeometry(strip);
        if (geometry.overflows) {
          // Too wide to center: the strip starts at its leading edge and scrolls inside itself.
          expect(geometry.scrollLeft).toBe(0);
          expect(geometry.firstChipInset).toBeLessThanOrEqual(24);
        } else expect(geometry.centerOffset).toBeLessThanOrEqual(4);
        if (width === 390) {
          expect(geometry.overflows).toBe(true);
          await strip.evaluate((node) => {
            node.scrollLeft = node.scrollWidth;
          });
          await expect(radio(accessibility.title)).toBeInViewport();
          await radio(accessibility.title).check();
          await expect(page.locator(`[data-ticket-slug="${laterWork.slug}"]`)).toHaveCount(0);
          await capture(`${step}-queue-columns-overflow-390`);
          await radio('All').check();
        } else {
          if (width === 1440) expect(geometry.overflows).toBe(false);
          await capture(`${step}-queue-columns-${width}`);
        }
      }
      await page.getByLabel('List View').click();
      await expect(lanes).toBeVisible();
      await expect
        .poll(() => laneIds(page))
        .toEqual([lane(later.id), lane(localization.id), lane(stable.id), lane(accessibility.id), 'milestone-other']);
      await capture('queue-list-1440-after-narrow');
    });
  } finally {
    await server.stop(page);
  }
});

// HS2-P7VXRC: a viewer with no pins, like a fresh browser or a remote tab (pins are private to each
// requester), still sees the three open milestones due soonest. Pinned appears only with a pin.
test('HS2-P7VXRC shows the open milestones due soonest to a viewer with no pins', async ({
  page,
  browserName,
}, testInfo) => {
  test.setTimeout(180_000);
  const server = await realTicketServer();
  const checkout = `/checkouts/${server.checkoutId}`;
  const capture = (name: string) =>
    page.screenshot({ path: testInfo.outputPath(`hs2-p7vxrc-${name}.png`), animations: 'disabled' });
  try {
    const milestone = async (title: string, due_on?: string) =>
      (await server.request<MilestoneWrite>(`${checkout}/milestones`, 'POST', { title, due_on })).milestone;
    const future = await milestone('Future Work');
    const late = await milestone('2.1', '2031-06-01');
    const beta = await milestone('2.0 Beta', '2030-11-01');
    const alpha = await milestone('2.0 Alpha', '2030-08-01');
    const patch = await milestone('1.9 Patch', '2030-08-01');
    const shipped = await milestone('1.8', '2030-01-01');
    await server.request(`${checkout}/milestones/${shipped.id}/close`, 'POST', { reason: 'completed' });
    const ticket = async (title: string, milestoneId?: string) =>
      server.request<FullTicket>(`${checkout}/tickets`, 'POST', { title, milestone: milestoneId });
    const betaWork = await ticket('Polish the 2.0 beta installer', beta.id);
    const alphaWork = await ticket('Cut the 2.0 alpha', alpha.id);
    const patchWork = await ticket('Backport the 1.9 fix', patch.id);
    const lateWork = await ticket('Plan 2.1', late.id);
    const someday = await ticket('Sketch a plugin store', future.id);
    expect((await server.request<{ pinned_ids: string[] }>(`${checkout}/milestone-settings`)).pinned_ids).toEqual([]);

    await page.setViewportSize({ width: 1440, height: 900 });
    await connectProject(page, browserName, server);
    const lanes = page.getByRole('group', { name: 'Milestone lanes' });
    const lane = (id: string) => `milestone:${id}`;
    const strip = page.getByRole('radiogroup', { name: 'Milestone focus' });
    const radio = (name: string) => strip.getByRole('radio', { name, exact: true });
    const choices = () =>
      strip.getByRole('radio').evaluateAll((inputs) => inputs.map((input) => input.parentElement?.textContent));

    await test.step('List View lanes: the three dated open milestones due soonest, newest first', async () => {
      await page.getByLabel('List View').click();
      await selectView(page, 'all');
      await expect(lanes).toBeVisible();
      // Equal due dates order by name; the undated Future Work and the later 2.1 stay in Other Milestones.
      await expect
        .poll(() => laneIds(page))
        .toEqual([lane(beta.id), lane(patch.id), lane(alpha.id), 'milestone-other']);
      await expect(inColumn(page, lane(beta.id), betaWork.slug)).toBeVisible();
      await expect(inColumn(page, lane(alpha.id), alphaWork.slug)).toBeVisible();
      await expect(inColumn(page, lane(patch.id), patchWork.slug)).toBeVisible();
      for (const other of [lateWork, someday])
        await expect(inColumn(page, 'milestone-other', other.slug)).toBeVisible();
      await capture('list-1440');
    });

    await test.step('Columns View strip: All and the default milestones, no Pinned', async () => {
      await page.getByLabel('Columns View').click();
      await expect(strip).toBeVisible();
      await expect.poll(choices).toEqual(['All', beta.title, patch.title, alpha.title]);
      await radio(alpha.title).check();
      await expect(inColumn(page, 'not-started', alphaWork.slug)).toBeVisible();
      await expect(page.locator(`[data-ticket-slug="${betaWork.slug}"]`)).toHaveCount(0);
      await capture('columns-1440');
      await radio('All').check();
    });

    await test.step('Pinning adds Pinned and the pinned milestone; unpinning removes both again', async () => {
      await server.request(`${checkout}/milestone-settings/${future.id}/pin`, 'PUT', { pinned: true });
      await page.reload();
      await expect(strip).toBeVisible({ timeout: 30_000 });
      await expect.poll(choices).toEqual(['All', 'Pinned', beta.title, patch.title, alpha.title, future.title]);
      await radio('Pinned').check();
      await expect(inColumn(page, 'not-started', someday.slug)).toBeVisible();
      await expect(page.locator(`[data-ticket-slug="${betaWork.slug}"]`)).toHaveCount(0);
      await server.request(`${checkout}/milestone-settings/${future.id}/pin`, 'PUT', { pinned: false });
      await page.reload();
      await expect(strip).toBeVisible({ timeout: 30_000 });
      // The remembered Pinned falls back to All while nothing is pinned.
      await expect.poll(choices).toEqual(['All', beta.title, patch.title, alpha.title]);
      await expect(radio('All')).toBeChecked();
      await expect(inColumn(page, 'not-started', betaWork.slug)).toBeVisible();
    });

    await test.step('Medium, phone, and back to wide keep the default strip', async () => {
      for (const width of [1100, 390, 1440]) {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
        await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute('data-mobile', String(width < 1024));
        await waitForSettledMotion(page);
        await expect(strip).toBeVisible();
        await expect.poll(choices).toEqual(['All', beta.title, patch.title, alpha.title]);
        await capture(`columns-${width}`);
      }
    });
  } finally {
    await server.stop(page);
  }
});
