import { expect, type Page, test, type Worker } from '@playwright/test';

import { defined } from '../src/test-defined';
import { appRequests } from './app-requests';
import { installProjects, openBothProjects, projects, row } from './change-stream-project-fixture';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch } from './real-ticket-server';
import { activityEvent, ticketChangeEvent } from './server-event-fixtures';

/**
 * HS2-SH9179: the shared change-stream worker, opted in through its local setting, follows two
 * projects' live streams from a dedicated worker while the user switches, searches, and updates.
 */

/** Open both projects with their streams in one dedicated change-stream worker. */
async function openBothProjectsInWorker(page: Page) {
  await page.addInitScript(() => {
    localStorage.setItem('hotsheet.change-stream-worker', 'true');
    localStorage.setItem('hotsheet.change-stream-shared-worker', 'false');
    // See `enableWorker` (HS2-5598QK).
    localStorage.setItem('hotsheet.change-stream-worker-ready-timeout-ms', '30000');
  });
  const workers: string[] = [];
  page.on('worker', (worker) => workers.push(worker.url()));
  const fixture = await installProjects(page);
  await openBothProjects(page);
  await expect.poll(() => workers.filter((url) => url.includes('change-stream')).length).toBe(1);
  return fixture;
}

test('follows two projects through the shared change-stream worker during switching and search', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const fixture = await openBothProjectsInWorker(page);

  // Sustained activity on both projects, interleaved with switching and searching.
  // Server-shaped low-importance activity: only its delivery volume matters here (HS2-F3S1ZZ).
  const activity = (index: number) =>
    activityEvent('git', {
      id: `activity-${index}`,
      ts: '2026-11-01T01:01:00Z',
      tool: 'codex',
      kind: 'tool_call',
      summary: 'codex called hotsheet_list',
      importance: 'low',
    });
  for (let index = 0; index < 20; index += 1) {
    fixture.emit(projects.alpha.id, activity(index));
    fixture.emit(projects.beta.id, activity(index));
  }
  const beta02 = row('BETA02', 'Beta second');
  fixture.rows[projects.beta.id] = [...defined(fixture.rows[projects.beta.id]), beta02];
  fixture.emit(projects.beta.id, ticketChangeEvent('created', beta02));
  await page.getByRole('tab', { name: 'Beta' }).click();
  await expect(page.locator('[data-ticket-slug="HS2-BETA02"]')).toBeVisible();
  const alpha2 = row('ALPHA2', 'Alpha second');
  fixture.rows[projects.alpha.id] = [...defined(fixture.rows[projects.alpha.id]), alpha2];
  fixture.emit(projects.alpha.id, ticketChangeEvent('created', alpha2));
  await page.getByRole('tab', { name: 'Alpha' }).click();
  await expect(page.locator('[data-ticket-slug="HS2-ALPHA2"]')).toBeVisible();
  await page.getByRole('button', { name: 'Search tickets' }).click();
  await page.getByRole('searchbox', { name: 'Search tickets' }).fill('second');
  fixture.rows[projects.alpha.id] = defined(fixture.rows[projects.alpha.id]).map((ticket) =>
    ticket.id === 'ALPHA2' ? { ...ticket, title: 'Alpha second updated' } : ticket,
  );
  fixture.emit(projects.alpha.id, ticketChangeEvent('updated', alpha2));
  await expect(page.locator('[data-ticket-slug="HS2-ALPHA2"]')).toContainText('Alpha second updated');
  await page.getByRole('button', { name: 'Clear search' }).click();
  // The worker owns every change transport: the main thread opened no change socket of its own.
  expect([...fixture.sockets.values()].flat()).toEqual([]);
});

