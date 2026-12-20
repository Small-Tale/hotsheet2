import { mkdir, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';

import { expect, type Page, test } from '@playwright/test';
import WebSocket from 'ws';

import { isRecord, tryParseJson } from '../src/json-value';
import { ORCHESTRATION_RUN_EVENTS_TOPIC, ORCHESTRATION_TIMELINE_TOPIC } from '../src/realtime-protocol';
import { defined } from '../src/test-defined';
import { openMockedProject, projectTab } from './open-mocked-project';
import { resizeTo, syntheticTool, visibleShare } from './orchestration-real-fixtures';
import { setLeftRail } from './project-sidebar-layout';
import { openUpstreamSocket, proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

/**
 * HS2-J89JC7: the Orchestration view through the real shell against a real server. The project is
 * its own orchestration target ("Self"), so the plan, the run and the inspector's run controls are
 * real records. Synthetic tickets only.
 */
type Server = Awaited<ReturnType<typeof realTicketServer>>;
const TARGET = '01ARZ3NDEKTSV4RRFFQ69G5FJ8';
const scheduler = { role: 'ai', id: 'scheduler-1' };

async function send(server: Server, method: string, path: string, body?: unknown) {
  const response = await fetch(`${server.url}${path}`, {
    method,
    headers: { 'content-type': 'application/json', 'X-Hotsheet-Secret': server.secret },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await response.text();
  if (!response.ok) throw new Error(`${method} ${path}: ${response.status} ${text}`);
  return JSON.parse(text) as Record<string, unknown>;
}

/** HS2-W27N1D: the Orchestration view is offered for a project whose Project Type is Orchestration. */
async function asOrchestrationProject(server: Server) {
  await send(server, 'PUT', `/checkouts/${server.checkoutId}/orchestration/project-type`, {
    project_type: 'orchestration',
    actor: { role: 'human' },
  });
}

/** Declare this project as its own target, bind it, and remember the scheduler's dispatch rule (HS2-XHQ1EH). */
async function declareSelf(server: Server, rememberDispatch = true) {
  const base = `/checkouts/${server.checkoutId}/orchestration`;
  const added = await send(server, 'POST', `${base}/targets`, {
    target_id: TARGET,
    label: 'Self',
    expected_revision: null,
  });
  const candidate = await send(server, 'POST', `${base}/inspect`, {
    destination: { kind: 'local', checkout_id: server.checkoutId },
  });
  await send(server, 'PUT', `${base}/targets/${TARGET}/binding`, {
    target: { owner_checkout_id: server.checkoutId, target_id: TARGET },
    expected_manifest_revision: added.revision,
    expected_binding_revision: 0,
    previous_destination: null,
    destination: candidate.destination,
  });
  if (rememberDispatch)
    await send(server, 'POST', `${base}/permission-rules`, {
      target_id: TARGET,
      action: 'work_start',
      actor: { role: 'human', id: 'maintainer' },
    });
}

async function planAndDispatch(server: Server) {
  const base = `/checkouts/${server.checkoutId}/orchestration`;
  const goal = await server.request<{ id: string; slug: string }>('/tickets', 'POST', {
    title: 'Ship the synthetic sign-on',
  });
  const first = await server.request<{ id: string; slug: string; connection_id: string }>('/tickets', 'POST', {
    title: 'Add the synthetic token endpoint',
  });
  const second = await server.request<{ id: string; slug: string }>('/tickets', 'POST', {
    title: 'Add the synthetic login page',
  });
  const define = (native: string, prerequisites: object[]) =>
    send(server, 'POST', `${base}/readiness/define`, {
      ticket: { native_id: goal.id },
      target_id: TARGET,
      connection_id: first.connection_id,
      native_id: native,
      prerequisites,
      actor: scheduler,
    });
  await define(first.id, []);
  await define(second.id, [
    { kind: 'ticket', target_id: TARGET, connection_id: first.connection_id, native_id: first.id, gates: 'none' },
  ]);
  return {
    goal,
    first,
    second,
    dispatch: () =>
      send(server, 'POST', `${base}/runs`, {
        ticket: { native_id: goal.id },
        target_id: TARGET,
        connection_id: first.connection_id,
        native_id: first.id,
        operation_id: 'op-view',
        worker_id: 'browser-worker',
        actor: scheduler,
      }),
  };
}

/**
 * Open the project through the real shell. `routes` installs a spec's own mocks after the API proxy
 * and before the page loads: an orchestration project opens straight in its Orchestration view
 * (HS2-BRRSYM), so a mock installed after opening misses the view's first reads.
 */
async function openProject(page: Page, server: Server, name: string, routes?: () => Promise<void>) {
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  await page.routeWebSocket(/.*/, (route) => {
    void route.close();
  });
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({
      status: 201,
      json: { id: server.checkoutId, root: server.root, name, stores: [server.store], apiPath },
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
  await routes?.();
  await page.goto('/');
  await openMockedProject(page);
}

const columnTitles = (page: Page) =>
  page
    .locator('[data-orchestration-view="true"] [data-component="ticket-board-column"]')
    .evaluateAll((columns) => columns.map((column) => column.getAttribute('aria-label') ?? ''));

const capture = async (page: Page, name: string, ticket = 'hs2-j89jc7') => {
  // Rails and sheets slide; capture once every finite animation has finished.
  await waitForSettledMotion(page);
  await page.screenshot({ path: test.info().outputPath(`${ticket}-${name}.png`) });
};

test('HS2-J89JC7 a project that is not an orchestration project has no Orchestration view', async ({ page }) => {
  const server = await realTicketServer();
  try {
    await resizeTo(page, { width: 1440, height: 900 });
    await openProject(page, server, 'Plain Project');
    await expect(page.locator('[data-segment-value="workers"]').first()).toBeVisible();
    await expect(page.locator('[data-segment-value="orchestration"]')).toHaveCount(0);
  } finally {
    await server.stop(page);
  }
});

test('HS2-BRRSYM switching back to an orchestration project shows its Orchestration view again', async ({ page }) => {
  test.setTimeout(120_000);
  const orchestration = await realTicketServer(),
    software = await realTicketServer();
  try {
    await send(orchestration, 'PUT', `/checkouts/${orchestration.checkoutId}/orchestration/targets`, {
      expected_revision: null,
      targets: [],
    });
    await asOrchestrationProject(orchestration);
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    const servers = [
      { server: orchestration, name: 'Launch' },
      { server: software, name: 'Plain Project' },
    ];
    let opened = 0;
    await page.route(/\/__hotsheet\/folders\/choose$/, (route) => route.fulfill({ json: { path: software.root } }));
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) => {
      const { server, name } = defined(servers[Math.min(opened++, 1)]);
      const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
      return route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name, stores: [server.store], apiPath },
      });
    });
    for (const { server } of servers) {
      const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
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
    }
    await resizeTo(page, { width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    const selected = (mode: string) => page.locator(`[data-segment-value="${mode}"][aria-pressed="true"]`).first();
    // A first visit to an orchestration project opens its Orchestration view.
    await expect(selected('orchestration')).toBeVisible({ timeout: 30_000 });
    await page.getByRole('button', { name: 'Add Project' }).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await expect(projectTab(page, 'Plain Project')).toBeVisible({ timeout: 30_000 });
    // The software project shows its ticket view; the person picks Columns there.
    await expect(selected('list')).toBeVisible({ timeout: 30_000 });
    await page.locator('[data-segment-value="board"]').first().click();
    await expect(selected('board')).toBeVisible();
    await projectTab(page, 'Launch').click();
    await expect(selected('orchestration')).toBeVisible({ timeout: 30_000 });
    await projectTab(page, 'Plain Project').click();
    await expect(selected('board')).toBeVisible({ timeout: 30_000 });
    // A ticket view chosen in the orchestration project is what it shows next time, apart from Columns.
    await projectTab(page, 'Launch').click();
    await expect(selected('orchestration')).toBeVisible({ timeout: 30_000 });
    await page.locator('[data-segment-value="list"]').first().click();
    await projectTab(page, 'Plain Project').click();
    await expect(selected('board')).toBeVisible({ timeout: 30_000 });
    await projectTab(page, 'Launch').click();
    await expect(selected('list')).toBeVisible({ timeout: 30_000 });
  } finally {
    await orchestration.stop(page);
    await software.stop(page);
  }
});

test('HS2-J89JC7 an orchestration project with no projects added shows the first-run empty state', async ({ page }) => {
  const server = await realTicketServer();
  try {
    await send(server, 'PUT', `/checkouts/${server.checkoutId}/orchestration/targets`, {
      expected_revision: null,
      targets: [],
    });
    await asOrchestrationProject(server);
    await resizeTo(page, { width: 1440, height: 900 });
    await openProject(page, server, 'Launch');
    const tab = page.locator('[data-segment-value="orchestration"]').first();
    await expect(tab).toBeVisible();
    // After Workers, before Notifications.
    const order = await page
      .locator('[data-component="segmented-control"]')
      .first()
      .locator('[data-segment-value]')
      .evaluateAll((items) => items.map((item) => item.getAttribute('data-segment-value')));
    expect(order.indexOf('orchestration')).toBe(order.indexOf('workers') + 1);
    await tab.click();
    const empty = page.locator('[data-orchestration-empty="no-projects"]');
    await expect(empty).toContainText('No Projects to Orchestrate Yet');
    await expect(page.locator('[data-orchestration-toolbar]')).toHaveCount(0);
    await capture(page, 'empty-1440');
    await empty.getByRole('button', { name: 'Choose Projects…' }).click();
    await expect(page.locator('[data-segment-value="settings"][aria-pressed="true"]').first()).toBeVisible();
  } finally {
    await server.stop(page);
  }
});

test('HS2-J89JC7 the timeline opens on current work, drives the inspector, and preserves user scroll (HS2-FQCK92)', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await declareSelf(server);
    await asOrchestrationProject(server);
    const plan = await planAndDispatch(server);
    await resizeTo(page, { width: 1440, height: 900 });
    await openProject(page, server, 'Launch');
    await page.locator('[data-segment-value="orchestration"]').first().click();

    // Before kick-off: the proposed plan, First on the right, labeled as a dry run.
    const view = page.locator('[data-orchestration-view="true"]');
    await expect(view).toHaveAttribute('data-phase', 'proposed');
    await expect(page.locator('[data-orchestration-toolbar="proposed"]')).toContainText('This Plan Is a Dry Run');
    expect(await columnTitles(page)).toEqual(['Second · About +1 h Column', 'First · On Start Column']);
    await expect(view.locator('[data-context-line-part="state"]').first()).toBeVisible();
    const start = page.getByRole('button', { name: 'Start Orchestration' });
    // HS2-D9KP86: with no policy saved, Start saves the default one.
    await expect(start).toBeEnabled();
    await expect(start).toHaveAttribute('title', 'Save the default policy and place sessions automatically within it');
    await capture(page, 'plan-1440');
    await resizeTo(page, { width: 390, height: 844 });
    await expect(view).toHaveAttribute('data-layout', 'paged');
    await expect.poll(() => visibleShare(page, 'First · On Start Column')).toBeGreaterThan(0.85);
    await capture(page, 'proposed-390', 'hs2-fqck92');
    await resizeTo(page, { width: 1440, height: 900 });

    // A dispatch reaches the open view through the long poll: Working Now and Next.
    await plan.dispatch();
    await expect(view).toHaveAttribute('data-phase', 'paused', { timeout: 30_000 });
    await expect
      .poll(() => columnTitles(page))
      .toEqual([
        expect.stringMatching(/^Later/),
        expect.stringMatching(/^Then/),
        expect.stringMatching(/^Next/),
        'Working Now Column',
        'Done Column',
      ]);
    // It opens scrolled to its right end, with Working Now in view.
    await page.locator('[data-segment-value="list"]').first().click();
    await page.locator('[data-segment-value="orchestration"]').first().click();
    await expect.poll(() => visibleShare(page, 'Working Now Column')).toBeGreaterThan(0.95);
    await expect.poll(() => visibleShare(page, 'Done Column')).toBeGreaterThan(0.95);

    // Cards: grouped by project, with the orchestration line.
    const working = view.locator(`[data-ticket-slug="${plan.first.slug}"]`);
    await expect(working).toContainText('Add the synthetic token endpoint');
    await expect(working.locator('[data-context-line-part="placement"]')).toHaveText('This machine');
    await expect(working.locator('[data-context-line-part="goal"]')).toHaveText(plan.goal.slug);
    const waiting = view.locator(`[data-ticket-slug="${plan.second.slug}"]`);
    await expect(waiting.locator('[data-context-line-part="state"]')).toHaveText(`Waits on ${plan.first.slug}`);
    await expect(view.locator('[data-ticket-group]').first()).toContainText('Self');

    // The inspector: where it runs, the run and the person's controls.
    await working.click();
    const inspector = page.locator(`[data-orchestration-inspector]`);
    await expect(inspector).toContainText('Where It Runs');
    await expect(inspector).toContainText('Add the synthetic token endpoint');
    await expect(inspector.locator('[data-orchestration-section="Run"]')).toContainText('Dispatched');
    await expect(inspector.locator('[data-orchestration-section="Events"]')).toBeVisible();
    await capture(page, 'running-1440');
    await inspector.locator('[data-control="pause"]').click();
    await expect(inspector.locator('[data-control="resume"]')).toBeVisible({ timeout: 30_000 });
    await expect(inspector.locator('[data-orchestration-section="Run"]')).toContainText('paused');
    await inspector.locator('[data-control="resume"]').click();
    await expect(inspector.locator('[data-control="pause"]')).toBeVisible({ timeout: 30_000 });

    // Selecting the waiting card shows what it waits on.
    await waiting.click();
    await expect(inspector.locator('[data-orchestration-section="Prerequisites"]')).toContainText(plan.first.slug);

    // Medium, then a phone: paged, opening on Working Now; then wide again.
    await resizeTo(page, { width: 1100, height: 820 });
    await expect.poll(() => visibleShare(page, 'Working Now Column')).toBeGreaterThan(0.95);
    await capture(page, 'running-1100');
    await resizeTo(page, { width: 390, height: 844 });
    await expect(view).toHaveAttribute('data-layout', 'paged');
    await expect.poll(() => visibleShare(page, 'Working Now Column')).toBeGreaterThan(0.85);
    await capture(page, 'running-390');
    await view.locator(`[data-ticket-slug="${plan.first.slug}"]`).click();
    await expect(inspector.locator('[data-orchestration-section="Run"]')).toBeVisible();
    await capture(page, 'running-inspector-390');
    await resizeTo(page, { width: 1440, height: 900 });
    await expect(view).toHaveAttribute('data-layout', 'grid');
    await expect.poll(() => visibleShare(page, 'Working Now Column')).toBeGreaterThan(0.95);
    await expect
      .poll(() => page.locator('[data-orchestration-inspector]').evaluate((node) => node.getBoundingClientRect().left))
      .toBeLessThan(1440);
    await capture(page, 'running-1440-after-narrow');
    await page.emulateMedia({ colorScheme: 'dark' });
    await capture(page, 'running-1440-dark');
    await page.emulateMedia({ colorScheme: 'light' });

    // After a sideways gesture, same-layout resizes preserve the new position.
    const [later] = await columnTitles(page);
    await view.locator('[data-component="column-track"]').hover();
    await page.mouse.wheel(-2000, 0);
    await expect.poll(() => visibleShare(page, defined(later))).toBeGreaterThan(0.95);
    await resizeTo(page, { width: 1370, height: 900 });
    await expect(view).toHaveAttribute('data-layout', 'grid');
    await expect.poll(() => visibleShare(page, defined(later))).toBeGreaterThan(0.95);
    await capture(page, 'user-scroll-1370', 'hs2-fqck92');

    // A project group collapses in this view's own scope.
    const group = view.locator('[data-ticket-group]').first();
    await group.locator('[data-action="toggle-ticket-group"]').first().click();
    await expect(view.locator(`[data-ticket-slug="${plan.first.slug}"]`)).toHaveCount(0);
  } finally {
    await server.stop(page);
  }
});

/**
 * HS2-DBQSWB: the scheduler's dispatch of a step waits on a person. The run route refuses the AI
 * actor with a real orchestrator permission request, and the pass's decision names it, exactly as
 * the scheduler logs it (`permission_required` with the request id), so the timeline links the card.
 */
async function waitOnPermission(server: Server, plan: Awaited<ReturnType<typeof planAndDispatch>>) {
  const base = `/checkouts/${server.checkoutId}/orchestration`;
  const timeline = await send(server, 'GET', `${base}/timeline`);
  const items = (timeline.waves as Array<{ items: Array<{ step_id: string; target: { native_id: string } }> }>)
    .flatMap((wave) => wave.items)
    .filter((item) => item.target.native_id === plan.first.id);
  const step = defined(items[0]).step_id,
    operation = `sched-run-${step}`;
  const response = await fetch(`${server.url}${base}/runs`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', 'X-Hotsheet-Secret': server.secret },
    body: JSON.stringify({
      ticket: { native_id: plan.goal.id },
      target_id: TARGET,
      connection_id: plan.first.connection_id,
      native_id: plan.first.id,
      operation_id: operation,
      worker_id: 'browser-worker',
      actor: scheduler,
    }),
  });
  const refused = (await response.json()) as { code?: string; request_id?: string };
  expect(response.status).toBe(403);
  expect(refused.code).toBe('permission_required');
  const decisions = resolve(server.home, 'orchestration-scheduler-decisions');
  await mkdir(decisions, { recursive: true });
  const record = {
    seq: 1,
    at_ms: Date.now(),
    tick_id: '01ARZ3NDEKTSV4RRFFQ69G5FB0',
    mode: 'applied',
    trigger: 'event',
    kind: 'start',
    actor_id: scheduler.id,
    target_id: TARGET,
    step_id: step,
    outcome: 'permission_required',
    outcome_detail: refused.request_id,
    operation_id: operation,
  };
  await writeFile(resolve(decisions, `${server.checkoutId}.jsonl`), `${JSON.stringify(record)}\n`);
  return refused.request_id!;
}

