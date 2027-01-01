import type { Request, Route } from '@playwright/test';

import { allFeaturesOn } from '../src/feature-areas';
import { projectScopedServerPath } from '../src/project-bridge';
import { defined } from '../src/test-defined';
import { ticketsJson } from './ticket-page-fixture';

/**
 * HS2-RYHPJB: every request a freshly opened, empty software project makes through
 * `/__hotsheet/project-api/<id>/`, answered with the shape the real server sends for that route.
 * Specs that fake a project (the compatibility banners first) use it instead of letting
 * unanswered reads reach the bridge, where a synthetic project has no session and the app shows
 * an unrelated "Project session is not open" error.
 *
 * `contract` names the OpenAPI path (docs/contracts/v1/openapi.yaml) the server path resolves to;
 * `compatibility.spec.ts` validates every body against that route's `200` response schema. A
 * route with `waitParam` is a long poll: its first read answers at once and a read that carries
 * the parameter waits, as the server does while nothing changes, so the fixture never drives a
 * request loop. A request no entry matches is recorded in `unanswered` and fails the spec.
 */
export interface InitializationAnswer {
  /** The OpenAPI path template the server path matches. */
  contract: string;
  /** The response body, or a function of the request for query-dependent answers. */
  body: unknown;
  /** The query parameter that marks a follow-up long-poll read. */
  waitParam?: string;
}

const CLEAN_REPOSITORY = (root: string) => ({
  initialized: true,
  branch: 'main',
  head: 'a'.repeat(40),
  upstream: null,
  ahead: 0,
  behind: 0,
  staged: 0,
  unstaged: 0,
  untracked: 0,
  conflicted: 0,
  clean: true,
  files: [],
  root,
  platform: 'macos',
  commit_count: 1,
  commits: [],
  ranges: [],
  difftool: null,
  truncated: false,
});

/** A signal before the host's first sample, as the server's `Monitor::new` builds it. */
const unsampled = { status: 'unavailable', reason: null, since: null };

/** `GET /host-health` before the first sample (crates/hotsheet-server/src/host_health/mod.rs). */
const UNSAMPLED_HOST_HEALTH = {
  host: { name: 'fixture-host', os: 'macos', arch: 'aarch64' },
  sampled_at: null,
  valid_until_ms: null,
  level: 'normal',
  signals: {
    disk: {
      ...unsampled,
      free_bytes: null,
      total_bytes: null,
      consumption_bytes_per_hour: null,
      hours_to_full: null,
      volume_id: null,
      volume_label: null,
    },
    memory: {
      ...unsampled,
      pressure: null,
      swap_used_bytes: null,
      swap_growth_bytes_per_hour: null,
      available_bytes: null,
      total_bytes: null,
    },
    cpu: {
      ...unsampled,
      busy_percent: null,
      busy_for_seconds: null,
      top_process: null,
      top_process_percent: null,
      history: { bucket_seconds: 300, ends_at: null, average_percent: Array.from({ length: 12 }, () => null) },
    },
    power: {
      ...unsampled,
      on_battery: null,
      battery_percent: null,
      lid_closed: null,
      sleep_prevented: null,
      idle_sleep_minutes: null,
    },
    network: { ...unsampled, reachable: null, interface: null },
    thermal: { ...unsampled, throttled: null, cpu_speed_limit: null },
  },
  disks: [],
};