// Split from the switching scenario so neither long flow nears the test budget under heavy parallel load (HS2-5598QK).
test('the shared change-stream worker idles on bounded long polls and stops a closed project', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const fixture = await openBothProjectsInWorker(page);
  // Both streams follow a cursor before the idle baseline, so their handshakes are not counted as idle polls.
  await expect
    .poll(() =>
      [projects.alpha.id, projects.beta.id].every((id) =>
        fixture.polls.some(
          (poll) => poll.startsWith(`${id}?`) && new URLSearchParams(poll.slice(poll.indexOf('?') + 1)).has('since'),
        ),
      ),
    )
    .toBe(true);

  // Idle: the worker's streams sit on pending long polls (this fixture refuses the worker's
  // socket upgrade), so the idle request rate stays bounded instead of looping.
  const idlePolls = fixture.polls.length;
  await page.waitForTimeout(3_000);
  expect(fixture.polls.length - idlePolls).toBeLessThanOrEqual(8);
  expect(fixture.held.get(projects.alpha.id)?.length ?? 0).toBeLessThanOrEqual(1);

  // Closing a project cancels its stream in the worker: its polls stop while the other continues.
  await page.getByRole('tab', { name: 'Beta' }).click();
  const betaPolls = () => fixture.polls.filter((poll) => poll.startsWith(`${projects.beta.id}?`)).length;
  await page.getByRole('button', { name: 'Close Beta' }).click();
  await page.getByRole('button', { name: 'Close Project' }).click();
  await expect(page.getByRole('tab', { name: 'Beta' })).toHaveCount(0);
  const afterClose = betaPolls();
  const alpha3 = row('ALPHA3', 'Alpha third');
  fixture.rows[projects.alpha.id] = [...defined(fixture.rows[projects.alpha.id]), alpha3];
  fixture.emit(projects.alpha.id, ticketChangeEvent('created', alpha3));
  await expect(page.locator('[data-ticket-slug="HS2-ALPHA3"]')).toBeVisible();
  await page.waitForTimeout(1_500);
  expect(betaPolls()).toBe(afterClose);
});

test('keeps the main-thread stream when the worker setting is off', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  const workers: string[] = [];
  page.on('worker', (worker) => workers.push(worker.url()));
  const fixture = await installProjects(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Add Project' }).click();
  await page.getByRole('button', { name: 'Local Project' }).click();
  await expect(page.locator('[data-ticket-slug="HS2-BETA01"]')).toBeVisible();
  const beta02 = row('BETA02', 'Beta second');
  fixture.rows[projects.beta.id] = [...defined(fixture.rows[projects.beta.id]), beta02];
  fixture.emit(projects.beta.id, ticketChangeEvent('created', beta02));
  await expect(page.locator('[data-ticket-slug="HS2-BETA02"]')).toBeVisible();
  expect(workers.filter((url) => url.includes('change-stream'))).toEqual([]);
});

/** HS2-9XF60G: crash the bundled worker for real by throwing an uncaught error inside it. */
async function crashWorker(worker: Worker) {
  await worker.evaluate(() => {
    setTimeout(() => {
      throw new Error('Simulated change-stream worker crash (HS2-9XF60G)');
    }, 0);
  });
}
const streamWorkers = (workers: Worker[]) => workers.filter((worker) => worker.url().includes('change-stream'));
const enableWorker = (page: Page) =>
  page.addInitScript(() => {
    localStorage.setItem('hotsheet.change-stream-worker', 'true');
    localStorage.setItem('hotsheet.change-stream-shared-worker', 'false');
    // The dev server compiles the worker's module graph on demand, which under heavy parallel load
    // can exceed the bundled worker's 2 s ready timeout and silently fall back to main-thread streams.
    // These scenarios are about a worker that did start, so wait for its real `ready` (HS2-5598QK).
    localStorage.setItem('hotsheet.change-stream-worker-ready-timeout-ms', '30000');
  });