test('HS2-DBQSWB Show Request opens that exact orchestrator request in Pending and focuses it', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await declareSelf(server, false);
    await asOrchestrationProject(server);
    const plan = await planAndDispatch(server);
    // Another pending request of the same project, so the link has to pick the right card.
    const other = await fetch(`${server.url}/checkouts/${server.checkoutId}/orchestration/runs`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'X-Hotsheet-Secret': server.secret },
      body: JSON.stringify({
        ticket: { native_id: plan.goal.id },
        target_id: TARGET,
        connection_id: plan.first.connection_id,
        native_id: plan.second.id,
        operation_id: 'op-other',
        worker_id: 'browser-worker',
        actor: scheduler,
      }),
    });
    expect(other.status).toBe(403);
    const requestId = await waitOnPermission(server, plan);
    for (const width of [1440, 1100, 390]) {
      await resizeTo(page, { width, height: width === 390 ? 844 : 900 });
      if (width === 1440) await openProject(page, server, 'Launch');
      // The popup asks first, as for any request; Ignore leaves both in Pending.
      const popup = page.locator('[data-component="permission-request-popup"]');
      if (width === 1440) await expect(popup).toContainText('Orchestrator: Start work on a ticket in Self');
      while (await popup.isVisible()) await popup.getByRole('button', { name: 'Ignore' }).click();
      await page.locator('[data-segment-value="orchestration"]').first().click();
      const view = page.locator('[data-orchestration-view="true"]');
      const card = view.locator(`[data-ticket-slug="${plan.first.slug}"]`);
      await expect(card.locator('[data-context-line-part="state"]')).toHaveText('Waits for permission', {
        timeout: 30_000,
      });
      await card.click();
      const inspector = page.locator('[data-orchestration-inspector]');
      const show = inspector.getByRole('button', { name: 'Show Request' });
      await expect(show).toHaveAttribute('data-request-id', requestId);
      await capture(page, `inspector-${width}`, 'hs2-dbqswb');
      await show.click();
      await expect(page.locator('[data-segment-value="notifications"][aria-pressed="true"]').first()).toBeVisible();
      const cards = page.locator('[data-component="permission-request-card"][data-presentation="list"]');
      await expect(cards).toHaveCount(2);
      const targeted = page.locator('[data-component="permission-request-card"][data-targeted="true"]');
      await expect(targeted).toHaveCount(1);
      await expect(targeted).toBeFocused();
      // The whole card and its focus ring show, not cut by the list's scroll edge.
      await expect(targeted).toBeInViewport({ ratio: 1 });
      // Nothing covers it: on a phone the inspector sheet that held Show Request closes.
      const box = (await targeted.boundingBox())!;
      const hit = await page.evaluate(
        ([x, y]) => document.elementFromPoint(x!, y!)?.closest('[data-targeted="true"]') !== null,
        [box.x + box.width / 2, box.y + Math.min(box.height / 2, 40)],
      );
      expect(hit).toBe(true);
      // The focused card is the one this step waits on, not the other request.
      const pending = (await send(server, 'GET', '/permissions')) as unknown as Array<{
        id: number;
        orchestrator?: { request_id: string };
      }>;
      const bridged = pending.find((item) => item.orchestrator?.request_id === requestId);
      await expect(targeted).toHaveAttribute('data-request-key', `${server.checkoutId}:${bridged!.id}`);
      await expect(targeted).toContainText('Orchestrator:');
      const outline = await targeted.evaluate((node) => getComputedStyle(node).outlineStyle);
      expect(outline).not.toBe('none');
      // It is never a Tab stop: Tab moves on into the card's own controls.
      await page.keyboard.press('Tab');
      await expect(targeted).not.toBeFocused();
      await targeted.focus();
      await capture(page, `pending-${width}`, 'hs2-dbqswb');
    }
    // Narrow back to wide: the focused card stays the same one, in view.
    await resizeTo(page, { width: 1440, height: 900 });
    await expect(page.locator('[data-component="permission-request-card"][data-targeted="true"]')).toBeInViewport();
    await capture(page, 'pending-1440-after-narrow', 'hs2-dbqswb');
  } finally {
    await server.stop(page);
  }
});

