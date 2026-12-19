import { expect, type Page, type Route, test, type WebSocketRoute } from '@playwright/test';

import type { ChangeEvent } from '../src/api';
import { PROJECT_WARM_CACHE_CAPACITY } from '../src/project-warm-cache';
import { defined } from '../src/test-defined';
import { appRequests } from './app-requests';
import { permissionAskedEvent, ticketChangeEvent } from './server-event-fixtures';
import { waitForSettledMotion } from './settled-motion';

// HS2-AZZ9TF: recently used project tabs stay warm (tickets, commands, AI tool inventory, terminal
// snapshot) so switching is instant — no loading placeholder, busy bars, or "Loading AI tools" /
// "Preparing terminals" activity label — while a bounded LRU sends older projects back to a cold load.

const PROJECT_COUNT = PROJECT_WARM_CACHE_CAPACITY + 1;
const projectId = (index: number) => `p${index}`;
const projects = Array.from({ length: PROJECT_COUNT }, (_, index) => ({
  id: projectId(index),
  root: `/work/p${index}`,
  name: `P${index}`,
  stores: [`/work/p${index}.hs2`],
  apiPath: `/__hotsheet/project-api/${projectId(index)}`,
  needsTicketSetup: false,
  needsHs1Migration: false,
}));
const base = {
  connection_id: 'git',
  category: 'bug',
  priority: 'default',
  status: 'not_started',
  feedback_needed: false,
  tags: [],
  blocked_by: [],
  claim_count: 0,
  created_at: '2026-09-11T00:00:00Z',
  updated_at: '2026-09-11T00:01:00Z',
};
const row = (id: string) => ({
  ...base,
  native_id: id,
  qualified_id: `git:${id}`,
  id,
  slug: `HS2-${id}`,
  title: `Ticket ${id}`,
  up_next: true,
});
type FixtureTicket = ReturnType<typeof row>;
const ticketPage = (tickets: FixtureTicket[]) => ({
  items: tickets,
  counts: {
    total: tickets.length,
    queued: tickets.length,
    backlog: 0,
    archive: 0,
    trash: 0,
    open: tickets.length,
    up_next: tickets.length,
    active: 0,
    started: 0,
    completed_today: 0,
    completion_trend: [],
  },
});
const capabilities = {
  create: true,
  update: true,
  close: true,
  notes: true,
  note_edit: true,
  note_delete: true,
  attachments: true,
  assignment: true,
  review_requests: true,
  dependencies: true,
  up_next: true,
  close_reasons: true,
  claims: true,
  atomic_batch: true,
  not_working_report: true,
  offline_mutation: true,
  history: true,
  watch: true,
  provider_idempotency: true,
  query_fields: [],
};
const aiTools = [
  {
    id: 'codex',
    display_name: 'Codex',
    default_model: 'gpt-6',
    models: [{ id: 'gpt-6', display_name: 'GPT-6', effort_levels: ['medium'] }],
  },
];

interface LoggedRequest {
  project: string;
  rest: string;
}

