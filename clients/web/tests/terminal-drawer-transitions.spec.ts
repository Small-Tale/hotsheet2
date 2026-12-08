import { expect, type Page, test } from '@playwright/test';

import { openMockedProject } from './open-mocked-project';
import { waitForSettledMotion } from './settled-motion';
import { installTerminalFixture, project } from './terminal-feedback-fixture';

// HS2-AQ40G7: adding or removing a drawer tab never passes through the drawer's Project grid.
// The grid mounts every terminal as a tile (reparenting the live instance and claiming the tile's
// PTY size), so a one-frame detour redraws and resizes terminals the person never asked to see.

type TransitionWindow = typeof window & {
  __drawerModes: string[];
  __drawerGridMounts: number;
  __terminalFeedbackSockets: Array<{ url: string; sent: unknown[] }>;
};

function deferred() {
  let resolve: () => void = () => undefined;
  const promise = new Promise<void>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

/** Gate terminal create and delete behind promises so the pending state is observable. */
async function installGatedTerminals(page: Page) {
  const sessions = [
      { id: 'nano', alive: true, busy: false, cwd: project.root },
      { id: 'second', alive: true, busy: false, cwd: project.root },
    ],
    gates = { create: deferred(), remove: deferred() };
  await page.route(
    (url) => /\/terminals(\/[^/]+)?$/.test(url.pathname) && url.pathname.startsWith(project.apiPath),
    async (route) => {
      const request = route.request(),
        path = new URL(request.url()).pathname,
        id = path.match(/\/terminals\/([^/]+)$/)?.[1];
      if (request.method() === 'POST' && !id) {
        await gates.create.promise;
        sessions.push({ id: 'terminal-new', alive: true, busy: false, cwd: project.root });
        return route.fulfill({ status: 201, json: sessions.at(-1) });
      }
      if (request.method() === 'DELETE' && id) {
        await gates.remove.promise;
        sessions.splice(
          sessions.findIndex((session) => session.id === id),
          1,
        );
        return route.fulfill({ status: 204, body: '' });
      }
      if (!id) return route.fulfill({ json: sessions });
      return route.fallback();
    },
  );
  return gates;
}

async function recordDrawerModes(page: Page) {
  await page.evaluate(() => {
    const target = window as TransitionWindow;
    target.__drawerModes = [];
    target.__drawerGridMounts = 0;
    const record = () => {
      const drawer = document.querySelector<HTMLElement>('[data-component="terminal-drawer"]');
      const mode = drawer?.dataset.mode ?? 'none';
      if (target.__drawerModes.at(-1) !== mode) target.__drawerModes.push(mode);
      if (drawer?.querySelector('[data-component="terminal-dashboard"]')) target.__drawerGridMounts += 1;
    };
    record();
    new MutationObserver(record).observe(document.body, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ['data-mode'],
    });
  });
}

/** Each attach socket's sent-message count, so later claims are read per socket. */
function sentCounts(page: Page) {
  return page.evaluate(() =>
    (window as TransitionWindow).__terminalFeedbackSockets.map((socket) => socket.sent.length),
  );
}

/** Visible resize claims sent after `counts`; a parked terminal only sends `visible:false`. */
function visibleClaimsSince(page: Page, counts: number[]) {
  return page.evaluate(
    (before) =>
      (window as TransitionWindow).__terminalFeedbackSockets.flatMap((socket, index) =>
        socket.sent
          .slice(before[index] ?? 0)
          .filter(
            (value): value is string =>
              typeof value === 'string' && value.includes('"resize"') && value.includes('"visible":true'),
          )
          .map((value) => ({ url: socket.url, value })),
      ),
    counts,
  );
}