/** The answers for project `id` rooted at `root`; `tickets` builds the ticket list for a request. */
export function projectInitializationAnswers(
  id: string,
  root: string,
  tickets: (request: Request | undefined) => unknown = (request) => (request ? ticketsJson(request, []) : []),
): InitializationAnswer[] {
  return [
    { contract: '/checkouts/{reference}/providers', body: [] },
    { contract: '/checkouts/{reference}/tickets', body: tickets },
    { contract: '/checkouts/{reference}/repository/status', body: CLEAN_REPOSITORY(root) },
    {
      contract: '/checkouts/{reference}/repository/size',
      body: {
        checkout_id: id,
        thresholds: { warning_bytes: 5_000_000_000, critical_bytes: 10_000_000_000 },
        level: 'ok',
        entries: [
          {
            kind: 'code',
            label: 'code',
            locator: root,
            status: 'measured',
            git: {
              loose_objects: 3,
              loose_bytes: 1_024,
              packed_objects: 0,
              packs: 0,
              packed_bytes: 0,
              total_bytes: 1_024,
            },
            shared_with_code: false,
            level: 'ok',
          },
        ],
      },
    },
    { contract: '/checkouts/{reference}/repository/sync', body: { checkout_id: id, stores: [] } },
    { contract: '/checkouts/{reference}/corrupt-tickets', body: [] },
    { contract: '/checkouts/{reference}/groups', body: { registry: true, groups: [] } },
    { contract: '/checkouts/{reference}/milestones', body: { registry: true, time_zone: 'UTC', milestones: [] } },
    { contract: '/checkouts/{reference}/milestone-settings', body: { milestones: [], pinned_ids: [] } },
    { contract: '/checkouts/{reference}/command-schedules', body: [] },
    { contract: '/checkouts/{reference}/commands', body: [] },
    { contract: '/checkouts/{reference}/command-groups', body: [] },
    { contract: '/checkouts/{reference}/command-runs', body: [] },
    { contract: '/checkouts/{reference}/views', body: [] },
    { contract: '/checkouts/{reference}/ai-settings', body: { tool: 'claude' } },
    // HS2-99S0ME: the sidebar's Drive button reads its project's launch availability on open.
    { contract: '/checkouts/{reference}/ai/launch-availability', body: { providers: [] } },
    {
      contract: '/checkouts/{reference}/permission-automation',
      body: { configured: false, action: 'off', delayMs: 0 },
    },
    {
      contract: '/checkouts/{owner}/orchestration/project-type',
      body: { project_type: 'software', declared: false, active_projects: 0, changed: false },
    },
    {
      contract: '/checkouts/{owner}/orchestration/timeline',
      waitParam: 'after',
      body: {
        version: 'v1',
        now_ms: Date.UTC(2026, 8, 2, 8),
        declared: false,
        phase: 'no_projects',
        automatic: false,
        kick_off: { can_start: false, start_blocked: 'no_projects', default_policy: true, can_pause: false },
        sessions: 0,
        targets: [],
        waves: [],
        counts: {},
        wave_minutes: 60,
        estimate: 'default',
      },
    },
    {
      contract: '/checkouts/{owner}/orchestration/target-lines',
      waitParam: 'after',
      body: { version: 'v1', orchestrated: false, lines: [] },
    },
    {
      contract: '/checkouts/{reference}/jobs',
      body: { checkout_id: id, cursor: 0, epoch: 'fixture-epoch', jobs: [], unreadable: [] },
    },
    { contract: '/checkouts/{reference}/provider-connections', body: [] },
    { contract: '/ai-tools', body: [] },
    { contract: '/notifications', body: [] },
    { contract: '/live-state', body: { epoch_ms: Date.UTC(2026, 8, 2, 8), stores: [] } },
    { contract: '/host-health', body: UNSAMPLED_HOST_HEALTH },
    {
      contract: '/host-health/provider-usage',
      body: { host_id: null, as_of_ms: Date.UTC(2026, 8, 2, 8), accounts: [] },
    },
    { contract: '/connections', body: [] },
    { contract: '/drive/sessions', body: [] },
    { contract: '/permissions', body: [] },
    { contract: '/feature-settings', body: allFeaturesOn() },
    {
      contract: '/standby-settings',
      body: {
        defaults: { enabled: true, idle_minutes: 15 },
        configured: { enabled: null, idle_minutes: null },
        effective: { enabled: true, idle_minutes: 15 },
      },
    },
    {
      contract: '/terminal-limits',
      body: {
        physical_memory_bytes: null,
        defaults: { history_lines: 5_000, replay_bytes: 960_000, warm_terminals: 12 },
        configured: { history_lines: null, replay_bytes: null, warm_terminals: null },
        effective: { history_lines: 5_000, replay_bytes: 960_000, warm_terminals: 12 },
      },
    },
    { contract: '/terminals', body: [] },
    {
      contract: '/host-health/cpu',
      waitParam: 'after',
      body: { seq: 0, status: 'starting', sampled_at: null, busy_percent: null, core_percent: [], interval_ms: 1_000 },
    },
    {
      contract: '/host-health/hardware',
      waitParam: 'after',
      body: { seq: 0, status: 'starting', sampled_at: null, interval_ms: 1_000, readings: null },
    },
  ];
}

const templatePattern = (contract: string) =>
  new RegExp(`^${contract.replace(/\{[^}]+\}/gu, '[^/]+').replaceAll('.', '\\.')}$`, 'u');

/** The answer whose contract path matches the server path `serverPath` (no query). */
export function answerFor(answers: readonly InitializationAnswer[], serverPath: string) {
  return answers.find((answer) => templatePattern(answer.contract).test(serverPath));
}

/** The server path the bridge forwards a project-api request to, without its query. */
export function serverPathOf(projectId: string, apiRelativePath: string): string {
  return projectScopedServerPath(projectId, apiRelativePath).split('?')[0] ?? '';
}

/**
 * A route handler for project-api reads. `handle` answers a request and returns `true`, or
 * returns `false` for anything outside `/__hotsheet/project-api/`. `unanswered` lists every
 * project-api request no fixture covers (HS2-RYHPJB).
 */
export function projectInitializationRoutes(options: { tickets?: (request: Request | undefined) => unknown } = {}): {
  handle: (route: Route) => Promise<boolean>;
  unanswered: string[];
} {
  const unanswered: string[] = [];
  return {
    unanswered,
    async handle(route) {
      const request = route.request(),
        url = new URL(request.url()),
        match = /^\/__hotsheet\/project-api\/([^/]+)(\/.*)$/u.exec(url.pathname);
      if (!match) return false;
      const [, id, rest] = match,
        answer =
          request.method() === 'GET'
            ? answerFor(
                projectInitializationAnswers(defined(id), `/work/${id}`, options.tickets),
                serverPathOf(defined(id), defined(rest)),
              )
            : undefined;
      if (!answer) {
        unanswered.push(`${request.method()} ${rest}`);
        await route.fulfill({ status: 501, json: { error: `No HS2-RYHPJB fixture for ${request.method()} ${rest}` } });
        return true;
      }
      // A follow-up long poll waits, as the server does while nothing changes.
      if (answer.waitParam && url.searchParams.has(answer.waitParam)) return true;
      const body = typeof answer.body === 'function' ? (answer.body as (r: Request) => unknown)(request) : answer.body;
      await route.fulfill({ json: body });
      return true;
    },
  };
}