test('HS2-T4V1TX arrow keys move between cards within and across columns and select their steps', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await declareSelf(server);
    await asOrchestrationProject(server);
    const plan = await planAndDispatch(server);
    // A third step with nothing before it shares First with the first one.
    const third = await server.request<{ id: string; slug: string }>('/tickets', 'POST', {
      title: 'Add the synthetic audit log',
    });
    await send(server, 'POST', `/checkouts/${server.checkoutId}/orchestration/readiness/define`, {
      ticket: { native_id: plan.goal.id },
      target_id: TARGET,
      connection_id: plan.first.connection_id,
      native_id: third.id,
      prerequisites: [],
      actor: scheduler,
    });
    const titles: Record<string, string> = {
      [plan.first.slug]: 'Add the synthetic token endpoint',
      [plan.second.slug]: 'Add the synthetic login page',
      [third.slug]: 'Add the synthetic audit log',
    };
    await resizeTo(page, { width: 1440, height: 900 });
    await openProject(page, server, 'Launch');
    await page.locator('[data-segment-value="orchestration"]').first().click();
    const view = page.locator('[data-orchestration-view="true"]');
    await expect(view).toHaveAttribute('data-phase', 'proposed');
    const inspector = page.locator('[data-orchestration-inspector]');
    const column = (label: string) => view.locator(`[aria-label="${label}"] [data-ticket-slug]`);
    const firstColumn = await column('First · On Start Column').evaluateAll((cards) =>
      cards.map((card) => card.getAttribute('data-ticket-slug') ?? ''),
    );
    expect(firstColumn).toHaveLength(2);
    const [top, bottom] = firstColumn as [string, string];
    const card = (slug: string) => view.locator(`[data-ticket-slug="${slug}"]`);
    const expectAt = async (slug: string) => {
      await expect(card(slug)).toBeFocused();
      await expect(card(slug)).toHaveAttribute('aria-selected', 'true');
      await expect(inspector).toContainText(defined(titles[slug]));
    };

    for (const width of [1440, 1100]) {
      await resizeTo(page, { width, height: 900 });
      await card(top).click();
      await expectAt(top);
      await page.keyboard.press('ArrowDown');
      await expectAt(bottom);
      await page.keyboard.press('ArrowDown');
      await expectAt(bottom);
      await page.keyboard.press('ArrowUp');
      await expectAt(top);
      // Left reaches Second (newer work is on the left); its only card.
      await page.keyboard.press('ArrowLeft');
      await expectAt(plan.second.slug);
      await expect(card(plan.second.slug)).toBeInViewport();
      await page.keyboard.press('ArrowLeft');
      await expectAt(plan.second.slug);
      await page.keyboard.press('ArrowRight');
      await expectAt(top);
      await page.keyboard.press('ArrowDown');
      await page.keyboard.press('ArrowLeft');
      await expectAt(plan.second.slug);
      // HS2-3JH0QV: the board fills the view below the page header, so no column scrolls its few
      // cards inside a short box (WebKit sized the auto row short of its content).
      const fit = await view.evaluate((root) => {
        const body = root.querySelector<HTMLElement>('.orchestration-timeline-view__body')!;
        return {
          gap: root.getBoundingClientRect().bottom - body.getBoundingClientRect().bottom,
          overflowing: [...root.querySelectorAll<HTMLElement>('.ticket-board-column__tickets')].filter(
            (tickets) => tickets.scrollHeight > tickets.clientHeight + 1,
          ).length,
        };
      });
      expect(fit).toEqual({ gap: 0, overflowing: 0 });
      await capture(page, `arrows-${width}`, 'hs2-t4v1tx');
    }

    // A phone pages one column at a time: Left and Right bring the card's column into view.
    await resizeTo(page, { width: 390, height: 844 });
    await expect(view).toHaveAttribute('data-layout', 'paged');
    await card(top).focus();
    await page.keyboard.press('ArrowLeft');
    await expect(card(plan.second.slug)).toBeFocused();
    await expect.poll(() => visibleShare(page, 'Second · About +1 h Column')).toBeGreaterThan(0.85);
    await capture(page, 'arrows-390', 'hs2-t4v1tx');
    await page.keyboard.press('ArrowRight');
    await expect(card(top)).toBeFocused();
    await expect.poll(() => visibleShare(page, 'First · On Start Column')).toBeGreaterThan(0.85);

    // Wide again: the focused card stays focused and in view.
    await resizeTo(page, { width: 1440, height: 900 });
    await expect(view).toHaveAttribute('data-layout', 'grid');
    await card(top).focus();
    await page.keyboard.press('ArrowLeft');
    await expectAt(plan.second.slug);
    await expect(card(plan.second.slug)).toBeInViewport();
    await capture(page, 'arrows-1440-after-narrow', 'hs2-t4v1tx');

    // A collapsed project group draws no cards in any column; expanding it again restores the walk.
    const group = view.locator('[data-ticket-group]').first();
    await group.locator('[data-action="toggle-ticket-group"]').first().click();
    await expect(view.locator('[data-ticket-slug]')).toHaveCount(0);
    await view.locator('[data-ticket-group]').first().locator('[data-action="toggle-ticket-group"]').first().click();
    await card(top).click();
    await expectAt(top);
    await page.keyboard.press('ArrowLeft');
    await expectAt(plan.second.slug);
  } finally {
    await server.stop(page);
  }
});