async function installWorkspace(page: Page) {
  const rows: Record<string, FixtureTicket[]> = Object.fromEntries(
    projects.map((item) => [item.id, [row(`${item.name}A`)]]),
  );
  const requests: LoggedRequest[] = [];
  const holds = new Set<string>();
  const held = new Map<string, Route>();
  // Gated reads keyed by `${project}${suffix}` (for example `p1/permissions`): the route is parked
  // until the test releases it, pinning an in-flight request across a project switch.
  const gates = new Set<string>();
  const gated = new Map<string, Route>();
  const catchupHolds = new Set<string>(),
    heldCatchups = new Map<string, Route>();
  const sockets = new Map<string, WebSocketRoute[]>(),
    cursor = new Map<string, number>(),
    events = new Map<string, Array<ChangeEvent & { cursor: number }>>();
  const pollPage = (id: string, since: string | null) => ({
    cursor: cursor.get(id) ?? 1,
    events: since === null ? [] : (events.get(id) ?? []).filter((event) => event.cursor > Number(since)),
    overflow: false,
  });
  // Opt-in server-faithful paging (HS2-38MPMC): a project listed here answers with a continuation cursor
  // bound to its request's sort, and rejects a cursor sent with any other sort as stale.
  const pagedProjects = new Set<string>(),
    staleCursorRejections: string[] = [],
    cursorPages: string[] = [];

  await page.addInitScript(
    ({ roots }) => {
      localStorage.setItem('hotsheet.open-projects', JSON.stringify(roots));
      localStorage.setItem('hotsheet.workspace.active-project-root.v1', roots[0]!);
      localStorage.setItem('hotsheet.show-loading-activity', 'true');
      localStorage.setItem('hotsheet.terminals.drawer-open', 'true');
      // Record every moment the global busy bars or loading-activity label become visible.
      const log: string[] = [];
      (window as unknown as { __busyLog: string[] }).__busyLog = log;
      const inspect = () => {
        const bars = document.querySelector('[data-component="server-busy-bars"]');
        const label = document.querySelector('[data-component="server-busy-message"]');
        if (bars?.getAttribute('data-visible') === 'true') log.push(`bars:${label?.textContent ?? ''}`);
        if (label?.getAttribute('data-visible') === 'true') log.push(`label:${label.textContent}`);
      };
      new MutationObserver(inspect).observe(document, {
        subtree: true,
        childList: true,
        characterData: true,
        attributes: true,
        attributeFilter: ['data-visible'],
      });
    },
    { roots: projects.map((item) => item.root) },
  );

  await page.routeWebSocket(/\/__hotsheet\/project-api\/[^/]+\/ws\/sync(?:\?.*)?$/, (socket) => {
    const id = decodeURIComponent(new URL(socket.url()).pathname.match(/project-api\/([^/]+)/)?.[1] ?? '');
    sockets.set(id, [...(sockets.get(id) ?? []), socket]);
    socket.onClose(() => {
      sockets.set(
        id,
        (sockets.get(id) ?? []).filter((candidate) => candidate !== socket),
      );
    });
  });

  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = decodeURIComponent(url.pathname);
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path) && request.method() === 'POST') {
      const root = (request.postDataJSON() as { root: string }).root;
      return route.fulfill({ status: 201, json: projects.find((item) => item.root === root) ?? projects[0] });
    }
    const api = path.match(/\/__hotsheet\/project-api\/([^/]+)(\/.*)$/);
    if (!api) {
      if (path.startsWith('/__hotsheet/')) return route.fulfill({ json: [] });
      return route.continue();
    }
    const [, id, rest] = api;
    if (!defined(rest).endsWith('/ws/poll')) requests.push({ project: defined(id), rest: defined(rest) });
    const gate = [...gates].find(
      (key) => key.startsWith(`${id}/`) && defined(rest).endsWith(key.slice(defined(id).length)),
    );
    if (gate && request.method() === 'GET') {
      gates.delete(gate);
      gated.set(gate, route);
      return;
    }
    if (defined(rest).endsWith('/ws/poll')) {
      cursor.set(defined(id), cursor.get(defined(id)) ?? 1);
      const since = url.searchParams.get('since');
      if (since !== null && catchupHolds.delete(defined(id))) {
        heldCatchups.set(defined(id), route);
        return;
      }
      return route.fulfill({ json: pollPage(defined(id), since) });
    }
    if (defined(rest).endsWith('/providers'))
      return route.fulfill({
        json: [
          {
            connection_id: 'git',
            provider: 'git',
            display_name: 'Hot Sheet Git',
            locator: `/work/${id}.hs2`,
            default: true,
            capabilities,
          },
        ],
      });
    if (defined(rest).endsWith('/ai-tools')) return route.fulfill({ json: aiTools });
    if (defined(rest).endsWith('/ai-settings')) return route.fulfill({ json: { tool: 'codex', model: 'gpt-6' } });
    if (defined(rest).endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (defined(rest).endsWith('/terminal-settings'))
      return route.fulfill({ json: { inherit_global_shell_history: false } });
    if (defined(rest).endsWith('/tickets') && request.method() === 'GET') {
      if (holds.has(defined(id))) {
        holds.delete(defined(id));
        held.set(defined(id), route);
        return;
      }
      if (pagedProjects.has(defined(id))) {
        const order = `${url.searchParams.get('sort')}:${url.searchParams.get('direction')}`,
          sent = url.searchParams.get('cursor');
        if (sent) {
          if (sent !== `next:${order}`) {
            staleCursorRejections.push(`${id} ${sent} with ${order}`);
            return route.fulfill({ status: 400, json: { error: 'stale checkout ticket cursor' } });
          }
          cursorPages.push(`${id} ${order}`);
          return route.fulfill({ json: ticketPage([row(`${projects.find((item) => item.id === id)!.name}B`)]) });
        }
        return route.fulfill({ json: { ...ticketPage(rows[defined(id)] ?? []), next_cursor: `next:${order}` } });
      }
      return route.fulfill({ json: ticketPage(rows[defined(id)] ?? []) });
    }
    if (request.method() === 'GET') return route.fulfill({ json: [] });
    return route.fulfill({ status: 204 });
  });

  const tab = (index: number) =>
    page.locator(`[data-tab-kind="project"][data-project-id="${projectId(index)}"]`).getByRole('tab');
  const ticketRow = (slug: string) => page.locator(`[data-component="summary-row"][data-ticket-slug="${slug}"]`);

  return {
    rows,
    requests,
    pagedProjects,
    staleCursorRejections,
    cursorPages,
    tab,
    ticketRow,
    loading: page.locator('.ticket-empty-state--loading'),
    requestsFor: (index: number, suffix: string) =>
      requests.filter((item) => item.project === projectId(index) && item.rest.endsWith(suffix)).length,
    hold: (index: number) => {
      holds.add(projectId(index));
    },
    release: async (index: number) => {
      const id = projectId(index);
      await expect.poll(() => held.has(id)).toBe(true);
      const route = held.get(id)!;
      held.delete(id);
      await route.fulfill({ json: ticketPage(defined(rows[id])) });
    },
    gate: (index: number, suffix: string) => {
      gates.add(`${projectId(index)}${suffix}`);
    },
    /** Wait until a gated read is parked, so the request is provably in flight. */
    gateReached: async (index: number, suffix: string) => {
      await expect.poll(() => gated.has(`${projectId(index)}${suffix}`)).toBe(true);
    },
    openGate: async (index: number, suffix: string) => {
      const key = `${projectId(index)}${suffix}`;
      await expect.poll(() => gated.has(key)).toBe(true);
      const route = gated.get(key)!;
      gated.delete(key);
      await route.fulfill({ json: [] });
    },
    holdCatchup: (index: number) => {
      catchupHolds.add(projectId(index));
    },
    releaseCatchup: async (index: number) => {
      const id = projectId(index);
      await expect.poll(() => heldCatchups.has(id)).toBe(true);
      const route = heldCatchups.get(id)!;
      heldCatchups.delete(id);
      await route.fulfill({ json: pollPage(id, new URL(route.request().url()).searchParams.get('since')) });
    },
    busyLog: () => page.evaluate(() => [...(window as unknown as { __busyLog: string[] }).__busyLog]),
    clearBusyLog: () =>
      page.evaluate(() => {
        (window as unknown as { __busyLog: string[] }).__busyLog.length = 0;
      }),
    /** Emits a server-shaped ticket change or nudge from `server-event-fixtures` (HS2-CSPDW8, HS2-Y59J3K). */
    emit: async (index: number, change: ChangeEvent) => {
      const id = projectId(index);
      await expect.poll(() => sockets.get(id)?.length ?? 0).toBeGreaterThan(0);
      const next = (cursor.get(id) ?? 1) + 1;
      cursor.set(id, next);
      const event = { ...change, cursor: next };
      events.set(id, [...(events.get(id) ?? []), event]);
      sockets.get(id)!.at(-1)!.send(JSON.stringify(event));
    },
  };
}