for (const mode of ['main-thread', 'worker'] as const)
  test(`a ${mode} stream applies a change made between the ticket load and its handshake (HS2-SQKJYG)`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 900 });
    if (mode === 'worker') await enableWorker(page);
    const workers: Worker[] = [];
    page.on('worker', (worker) => workers.push(worker));
    const fixture = await installProjects(page);
    const beta = projects.beta.id,
      handshake = fixture.holdHandshake(beta);
    await page.goto('/');
    await openMockedProject(page);
    await page.getByRole('button', { name: 'Add Project' }).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await expect(page.locator('[data-ticket-slug="HS2-BETA01"]')).toBeVisible();
    // Beta's tickets were read and its stream's handshake is pending: the window is open.
    await expect.poll(handshake.arrived).toBe(true);
    const loadsBefore = fixture.ticketLoads.get(beta) ?? 0;
    const beta02 = row('BETA02', 'Beta second');
    fixture.rows[beta] = [...defined(fixture.rows[beta]), beta02];
    fixture.emit(beta, ticketChangeEvent('created', beta02));
    // The handshake answers with the cursor that already includes the change, so the stream never
    // delivers it: the read's stamp (1) is below the handshake (2), and only that gap is replayed.
    handshake.release();
    await expect(page.locator('[data-ticket-slug="HS2-BETA02"]')).toBeVisible();
    await expect(page.locator('[data-ticket-slug="HS2-BETA02"]')).toHaveCount(1);
    expect(fixture.polls.filter((poll) => poll.startsWith(`${beta}?timeout_ms=0&since=1&`))).toHaveLength(1);
    if (mode === 'worker') {
      expect(streamWorkers(workers)).toHaveLength(1);
      expect([...fixture.sockets.values()].flat(), 'the worker owns the streams').toEqual([]);
    } else expect(streamWorkers(workers)).toEqual([]);
    // Reconciled once; idle time reads no tickets and holds a bounded number of change polls.
    expect((fixture.ticketLoads.get(beta) ?? 0) - loadsBefore).toBeGreaterThanOrEqual(1);
    await expect
      .poll(() =>
        fixture.polls.some(
          (poll) => poll.startsWith(`${beta}?`) && new URLSearchParams(poll.slice(poll.indexOf('?') + 1)).has('since'),
        ),
      )
      .toBe(true);
    const idleLoads = new Map(fixture.ticketLoads),
      idlePolls = fixture.polls.length;
    await page.waitForTimeout(3_000);
    expect(fixture.ticketLoads).toEqual(idleLoads);
    expect(fixture.polls.length - idlePolls).toBeLessThanOrEqual(8);
    // A later change still arrives exactly once: the reconcile did not disturb the cursor.
    const beta03 = row('BETA03', 'Beta third');
    fixture.rows[beta] = [...fixture.rows[beta], beta03];
    fixture.emit(beta, ticketChangeEvent('created', beta03));
    await expect(page.locator('[data-ticket-slug="HS2-BETA03"]')).toBeVisible();
    await expect(page.locator('[data-ticket-slug="HS2-BETA02"]')).toHaveCount(1);
  });

