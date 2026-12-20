import { allFeaturesOn } from '../src/feature-areas';
import { appRequests } from './app-requests';
import { routeEmptyJobs } from './empty-jobs-route';
import { mockProjectChannels } from './project-channels-fixture';
import { startScreenOpenProject, waitForStartScreen } from './start-screen';
/**
 * A mocked single-project phone/desktop app fixture shared by the mobile layout and touch field
 * audits: provider capabilities, one checkout, `count` started tickets, and optional terminals.
 */
export const capabilities = {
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
export const project = (id: string, root: string) => ({
  id,
  root,
  name: root.split('/').at(-1),
  stores: [`${root}.hs2`],
  apiPath: `/__hotsheet/project-api/${id}`,
  compatibility: {
    kind: 'compatible',
    revisionMismatch: false,
    sourceStale: false,
    canRestartServer: false,
    server: { generation: 'hs2', build_revision: 'fixture-build' },
  },
});
export const ticket = (slug: string, status: string, title = slug) => ({
  connection_id: 'git-local',
  native_id: slug,
  qualified_id: `git-local:${slug}`,
  id: slug,
  slug,
  title,
  status,
  up_next: false,
  feedback_needed: false,
  tags: [],
  blocked_by: [],
  claim_count: 0,
});

const CLEAN_REPOSITORY = {
  branch: 'main',
  ahead: 0,
  behind: 0,
  staged: 0,
  unstaged: 0,
  untracked: 0,
  conflicted: 0,
  clean: true,
};

export const DEFAULT_TERMINALS = [{ id: 'codex-main', alive: true, busy: false, cwd: '/work/demo' }];

export async function openDemoProject(
  page: import('@playwright/test').Page,
  withTerminal = false,
  ticketCount = 1,
  terminals: Array<{ id: string; alive: boolean; busy: boolean; cwd: string }> = DEFAULT_TERMINALS,
  firstTicketTitle?: string,
  /** Saved commands and custom views (HS2-NYGR2Q), shaped like `GET /commands` and `GET /views`. */
  populated: {
    commands?: unknown[];
    views?: unknown[];
    /** Installed AI tools and saved defaults (HS2-ME1XBC), shaped like `GET /ai-tools` and `GET /ai-settings`. */
    aiTools?: unknown[];
    aiSettings?: unknown;
    /** Start in a folder without a repository, so the setup and remote steps render (HS2-ME1XBC). */
    uninitializedRepository?: boolean;
    bundledGuidanceBlocked?: Array<{ path: string; section: string; installedVersion: number; bundledVersion: number }>;
    /** Simulates the running server build across app reopen and upgrade. */
    buildRevision?: () => string;
    /** Simulates the selected client host build. */
    hostRevision?: () => string;
    /** Glance live state (HS2-EQVZTZ), shaped like `GET /live-state`. */
    liveState?: () => unknown;
    /** Machine-wide standby settings (HS2-EQVZTZ): `GET` answers `get()`, `PUT` answers `put(body)`. */
    standbySettings?: { get: () => unknown; put?: (body: unknown) => unknown };
    /** The host's device-management bridge routes (`/__hotsheet/remote-auth/owner…`, HS2-BZHMEV). */
    remoteAuthOwner?: (route: import('@playwright/test').Route) => Promise<void>;
    /** Fail the change stream and the project's channels, as when the server is unreachable. */
    pollDown?: () => boolean;
    /** Extra fields of the `projects/open` answer, such as banner triggers (HS2-YCB15Z). */
    openExtras?: Record<string, unknown>;
    /** Override the started ticket rows for layout cases with long titles or groups. */
    tickets?: readonly (ReturnType<typeof ticket> & { group?: string })[];
    /** The `GET /feature-settings` answer; every feature area is on when omitted (HS2-4TKASN). */
    featureSettings?: unknown;
    /** The project channels to mock (both by default); a spec that mocks its host channel names `tickets`. */
    channels?: readonly ('tickets' | 'host')[];
    /** The channel `welcome`'s `heartbeat_ms`; 0 for a page whose fake clock jumps (HS2-SEZK6F). */
    channelHeartbeatMs?: number;
    /** Hold the client's legacy change socket open while it runs, for standby's freshness (HS2-SEZK6F). */
    legacySocket?: boolean;
  } = {},
) {
  let repositoryInitialized = false;
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname;
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path))
      return route.fulfill({
        status: 201,
        json: {
          ...project('demo-checkout', request.postDataJSON().root as string),
          ...(populated.buildRevision || populated.hostRevision
            ? {
                compatibility: {
                  kind: 'compatible',
                  revisionMismatch: false,
                  sourceStale: false,
                  canRestartServer: false,
                  ...(populated.hostRevision ? { clientRevision: populated.hostRevision() } : {}),
                  server: { generation: 'hs2', build_revision: populated.buildRevision?.() ?? 'fixture-build' },
                },
              }
            : {}),
          ...(populated.bundledGuidanceBlocked ? { bundledGuidanceBlocked: populated.bundledGuidanceBlocked } : {}),
          ...populated.openExtras,
        },
      });
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: '/work/demo' } });
    if (path.endsWith('/providers'))
      return route.fulfill({
        json: [
          {
            connection_id: 'git-local',
            provider: 'git',
            display_name: 'Hot Sheet Git',
            locator: '/tickets',
            default: true,
            capabilities,
          },
        ],
      });
    // Flattened ticket + store, matching GET /checkouts/{ref}/tickets/{id} (the client wraps it itself).
    if (path.endsWith('/checkouts/demo-checkout/tickets/git-local%3AHS2-M1'))
      return route.fulfill({
        json: {
          store: 'git-local',
          ...ticket('HS2-M1', 'started', firstTicketTitle),
          category: 'bug',
          priority: 'default',
          details: '',
          blocked_reason: null,
          notes: [],
          attachments: [],
          created_at: '2026-09-01T00:00:00Z',
          updated_at: '2026-09-14T00:00:00Z',
          concurrency_token: 't1',
        },
      });
    if (path.endsWith('/tickets')) {
      const items =
        populated.tickets ??
        Array.from({ length: ticketCount }, (_, index) =>
          ticket(`HS2-M${index + 1}`, 'started', index === 0 ? firstTicketTitle : undefined),
        );
      return route.fulfill({
        json: {
          items,
          counts: {
            total: items.length,
            queued: items.length,
            backlog: 0,
            archive: 0,
            open: items.length,
            up_next: 0,
            active: 0,
            started: items.length,
            completed_today: 0,
            completion_trend: [0, 0, 0, 0, 0, 0, 0],
          },
        },
      });
    }
    if (path.endsWith('/repository/init') && request.method() === 'POST') {
      repositoryInitialized = true;
      return route.fulfill({ json: { ...CLEAN_REPOSITORY, initialized: true } });
    }
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: populated.uninitializedRepository && !repositoryInitialized ? { initialized: false } : CLEAN_REPOSITORY,
      });
    if (path.endsWith('/repository/files') || path.endsWith('/repository/commits'))
      return route.fulfill({ json: { items: [], next_cursor: null } });
    if (path.endsWith('/ai-tools') && populated.aiTools) return route.fulfill({ json: populated.aiTools });
    if (path.endsWith('/ai-settings') && populated.aiSettings) return route.fulfill({ json: populated.aiSettings });
    if (path.endsWith('/live-state') && populated.liveState) return route.fulfill({ json: populated.liveState() });
    if (path.startsWith('/__hotsheet/remote-auth/owner') && populated.remoteAuthOwner)
      return populated.remoteAuthOwner(route);
    // HS2-3GJZGG: these specs exercise the features themselves, so every feature area is on.
    if (path.endsWith('/feature-settings'))
      return route.fulfill({ json: populated.featureSettings ?? allFeaturesOn() });
    if (path.endsWith('/standby-settings') && populated.standbySettings)
      return route.fulfill({
        json:
          request.method() === 'PUT' && populated.standbySettings.put
            ? populated.standbySettings.put(request.postDataJSON())
            : populated.standbySettings.get(),
      });
    if (path.endsWith('/terminals'))
      return route.fulfill({
        json: withTerminal ? terminals : [],
      });
    if (path.endsWith('/commands') && populated.commands) return route.fulfill({ json: populated.commands });
    if (path.endsWith('/views') && populated.views) return route.fulfill({ json: populated.views });
    if (
      path.endsWith('/connections') ||
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/views') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    return route.continue();
  });
  // After the catch-all route, which sends unknown paths to the network (HS2-X6Q8ZJ).
  await routeEmptyJobs(page);
  // HS2-AD0BXV: the project's change events arrive on its mocked channels, as they will once the
  // legacy change stream is gone.
  const channels = await mockProjectChannels(page, {
    down: populated.pollDown,
    ...(populated.channels ? { channels: populated.channels } : {}),
    ...(populated.channelHeartbeatMs === undefined ? {} : { heartbeatMs: populated.channelHeartbeatMs }),
    ...(populated.legacySocket ? { legacySocket: true } : {}),
  });
  await page.goto('/');
  // A start screen that never appears fails with the boot's diagnostics (HS2-C10P75).
  await waitForStartScreen(page);
  await startScreenOpenProject(page).click();
  await page.getByRole('button', { name: 'Local Project' }).click();
  await page.getByRole('textbox', { name: /^Project Folder/ }).fill('/work/demo');
  await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();
  return channels;
}