test('HS2-S3FKJ7 a target project’s List and Columns show the orchestration line of planned tickets', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    // The project is its own target ("Self"), so its List shows the tickets the plan works.
    await declareSelf(server);
    await asOrchestrationProject(server);
    const plan = await planAndDispatch(server);
    const unplanned = await server.request<{ slug: string }>('/tickets', 'POST', { title: 'Unplanned synthetic work' });
    await resizeTo(page, { width: 1440, height: 900 });
    await openProject(page, server, 'Launch');
    await page.locator('[data-segment-value="list"]').first().click();
    const row = (slug: string) => page.locator(`[data-ticket-slug="${slug}"]`).first();
    const line = (slug: string) => row(slug).locator('[data-row-context-line="true"]');
    // A proposed plan: the first step is ready, the second comes after it, both from the same goal.
    await expect(line(plan.first.slug).locator('[data-context-line-part="state"]')).toHaveText('Ready', {
      timeout: 30_000,
    });
    await expect(line(plan.first.slug).locator('[data-context-line-part="placement"]')).toHaveText('This machine');
    await expect(line(plan.first.slug).locator('[data-context-line-part="goal"]')).toHaveText(plan.goal.slug);
    await expect(line(plan.first.slug).locator('[data-context-line-part="goal"]')).toHaveAttribute(
      'title',
      // The orchestration project's name as this machine registered it (the fixture's folder).
      `Goal ${plan.goal.slug}: Ship the synthetic sign-on, in project`,
    );
    await expect(line(plan.second.slug).locator('[data-context-line-part="state"]')).toHaveText(
      `After ${plan.first.slug}`,
    );
    // Tickets no plan works, the goal ticket included, have no line.
    await expect(line(unplanned.slug)).toHaveCount(0);
    await expect(line(plan.goal.slug)).toHaveCount(0);
    await capture(page, 'list-1440', 'hs2-s3fkj7');

    // A dispatch reaches the open List through the long poll: the line now waits on nothing and the
    // second step waits on the running one.
    await plan.dispatch();
    await expect(line(plan.second.slug).locator('[data-context-line-part="state"]')).toHaveText(
      `Waits on ${plan.first.slug}`,
      { timeout: 30_000 },
    );
    await expect(line(plan.first.slug).locator('[data-context-line-part="state"]')).toHaveCount(0);
    await expect(line(plan.first.slug).locator('[data-context-line-part="placement"]')).toHaveText('This machine');

    for (const width of [1100, 390]) {
      await resizeTo(page, { width, height: width === 390 ? 844 : 900 });
      await expect(line(plan.second.slug)).toBeVisible();
      await capture(page, `list-${width}`, 'hs2-s3fkj7');
    }
    // Columns, narrow then wide again.
    await page.locator('[data-segment-value="board"]').first().click();
    await expect(line(plan.second.slug).locator('[data-context-line-part="state"]')).toHaveText(
      `Waits on ${plan.first.slug}`,
    );
    await capture(page, 'columns-390', 'hs2-s3fkj7');
    for (const width of [1100, 1440]) {
      await resizeTo(page, { width, height: 900 });
      await expect(line(plan.second.slug)).toBeVisible();
      await capture(page, `columns-${width}`, 'hs2-s3fkj7');
    }
    await page.locator('[data-segment-value="list"]').first().click();
    await expect(line(plan.second.slug)).toBeVisible();
    await capture(page, 'list-1440-after-narrow', 'hs2-s3fkj7');
    await page.emulateMedia({ colorScheme: 'dark' });
    await capture(page, 'list-1440-dark', 'hs2-s3fkj7');
  } finally {
    await server.stop(page);
  }
});

test('HS2-HDHT5E remote target tickets show their titles, read once through the gate while the view is open', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await declareSelf(server);
    await asOrchestrationProject(server);
    const plan = await planAndDispatch(server);
    await resizeTo(page, { width: 1440, height: 900 });
    // The real timeline, with both target tickets placed on a paired server: the read on this machine has
    // only their slugs, never their titles (HS2-J89JC7).
    const remote = new Set([plan.first.id, plan.second.id]);
    const reads: string[] = [];
    await openProject(page, server, 'Launch', async () => {
      await page.route(/\/orchestration\/timeline(\?|$)/, async (route) => {
        const apiPath = `/__hotsheet/project-api/${server.checkoutId}`,
          incoming = new URL(route.request().url());
        try {
          const response = await proxyFetch(route, {
            url: `${server.url}${incoming.pathname.slice(apiPath.length)}${incoming.search}`,
            headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
            timeout: 60_000,
          });
          const body = (await response.json()) as {
            waves: Array<{ items: Array<Record<string, unknown> & { target: { native_id: string } }> }>;
          };
          for (const wave of body.waves)
            for (const item of wave.items)
              if (remote.has(item.target.native_id)) {
                item.location = 'remote';
                item.machine_label = 'Build host';
                delete item.title;
              }
          await route.fulfill({ response, json: body });
        } catch {
          // A long poll still open when the page or the server goes away.
          await route.abort().catch(() => undefined);
        }
      });
      // The label read goes to the real gated route; the second ticket's target refuses it.
      await page.route(/\/orchestration\/tickets\/read$/, async (route) => {
        const native = (route.request().postDataJSON() as { native_id: string }).native_id;
        reads.push(native);
        if (native === plan.second.id)
          return route.fulfill({
            status: 404,
            json: { error: 'target ticket not found', code: 'target_ticket_not_found' },
          });
        return route.fallback();
      });
    });
    await page.locator('[data-segment-value="orchestration"]').first().click();
    const view = page.locator('[data-orchestration-view="true"]');
    const first = view.locator(`[data-ticket-slug="${plan.first.slug}"]`);
    await expect(first).toContainText('Add the synthetic token endpoint', { timeout: 30_000 });
    await expect(first.locator('[data-context-line-part="placement"]')).toHaveText('Build host');
    // A refused read keeps the slug and the fallback title.
    const second = view.locator(`[data-ticket-slug="${plan.second.slug}"]`);
    await expect(second).toContainText(`${plan.second.slug} in Self`);
    await capture(page, 'remote-1440', 'hs2-hdht5e');
    // The inspector shows the read title too.
    await first.click();
    await expect(page.locator('[data-orchestration-inspector]')).toContainText('Add the synthetic token endpoint');
    // A new timeline version reads nothing again: each ticket was asked once.
    await plan.dispatch();
    await expect(view).toHaveAttribute('data-phase', 'paused', { timeout: 30_000 });
    await expect(first).toContainText('Add the synthetic token endpoint');
    expect(reads.sort()).toEqual([plan.first.id, plan.second.id].sort());
    for (const width of [1100, 390]) {
      await resizeTo(page, { width, height: width === 390 ? 844 : 900 });
      await expect(view).toHaveAttribute('data-layout', width === 390 ? 'paged' : 'grid');
      await capture(page, `remote-${width}`, 'hs2-hdht5e');
    }
    await resizeTo(page, { width: 1440, height: 900 });
    await expect(first).toContainText('Add the synthetic token endpoint');
    await capture(page, 'remote-1440-after-narrow', 'hs2-hdht5e');
    // Nothing the read found was written to this machine's records.
    const timeline = await send(server, 'GET', `/checkouts/${server.checkoutId}/orchestration/timeline`);
    expect(JSON.stringify(timeline)).not.toContain('"location":"remote"');
  } finally {
    await server.stop(page);
  }
});