type Workspace = Awaited<ReturnType<typeof installWorkspace>>;

async function bootWorkspace(page: Page, workspace: Workspace) {
  await page.goto('/');
  await expect(workspace.tab(0)).toHaveAttribute('aria-selected', 'true');
  await expect(workspace.ticketRow('HS2-P0A')).toBeVisible();
  // Startup stays active-only (HS2-V9ZVW0): inactive projects load when first selected.
  for (let index = 1; index < PROJECT_COUNT; index += 1) expect(workspace.requestsFor(index, '/tickets')).toBe(0);
}

/** First visits are ordinary cold loads; they are what makes a project warm. */
async function warmUp(workspace: Workspace, indexes: number[]) {
  for (const index of indexes) {
    await switchTo(workspace, index);
    await expect(workspace.ticketRow(`HS2-P${index}A`)).toBeVisible();
    await expect.poll(() => workspace.requestsFor(index, '/ai-settings')).toBeGreaterThan(0);
  }
}

async function switchTo(workspace: Workspace, index: number) {
  await workspace.tab(index).click();
  await expect(workspace.tab(index)).toHaveAttribute('aria-selected', 'true');
}

test.beforeEach(async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
});

test('A→B→A switching between warm projects paints from cache without loading, busy bars, or AI/terminal refetches', async ({
  page,
}) => {
  const workspace = await installWorkspace(page);
  await bootWorkspace(page, workspace);
  await warmUp(workspace, [1, 2, 0]);
  await expect(page.locator('[data-component="server-busy-message"]')).toHaveAttribute('data-visible', 'false');
  await workspace.clearBusyLog();
  const aiBefore = workspace.requests.filter((item) => /\/ai-(tools|settings)$/.test(item.rest)).length,
    terminalsBefore = workspace.requests.filter((item) => item.rest.endsWith('/terminals')).length;

  for (const index of [1, 0, 1, 2, 1, 0]) {
    await switchTo(workspace, index);
    // Instant paint: the cached rows are present in the same frame the tab becomes selected.
    await expect(workspace.ticketRow(`HS2-P${index}A`)).toBeVisible({ timeout: 250 });
    await expect(workspace.loading).toHaveCount(0);
  }
  await page.waitForTimeout(600);
  expect(workspace.requests.filter((item) => /\/ai-(tools|settings)$/.test(item.rest)).length).toBe(aiBefore);
  expect(workspace.requests.filter((item) => item.rest.endsWith('/terminals')).length).toBe(terminalsBefore);
  expect(await workspace.busyLog()).toEqual([]);
  await expect(page.locator('[data-component="server-busy-message"]')).toHaveAttribute('data-visible', 'false');

  // Visual evidence (HS2-AZZ9TF): the frame right after a warm switch, at wide and narrow widths.
  const shots = process.env.HS2_AZZ9TF_SHOTS;
  if (shots) {
    await workspace.tab(1).click();
    await page.screenshot({ path: `${shots}/warm-switch-wide.png` });
    await page.setViewportSize({ width: 760, height: 800 });
    await expect(workspace.ticketRow('HS2-P1A')).toBeVisible();
    await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute('data-mobile', 'true');
    await waitForSettledMotion(page);
    await page.screenshot({ path: `${shots}/warm-switch-narrow.png` });
  }
});