test('a crashed worker restarts and replays from the last applied cursor without duplicates', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await enableWorker(page);
  const workers: Worker[] = [];
  page.on('worker', (worker) => workers.push(worker));
  const fixture = await installProjects(page);
  await openBothProjects(page);
  await expect.poll(() => streamWorkers(workers).length).toBe(1);
  const sinceOf = (projectId: string) =>
    fixture.polls
      .filter((poll) => poll.startsWith(`${projectId}?`))
      .map((poll) => new URLSearchParams(poll.slice(poll.indexOf('?') + 1)).get('since'));
  const loads = (projectId: string) => fixture.ticketLoads.get(projectId) ?? 0;
  // A worker that has spawned may not have subscribed yet: a change published before a project's stream
  // handshake is not part of this scenario (HS2-4FGEQ5), so wait until both streams follow a cursor.
  await expect
    .poll(() => [projects.alpha.id, projects.beta.id].every((id) => sinceOf(id).some((since) => since !== null)))
    .toBe(true);
  const alpha2 = row('ALPHA2', 'Alpha second');
  fixture.rows[projects.alpha.id] = [...defined(fixture.rows[projects.alpha.id]), alpha2];
  fixture.emit(projects.alpha.id, ticketChangeEvent('created', alpha2));
  await expect(page.locator('[data-ticket-slug="HS2-ALPHA2"]')).toBeVisible();
  const applied = { alpha: fixture.cursor.get(projects.alpha.id)!, beta: fixture.cursor.get(projects.beta.id)! };
  // The scenario needs a worker that became ready: one that misses the host's ready timeout falls back to
  // main-thread sockets for good, and crashing it would test nothing (HS2-4FGEQ5).
  expect([...fixture.sockets.values()].flat(), 'the worker still owns both streams before the crash').toEqual([]);

  await crashWorker(defined(streamWorkers(workers)[0]));
  // A change published while the worker is down must be replayed by its replacement.
  const beta02 = row('BETA02', 'Beta second');
  fixture.rows[projects.beta.id] = [...defined(fixture.rows[projects.beta.id]), beta02];
  fixture.emit(projects.beta.id, ticketChangeEvent('created', beta02));
  await expect.poll(() => streamWorkers(workers).length).toBe(2);
  // The restarted worker resumes each project from what the main thread already applied.
  await expect.poll(() => sinceOf(projects.alpha.id)).toContain(String(applied.alpha));
  await expect.poll(() => sinceOf(projects.beta.id)).toContain(String(applied.beta));
  await page.getByRole('tab', { name: 'Beta' }).click();
  await expect(page.locator('[data-ticket-slug="HS2-BETA02"]')).toHaveCount(1);
  // Selecting a project tab reloads its tickets once. Its rows are already rendered, so wait for that
  // reload itself before taking the baseline; on a slow runner it otherwise lands after the baseline and
  // is charged to the next change (HS2-4FGEQ5).
  const beforeSwitch = loads(projects.alpha.id);
  await page.getByRole('tab', { name: 'Alpha' }).click();
  await expect.poll(() => loads(projects.alpha.id)).toBeGreaterThan(beforeSwitch);
  await expect(page.locator('[data-ticket-slug="HS2-ALPHA2"]')).toHaveCount(1);
  // Replay repeats nothing: one new change costs at most one ticket reload.
  const alphaLoads = loads(projects.alpha.id);
  const alpha3 = row('ALPHA3', 'Alpha third');
  fixture.rows[projects.alpha.id] = [...defined(fixture.rows[projects.alpha.id]), alpha3];
  fixture.emit(projects.alpha.id, ticketChangeEvent('created', alpha3));
  await expect(page.locator('[data-ticket-slug="HS2-ALPHA3"]')).toBeVisible();
  // A later change is the settle point: a project's deliveries apply in order, so once it renders, any
  // repeated ALPHA3 delivery has already been applied and counted. Two changes, at most two reloads.
  const alpha4 = row('ALPHA4', 'Alpha fourth');
  fixture.rows[projects.alpha.id] = [...defined(fixture.rows[projects.alpha.id]), alpha4];
  fixture.emit(projects.alpha.id, ticketChangeEvent('created', alpha4));
  await expect(page.locator('[data-ticket-slug="HS2-ALPHA4"]')).toBeVisible();
  expect(loads(projects.alpha.id) - alphaLoads).toBeLessThanOrEqual(2);
  await expect(page.locator('[data-ticket-slug="HS2-ALPHA3"]')).toHaveCount(1);
  // Still worker-owned: the main thread never opened its own change socket.
  expect([...fixture.sockets.values()].flat()).toEqual([]);
});

test('a crash-looping worker falls back to main-thread streams for both projects', async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 800 });
  await enableWorker(page);
  const workers: Worker[] = [];
  page.on('worker', (worker) => workers.push(worker));
  const fixture = await installProjects(page);
  await openBothProjects(page);
  // Four crashes inside the restart window exceed the three allowed restarts.
  for (let crash = 1; crash <= 4; crash += 1) {
    await expect.poll(() => streamWorkers(workers).length).toBe(crash);
    await crashWorker(defined(streamWorkers(workers)[crash - 1]));
  }
  await fixture.socketFor(projects.alpha.id);
  await fixture.socketFor(projects.beta.id);
  await page.waitForTimeout(1_000);
  expect(streamWorkers(workers)).toHaveLength(4);
  const beta02 = row('BETA02', 'Beta second');
  fixture.rows[projects.beta.id] = [...defined(fixture.rows[projects.beta.id]), beta02];
  fixture.emit(projects.beta.id, ticketChangeEvent('created', beta02));
  const alpha2 = row('ALPHA2', 'Alpha second');
  fixture.rows[projects.alpha.id] = [...defined(fixture.rows[projects.alpha.id]), alpha2];
  fixture.emit(projects.alpha.id, ticketChangeEvent('created', alpha2));
  await expect(page.locator('[data-ticket-slug="HS2-ALPHA2"]')).toBeVisible();
  await page.getByRole('tab', { name: 'Beta' }).click();
  await expect(page.locator('[data-ticket-slug="HS2-BETA02"]')).toBeVisible();
});

