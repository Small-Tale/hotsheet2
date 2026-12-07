import { expect, type Page, type WebSocketRoute } from '@playwright/test';

import type { ChangeEvent } from '../src/api';
import { appRequests } from './app-requests';
import { openMockedProject } from './open-mocked-project';

/**
 * Two mocked projects with routed ticket reads, project sockets, and genuine long polls, shared by
 * the dedicated (HS2-SH9179) and SharedWorker (HS2-H14QD4) change-stream browser specs. Routes are
 * per page, so every tab installs its own fixture.
 */
export const projects = {
  alpha: {
    id: 'alpha-project',
    root: '/work/alpha',
    name: 'Alpha',
    stores: ['/work/alpha.hs2'],
    apiPath: '/__hotsheet/project-api/alpha-project',
  },
  beta: {
    id: 'beta-project',
    root: '/work/beta',
    name: 'Beta',
    stores: ['/work/beta.hs2'],
    apiPath: '/__hotsheet/project-api/beta-project',
  },
} as const;
export const row = (id: string, title: string, upNext = true) => ({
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
  native_id: id,
  qualified_id: `git:${id}`,
  id,
  slug: `HS2-${id}`,
  title,
  up_next: upNext,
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
    up_next: tickets.filter((ticket) => ticket.up_next).length,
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

export async function installProjects(page: Page) {
  const rows: Record<string, FixtureTicket[]> = {
    'alpha-project': [row('ALPHA1', 'Alpha first')],
    'beta-project': [row('BETA01', 'Beta first')],
  };
  const sockets = new Map<string, WebSocketRoute[]>(),
    cursor = new Map<string, number>(),
    polls: string[] = [],
    log = new Map<string, Array<{ cursor: number; [key: string]: unknown }>>(),
    held = new Map<string, Array<{ since: number; finish: () => void }>>();
  const eventsAfter = (projectId: string, since: number) =>
    (log.get(projectId) ?? []).filter((item) => item.cursor > since);
  const ticketLoads = new Map<string, number>();
  // Projects whose stream handshake (a poll without `since`) is held until the test releases it (HS2-SQKJYG).
  const handshakeGates = new Map<string, { arrived: boolean; open: Promise<void>; release: () => void }>();
  await page.routeWebSocket(/\/__hotsheet\/project-api\/[^/]+\/ws\/sync(?:\?.*)?$/, (socket) => {
    const projectId = decodeURIComponent(new URL(socket.url()).pathname.match(/project-api\/([^/]+)/)?.[1] ?? '');
    sockets.set(projectId, [...(sockets.get(projectId) ?? []), socket]);
    socket.onClose(() => {
      sockets.set(
        projectId,
        (sockets.get(projectId) ?? []).filter((candidate) => candidate !== socket),
      );
    });
  });
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = decodeURIComponent(url.pathname);
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) {
      const root = (request.postDataJSON() as { root: string }).root;
      return route.fulfill({ status: 201, json: root === projects.beta.root ? projects.beta : projects.alpha });
    }
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: projects.beta.root } });
    const projectId = path.match(/project-api\/([^/]+)/)?.[1],
      tickets = projectId ? (rows[projectId] ?? []) : [];
    if (path.endsWith('/ws/poll') && projectId) {
      polls.push(`${projectId}?${url.searchParams.toString()}`);
      cursor.set(projectId, cursor.get(projectId) ?? 1);
      const sinceParam = url.searchParams.get('since'),
        timeout = Math.min(Number(url.searchParams.get('timeout_ms') ?? 0), 2_000);
      const respond = () =>
        route
          .fulfill({
            json: {
              cursor: cursor.get(projectId),
              events: sinceParam === null ? [] : eventsAfter(projectId, Number(sinceParam)),
              overflow: false,
            },
          })
          .catch(() => undefined);
      const gate = sinceParam === null ? handshakeGates.get(projectId) : undefined;
      if (gate) {
        gate.arrived = true;
        await gate.open;
        handshakeGates.delete(projectId);
        return respond();
      }
      // A genuine long poll: an idle request stays pending until an event or its bounded timeout.
      if (sinceParam === null || timeout === 0 || eventsAfter(projectId, Number(sinceParam)).length) return respond();
      await new Promise<void>((resolve) => {
        let done = false;
        const finish = () => {
          if (done) return;
          done = true;
          held.set(
            projectId,
            (held.get(projectId) ?? []).filter((item) => item.finish !== finish),
          );
          resolve();
        };
        held.set(projectId, [...(held.get(projectId) ?? []), { since: Number(sinceParam), finish }]);
        setTimeout(finish, timeout);
      });
      return respond();
    }
    if (path.endsWith('/providers'))
      return route.fulfill({
        json: [
          {
            connection_id: 'git',
            provider: 'git',
            display_name: 'Hot Sheet Git',
            locator: `/work/${projectId}.hs2`,
            default: true,
            capabilities,
          },
        ],
      });
    if (
      ['/provider-connections', '/corrupt-tickets', '/commands', '/command-runs', '/views', '/terminals'].some(
        (suffix) => path.endsWith(suffix),
      ) ||
      ['/permissions', '/connections', '/drive/sessions'].some((suffix) => path.endsWith(suffix))
    )
      return route.fulfill({ json: [] });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (path.endsWith('/terminal-settings')) return route.fulfill({ json: { inherit_global_shell_history: false } });
    if (path.endsWith('/tickets') && request.method() === 'GET') {
      ticketLoads.set(projectId!, (ticketLoads.get(projectId!) ?? 0) + 1);
      // Like the server, name the change cursor the read was served at (HS2-SQKJYG).
      return route.fulfill({
        json: ticketPage(tickets),
        headers: { 'x-hotsheet-change-cursor': String(cursor.get(projectId!) ?? 1) },
      });
    }
    if (!path.startsWith('/__hotsheet/')) return route.continue();
    return route.fulfill({ status: 404, json: { error: `Unhandled ${request.method()} ${path}` } });
  });
  const socketFor = async (projectId: string) => {
    await expect.poll(() => sockets.get(projectId)?.length ?? 0).toBeGreaterThan(0);
    return sockets.get(projectId)!.at(-1)!;
  };
  /** Publish one change: to a routed (main-thread) socket when there is one, and to long polls. */
  const emit = (projectId: string, event: ChangeEvent) => {
    const next = (cursor.get(projectId) ?? 1) + 1;
    cursor.set(projectId, next);
    const change = { ...event, cursor: next };
    log.set(projectId, [...(log.get(projectId) ?? []), change]);
    sockets.get(projectId)?.at(-1)?.send(JSON.stringify(change));
    for (const waiting of held.get(projectId) ?? []) waiting.finish();
  };
  /** Hold a project's next stream handshake; `arrived` reports it is pending, `release` answers it. */
  const holdHandshake = (projectId: string) => {
    let release!: () => void;
    const open = new Promise<void>((resolve) => {
      release = resolve;
    });
    const gate = { arrived: false, open, release };
    handshakeGates.set(projectId, gate);
    return { arrived: () => gate.arrived, release };
  };
  return { rows, emit, polls, sockets, socketFor, cursor, ticketLoads, held, holdHandshake };
}

export async function openBothProjects(page: Page) {
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Add Project' }).click();
  await page.getByRole('button', { name: 'Local Project' }).click();
  await expect(page.getByRole('tab', { name: 'Beta' })).toHaveAttribute('aria-selected', 'true');
  await expect(page.locator('[data-ticket-slug="HS2-BETA01"]')).toBeVisible();
  await page.getByRole('tab', { name: 'Alpha' }).click();
  await expect(page.locator('[data-ticket-slug="HS2-ALPHA1"]')).toBeVisible();
}