test('HS2-6GE7WM a card shows the site its run was placed on and gathers under that site', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await declareSelf(server);
    await asOrchestrationProject(server);
    const plan = await planAndDispatch(server);
    await plan.dispatch();
    // The real timeline names the site each item runs on: here the one site, for both steps.
    const real = (await send(server, 'GET', `/checkouts/${server.checkoutId}/orchestration/timeline`)) as {
      waves: Array<{ items: Array<{ site_id?: string }> }>;
    };
    const sites = real.waves.flatMap((wave) => wave.items.map((item) => item.site_id));
    expect(sites).toEqual([TARGET, TARGET]);
    await resizeTo(page, { width: 1440, height: 900 });
    // The scheduler placed the first step's run on another site of the project, on a paired Mac, as the
    // two-site server test (`e2e_sites.rs`) shows the real timeline reporting it.
    const otherSite = '01ARZ3NDEKTSV4RRFFQ69G5FJ9';
    await openProject(page, server, 'Launch', async () => {
      await page.route(/\/orchestration\/timeline(\?|$)/, async (route) => {
        const apiPath = `/__hotsheet/project-api/${server.checkoutId}`,
          incoming = new URL(route.request().url());
        try {
          const response = await proxyFetch(route, {
            url: `${server.url}${incoming.pathname.slice(apiPath.length)}${incoming.search}`,
            headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
            timeout: 60_000,
          });
          const body = (await response.json()) as {
            waves: Array<{ items: Array<Record<string, unknown> & { target: { native_id: string } }> }>;
          };
          for (const wave of body.waves)
            for (const item of wave.items)
              if (item.target.native_id === plan.first.id)
                Object.assign(item, {
                  site_id: otherSite,
                  project_label: 'Self on the second Mac',
                  location: 'remote',
                  machine_label: 'Second Mac',
                });
          await route.fulfill({ response, json: body });
        } catch {
          await route.abort().catch(() => undefined);
        }
      });
    });
    await page.locator('[data-segment-value="orchestration"]').first().click();
    const view = page.locator('[data-orchestration-view="true"]');
    const placed = view.locator(`[data-component="ticket-group"][data-ticket-group="${otherSite}"]`);
    await expect(placed).toHaveAttribute('aria-label', 'Self on the second Mac group', { timeout: 30_000 });
    const first = placed.locator(`[data-ticket-slug="${plan.first.slug}"]`);
    await expect(first.locator('[data-context-line-part="placement"]')).toHaveText('Second Mac');
    const home = view.locator(`[data-component="ticket-group"][data-ticket-group="${TARGET}"]`);
    await expect(home).toHaveAttribute('aria-label', 'Self group');
    const second = home.locator(`[data-ticket-slug="${plan.second.slug}"]`);
    await expect(second).toBeVisible();
    await expect(home.locator(`[data-ticket-slug="${plan.first.slug}"]`)).toHaveCount(0);
    await capture(page, 'sites-1440', 'hs2-6ge7wm');
    // The inspector names the run's site too.
    await first.click();
    await expect(page.locator('[data-orchestration-inspector]')).toContainText('Self on the second Mac (remote)');
    await capture(page, 'sites-inspector-1440', 'hs2-6ge7wm');
    for (const width of [1100, 390]) {
      await resizeTo(page, { width, height: width === 390 ? 844 : 900 });
      await expect(view).toHaveAttribute('data-layout', width === 390 ? 'paged' : 'grid');
      await expect.poll(() => visibleShare(page, 'Working Now Column')).toBeGreaterThan(0.85);
      await capture(page, `sites-${width}`, 'hs2-6ge7wm');
    }
    await resizeTo(page, { width: 1440, height: 900 });
    await expect.poll(() => visibleShare(page, 'Working Now Column')).toBeGreaterThan(0.95);
    await expect(first.locator('[data-context-line-part="placement"]')).toHaveText('Second Mac');
    await capture(page, 'sites-1440-after-narrow', 'hs2-6ge7wm');
  } finally {
    await server.stop(page);
  }
});

test('HS2-AMCSKS an orchestration project shows its Orchestration entries on the first paint', async ({
  browser,
  baseURL,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await asOrchestrationProject(server);
    // Record each view-mode group and settings category list as first painted, and every later
    // insertion of an Orchestration entry, so a late insertion under the pointer fails the test.
    const firstPaint = () => {
      const state = window as unknown as {
        __firstViewModes?: string[];
        __firstCategories?: string[];
        __late: string[];
      };
      state.__late = [];
      const labels = (root: Element, selector: string) =>
        [...root.querySelectorAll(selector)].map((node) => node.getAttribute('aria-label') ?? node.textContent.trim());
      const containers = '[role="group"][aria-label="View mode"], nav[aria-label="Project Settings"]';
      const painted = new WeakSet<Element>();
      new MutationObserver((records) => {
        // An Orchestration entry added inside a container painted in an earlier batch arrived late.
        for (const record of records)
          for (const node of record.addedNodes) {
            if (!(node instanceof Element)) continue;
            const container = node.closest(containers);
            if (container && painted.has(container) && /Orchestration/.test(node.textContent))
              state.__late.push(node.outerHTML.slice(0, 80));
          }
        const group = document.querySelector('[role="group"][aria-label="View mode"]');
        if (group && !state.__firstViewModes) state.__firstViewModes = labels(group, 'button');
        const nav = document.querySelector('nav[aria-label="Project Settings"]');
        if (nav && !state.__firstCategories) state.__firstCategories = labels(nav, 'button');
        for (const container of document.querySelectorAll(containers)) painted.add(container);
      }).observe(document, { childList: true, subtree: true });
    };
    for (const width of [1440, 1100, 390]) {
      // A fresh browser each time, so the first paint is the project's first paint.
      const context = await browser.newContext({ baseURL, viewport: { width, height: width === 390 ? 844 : 900 } });
      await context.addInitScript(firstPaint);
      const page = await context.newPage();
      await openProject(page, server, 'Launch');
      const group = page.getByRole('group', { name: 'View mode' });
      await expect(group.getByRole('button', { name: 'Orchestration View' })).toBeVisible();
      const first = await page.evaluate(() => (window as unknown as { __firstViewModes?: string[] }).__firstViewModes);
      expect(first).toContain('Orchestration View');
      await capture(page, `toolbar-${width}`, 'hs2-amcsks');
      await group.getByRole('button', { name: 'Settings View' }).click();
      // A phone keeps the settings sidebar closed until asked.
      await setLeftRail(page, true, 'Settings Sidebar');
      await expect(page.getByRole('navigation', { name: 'Project Settings' })).toBeVisible();
      const categories = await page.evaluate(
        () => (window as unknown as { __firstCategories?: string[] }).__firstCategories,
      );
      expect(categories?.some((label) => /Orchestration/.test(label))).toBe(true);
      await capture(page, `settings-${width}`, 'hs2-amcsks');
      expect(await page.evaluate(() => (window as unknown as { __late: string[] }).__late)).toEqual([]);
      if (width === 1440) {
        // Wide, narrow and wide again: nothing is inserted on a resize either.
        await resizeTo(page, { width: 390, height: 844 });
        await resizeTo(page, { width: 1440, height: 900 });
        await capture(page, 'settings-1440-after-narrow', 'hs2-amcsks');
        expect(await page.evaluate(() => (window as unknown as { __late: string[] }).__late)).toEqual([]);
      }
      await context.close();
    }
  } finally {
    await server.stop();
  }
});