test('a version-skewed worker falls back to main-thread streams for both projects', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await enableWorker(page);
  await page.addInitScript(() => {
    // Simulate a stale cached worker bundle: its ready message advertises another protocol.
    const NativeWorker = window.Worker;
    window.Worker = class extends NativeWorker {
      override addEventListener(
        type: string,
        listener: EventListenerOrEventListenerObject | null,
        options?: boolean | AddEventListenerOptions,
      ) {
        if (!listener) return;
        if (type !== 'message' || typeof listener !== 'function') {
          super.addEventListener(type, listener, options);
          return;
        }
        super.addEventListener(
          type,
          (event) => {
            const data = event.data as { type?: string } | undefined;
            listener.call(
              this,
              data?.type === 'ready' ? new MessageEvent('message', { data: { ...data, protocol: 999 } }) : event,
            );
          },
          options,
        );
      }
    };
  });
  const workers: Worker[] = [];
  page.on('worker', (worker) => workers.push(worker));
  const fixture = await installProjects(page);
  await openBothProjects(page);
  await fixture.socketFor(projects.alpha.id);
  await fixture.socketFor(projects.beta.id);
  expect(streamWorkers(workers)).toHaveLength(1);
  const alpha2 = row('ALPHA2', 'Alpha second');
  fixture.rows[projects.alpha.id] = [...defined(fixture.rows[projects.alpha.id]), alpha2];
  fixture.emit(projects.alpha.id, ticketChangeEvent('created', alpha2));
  await expect(page.locator('[data-ticket-slug="HS2-ALPHA2"]')).toBeVisible();
  const beta02 = row('BETA02', 'Beta second');
  fixture.rows[projects.beta.id] = [...defined(fixture.rows[projects.beta.id]), beta02];
  fixture.emit(projects.beta.id, ticketChangeEvent('created', beta02));
  await page.getByRole('tab', { name: 'Beta' }).click();
  await expect(page.locator('[data-ticket-slug="HS2-BETA02"]')).toBeVisible();
});

test('a worker-owned bridge socket relays the host client build to the newer-version notice (HS2-WHW3M1)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await enableWorker(page);
  const workers: Worker[] = [];
  page.on('worker', (worker) => workers.push(worker));
  await installProjects(page);
  const MUX = '/__hotsheet/change-mux/poll';
  const STAMPED = 'bundle-0123456789abcdef';
  // Registered after the fixture, so these run first: the projects advertise the change bridge, and
  // the document is stamped with another bundle than the dev bridge serves.
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      path = new URL(request.url()).pathname;
    if (request.resourceType() === 'document') {
      const response = await proxyFetch(route);
      const html = (await response.text()).replace(
        /(<meta name="hotsheet-client-build" content=")[^"]*(")/u,
        `$1${STAMPED}$2`,
      );
      return route.fulfill({ response, body: html });
    }
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) {
      const root = (request.postDataJSON() as { root: string }).root;
      return route.fulfill({
        status: 201,
        json: { ...(root === projects.beta.root ? projects.beta : projects.alpha), changeMuxPath: MUX },
      });
    }
    if (path === MUX) {
      const polls = (request.postDataJSON() as { polls: { project: string; since?: number; timeout_ms: number }[] })
        .polls;
      // A genuine long poll: idle, it stays pending until its bounded timeout.
      if (polls.every((poll) => poll.since !== undefined && poll.timeout_ms > 0))
        await new Promise((resolve) => setTimeout(resolve, Math.min(2_000, ...polls.map((poll) => poll.timeout_ms))));
      return route
        .fulfill({
          json: {
            version: 1,
            results: polls.map((poll) => ({
              project: poll.project,
              status: 200,
              body: { cursor: 1, events: [], overflow: false },
            })),
          },
        })
        .catch(() => undefined);
    }
    return route.fallback();
  });
  await openBothProjects(page);
  expect(await page.locator('meta[name="hotsheet-client-build"]').getAttribute('content')).toBe(STAMPED);
  await expect.poll(() => streamWorkers(workers).length).toBe(1);
  // The worker's socket reaches the real dev bridge, which has no session for these projects: its
  // `closed` answer carries the dev server's build, which the worker relays to this page.
  const notice = page.locator('[data-component="client-update-notice-banner"]');
  await expect(notice).toBeVisible();
  await expect(notice).toContainText('A newer version of Hot Sheet is available');
  await page.screenshot({
    path: 'target/visual-captures/hs2-whw3m1-worker-client-update-notice-1280.png',
    animations: 'disabled',
  });
  // Still worker-owned: no fallback started main-thread project sockets or a second worker.
  expect(streamWorkers(workers)).toHaveLength(1);
});