for (const width of [1280, 900, 390]) {
  test(`adds and removes a drawer terminal without passing through the Project grid at ${width}px (HS2-AQ40G7)`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 800 });
    await installTerminalFixture(page);
    const gates = await installGatedTerminals(page);
    await page.goto('/');
    await openMockedProject(page);
    await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
    const drawer = page.locator('[data-component="terminal-drawer"]');
    await drawer.locator('[data-tab-kind="terminal"][data-terminal-id="nano"] .kui-tab-bar-item__select').click();
    await expect(drawer).toHaveAttribute('data-mode', 'dedicated');
    await expect(drawer.locator('[data-component="terminal-viewport"][data-terminal-id="nano"]')).toHaveAttribute(
      'data-connection',
      'connected',
    );
    await recordDrawerModes(page);

    // Add: a pending tab is selected at once and shows a busy placeholder until the terminal exists.
    await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
    await drawer.getByRole('menuitem', { name: 'Terminal' }).click();
    const pendingTab = drawer.locator('[data-pending-tab-id]');
    await expect(pendingTab).toHaveCount(1);
    await expect(pendingTab.getByRole('tab')).toHaveAttribute('aria-selected', 'true');
    await expect(pendingTab).toHaveAttribute('aria-busy', 'true');
    await expect(pendingTab.getByRole('tab')).toHaveAccessibleName('Terminal');
    await expect(drawer).toHaveAttribute('data-mode', 'pending');
    await expect(drawer.locator('.terminal-drawer__content [aria-busy="true"]')).toBeVisible();
    // From here the previous terminal is parked; any visible claim but the new tab's would be a grid tile.
    const claimsBefore = await sentCounts(page);
    await drawer.screenshot({ path: `target/visual-captures/hs2-aq40g7-pending-tab-${width}.png` });
    if (width === 1280) {
      // Wide to narrow to wide while starting: the placeholder keeps the selection throughout.
      for (const next of [390, 1280]) {
        await page.setViewportSize({ width: next, height: 800 });
        await expect(drawer).toHaveAttribute('data-mode', 'pending');
        await expect(pendingTab.getByRole('tab')).toHaveAttribute('aria-selected', 'true');
        await drawer.screenshot({ path: `target/visual-captures/hs2-aq40g7-pending-tab-resized-${next}.png` });
      }
    }
    gates.create.resolve();
    const created = drawer.locator('[data-tab-kind="terminal"][data-terminal-id="terminal-new"]');
    await expect(created.getByRole('tab')).toHaveAttribute('aria-selected', 'true');
    await expect(pendingTab).toHaveCount(0);
    await expect(drawer).toHaveAttribute('data-mode', 'dedicated');
    await expect(
      drawer.locator('[data-component="terminal-viewport"][data-terminal-id="terminal-new"]'),
    ).toHaveAttribute('data-connection', 'connected');

    // Remove: closing the selected tab selects its neighbor directly.
    await created.hover();
    await created.locator('[data-action="close-terminal-tab"]').click();
    await expect(
      drawer.locator('[data-tab-kind="terminal"][data-terminal-id="second"]').getByRole('tab'),
    ).toHaveAttribute('aria-selected', 'true');
    gates.remove.resolve();
    await expect(created).toHaveCount(0);
    await expect(drawer).toHaveAttribute('data-mode', 'dedicated');

    const recorded = await page.evaluate(() => ({
      modes: (window as TransitionWindow).__drawerModes,
      gridMounts: (window as TransitionWindow).__drawerGridMounts,
    }));
    expect(recorded.modes).toEqual(['dedicated', 'pending', 'dedicated']);
    expect(recorded.gridMounts).toBe(0);
    // No size claim reaches a grid tile: every visible claim after the add is a dedicated terminal's.
    const claims = await visibleClaimsSince(page, claimsBefore);
    expect(claims.filter((claim) => !/terminals\/(terminal-new|second)\/attach/.test(claim.url))).toEqual([]);
  });
}

