import { expect, type Page } from '@playwright/test';

import type { Attachment } from '../src/api';
import { defined } from '../src/test-defined';
import { appRequests } from './app-requests';
import { routeEmptyJobs } from './empty-jobs-route';
import { routeAllFeaturesOn } from './feature-areas-route';
import { openMockedProject } from './open-mocked-project';
import { mockProjectChannels } from './project-channels-fixture';
import { ticketsJson } from './ticket-page-fixture';

/** Three projects whose tickets link across projects, for the layered reader and phone stack specs. */
export const projects = {
  source: {
    id: 'source-project',
    root: '/work/source',
    name: 'Kerf',
    stores: ['/work/source.hs2'],
    apiPath: '/__hotsheet/project-api/source-project',
  },
  target: {
    id: 'target-project',
    root: '/work/target',
    name: 'Hot Sheet 2',
    stores: ['/work/target.hs2'],
    apiPath: '/__hotsheet/project-api/target-project',
  },
  deep: {
    id: 'third-project',
    root: '/work/deep',
    name: 'Deep Work',
    stores: ['/work/deep.hs2'],
    apiPath: '/__hotsheet/project-api/third-project',
  },
} as const;
const base = {
  category: 'bug',
  priority: 'default',
  status: 'started',
  up_next: false,
  feedback_needed: false,
  tags: [],
  blocked_by: [],
  claim_count: 0,
  created_at: '2026-09-11T00:00:00Z',
  updated_at: '2026-09-11T00:01:00Z',
};
export const source = {
  ...base,
  connection_id: 'git-source',
  native_id: 'source',
  qualified_id: 'git-source:source',
  id: 'source',
  slug: 'KF-ROOT01',
  title: 'Original workspace selection',
  details: 'Open @target-project/HS2-LINK01 without leaving this ticket.',
};
export const target = {
  ...base,
  connection_id: 'git-target',
  native_id: 'target',
  qualified_id: 'git-target:target',
  id: 'target',
  slug: 'HS2-LINK01',
  title: 'First linked reader',
  details: 'Continue to @third-project/HS2-LINK01 in another project.',
};
export const deep = {
  ...base,
  connection_id: 'git-deep',
  native_id: 'deep',
  qualified_id: 'git-deep:deep',
  id: 'deep',
  slug: 'HS2-LINK01',
  title: 'Same slug, different project',
  details: 'The navigation stack can now unwind safely.',
};
type FixtureTicket = (typeof source | typeof target | typeof deep) & {
  blocked_reason?: unknown;
  concurrency_token?: string;
};
const projectByRoot = new Map<string, (typeof projects)[keyof typeof projects]>(
  Object.values(projects).map((project) => [project.root, project]),
);

// A 1×1 PNG served for fixture attachment media.
export const GALLERY_PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
  'base64',
);