for (const width of [1280, 390]) {
  test(`switching projects keeps each search editor and its layout at ${width}px (HS2-RDFY4A)`, async ({ page }) => {
    await page.setViewportSize({ width: 1280, height: 844 });
    const workspace = await installWorkspace(page);
    await bootWorkspace(page, workspace);
    await page.setViewportSize({ width, height: 844 });
    const selectProject = async (index: number) => {
      if (width > 700) return switchTo(workspace, index);
      const picker = page.locator('kui-select[name="mobile-project"]');
      await picker.click();
      await picker.locator(`.kui-select__option[data-value="${projectId(index)}"]`).click();
      await expect(picker).toHaveJSProperty('value', projectId(index));
    };
    const search = page.getByRole('searchbox', { name: 'Search tickets' });
    await page.getByRole('button', { name: 'Search tickets' }).click();
    await search.fill('hello');
    await expect(search).toContainText('hello');

    workspace.hold(1);
    workspace.gate(1, '/commands');
    await selectProject(1);
    await expect(page.locator('[data-search-field-id="workspace-search"]')).toHaveAttribute('data-expanded', 'false');
    await workspace.release(1);
    await expect(workspace.ticketRow('HS2-P1A')).toBeVisible();
    await page.locator('[data-component="toolbar"][aria-label="Workspace Toolbar"]').screenshot({
      path: `target/visual-captures/hs2-rdfy4a-after-switch-toolbar-${width}.png`,
      animations: 'disabled',
    });
    await page.getByRole('button', { name: 'Search tickets' }).click();
    await search.fill('second');
    await expect(search).toContainText('second');
    await workspace.openGate(1, '/commands');
    await expect(search).toContainText('second');

    await selectProject(0);
    await expect(search).toContainText('hello', { timeout: 250 });
    await selectProject(1);
    await expect(search).toContainText('second', { timeout: 250 });
    const editor = page.locator('[data-search-field-id="workspace-search"]');
    await expect.poll(() => editor.evaluate((node) => node.getBoundingClientRect().width)).toBeGreaterThan(180);
    await expect.poll(() => editor.evaluate((node) => node.getBoundingClientRect().height)).toBeLessThan(65);
    await expect(page.locator('[data-component="server-busy-bars"]')).toHaveAttribute('data-visible', 'false');
    await page.screenshot({
      path: `target/visual-captures/hs2-rdfy4a-restored-search-${width}.png`,
      animations: 'disabled',
    });
  });
}

