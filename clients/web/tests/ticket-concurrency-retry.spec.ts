import { expect, type Locator, type Page, test } from '@playwright/test';

import {
  controlInspectorResizeDelivery,
  expectPendingInspectorResize,
  releaseInspectorResizeDelivery,
} from './inspector-resize-delivery';
import { openMockedProject } from './open-mocked-project';
import { backOnPhone, openTicketOnPhone, phoneTicketView } from './phone-stack';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

// HS2-9S8CV1: a real Markdown checkout 409 names the ticket in its message (`ticket '<slug>' changed
// since it was read`), so the editors recognize the stale-token refusal by its typed `code`. Every
// conflict here comes from the real rebuilt server: another writer lands on the ticket in the instant
// before the browser's PATCH reaches it, exactly as an AI renewing its lease or adding a note would.

type Server = Awaited<ReturnType<typeof realTicketServer>>;
interface Seeded {
  id: string;
  slug: string;
}
interface Attempt {
  path: string;
  status: number;
  body: { error?: string; code?: string };
}

async function openRealProject(
  page: Page,
  server: Server,
  beforePatch: (attempt: number, path: string) => Promise<void>,
  afterGet?: (path: string) => void,
  beforeGetFulfill?: (path: string) => Promise<void>,
) {
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`,
    attempts: Attempt[] = [];
  await page.routeWebSocket(/.*/, (route) => {
    void route.close();
  });
  // HS2-SEZK6F: the project's change sockets reach the real server; every other socket stays closed.
  await routeProjectChangeSocket(page, server, server.checkoutId);
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({
      status: 201,
      json: { id: server.checkoutId, root: server.root, name: 'conflicts', stores: [server.store], apiPath },
    }),
  );
  await page.route(`**${apiPath}/**`, async (route) => {
    const request = route.request(),
      incoming = new URL(request.url()),
      path = incoming.pathname.slice(apiPath.length),
      patch = request.method() === 'PATCH' && /\/checkouts\/[^/]+\/tickets\/[^/]+$/u.test(path);
    try {
      if (patch) await beforePatch(attempts.length, decodeURIComponent(path));
      const response = await proxyFetch(route, {
        url: `${server.url}${path}${incoming.search}`,
        headers: { ...request.headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      // Recorded after the response is read, so it can trail the server's own write: assertions poll it.
      if (patch)
        attempts.push({
          path: decodeURIComponent(path),
          status: response.status(),
          body: (await response.json()) as Attempt['body'],
        });
      if (request.method() === 'GET') await beforeGetFulfill?.(decodeURIComponent(path));
      await route.fulfill({ response });
      if (request.method() === 'GET') afterGet?.(decodeURIComponent(path));
    } catch {
      await route.abort().catch(() => undefined);
    }
  });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/');
  await openMockedProject(page);
  return attempts;
}

async function seed(server: Server, title: string, details: string) {
  return server.request<Seeded>('/tickets', 'POST', { title, details });
}

async function stored(server: Server, ticket: Seeded) {
  return server.request<{ details: string; notes: Array<{ text: string }> }>(`/tickets/${ticket.id}`);
}

async function editDetails(page: Page, slug: string, value: string) {
  await page.locator(`[data-action="select-ticket-row"][data-ticket-slug="${slug}"]`).click();
  const inspector = page.locator('#app-right-rail');
  await inspector.getByRole('button', { name: 'Edit Ticket details' }).click({ position: { x: 4, y: 4 } });
  const editor = inspector.getByRole('textbox', { name: 'Ticket details' });
  await expect(editor).toBeVisible();
  await editor.fill(value);
  return editor;
}

function expectRealStaleRefusal(attempt: Attempt | undefined, slug: string) {
  expect(attempt?.status).toBe(409);
  expect(attempt?.body).toEqual({ error: `ticket '${slug}' changed since it was read`, code: 'ticket_changed' });
}

test('rebases and retries a real Markdown slug-bearing 409 instead of failing the edit (HS2-9S8CV1)', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const ticket = await seed(server, 'Real retry', 'Intro\nMiddle\nEnd');
    const attempts = await openRealProject(page, server, async (attempt) => {
      // An AI appends a line and records a note between the client's read and its save.
      if (attempt === 0) {
        await server.request(`/tickets/${ticket.id}`, 'PATCH', { details: 'Intro\nMiddle\nEnd\nAppended by the AI' });
        await server.request(`/tickets/${ticket.id}`, 'PATCH', { note: 'Lease renewed by the AI' });
      }
    });
    const editor = await editDetails(page, ticket.slug, 'Intro, edited locally\nMiddle\nEnd');
    await editor.blur();
    await expect
      .poll(async () => (await stored(server, ticket)).details)
      .toBe('Intro, edited locally\nMiddle\nEnd\nAppended by the AI');
    expectRealStaleRefusal(attempts[0], ticket.slug);
    await expect.poll(() => attempts.map((attempt) => attempt.status)).toEqual([409, 200]);
    expect((await stored(server, ticket)).notes.map((note) => note.text)).toEqual(['Lease renewed by the AI']);
    const inspector = page.locator('#app-right-rail');
    await expect(inspector.locator('[data-component="ticket-field-conflict"]')).toHaveCount(0);
    await expect(page.locator('.app-error')).toHaveCount(0);
    await inspector.getByRole('button', { name: 'Edit Ticket details' }).click({ position: { x: 4, y: 4 } });
    await expect(editor).toHaveValue('Intro, edited locally\nMiddle\nEnd\nAppended by the AI');
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

test('finishes a held real 409 retry for the inactive owner without touching the newer owner draft (HS2-9S8CV1)', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const owner = await seed(server, 'Inactive owner', 'First\nSecond'),
      next = await seed(server, 'Newer owner', 'Base of the newer owner');
    let releaseRetry!: () => void, signalRetry!: () => void;
    const retryHeld = new Promise<undefined>((resolve) => {
        releaseRetry = () => {
          resolve(undefined);
        };
      }),
      retryArrived = new Promise<undefined>((resolve) => {
        signalRetry = () => {
          resolve(undefined);
        };
      });
    const attempts = await openRealProject(page, server, async (attempt, path) => {
      if (!path.includes(owner.id)) return;
      if (attempt === 0) await server.request(`/tickets/${owner.id}`, 'PATCH', { note: 'Concurrent AI note' });
      // Hold the owner's rebased retry until the user has a newer draft open on another ticket.
      if (attempt === 1) {
        signalRetry();
        await retryHeld;
      }
    });
    await editDetails(page, owner.slug, 'First, edited\nSecond');
    // Selecting another ticket blurs the owner's editor: its save hits a real 409 and retries with no editor open.
    await page.locator(`[data-action="select-ticket-row"][data-ticket-slug="${next.slug}"]`).click();
    await retryArrived;
    const inspector = page.locator('#app-right-rail');
    await expect(inspector).toContainText('Newer owner');
    await inspector.getByRole('button', { name: 'Edit Ticket details' }).click({ position: { x: 4, y: 4 } });
    const editor = inspector.getByRole('textbox', { name: 'Ticket details' });
    await expect(editor).toHaveValue('Base of the newer owner');
    await editor.fill('Newer owner draft, still typing');
    const recovery = () =>
      page.evaluate((id) => {
        const key = Object.keys(localStorage).find(
          (item) => item.startsWith('hotsheet.ticket-draft:') && item.includes(id) && item.endsWith(':details'),
        );
        return key ? (JSON.parse(localStorage.getItem(key) ?? '{}') as { base?: string; draft?: string }) : undefined;
      }, next.id);
    await expect
      .poll(recovery)
      .toMatchObject({ base: 'Base of the newer owner', draft: 'Newer owner draft, still typing' });

    releaseRetry();
    await expect.poll(async () => (await stored(server, owner)).details).toBe('First, edited\nSecond');
    expectRealStaleRefusal(attempts[0], owner.slug);
    await expect.poll(() => attempts.map((attempt) => attempt.status)).toEqual([409, 200]);
    // Both attempts addressed the owner's qualified id, never the newly selected ticket.
    for (const attempt of attempts) {
      expect(attempt.path).toContain(owner.id);
      expect(attempt.path).not.toContain(next.id);
    }
    expect((await stored(server, owner)).notes.map((note) => note.text)).toEqual(['Concurrent AI note']);
    // The newer owner's draft, focus, recovery copy and base are untouched by the late completion.
    await expect(editor).toHaveValue('Newer owner draft, still typing');
    await expect(editor).toBeFocused();
    await expect(inspector).toContainText('Newer owner');
    await expect
      .poll(recovery)
      .toMatchObject({ base: 'Base of the newer owner', draft: 'Newer owner draft, still typing' });
    expect((await stored(server, next)).details).toBe('Base of the newer owner');
    await expect(page.locator('.app-error')).toHaveCount(0);

    // The newer owner then saves normally, its recovery copy clears, and a further edit saves on top.
    await editor.blur();
    await expect.poll(async () => (await stored(server, next)).details).toBe('Newer owner draft, still typing');
    await expect.poll(recovery).toBeUndefined();
    await inspector.getByRole('button', { name: 'Edit Ticket details' }).click({ position: { x: 4, y: 4 } });
    await editor.fill('Newer owner draft, saved twice');
    await editor.blur();
    await expect.poll(async () => (await stored(server, next)).details).toBe('Newer owner draft, saved twice');
    await expect
      .poll(() => attempts.filter((attempt) => attempt.path.includes(next.id)).map((attempt) => attempt.status))
      .toEqual([200, 200]);
    expect((await stored(server, owner)).details).toBe('First, edited\nSecond');
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

test('surfaces a true same-place conflict from a real 409 without a blind retry (HS2-9S8CV1)', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const ticket = await seed(server, 'True conflict', 'Intro\nMiddle');
    const attempts = await openRealProject(page, server, async (attempt) => {
      if (attempt === 0) await server.request(`/tickets/${ticket.id}`, 'PATCH', { details: 'Intro by the AI\nMiddle' });
    });
    const editor = await editDetails(page, ticket.slug, 'Intro by me\nMiddle');
    await editor.blur();
    const conflict = page.locator('#app-right-rail [data-component="ticket-field-conflict"]');
    await expect(conflict).toBeVisible();
    await expect(conflict).toContainText('Intro by the AI');
    expect(attempts).toHaveLength(1);
    expectRealStaleRefusal(attempts[0], ticket.slug);
    expect((await stored(server, ticket)).details).toBe('Intro by the AI\nMiddle');
    await conflict.getByRole('textbox', { name: 'Merged details' }).fill('Intro by me and the AI\nMiddle');
    await conflict.getByRole('button', { name: 'Apply Merged Value' }).click();
    await expect(conflict).toHaveCount(0);
    await expect.poll(async () => (await stored(server, ticket)).details).toBe('Intro by me and the AI\nMiddle');
    await expect.poll(() => attempts.at(-1)?.status).toBe(200);
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

test('a refresh re-deriving the open conflict keeps the merge Apply Merged Value saves (HS2-GDDXDH)', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const ticket = await seed(server, 'Refreshed conflict', 'Intro\nMiddle');
    const attempts = await openRealProject(page, server, async (attempt) => {
      if (attempt === 0) await server.request(`/tickets/${ticket.id}`, 'PATCH', { details: 'Intro by the AI\nMiddle' });
    });
    const editor = await editDetails(page, ticket.slug, 'Intro by me\nMiddle');
    await editor.blur();
    const inspector = page.locator('#app-right-rail'),
      conflict = inspector.locator('[data-component="ticket-field-conflict"]');
    await expect(conflict).toContainText('Intro by the AI');
    const merged = conflict.getByRole('textbox', { name: 'Merged details' });
    await merged.fill('Intro by me and the AI\nMiddle');
    // The AI retitles the ticket, so the refresh below is observable once it reconciles the inspector.
    await server.request(`/tickets/${ticket.id}`, 'PATCH', { title: 'Refreshed conflict, retitled' });
    // Choosing List View again moves focus out of the merge (publishing it) and refreshes the project,
    // which reads the selected ticket and derives the same details conflict over the open card.
    await page.getByRole('button', { name: 'List View' }).click();
    await expect(inspector).toContainText('Refreshed conflict, retitled');
    await expect(merged).toHaveValue('Intro by me and the AI\nMiddle');
    await conflict.getByRole('button', { name: 'Apply Merged Value' }).click();
    await expect(conflict).toHaveCount(0);
    await expect.poll(async () => (await stored(server, ticket)).details).toBe('Intro by me and the AI\nMiddle');
    await expect.poll(() => attempts.map((attempt) => attempt.status)).toEqual([409, 200]);
    await expect(page.locator('.app-error')).toHaveCount(0);
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

test('bounds real stale-token retries, keeps the failure through refresh, then saves the next edit (HS2-9S8CV1/HS2-4Q44N2)', async ({
  page,
}, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const ticket = await seed(server, 'Bounded retry', 'Original');
    let churning = true;
    const gets: string[] = [];
    const corruptPath = /\/checkouts\/[^/]+\/corrupt-tickets$/u,
      selectedPath = /\/checkouts\/[^/]+\/tickets\/[^/]+$/u;
    let holdNextCorrupt = false,
      corruptHeld = false,
      corruptGateReleased = false,
      selectedAfterRelease = false,
      releaseCorrupt!: () => void;
    const corruptGate = new Promise<void>((resolve) => {
      releaseCorrupt = resolve;
    });
    const attempts = await openRealProject(
      page,
      server,
      async (attempt) => {
        // Every save loses the race to another writer until the churn stops.
        if (churning) await server.request(`/tickets/${ticket.id}`, 'PATCH', { note: `Churn ${attempt}` });
      },
      (path) => {
        gets.push(path);
        if (corruptGateReleased && selectedPath.test(path)) selectedAfterRelease = true;
      },
      async (path) => {
        if (!holdNextCorrupt || !corruptPath.test(path)) return;
        holdNextCorrupt = false;
        corruptHeld = true;
        await corruptGate;
        corruptGateReleased = true;
      },
    );
    const editor = await editDetails(page, ticket.slug, 'Never lands');
    await editor.blur();
    // The first attempt plus four bounded retries, every one a real refusal, then the failure is shown. Each
    // attempt is a real write, re-read and refusal, so the whole sequence waits on attempts, not a fixed delay.
    await expect.poll(() => attempts.length, { timeout: 60_000 }).toBe(5);
    const banner = page.locator('.app-error');
    await expect(banner).toContainText(`ticket '${ticket.slug}' changed since it was read`);
    const indexPath = /\/checkouts\/[^/]+\/tickets$/u,
      indexBefore = gets.filter((path) => indexPath.test(path)).length;
    // A further competing write schedules a background project refresh after the error is already visible.
    // Hold the sibling corrupt-ticket response: the index GET alone cannot complete the refresh merge.
    holdNextCorrupt = true;
    await server.request(`/tickets/${ticket.id}`, 'PATCH', { note: 'After the refused edit' });
    await expect.poll(() => corruptHeld).toBe(true);
    await expect.poll(() => gets.filter((path) => indexPath.test(path)).length).toBeGreaterThan(indexBefore);
    await expect(banner).toContainText(`ticket '${ticket.slug}' changed since it was read`);
    await expect(editor).toHaveValue('Never lands');
    // A selected-ticket GET starts only after the complete index/corrupt merge has assigned its error.
    releaseCorrupt();
    await expect.poll(() => selectedAfterRelease).toBe(true);
    await expect(banner).toContainText(`ticket '${ticket.slug}' changed since it was read`);
    expect(attempts).toHaveLength(5);
    for (const attempt of attempts) expectRealStaleRefusal(attempt, ticket.slug);
    expect((await stored(server, ticket)).details).toBe('Original');
    // The refused draft stays in the open editor; once the churn stops, a further edit saves.
    await expect(editor).toHaveValue('Never lands');
    for (const [name, width, height] of [
      ['wide', 1440, 900],
      ['medium', 1024, 800],
      ['narrow', 390, 844],
      ['wide-again', 1440, 900],
    ] as const) {
      await page.setViewportSize({ width, height });
      await waitForSettledMotion(page);
      if (width >= 1024) {
        await expect
          .poll(() => page.locator('#app-left-rail').evaluate((node) => node.getBoundingClientRect().left))
          .toBe(0);
        await expect
          .poll(() =>
            page.locator('#app-right-rail').evaluate((node) => node.getBoundingClientRect().right <= innerWidth + 1),
          )
          .toBe(true);
      }
      await expect(banner).toBeVisible();
      await expect(banner).toContainText(`ticket '${ticket.slug}' changed since it was read`);
      if (process.env.HOTSHEET_CAPTURE_4Q44N2) {
        await page.screenshot({ path: testInfo.outputPath(`hs2-4q44n2-${name}.png`) });
        await banner.screenshot({ path: testInfo.outputPath(`hs2-4q44n2-banner-${name}.png`) });
      }
    }
    await banner.getByRole('button', { name: 'Dismiss Error' }).click();
    await expect(banner).toHaveCount(0);
    await expect(editor).toHaveValue('Never lands');
    churning = false;
    await editor.fill('Lands after reset');
    await editor.blur();
    await expect.poll(async () => (await stored(server, ticket)).details).toBe('Lands after reset');
    await expect.poll(() => attempts.at(-1)?.status).toBe(200);
    await expect(page.locator('#app-right-rail [data-component="ticket-field-conflict"]')).toHaveCount(0);
    await page.reload();
    await expect(banner).toHaveCount(0);
    await expect(page.locator('#app-right-rail')).toContainText('Lands after reset');
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

test('retries a real 409 from a linked reader through the same typed recognition (HS2-9S8CV1)', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const linked = await seed(server, 'Linked target', 'Top\nBottom'),
      host = await seed(server, 'Linking host', 'Host');
    await server.request(`/tickets/${host.id}`, 'PATCH', { note: `See ${linked.slug}.` });
    let raced = false;
    const attempts = await openRealProject(page, server, async () => {
      if (!raced) {
        raced = true;
        await server.request(`/tickets/${linked.id}`, 'PATCH', { details: 'Top\nBottom\nAppended by the AI' });
      }
    });
    await page.locator(`[data-action="select-ticket-row"][data-ticket-slug="${host.slug}"]`).click();
    await page.locator('#app-right-rail [data-action="open-linked-ticket"]').first().click();
    const reader = page.getByRole('dialog', { name: /^Read and edit / }).last();
    await expect(reader).toBeVisible();
    await reader.getByRole('button', { name: 'Edit Ticket details' }).click({ position: { x: 4, y: 4 } });
    const editor = reader.getByRole('textbox', { name: 'Ticket details' });
    await editor.fill('Top, edited in the reader\nBottom');
    await editor.blur();
    await expect
      .poll(async () => (await stored(server, linked)).details)
      .toBe('Top, edited in the reader\nBottom\nAppended by the AI');
    expectRealStaleRefusal(attempts[0], linked.slug);
    await expect.poll(() => attempts.map((attempt) => attempt.status)).toEqual([409, 200]);
    await expect(reader.locator('[data-component="ticket-field-conflict"]')).toHaveCount(0);
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

async function exerciseResponsiveConflict(page: Page, controlledResize: boolean) {
  test.setTimeout(180_000);
  if (controlledResize) await controlInspectorResizeDelivery(page);
  const server = await realTicketServer();
  const widths = [
      ['wide', 1440, 900],
      ['medium', 1024, 800],
      ['narrow', 390, 844],
      ['wide-again', 1440, 900],
    ] as const,
    /** `subject` names the outcome in the right rail, or on a phone in the ticket's pushed reader. */
    capture = async (state: string, slug: string, subject: (phone: boolean) => Locator) => {
      const rail = page.locator('#app-right-rail'),
        shell = page.locator('section#app');
      for (const [label, width, height] of widths) {
        const controlled = controlledResize && state === 'conflict' && label === 'narrow',
          phone = width < 1024;
        if (controlled) await page.evaluate(() => window.dispatchEvent(new Event('hs2-zv9m6r-arm-resize')));
        await page.setViewportSize({ width, height });
        if (controlled) await expectPendingInspectorResize(page);
        const readLayout = async () => {
          const value = (await shell.getAttribute('data-compact-navigation-active')) === 'true';
          if (controlled) await releaseInspectorResizeDelivery(page);
          return value;
        };
        // HS2-ZV9M6R/HS2-3HJP95: resize delivery can follow setViewportSize. Observe the new layout
        // before opening the ticket; desktop return also restores the saved rail preference in a later
        // animation frame. A phone has no right rail: a row tap pushes the ticket's reader (HS2-AZTESX).
        await expect.poll(readLayout).toBe(phone);
        if (phone) {
          await expect(rail).toHaveCount(0);
          await openTicketOnPhone(page, slug);
        } else await expect(rail).toHaveAttribute('data-collapsed', 'false');
        // Rails slide after a breakpoint change; wait until no finite animation is still running.
        await waitForSettledMotion(page);
        await subject(phone).scrollIntoViewIfNeeded();
        await expect(subject(phone)).toBeInViewport();
        await expect
          .poll(() => subject(phone).evaluate((node) => node.getBoundingClientRect().right <= innerWidth + 1))
          .toBe(true);
        if (width >= 1024)
          await expect
            .poll(() => page.locator('#app-left-rail').evaluate((node) => node.getBoundingClientRect().left))
            .toBe(0);
        const captureSlug = controlledResize ? 'hs2-zv9m6r-controlled' : 'hs2-zv9m6r';
        await page.screenshot({ path: `target/visual-captures/${captureSlug}-${state}-${label}.png` });
        if (phone) await backOnPhone(page);
      }
    };
  try {
    const ticket = await seed(
      server,
      'Real conflict outcome with a long title that has to wrap at narrow widths',
      'Intro\nMiddle',
    );
    const attempts = await openRealProject(page, server, async (attempt) => {
      if (attempt === 0) await server.request(`/tickets/${ticket.id}`, 'PATCH', { details: 'Intro by the AI\nMiddle' });
    });
    const editor = await editDetails(page, ticket.slug, 'Intro by me\nMiddle');
    await editor.blur();
    const conflict = page.locator('#app-right-rail [data-component="ticket-field-conflict"]');
    await expect(conflict).toBeVisible();
    expectRealStaleRefusal(attempts[0], ticket.slug);
    await capture('conflict', ticket.slug, (phone) =>
      phone ? phoneTicketView(page).locator('[data-component="ticket-field-conflict"]') : conflict,
    );
    await expect(conflict).toBeVisible();
    await expect(conflict).toContainText('Intro by the AI');
    await conflict.getByRole('textbox', { name: 'Merged details' }).fill('Intro by me and the AI\nMiddle');
    await conflict.getByRole('button', { name: 'Apply Merged Value' }).click();
    await expect(conflict).toHaveCount(0);
    await expect.poll(async () => (await stored(server, ticket)).details).toBe('Intro by me and the AI\nMiddle');
    await expect(page.locator('#app-right-rail')).toContainText('Intro by me and the AI');
    const saved = page.locator('#app-right-rail').getByRole('textbox', { name: 'Ticket details' });
    await expect(saved).toHaveValue('Intro by me and the AI\nMiddle');
    await capture('saved', ticket.slug, (phone) =>
      phone ? phoneTicketView(page).getByText('Intro by me and the AI').first() : saved,
    );
    await expect(saved).toHaveValue('Intro by me and the AI\nMiddle');
    await expect(page.locator('.app-error')).toHaveCount(0);
  } finally {
    if (controlledResize)
      await page.evaluate(() => window.dispatchEvent(new Event('hs2-zv9m6r-restore-resize'))).catch(() => undefined);
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
}

test('keeps the real-409 conflict and saved outcomes readable from wide to narrow and back (HS2-9S8CV1)', async ({
  page,
}) => {
  await exerciseResponsiveConflict(page, false);
});

test('delivers a pending real resize before opening the inspector (HS2-ZV9M6R)', async ({ page }) => {
  await exerciseResponsiveConflict(page, true);
});