test('HS2-5RYXNN a planner waiting on its tool’s first-run question says so in the Orchestration header', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await declareSelf(server, false);
    await asOrchestrationProject(server);
    await server.request('/tickets', 'POST', { title: 'Ship the synthetic sign-on' });
    // HS2-FA8G9J: the planner's terminal is a real terminal of the project, so Show Planner can open its tab.
    const plannerTerminal = await server.request<{ id: string }>('/terminals', 'POST', {
      command: 'sh',
      args: ['-c', 'echo SYNTHETIC-PLANNER; sleep 600'],
      cwd: server.root,
    });
    await resizeTo(page, { width: 1440, height: 900 });
    // `plan show` as the server answers it while the planner's terminal runs and its tool has not reported
    // its session start yet (it stopped on a trust question). Every other request reaches the real server.
    let toolReady = false;
    let planningReads = 0;
    // HS2-GYJHA3: opening an orchestration project starts its first planning read immediately.
    await openProject(page, server, 'Launch', async () => {
      // HS2-SEZK6F: the project's change sockets reach the real server, whose stream lifecycle reads
      // the terminal list Show Planner opens.
      await routeProjectChangeSocket(page, server, server.checkoutId);
      await page.route(/\/orchestration\/planning\/show$/, (route) => {
        planningReads += 1;
        return route.fulfill({
          json: {
            state: 'planning',
            proposal_id: 'press-1',
            session: {
              session: {
                checkout_id: server.checkoutId,
                session_id: plannerTerminal.id,
                operation_id: 'press-1',
                role: 'planner',
              },
              server_id: '01M7P876C534DEY3F1YTD2QR8Y',
              worker_id: 'claude-01M7P8BSGHY0SJ91R2ZG39V8JC',
              label: 'Launch: planner',
              alive: true,
              busy: false,
              role_prompt: 'pending',
              tool_ready: toolReady,
            },
            goals: [],
            goal_count: 1,
            steps: 0,
            placement_automatic: false,
          },
        });
      });
    });
    await expect.poll(() => planningReads).toBeGreaterThan(0);
    await page.locator('[data-segment-value="orchestration"]').first().click();
    const toolbar = page.locator('[data-orchestration-toolbar="no_plan"]');
    await expect(toolbar).toContainText('No Plan Yet · Planner waiting in its terminal');
    // HS2-2Z4M6M: the planner's state takes Propose Plan's place, with a spinner and the reason as its title.
    const propose = toolbar.locator('[data-planner-state]');
    await expect(propose).toHaveAttribute('data-planner-state', 'Planner Waiting');
    await expect(propose).toContainText('Planner Waiting');
    await expect(propose).toBeDisabled();
    await expect(toolbar.getByRole('button', { name: 'Propose Plan' })).toHaveCount(0);
    await expect(propose).toHaveAttribute('title', 'The planning session is waiting for an answer in its terminal tab');
    await capture(page, 'waiting-1440', 'hs2-5ryxnn');
    await resizeTo(page, { width: 1100, height: 820 });
    await expect(toolbar).toContainText('Planner waiting in its terminal');
    await capture(page, 'waiting-1100', 'hs2-5ryxnn');
    await resizeTo(page, { width: 390, height: 844 });
    await expect(toolbar).toContainText('Planner waiting in its terminal');
    await capture(page, 'waiting-390', 'hs2-5ryxnn');
    await resizeTo(page, { width: 1440, height: 900 });
    await capture(page, 'waiting-1440-after-narrow', 'hs2-5ryxnn');

    // HS2-FA8G9J: Show Planner, beside the busy button and as the empty state's action, opens the drawer on
    // the planner's terminal tab.
    const show = toolbar.getByRole('button', { name: 'Show Planner' });
    await expect(show).toBeEnabled();
    const empty = page.locator('[data-orchestration-empty="no-plan"]');
    await expect(empty.getByRole('button', { name: 'Show Planner' })).toBeVisible();
    for (const [width, height] of [
      [1440, 900],
      [1100, 820],
      [390, 844],
      [1440, 900],
    ] as const) {
      await resizeTo(page, { width, height });
      await capture(page, `show-planner-${width}`, 'hs2-fa8g9j');
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await capture(page, 'show-planner-1440-dark', 'hs2-fa8g9j');
    await page.emulateMedia({ colorScheme: 'light' });
    await show.click();
    const plannerTab = page.locator(`[data-tab-kind="terminal"][data-terminal-id="${plannerTerminal.id}"]`);
    await expect(plannerTab.getByRole('tab')).toHaveAttribute('aria-selected', 'true');
    await expect(page.locator('[data-app-toast]').filter({ hasText: 'not open in this window' })).toHaveCount(0);
    await capture(page, 'planner-tab-1440', 'hs2-fa8g9j');

    // The person answered it; reopening the view reads the planner working.
    toolReady = true;
    await page.locator('[data-segment-value="list"]').first().click();
    await page.locator('[data-segment-value="orchestration"]').first().click();
    await expect(toolbar).toContainText('No Plan Yet · Planning');
    await expect(toolbar).not.toContainText('waiting');
    await expect(propose).toHaveAttribute('data-planner-state', 'Planning');
    await expect(propose).toHaveAttribute('title', 'A planning session is working on the plan now');
  } finally {
    await server.stop(page);
  }
});

test('HS2-190RDX Update Plan re-plans while the plan runs, shows the update and cancels it', async ({ page }) => {
  test.setTimeout(120_000);
  // Update Plan runs the planner in an installed tool (Auto, HS2-N3HWP9). The synthetic tool keeps it
  // independent of which AI tools the test host has; the planning requests are routed below.
  const server = await realTicketServer({ seed: ({ env }) => syntheticTool(env.HOTSHEET_HOME!) });
  try {
    await declareSelf(server);
    await asOrchestrationProject(server);
    await planAndDispatch(server);
    await resizeTo(page, { width: 1440, height: 900 });
    await openProject(page, server, 'Launch');
    // No live AI session: Update Plan and Cancel answer as the server does, and `plan show` reports the
    // drafting update once it was pressed. Every other request reaches the real server.
    let drafting = false;
    const pressed: string[] = [];
    await page.route(/\/orchestration\/planning\/update$/, (route) => {
      pressed.push('update');
      drafting = true;
      return route.fulfill({ json: { update_id: 'update-1', state: 'drafting', outcome: 'started', draft_steps: 2 } });
    });
    await page.route(/\/orchestration\/planning\/update_cancel$/, (route) => {
      pressed.push('cancel');
      drafting = false;
      return route.fulfill({ json: { update_id: 'update-1', state: 'cancelled', draft_steps: 0 } });
    });
    await page.route(/\/orchestration\/planning\/show$/, (route) =>
      route.fulfill({
        json: {
          state: drafting ? 'planning' : 'idle',
          goals: [],
          goal_count: 1,
          steps: 2,
          placement_automatic: false,
          ...(drafting ? { update: { update_id: 'update-1', state: 'drafting', draft_steps: 2 } } : {}),
        },
      }),
    );
    await page.locator('[data-segment-value="orchestration"]').first().click();
    const toolbar = page.locator('[data-orchestration-toolbar="proposed"]');
    const update = toolbar.getByRole('button', { name: 'Update Plan' });
    await expect(update).toBeVisible();
    // The kick-off action stays beside it: re-planning never needs a pause.
    await expect(toolbar.getByRole('button', { name: 'Start Orchestration' })).toBeVisible();
    await expect(update).toBeEnabled();
    await update.click();
    await expect(toolbar).toContainText('· Updating Plan');
    const cancel = toolbar.getByRole('button', { name: 'Cancel Plan Update' });
    await expect(cancel).toBeEnabled();
    await capture(page, 'updating-1440', 'hs2-190rdx');
    await resizeTo(page, { width: 390, height: 844 });
    await expect(cancel).toBeVisible();
    await capture(page, 'updating-390', 'hs2-190rdx');
    await resizeTo(page, { width: 1440, height: 900 });
    await cancel.click();
    await expect(toolbar).not.toContainText('Updating Plan');
    await expect(toolbar.getByRole('button', { name: 'Update Plan' })).toBeVisible();
    expect(pressed).toEqual(['update', 'cancel']);
  } finally {
    await server.stop(page);
  }
});

test('HS2-N5BDE4 a planner that asked a question says so and opens the goal ticket to answer it', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await declareSelf(server);
    await asOrchestrationProject(server);
    const plan = await planAndDispatch(server);
    await resizeTo(page, { width: 1440, height: 900 });
    // `plan show` as the server answers it while the goal holds the planner's unanswered question.
    // HS2-Z19C1Y: installed before the page loads, as HS2-GYJHA3 did: an orchestration project opens
    // straight in its Orchestration view and reads planning at once, so a mock installed after opening
    // lost that first read to the real server (no question) under load, and nothing read it again.
    let asked = true;
    let planningReads = 0;
    const askedRoute = async () => {
      await page.route(/\/orchestration\/planning\/show$/, (route) => {
        planningReads += 1;
        return route.fulfill({
          json: {
            state: 'planning',
            goals: [],
            goal_count: 1,
            steps: 2,
            placement_automatic: false,
            ...(asked
              ? {
                  questions: [
                    {
                      connection_id: plan.first.connection_id,
                      native_id: plan.goal.id,
                      slug: plan.goal.slug,
                      steps: 2,
                      question: '01M83N3G2NMF22HWJS0R203RH9',
                    },
                  ],
                }
              : {}),
          },
        });
      });
    };
    await openProject(page, server, 'Launch', askedRoute);
    await expect.poll(() => planningReads).toBeGreaterThan(0);
    await page.locator('[data-segment-value="orchestration"]').first().click();
    const toolbar = page.locator('[data-orchestration-toolbar="proposed"]');
    await expect(toolbar).toContainText('· Planner asked a question');
    const answer = toolbar.getByRole('button', { name: 'Answer Question' });
    await expect(answer).toHaveAttribute(
      'title',
      `Open ${plan.goal.slug}, where the planning session asked you a question`,
    );
    await capture(page, 'asked-1440', 'hs2-n5bde4');
    await resizeTo(page, { width: 390, height: 844 });
    await expect(answer).toBeVisible();
    await capture(page, 'asked-390', 'hs2-n5bde4');
    await resizeTo(page, { width: 1440, height: 900 });
    await answer.click();
    await expect(page.getByText('Ship the synthetic sign-on').first()).toBeVisible();
    await capture(page, 'asked-opened-1440', 'hs2-n5bde4');
    // Answered: the header no longer says so once planning is read again.
    asked = false;
    await page.keyboard.press('Escape');
    await expect(page.getByRole('dialog')).toHaveCount(0);
    await page.locator('[data-segment-value="list"]').first().click();
    await page.locator('[data-segment-value="orchestration"]').first().click();
    await expect(toolbar).not.toContainText('asked a question');
  } finally {
    await server.stop(page);
  }
});