for (const width of [1280, 900, 390])
  test(`returning to a project whose saved search has text shows the search field expanded at ${width}px (HS2-C5Y899)`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 844 });
    const workspace = await installWorkspace(page);
    await bootWorkspace(page, workspace);
    const search = page.getByRole('searchbox', { name: 'Search tickets' });
    const editor = page.locator('[data-search-field-id="workspace-search"]');
    const slot = page.locator('.workspace-header__search-actions');
    await page.getByRole('button', { name: 'Search tickets' }).click();
    await search.fill('gauge');
    await expect(search).toContainText('gauge');
    await switchTo(workspace, 1);
    await expect(editor).toHaveAttribute('data-expanded', 'false');
    // The reported state: project A's saved session holds its query but a closed search, as a
    // session saved closed (or before the search-open field existed) does. Each switch re-saved it.
    await page.evaluate((key) => {
      const stored = JSON.parse(localStorage.getItem(key) ?? '{}') as Record<string, unknown>;
      localStorage.setItem(key, JSON.stringify({ ...stored, searchOpen: false, searchQuery: 'gauge' }));
    }, 'hotsheet.workspace.project-session.v1.p0');
    const fits = async (label: string) => {
      await expect(search, label).toContainText('gauge');
      await expect(editor, label).toHaveAttribute('data-expanded', 'true');
      await expect(slot, label).toHaveAttribute('data-search-open', 'true');
      // One line at its expanded width, never the collapsed icon's width with wrapped text.
      await expect
        .poll(() => editor.evaluate((node) => node.getBoundingClientRect().width), label)
        .toBeGreaterThan(180);
      await expect.poll(() => editor.evaluate((node) => node.getBoundingClientRect().height), label).toBeLessThan(48);
      expect(
        await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth),
      ).toBe(true);
    };
    await switchTo(workspace, 0);
    await fits('returned at 1280px');
    await page.setViewportSize({ width, height: 844 });
    await fits(`returned, then at ${width}px`);
    await expect(page.locator('[data-component="server-busy-bars"]')).toHaveAttribute('data-visible', 'false');
    await page.screenshot({
      path: `target/visual-captures/hs2-c5y899-returned-${width}-${test.info().project.use.browserName ?? 'chromium'}.png`,
      animations: 'disabled',
    });
    // Wide to narrow to wide keeps it expanded on one line.
    for (const size of [1280, 390, width]) {
      await page.setViewportSize({ width: size, height: 844 });
      await fits(`resized to ${size}px`);
    }
    // A later switch away and back saves and restores the open state.
    await page.setViewportSize({ width: 1280, height: 844 });
    await switchTo(workspace, 1);
    await switchTo(workspace, 0);
    await fits('second return');
  });

test('a project evicted beyond the warm LRU bound reloads with a loading state; warm ones stay instant', async ({
  page,
}) => {
  const workspace = await installWorkspace(page);
  await bootWorkspace(page, workspace);
  const cold = PROJECT_WARM_CACHE_CAPACITY;
  // Visit P1..P7 so the warm set is full and P0 becomes its least recently used project.
  await warmUp(
    workspace,
    Array.from({ length: cold - 1 }, (_, index) => index + 1),
  );
  // The never-visited project is cold: it shows the loading state until its tickets arrive.
  workspace.hold(cold);
  await switchTo(workspace, cold);
  await expect(workspace.loading).toBeVisible();
  await workspace.release(cold);
  await expect(workspace.ticketRow(`HS2-P${cold}A`)).toBeVisible();
  await expect(workspace.loading).toHaveCount(0);

  // Visiting it evicted P0 (least recently used): P0 now reloads cold.
  const aiBefore = workspace.requestsFor(0, '/ai-tools');
  workspace.hold(0);
  await switchTo(workspace, 0);
  await expect(workspace.loading).toBeVisible();
  await workspace.release(0);
  await expect(workspace.ticketRow('HS2-P0A')).toBeVisible();
  await expect.poll(() => workspace.requestsFor(0, '/ai-tools')).toBeGreaterThan(aiBefore);
  // Let the cold reload (and its visible busy indicator) settle before asserting warm switches.
  await expect.poll(() => workspace.requestsFor(0, '/ai-settings')).toBeGreaterThan(aiBefore);
  await expect(page.locator('[data-component="server-busy-message"]')).toHaveAttribute('data-visible', 'false');

  // Recently used projects are still warm and instant.
  await workspace.clearBusyLog();
  for (const index of [cold, cold - 1, 0]) {
    await switchTo(workspace, index);
    await expect(workspace.ticketRow(`HS2-P${index}A`)).toBeVisible({ timeout: 250 });
    await expect(workspace.loading).toHaveCount(0);
  }
  await page.waitForTimeout(600);
  expect(await workspace.busyLog()).toEqual([]);
});