test('a hung terminal create becomes a recoverable drawer error and Retry can start a session (HS2-S2T4VJ)', async ({
  page,
}) => {
  await installTerminalFixture(page);
  let attempts = 0;
  let requestedId: string | undefined;
  const first = deferred();
  await page.route(
    (url) => url.pathname === `${project.apiPath}/terminals`,
    async (route) => {
      if (route.request().method() !== 'POST')
        return route.fulfill({
          json: [
            { id: 'nano', alive: true, busy: true, cwd: project.root, progress: 50 },
            ...(attempts >= 2 && requestedId ? [{ id: requestedId, alive: true, busy: false, cwd: project.root }] : []),
          ],
        });
      const body = route.request().postDataJSON() as { id: string };
      attempts += 1;
      if (attempts === 1) {
        requestedId = body.id;
        await first.promise;
        try {
          await route.abort('failed');
        } catch {
          /* The client already aborted the timed-out request. */
        }
        return;
      }
      expect(body.id).toBe(requestedId);
      await route.fulfill({ status: 201, json: { id: body.id, alive: true, busy: false, cwd: project.root } });
    },
  );
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
  const drawer = page.locator('[data-component="terminal-drawer"]');
  await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
  await drawer.getByRole('menuitem', { name: 'Terminal' }).click();
  await expect(drawer).toHaveAttribute('data-mode', 'pending');
  await expect(drawer).toHaveAttribute('data-mode', 'failed', { timeout: 20_000 });
  first.resolve();
  await expect(drawer.getByText('Terminal Could Not Start')).toBeVisible();
  await expect(drawer.getByText(/15 seconds/)).toBeVisible();
  await expect(page.getByText('Preparing terminals')).toHaveCount(0);
  for (const width of [1280, 900, 390, 1280]) {
    await page.setViewportSize({ width, height: 800 });
    await expect(drawer).toHaveAttribute('data-mode', 'failed');
    await expect(drawer.getByRole('button', { name: 'Retry' })).toBeVisible();
    await expect(drawer.getByRole('button', { name: 'Close', exact: true })).toBeVisible();
    await drawer.screenshot({ path: `target/visual-captures/hs2-s2t4vj-failed-${width}.png` });
    if (width === 1280 || width === 390)
      await page.screenshot({ path: `target/visual-captures/hs2-s2t4vj-app-${width}.png` });
  }
  await page.setViewportSize({ width: 2048, height: 1128 });
  await page.screenshot({ path: 'target/visual-captures/hs2-s2t4vj-after-2048.png' });
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.emulateMedia({ colorScheme: 'dark' });
  await drawer.screenshot({ path: 'target/visual-captures/hs2-s2t4vj-failed-1280-dark.png' });
  await drawer.getByRole('button', { name: 'Retry' }).click();
  await expect.poll(() => attempts).toBe(2);
  await expect(drawer.locator(`[data-tab-kind="terminal"][data-terminal-id="${requestedId}"]`)).toBeVisible();
  await expect(drawer).toHaveAttribute('data-mode', 'dedicated');
});

test('a hung terminal list after create fails the drawer and releases the create queue (HS2-S2T4VJ)', async ({
  page,
}) => {
  await installTerminalFixture(page);
  const listGate = deferred();
  let created = false;
  let postCount = 0;
  await page.route(
    (url) => url.pathname === `${project.apiPath}/terminals`,
    async (route) => {
      if (route.request().method() === 'POST') {
        postCount += 1;
        if (postCount > 1) return route.fulfill({ status: 503, body: 'unavailable' });
        created = true;
        const body = route.request().postDataJSON() as { id: string };
        return route.fulfill({
          status: 201,
          json: { id: body.id, alive: true, busy: false, cwd: project.root },
        });
      }
      if (created) await listGate.promise;
      return route.fulfill({ json: [{ id: 'nano', alive: true, busy: true, cwd: project.root }] });
    },
  );
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
  const drawer = page.locator('[data-component="terminal-drawer"]');
  await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
  await drawer.getByRole('menuitem', { name: 'Terminal' }).click();
  await expect(drawer).toHaveAttribute('data-mode', 'failed', { timeout: 20_000 });
  await expect(drawer.getByText('Terminal Could Not Start')).toBeVisible();
  await expect(drawer.getByText(/did not appear in the terminal list/)).toBeVisible();
  await expect(page.getByText('Preparing terminals')).toHaveCount(0);
  await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
  await drawer.getByRole('menuitem', { name: 'Terminal' }).click();
  await expect.poll(() => postCount).toBe(2);
  listGate.resolve();
});