/**
 * HS2-8Z9VHH: the synthetic tool, and this machine's own admission file refusing every session
 * (`max_sessions: 0`), so the next session start is refused by the real admission.
 */
async function refusingMachine(home: string) {
  await syntheticTool(home);
  await writeFile(
    resolve(home, 'orchestration-admission.json'),
    JSON.stringify({ schema_version: 1, admission: { max_sessions: 0 } }),
  );
}

const refusalToast = (page: Page, text: string) => page.locator('[data-app-toast]').filter({ hasText: text });

test('HS2-2Z4M6M a refused Propose Plan says why on the first press, from the real admission', async ({ page }) => {
  test.setTimeout(120_000);
  // The planner runs in an installed tool (Auto); the synthetic tool keeps that independent of the host.
  const server = await realTicketServer({ seed: ({ env }) => refusingMachine(env.HOTSHEET_HOME!) });
  try {
    await declareSelf(server, false);
    await asOrchestrationProject(server);
    await server.request('/tickets', 'POST', { title: 'Ship the synthetic sign-on' });
    await resizeTo(page, { width: 1440, height: 900 });
    let proposals = 0;
    await openProject(page, server, 'Launch', async () => {
      await page.route(/\/orchestration\/planning\/propose$/, async (route) => {
        proposals += 1;
        expect(route.request().postDataJSON()).not.toHaveProperty('tool');
        await route.fallback();
      });
    });
    await page.locator('[data-segment-value="orchestration"]').first().click();
    const toolbar = page.locator('[data-orchestration-toolbar="no_plan"]');
    const propose = toolbar.getByRole('button', { name: 'Propose Plan' });
    await expect(propose).toBeEnabled();
    await propose.click();
    // One press, one answer in words: the machine's limit and the setting to change, with the code after it.
    const toast = refusalToast(page, 'Propose Plan failed: The machine’s session limit is 0');
    await expect(toast).toBeVisible();
    await expect(toast).toContainText('Sessions per Machine in Settings › Orchestration › Machine Defaults');
    await expect(toast).toContainText('(session_cap_reached)');
    expect(proposals).toBe(1);
    // Nothing started: the button is back for another press.
    await expect(propose).toBeEnabled();
    await capture(page, 'refused-1440', 'hs2-dysnc1');
    await resizeTo(page, { width: 1100, height: 850 });
    await expect(propose).toBeEnabled();
    await capture(page, 'refused-1100', 'hs2-dysnc1');
    await resizeTo(page, { width: 390, height: 844 });
    await propose.click();
    await expect(toast).toBeVisible();
    await capture(page, 'refused-390', 'hs2-dysnc1');
    await resizeTo(page, { width: 1440, height: 900 });
    await page.emulateMedia({ colorScheme: 'dark' });
    await propose.click();
    await expect(toast).toBeVisible();
    await capture(page, 'refused-1440-after-narrow-dark', 'hs2-dysnc1');
  } finally {
    await server.stop(page);
  }
});

test('HS2-8Z9VHH a refused planner session start for Update Plan says why on the first press', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer({ seed: ({ env }) => refusingMachine(env.HOTSHEET_HOME!) });
  try {
    await declareSelf(server);
    await asOrchestrationProject(server);
    await planAndDispatch(server);
    await resizeTo(page, { width: 1440, height: 900 });
    await openProject(page, server, 'Launch');
    await page.locator('[data-segment-value="orchestration"]').first().click();
    const update = page.locator('[data-orchestration-toolbar="proposed"]').getByRole('button', { name: 'Update Plan' });
    await expect(update).toBeEnabled();
    await update.click();
    const toast = refusalToast(page, 'Update Plan failed: The machine’s session limit is 0');
    await expect(toast).toBeVisible();
    await expect(toast).toContainText('(session_cap_reached)');
    await expect(toast).not.toContainText('orchestration session refused the request');
    await capture(page, 'update-refused-1440', 'hs2-8z9vhh');
  } finally {
    await server.stop(page);
  }
});

test('HS2-EX594V the view warns while a multi-site project’s home site is unavailable, and clears', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await declareSelf(server);
    await asOrchestrationProject(server);
    const plan = await planAndDispatch(server);
    await resizeTo(page, { width: 1440, height: 900 });
    // The scheduler's ledger, as the real timeline carries it on a server whose project has a second site
    // (crates/hotsheet-server/tests/remote_servers/e2e_sites.rs proves the server side): Self is the home
    // and is unreachable, so no dispatcher or integrator starts and work still runs on the other site.
    const otherSite = '01ARZ3NDEKTSV4RRFFQ69G5FJ9';
    let outage = false;
    await openProject(page, server, 'Launch', async () => {
      await page.route(/\/orchestration\/timeline(\?|$)/, async (route) => {
        const apiPath = `/__hotsheet/project-api/${server.checkoutId}`,
          incoming = new URL(route.request().url());
        try {
          const response = await proxyFetch(route, {
            url: `${server.url}${incoming.pathname.slice(apiPath.length)}${incoming.search}`,
            headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
            timeout: 60_000,
          });
          const body = (await response.json()) as Record<string, unknown> & {
            now_ms: number;
            targets: Array<Record<string, unknown>>;
          };
          body.targets.push({
            target_id: otherSite,
            label: 'Self on the second Mac',
            location: 'remote',
            machine_label: 'Second Mac',
          });
          if (outage)
            body.home_outages = [
              {
                home_target_id: TARGET,
                sites: [otherSite],
                since_ms: body.now_ms - 7 * 60_000,
                reason: 'unreachable',
                detail: 'unreachable',
                announced: true,
              },
            ];
          await route.fulfill({ response, json: body });
        } catch {
          await route.abort().catch(() => undefined);
        }
      });
    });
    await page.locator('[data-segment-value="orchestration"]').first().click();
    const view = page.locator('[data-orchestration-view="true"]');
    await expect(view.locator(`[data-ticket-slug="${plan.first.slug}"]`)).toBeVisible({ timeout: 30_000 });
    const banners = view.locator('[data-orchestration-home-outages]');
    await expect(banners).toHaveCount(0);

    // The home becomes unavailable: the next real change of the timeline carries the outage.
    outage = true;
    const run = (await plan.dispatch()) as { run_id: string };
    const banner = view.locator('[data-home-outage="01ARZ3NDEKTSV4RRFFQ69G5FJ8"]');
    await expect(banner).toBeVisible({ timeout: 30_000 });
    await expect(banner).toHaveAttribute('data-tone', 'warning');
    await expect(banner).toContainText('Home Site of Self Is Unavailable');
    await expect(banner).toContainText('Its machine cannot be reached.');
    await expect(banner).toContainText('there is no failover');
    await expect(banner).toContainText('Work on Self on the second Mac still runs');
    await expect(banner).toContainText('claims its ticket for its own session');
    await expect(banners).toHaveAttribute('data-orchestration-home-outages', '1');
    // It sits above the board, which keeps showing the plan.
    const bannerBox = await banner.boundingBox(),
      boardBox = await view.locator('.orchestration-timeline-view__body').boundingBox();
    expect(bannerBox && boardBox && bannerBox.y + bannerBox.height <= boardBox.y + 1).toBe(true);
    await capture(page, 'home-outage-1440', 'hs2-ex594v');
    for (const width of [1100, 390]) {
      await resizeTo(page, { width, height: width === 390 ? 844 : 900 });
      await expect(view).toHaveAttribute('data-layout', width === 390 ? 'paged' : 'grid');
      await expect(banner).toBeVisible();
      await expect.poll(() => visibleShare(page, 'Working Now Column')).toBeGreaterThan(0.85);
      const box = await banner.boundingBox();
      expect(box && box.x >= 0 && box.x + box.width <= width + 0.5).toBe(true);
      await capture(page, `home-outage-${width}`, 'hs2-ex594v');
    }
    await resizeTo(page, { width: 1440, height: 900 });
    await expect(view).toHaveAttribute('data-layout', 'grid');
    await expect(banner).toBeVisible();
    await expect.poll(() => visibleShare(page, 'Working Now Column')).toBeGreaterThan(0.95);
    await capture(page, 'home-outage-1440-after-narrow', 'hs2-ex594v');
    await page.emulateMedia({ colorScheme: 'dark' });
    await capture(page, 'home-outage-1440-dark', 'hs2-ex594v');
    await page.emulateMedia({ colorScheme: 'light' });

    // The home is back: the next real change of the timeline no longer carries it, and the banner leaves.
    outage = false;
    await send(server, 'POST', `/checkouts/${server.checkoutId}/orchestration/runs/${run.run_id}/renew`, {
      actor: scheduler,
      lease_minutes: 45,
    });
    await expect(banners).toHaveCount(0, { timeout: 30_000 });
    await expect(view.locator(`[data-ticket-slug="${plan.first.slug}"]`)).toBeVisible();
  } finally {
    await server.stop(page);
  }
});