test('live change events keep a cached background project current so its switch shows fresh rows immediately', async ({
  page,
}) => {
  const workspace = await installWorkspace(page);
  await bootWorkspace(page, workspace);
  await warmUp(workspace, [1, 0]);

  const before = workspace.requestsFor(1, '/tickets');
  workspace.rows.p1 = [row('P1A'), row('P1LIVE')];
  await workspace.emit(1, ticketChangeEvent('created', row('P1LIVE')));
  await expect.poll(() => workspace.requestsFor(1, '/tickets')).toBeGreaterThan(before);
  await expect(workspace.tab(1).locator('..').locator('.project-tab__work')).toHaveAttribute(
    'aria-label',
    '2 Up Next tickets',
  );

  // Hold the activation's silent revalidation: the live-updated cache alone must already show the new row.
  // Start from an idle indicator so only work begun by the switch itself can reach the busy log.
  await expect(page.locator('[data-component="server-busy-bars"]')).toHaveAttribute('data-visible', 'false');
  workspace.hold(1);
  await workspace.clearBusyLog();
  await switchTo(workspace, 1);
  await expect(workspace.ticketRow('HS2-P1LIVE')).toBeVisible({ timeout: 250 });
  await expect(workspace.loading).toHaveCount(0);
  await workspace.release(1);
  await expect(workspace.ticketRow('HS2-P1LIVE')).toBeVisible();
  await page.waitForTimeout(600);
  expect(await workspace.busyLog()).toEqual([]);
});

test('replays a background ticket event emitted during the socket catch-up poll (HS2-T8FR9Q)', async ({ page }) => {
  const workspace = await installWorkspace(page);
  await bootWorkspace(page, workspace);
  workspace.holdCatchup(1);
  await warmUp(workspace, [1, 0]);

  const before = workspace.requestsFor(1, '/tickets');
  workspace.rows.p1 = [row('P1A'), row('P1LIVE')];
  // The socket exists, but its zero-wait replay has not returned. The same event must be
  // delivered by that replay even if the queued socket copy becomes a duplicate.
  await workspace.emit(1, ticketChangeEvent('created', row('P1LIVE')));
  await workspace.releaseCatchup(1);
  await expect.poll(() => workspace.requestsFor(1, '/tickets')).toBeGreaterThan(before);
  await expect(workspace.tab(1).locator('..').locator('.project-tab__work')).toHaveAttribute(
    'aria-label',
    '2 Up Next tickets',
  );
  await switchTo(workspace, 1);
  await expect(workspace.ticketRow('HS2-P1LIVE')).toBeVisible({ timeout: 250 });
});