export async function mockLayeredProjects(
  page: Page,
  mutations: Array<{ projectId: string; ticketId: string; patch: Record<string, unknown> }> = [],
  rejectMutations = false,
  attachmentsFor: Record<string, Attachment[]> = {},
  notesFor: Record<string, unknown[]> = {},
  codeReviewRequests: Array<{ projectId: string; ticketId: string; method: string }> = [],
  capabilityOverrides: Record<string, Record<string, unknown>> = {},
) {
  const chooser = ['/work/target', '/work/deep'];
  const rows: Record<string, FixtureTicket[]> = {
    'source-project': [source],
    'target-project': [target],
    'third-project': [deep],
  };
  const detail = (ticket: FixtureTicket) => ({
    store: ticket.connection_id,
    ...ticket,
    blocked_reason: ticket.blocked_reason ?? null,
    concurrency_token: ticket.concurrency_token ?? `token-${ticket.id}`,
    notes: notesFor[ticket.id] ?? [],
    attachments: attachmentsFor[ticket.id] ?? [],
  });
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = decodeURIComponent(url.pathname);
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) {
      const root = (request.postDataJSON() as { root: string }).root;
      return route.fulfill({ status: 201, json: projectByRoot.get(root) ?? projects.source });
    }
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: chooser.shift() } });
    const projectId = path.match(/project-api\/([^/]+)/)?.[1],
      project = projectId ? Object.values(projects).find((item) => item.id === projectId) : undefined,
      tickets = projectId ? (rows[projectId] ?? []) : [];
    if (path.endsWith('/providers'))
      return route.fulfill({
        json: [
          {
            connection_id: tickets[0]?.connection_id ?? 'git-source',
            provider: 'git',
            display_name: `${project?.name ?? 'Project'} git`,
            locator: project?.stores[0] ?? '',
            default: true,
            capabilities: {
              create: true,
              update: true,
              close: true,
              notes: true,
              note_edit: true,
              note_delete: true,
              attachments: true,
              attachment_edit: true,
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
              ...(capabilityOverrides[projectId ?? ''] ?? {}),
            },
          },
        ],
      });
    if (
      path.endsWith('/provider-connections') ||
      path.endsWith('/corrupt-tickets') ||
      path.endsWith('/commands') ||
      path.endsWith('/terminals') ||
      path.endsWith('/permissions') ||
      path.endsWith('/connections') ||
      path.endsWith('/drive/sessions')
    )
      return route.fulfill({ json: [] });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (path.endsWith('/terminal-settings')) return route.fulfill({ json: { inherit_global_shell_history: false } });
    if (path.endsWith('/tickets') && request.method() === 'GET') {
      const query = url.searchParams.get('text')?.toLocaleLowerCase();
      return route.fulfill({
        json: ticketsJson(
          request,
          query
            ? tickets.filter(
                (ticket) =>
                  ticket.slug.toLocaleLowerCase() === query || ticket.title.toLocaleLowerCase().includes(query),
              )
            : tickets,
        ),
      });
    }
    const reviewTicket = path.match(/\/tickets\/([^/]+)\/code-review$/)?.[1];
    if (reviewTicket) {
      codeReviewRequests.push({ projectId: projectId!, ticketId: reviewTicket, method: request.method() });
      if (request.method() === 'POST') return route.fulfill({ status: 204, body: '' });
      if (projectId === 'target-project')
        return route.fulfill({ status: 500, json: { error: 'Code review unavailable for this checkout' } });
      return route.fulfill({
        json: {
          difftool: 'Glassbox',
          truncated: false,
          ranges: [],
          commits: [
            {
              sha: `${projectId}-sha`,
              short_sha: `${projectId}`.slice(0, 7),
              subject: `${reviewTicket}: commit in ${projectId}`,
              committed_at: '2026-09-02T10:00:00Z',
            },
          ],
        },
      });
    }
    const ticketId = path.match(/\/tickets\/([^/]+)$/)?.[1];
    if (ticketId && request.method() === 'PATCH') {
      if (rejectMutations) return route.fulfill({ status: 500, json: { error: 'Draft persistence failed' } });
      const index = tickets.findIndex((item) =>
        [item.id, item.native_id, item.qualified_id].some((identity) => identity === ticketId),
      );
      if (index < 0) return route.fulfill({ status: 404, json: { error: `No ${ticketId}` } });
      const ticket = defined(tickets[index]),
        patch = request.postDataJSON() as Record<string, unknown>;
      mutations.push({ projectId: projectId!, ticketId, patch });
      const updated = { ...ticket, ...patch, concurrency_token: `token-${ticket.id}-${mutations.length}` };
      tickets[index] = updated;
      return route.fulfill({ json: detail(updated) });
    }
    if (/\/attachments\/[^/]+$/.test(path) && request.method() === 'GET')
      return route.fulfill({ contentType: 'image/png', body: GALLERY_PNG });
    if (ticketId && request.method() === 'GET') {
      const ticket = tickets.find((item) =>
        [item.id, item.native_id, item.qualified_id].some((identity) => identity === ticketId),
      );
      return ticket
        ? route.fulfill({ json: detail(ticket) })
        : route.fulfill({ status: 404, json: { error: `No ${ticketId}` } });
    }
    if (!path.startsWith('/__hotsheet/')) return route.continue();
    return route.fulfill({ status: 404, json: { error: `Unhandled ${request.method()} ${path}` } });
  });
  // HS2-SEZK6F: the project's change events arrive on its mocked channels.
  await mockProjectChannels(page, { project: 'source-project' });
  await mockProjectChannels(page, { project: 'target-project' });
  await mockProjectChannels(page, { project: 'third-project' });
  await routeAllFeaturesOn(page);
  // After the catch-all route, which sends unknown paths to the network (HS2-X6Q8ZJ).
  await routeEmptyJobs(page);
}

/** Open Kerf, Hot Sheet 2, and Deep Work, then select Kerf's KF-ROOT01. */
export async function openProjects(page: Page) {
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Add Project' }).click();
  await page.getByRole('button', { name: 'Local Project' }).click();
  await expect(page.getByRole('tab', { name: 'Hot Sheet 2' })).toHaveAttribute('aria-selected', 'true');
  await page.getByRole('button', { name: 'Add Project' }).click();
  await page.getByRole('button', { name: 'Local Project' }).click();
  await expect(page.getByRole('tab', { name: 'Deep Work' })).toHaveAttribute('aria-selected', 'true');
  await page.getByRole('tab', { name: 'Kerf' }).click();
  await page.locator('[data-ticket-slug="KF-ROOT01"]').click();
}