/**
 * HS2-MA5VQA: proxy the page's `tickets` channel socket to the real server with the project's checkout, as the
 * project bridge does, counting connections, orchestration timeline frames and run events (HS2-MV2YGD).
 */
async function proxyTicketsChannel(page: Page, server: Server) {
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  const target = new URL('/rt/tickets/ws', server.url);
  target.protocol = 'ws:';
  target.searchParams.set('secret', server.secret);
  target.searchParams.set('checkout', server.checkoutId);
  const upstreams = new Set<WebSocket>();
  let opened = 0;
  let timelineFrames = 0;
  const runEvents: number[] = [];
  await page.routeWebSocket(
    (url) => url.pathname === `${apiPath}/rt/tickets/ws`,
    (socket) => {
      const peer = openUpstreamSocket(socket, target);
      if (!peer) return;
      opened++;
      upstreams.add(peer);
      socket.onMessage((message) => {
        if (peer.readyState === WebSocket.OPEN) peer.send(message);
        else if (peer.readyState === WebSocket.CONNECTING)
          peer.once('open', () => {
            peer.send(message);
          });
      });
      peer.on('message', (message, isBinary) => {
        if (isBinary || !Buffer.isBuffer(message)) return;
        const text = message.toString('utf8');
        const frame = tryParseJson(text);
        if (isRecord(frame) && frame.type === 'latest' && frame.topic === ORCHESTRATION_TIMELINE_TOPIC)
          timelineFrames++;
        if (
          isRecord(frame) &&
          frame.type === 'event' &&
          frame.topic === ORCHESTRATION_RUN_EVENTS_TOPIC &&
          isRecord(frame.data) &&
          typeof frame.data.cursor === 'number'
        )
          runEvents.push(frame.data.cursor);
        socket.send(text);
      });
      peer.on('close', () => upstreams.delete(peer));
    },
  );
  return {
    opened: () => opened,
    timelineFrames: () => timelineFrames,
    /** The journal cursors of the run events the server pushed to the page, in arrival order. */
    runEvents: () => [...runEvents],
    /** Drop every upstream connection, as a restarting bridge or a network change does. */
    drop: () => {
      for (const peer of upstreams) peer.terminate();
    },
  };
}

test('HS2-MA5VQA the open timeline follows the tickets channel without long polls, across a reconnect', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await declareSelf(server);
    await asOrchestrationProject(server);
    const plan = await planAndDispatch(server);
    await resizeTo(page, { width: 1440, height: 900 });
    const timelineReads: string[] = [];
    page.on('request', (request) => {
      const url = new URL(request.url());
      if (url.pathname.endsWith('/orchestration/timeline')) timelineReads.push(url.search);
    });
    let channel: Awaited<ReturnType<typeof proxyTicketsChannel>> | undefined;
    await openProject(page, server, 'Launch', async () => {
      channel = await proxyTicketsChannel(page, server);
    });
    if (!channel) throw new Error('the tickets channel proxy is installed');
    const tickets = channel;
    await page.locator('[data-segment-value="orchestration"]').first().click();
    const view = page.locator('[data-orchestration-view="true"]');
    await expect(view).toHaveAttribute('data-phase', 'proposed');
    await expect.poll(tickets.timelineFrames).toBeGreaterThan(0);
    // Opening reads cover the channel's welcome; no versioned long poll follows them.
    const longPolls = () => timelineReads.filter((search) => search.includes('after='));
    expect(longPolls()).toEqual([]);
    const opening = timelineReads.length;

    // A dispatch reaches the open view as a pushed latest value.
    const before = tickets.timelineFrames();
    await plan.dispatch();
    await expect(view).toHaveAttribute('data-phase', 'paused', { timeout: 30_000 });
    expect(tickets.timelineFrames()).toBeGreaterThan(before);
    expect(longPolls()).toEqual([]);
    expect(timelineReads).toHaveLength(opening);

    // The socket drops; the channel reconnects and the next change still arrives, still without HTTP reads.
    tickets.drop();
    await expect.poll(tickets.opened, { timeout: 30_000 }).toBeGreaterThan(1);
    const third = await server.request<{ id: string; slug: string }>('/tickets', 'POST', {
      title: 'Add the synthetic logout page',
    });
    await send(server, 'POST', `/checkouts/${server.checkoutId}/orchestration/readiness/define`, {
      ticket: { native_id: plan.goal.id },
      target_id: TARGET,
      connection_id: plan.first.connection_id,
      native_id: third.id,
      prerequisites: [],
      actor: scheduler,
    });
    await expect(view.locator(`[data-ticket-slug="${third.slug}"]`)).toBeVisible({ timeout: 30_000 });
    expect(longPolls()).toEqual([]);
    expect(timelineReads).toHaveLength(opening);
    await capture(page, 'channel-1440', 'hs2-ma5vqa');
  } finally {
    await server.stop(page);
  }
});

test('HS2-MV2YGD the selected run’s events arrive on the tickets channel without a long poll, across a reconnect', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await declareSelf(server);
    await asOrchestrationProject(server);
    const plan = await planAndDispatch(server);
    const run = (await plan.dispatch()) as { run_id: string };
    await resizeTo(page, { width: 1440, height: 900 });
    const runEventReads: string[] = [];
    const detailReads: string[] = [];
    page.on('request', (request) => {
      const url = new URL(request.url());
      if (url.pathname.endsWith('/orchestration/run-events')) runEventReads.push(url.search);
      if (url.pathname.endsWith('/orchestration/gates') && url.searchParams.get('run') === run.run_id)
        detailReads.push(url.search);
    });
    let channel: Awaited<ReturnType<typeof proxyTicketsChannel>> | undefined;
    await openProject(page, server, 'Launch', async () => {
      channel = await proxyTicketsChannel(page, server);
    });
    if (!channel) throw new Error('the tickets channel proxy is installed');
    const tickets = channel;
    await page.locator('[data-segment-value="orchestration"]').first().click();
    const view = page.locator('[data-orchestration-view="true"]');
    const working = view.locator(`[data-ticket-slug="${plan.first.slug}"]`);
    await expect(working).toBeVisible({ timeout: 30_000 });
    await working.click();
    const events = page.locator('[data-orchestration-inspector] [data-orchestration-section="Events"]');
    await expect(events).toBeVisible();
    await expect.poll(() => detailReads.length).toBeGreaterThan(0);
    // The cursor long poll (`wait_ms=20000`) never runs; reads answer at once.
    const longPolls = () =>
      runEventReads.filter((search) => !search.includes('wait_ms=0') && search.includes('wait_ms'));
    const renew = (minutes: number) =>
      send(server, 'POST', `/checkouts/${server.checkoutId}/orchestration/runs/${run.run_id}/renew`, {
        actor: scheduler,
        lease_minutes: minutes,
      });

    // A renewal records a lease event: it reaches the page as a pushed event and the inspector reads it.
    const reads = detailReads.length;
    await renew(45);
    await expect.poll(() => tickets.runEvents().length, { timeout: 30_000 }).toBeGreaterThan(0);
    await expect.poll(() => detailReads.length, { timeout: 30_000 }).toBeGreaterThan(reads);
    await expect(events).toContainText('Lease', { timeout: 30_000 });
    expect(longPolls()).toEqual([]);

    // The socket drops; the channel reconnects and the next event still arrives, in journal order.
    const opened = tickets.opened();
    tickets.drop();
    await expect.poll(tickets.opened, { timeout: 30_000 }).toBeGreaterThan(opened);
    const pushed = tickets.runEvents().length;
    const afterDrop = detailReads.length;
    await renew(50);
    await expect.poll(() => tickets.runEvents().length, { timeout: 30_000 }).toBeGreaterThan(pushed);
    await expect.poll(() => detailReads.length, { timeout: 30_000 }).toBeGreaterThan(afterDrop);
    const cursors = tickets.runEvents();
    expect([...cursors].sort((a, b) => a - b)).toEqual(cursors);
    expect(longPolls()).toEqual([]);
    await capture(page, 'run-events-channel-1440', 'hs2-mv2ygd');
  } finally {
    await server.stop(page);
  }
});