test('a stream-triggered permission reconciliation in flight across a warm switch stays invisible (HS2-7G3C19)', async ({
  page,
}) => {
  const workspace = await installWorkspace(page);
  await bootWorkspace(page, workspace);
  await warmUp(workspace, [1, 0]);
  // Startup reconciles permissions after the remembered projects open, and the project's
  // initial stream handshake reconciles them again. Wait for both before measuring whether
  // the P2 event below causes an unrelated P1 read (HS2-87VA0A).
  await expect.poll(() => workspace.requestsFor(1, '/permissions')).toBe(2);
  await expect(page.locator('[data-component="server-busy-bars"]')).toHaveAttribute('data-visible', 'false');
  await workspace.clearBusyLog();

  // A permission event reconciles only its own project. Park that read so it is provably still
  // in flight while the user switches to another warm project.
  const otherBefore = workspace.requestsFor(1, '/permissions');
  workspace.gate(2, '/permissions');
  // The server's nudge names the asking project, the request id and the tool (HS2-CSPDW8).
  await workspace.emit(2, permissionAskedEvent('1', 'Bash', `checkout:${projectId(2)}`));
  await workspace.gateReached(2, '/permissions');
  workspace.hold(1);
  await switchTo(workspace, 1);
  await expect(workspace.ticketRow('HS2-P1A')).toBeVisible({ timeout: 250 });
  await expect(workspace.loading).toHaveCount(0);
  await workspace.release(1);
  await workspace.openGate(2, '/permissions');
  await page.waitForTimeout(600);
  expect(workspace.requestsFor(1, '/permissions')).toBe(otherBefore);
  // Background reconciliation is invisible work: no busy bars or "Loading…" label at any point.
  expect(await workspace.busyLog()).toEqual([]);
});

test('rapid switching and leaving a cold load in flight never shows stale rows or strands a loading state', async ({
  page,
}) => {
  const workspace = await installWorkspace(page);
  await bootWorkspace(page, workspace);
  await warmUp(workspace, [1, 2, 0]);
  const cold = PROJECT_WARM_CACHE_CAPACITY;

  // Leave the cold project while its first load is still in flight.
  workspace.hold(cold);
  await switchTo(workspace, cold);
  await expect(workspace.loading).toBeVisible();
  await switchTo(workspace, 1);
  await expect(workspace.ticketRow('HS2-P1A')).toBeVisible({ timeout: 250 });
  await expect(workspace.loading).toHaveCount(0);
  await workspace.release(cold);
  await page.waitForTimeout(300);
  // The late cold response must not leak into the active warm project.
  await expect(workspace.ticketRow(`HS2-P${cold}A`)).toHaveCount(0);
  await expect(workspace.ticketRow('HS2-P1A')).toBeVisible();

  // An abandoned cold activation must not have cached an empty projection: returning loads it properly.
  await switchTo(workspace, cold);
  await expect(workspace.ticketRow(`HS2-P${cold}A`)).toBeVisible();
  await expect(page.locator('.ticket-empty-state--project')).toHaveCount(0);

  // Hammer A/B/C switching without waiting for any revalidation to settle.
  for (const index of [0, 1, 2, 0, 2, 1, 0, 1]) await workspace.tab(index).click();
  await expect(workspace.tab(1)).toHaveAttribute('aria-selected', 'true');
  await expect(workspace.ticketRow('HS2-P1A')).toBeVisible();
  await expect(workspace.ticketRow('HS2-P0A')).toHaveCount(0);
  await expect(workspace.ticketRow('HS2-P2A')).toHaveCount(0);
  await expect(workspace.loading).toHaveCount(0);
});

test('a warm switch restores the list cursor with the query that issued it, so Load more stays valid after a sort change (HS2-38MPMC)', async ({
  page,
}) => {
  const workspace = await installWorkspace(page);
  workspace.pagedProjects.add(projectId(1));
  await bootWorkspace(page, workspace);
  // P1 warms with a cursor issued for the default sort.
  await warmUp(workspace, [1, 0]);
  // Changing the (workspace-wide) sort in P0 leaves P1's cached cursor bound to the old sort.
  const sort = page.locator('[data-workspace-sort-menu]');
  await sort.locator('.kui-popup-menu__trigger').click();
  await sort.locator('[data-workspace-sort="priority"]').click();
  await expect(sort.locator('[data-workspace-sort="priority"]')).toHaveAttribute('aria-checked', 'true');
  // Park P1's own reload so Load more acts on the restored warm continuation, not a fresh first page.
  workspace.hold(1);
  await switchTo(workspace, 1);
  await expect(workspace.ticketRow('HS2-P1A')).toBeVisible();
  const more = page.getByRole('button', { name: 'Load more tickets' });
  await more.click();
  await expect(workspace.ticketRow('HS2-P1B')).toBeVisible();
  expect(workspace.staleCursorRejections).toEqual([]);
  await expect(page.getByText('stale checkout ticket cursor')).toHaveCount(0);
  await workspace.release(1);
  await expect(workspace.ticketRow('HS2-P1A')).toBeVisible();
  expect(workspace.staleCursorRejections).toEqual([]);
});