// HS2-98K3F2: the HS2-YAME3D failed-placeholder close through the shipped drawer. A create is held
// while the person closes the tab it started from (and, in the second case, every other tab); the
// create then fails, and closing the failed tab selects the last open tab, or the Project grid,
// never the closed tab, and the remembered selection names what is shown.
for (const closeEveryTab of [false, true]) {
  test(`closing a failed placeholder after ${closeEveryTab ? 'every tab' : 'its origin tab'} closed selects ${closeEveryTab ? 'the Project grid' : 'the last open tab'} (HS2-98K3F2)`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 800 });
    await installTerminalFixture(page);
    const sessions = [
        { id: 'nano', alive: true, busy: false, cwd: project.root },
        { id: 'second', alive: true, busy: false, cwd: project.root },
      ],
      create = deferred(),
      deleted: string[] = [];
    await page.route(
      (url) => /\/terminals(\/[^/]+)?$/.test(url.pathname) && url.pathname.startsWith(project.apiPath),
      async (route) => {
        const request = route.request(),
          id = new URL(request.url()).pathname.match(/\/terminals\/([^/]+)$/)?.[1];
        if (request.method() === 'POST' && !id) {
          await create.promise;
          return route.fulfill({ status: 500, body: 'no pty' });
        }
        if (request.method() === 'DELETE' && id) {
          deleted.push(id);
          sessions.splice(
            sessions.findIndex((session) => session.id === id),
            1,
          );
          return route.fulfill({ status: 204, body: '' });
        }
        if (!id) return route.fulfill({ json: sessions });
        return route.fallback();
      },
    );
    await page.goto('/');
    await openMockedProject(page);
    await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
    await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
    const drawer = page.locator('[data-component="terminal-drawer"]');
    const tab = (id: string) => drawer.locator(`[data-tab-kind="terminal"][data-terminal-id="${id}"]`);
    await tab('second').locator('.kui-tab-bar-item__select').click();
    await expect(tab('second').getByRole('tab')).toHaveAttribute('aria-selected', 'true');
    await expect(drawer).toHaveAttribute('data-mode', 'dedicated');

    // The create is held: its placeholder is selected while the origin tab (and maybe every tab) closes.
    await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
    await drawer.getByRole('menuitem', { name: 'Terminal' }).click();
    const pendingTab = drawer.locator('[data-pending-tab-id]');
    await expect(pendingTab.getByRole('tab')).toHaveAttribute('aria-selected', 'true');
    const closing = closeEveryTab ? ['second', 'nano'] : ['second'];
    for (const id of closing) {
      await tab(id).hover();
      await tab(id).locator('[data-action="close-terminal-tab"]').click();
      await expect(tab(id)).toHaveCount(0);
    }
    expect(deleted).toEqual(closing);
    // Closing other tabs leaves the placeholder selected.
    await expect(pendingTab.getByRole('tab')).toHaveAttribute('aria-selected', 'true');
    await expect(drawer).toHaveAttribute('data-mode', 'pending');

    create.resolve();
    await expect(drawer).toHaveAttribute('data-mode', 'failed');
    await expect(drawer.getByText('Terminal Could Not Start')).toBeVisible();
    await recordDrawerModes(page);
    await drawer.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(pendingTab).toHaveCount(0);

    const expected = closeEveryTab ? 'grid' : 'nano';
    if (closeEveryTab) {
      await expect(drawer).toHaveAttribute('data-mode', 'grid');
    } else {
      await expect(tab('nano').getByRole('tab')).toHaveAttribute('aria-selected', 'true');
      await expect(drawer).toHaveAttribute('data-mode', 'dedicated');
      await expect(drawer.locator('[data-component="terminal-viewport"][data-terminal-id="nano"]')).toHaveAttribute(
        'data-connection',
        'connected',
      );
    }
    // The remembered selection is what the drawer shows, never the closed tab.
    await expect
      .poll(() =>
        page.evaluate((key) => localStorage.getItem(key), `hotsheet.project.${project.id}.terminal-drawer-selection`),
      )
      .toBe(expected);
    // The drawer went from the failed placeholder straight to its new selection, never via a closed tab.
    const modes = await page.evaluate(() => (window as TransitionWindow).__drawerModes);
    expect(modes).toEqual(['failed', closeEveryTab ? 'grid' : 'dedicated']);
    await waitForSettledMotion(page);
    await drawer.screenshot({
      path: `target/visual-captures/hs2-98k3f2-failed-close-${closeEveryTab ? 'grid' : 'last-tab'}.png`,
    });
  });
}
