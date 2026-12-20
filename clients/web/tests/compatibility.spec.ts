import { mkdtempSync, readFileSync, rmSync, symlinkSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { expect, type Page, test } from '@playwright/test';
import Ajv2020 from 'ajv/dist/2020.js';
import addFormats from 'ajv-formats';
import YAML from 'yaml';

import type { CompatibilityAssessment } from '../src/compatibility';
import { releaseBinaryEnvironment } from '../src/local-host';
import { defined } from '../src/test-defined';
import { appRequests } from './app-requests';
import { mockHostChannel } from './host-channel-fixture';
import { openMockedProject } from './open-mocked-project';
import {
  answerFor,
  projectInitializationAnswers,
  projectInitializationRoutes,
  serverPathOf,
} from './project-initialization-fixture';
import { waitForSettledMotion } from './settled-motion';

test('selects current local server, CLI, and migrator binaries from the real checkout', () => {
  const root = fileURLToPath(new URL('../../../', import.meta.url));
  const target = resolve(root, process.env.CARGO_TARGET_DIR || 'target');
  // HS2-VDGWY1: give the ordinary selector a private default-layout view of a gate-owned target.
  const fixtureRoot =
    target === join(root, 'target') ? undefined : mkdtempSync(join(tmpdir(), 'hotsheet-compatibility-'));
  try {
    if (fixtureRoot) symlinkSync(target, join(fixtureRoot, 'target'), 'junction');
    const selected = releaseBinaryEnvironment(fixtureRoot ?? root, {});
    const suffix = process.platform === 'win32' ? '.exe' : '';
    for (const [variable, name] of [
      ['HOTSHEET_SERVER_BIN', 'hotsheet-server'],
      ['HOTSHEET_CLI_BIN', 'hotsheet-cli'],
      ['HOTSHEET_MIGRATE_BIN', 'hotsheet-migrate'],
    ] as const) {
      const binary = defined(selected[variable]).replaceAll('\\', '/');
      expect(binary).toMatch(/\/target\/(?:debug|release)\/hotsheet-(?:server|cli|migrate)(?:\.exe)?$/);
      expect(binary.endsWith(`${name}${suffix}`)).toBe(true);
    }
    expect(selected.HOT_SHEET_BUILD_REVISION).toMatch(/^source-sha256:[0-9a-f]{64}$/);
  } finally {
    if (fixtureRoot) rmSync(fixtureRoot, { recursive: true, force: true });
  }
});

const contractFile = (name: string) => fileURLToPath(new URL(`../../../docs/contracts/v1/${name}`, import.meta.url));

test('HS2-RYHPJB answers each project initialization read with its OpenAPI response shape', () => {
  const openapi = YAML.parse(readFileSync(contractFile('openapi.yaml'), 'utf8')) as {
      paths: Partial<
        Record<
          string,
          { get?: { responses: Partial<Record<string, { content?: Record<string, { schema: object }> }>> } }
        >
      >;
      components: object;
    },
    ajv = new Ajv2020({ strict: false, allErrors: true });
  addFormats(ajv, ['date', 'date-time', 'int64']);
  ajv.addSchema(JSON.parse(readFileSync(contractFile('change-event.schema.json'), 'utf8')) as object);
  ajv.addSchema(JSON.parse(readFileSync(contractFile('poll-envelope.schema.json'), 'utf8')) as object);
  const answers = projectInitializationAnswers('skew', '/work/skew');
  for (const answer of answers) {
    const schema = openapi.paths[answer.contract]?.get?.responses['200']?.content?.['application/json']?.schema;
    expect(schema, `GET ${answer.contract} has a 200 JSON schema`).toBeDefined();
    const ref = (schema as { $ref?: string }).$ref,
      validate =
        ref && !ref.startsWith('#')
          ? ajv.getSchema(`https://raw.githubusercontent.com/Small-Tale/hotsheet2/main/docs/contracts/v1/${ref}`)!
          : ajv.compile({ ...schema, components: openapi.components }),
      body =
        typeof answer.body === 'function' ? (answer.body as (request: undefined) => unknown)(undefined) : answer.body;
    expect(validate(body), `GET ${answer.contract}: ${JSON.stringify(validate.errors)}`).toBe(true);
  }
  // Each browser path resolves to its contract route through the bridge's own path mapping.
  for (const [browserPath, contract] of [
    ['/ai-settings', '/checkouts/{reference}/ai-settings'],
    ['/commands', '/checkouts/{reference}/commands'],
    ['/checkouts/skew/orchestration/timeline', '/checkouts/{owner}/orchestration/timeline'],
    ['/host-health/hardware', '/host-health/hardware'],
    ['/host-health/cpu', '/host-health/cpu'],
  ])
    expect(answerFor(answers, serverPathOf('skew', defined(browserPath)))?.contract).toBe(contract);
  expect(answerFor(answers, serverPathOf('skew', '/checkouts/skew/not-an-initialization-route'))).toBeUndefined();
});

/**
 * Fake the project-api reads of an opened project (HS2-RYHPJB) so a spec sees only its own
 * scenario. `unanswered` is checked after each test: a new initialization read needs a fixture.
 */
let initialization: ReturnType<typeof projectInitializationRoutes> | undefined;

function routeInitialization(): ReturnType<typeof projectInitializationRoutes> {
  initialization = projectInitializationRoutes();
  return initialization;
}

test.afterEach(async ({ page }, testInfo) => {
  const routes = initialization;
  initialization = undefined;
  if (!routes || testInfo.status !== testInfo.expectedStatus) return;
  expect(routes.unanswered, 'project-api reads without an HS2-RYHPJB fixture').toEqual([]);
  await expect(page.getByText('Project session is not open')).toHaveCount(0);
});

const openAnswer = (id: string, compatibility: CompatibilityAssessment, project: Record<string, unknown> = {}) => ({
  id,
  root: `/work/${id}`,
  name: id,
  stores: [`/work/${id}.hs2`],
  apiPath: `/__hotsheet/project-api/${id}`,
  compatibility,
  ...project,
});

async function openWithCompatibility(
  page: Page,
  compatibility: CompatibilityAssessment,
  project: Record<string, unknown> = {},
) {
  const routes = routeInitialization();
  await page.route(appRequests, async (route) => {
    const path = new URL(route.request().url()).pathname;
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path))
      return route.fulfill({ status: 201, json: openAnswer('skew', compatibility, project) });
    if (await routes.handle(route)) return;
    return route.continue();
  });
  await page.goto('/');
  await openMockedProject(page);
}

test('does not offer unsafe restart for an old server', async ({ page }) => {
  await openWithCompatibility(page, {
    kind: 'server_too_old',
    detail: 'Server protocol 0–0 is older.',
    revisionMismatch: false,
    sourceStale: false,
    canRestartServer: false,
  });
  const banner = page.locator('.connection-state-banner');
  await expect(banner).toContainText('Server update required');
  await expect(banner).toContainText('Safe restart is unavailable');
  await expect(banner.getByRole('button', { name: /Restart/ })).toHaveCount(0);
});

test('offers reload when the client is too old', async ({ page }) => {
  await openWithCompatibility(page, {
    kind: 'client_too_old',
    detail: 'Client protocol 1–1 is older.',
    revisionMismatch: false,
    sourceStale: false,
    canRestartServer: false,
  });
  await expect(page.locator('.connection-state-banner')).toContainText('Client update required');
  await expect(page.getByRole('button', { name: 'Reload client' })).toBeVisible();
});

test('surfaces unavailable compatibility metadata without blocking project data', async ({ page }) => {
  await openWithCompatibility(page, {
    kind: 'unknown',
    detail: 'The server did not provide compatibility metadata.',
    revisionMismatch: false,
    sourceStale: false,
    canRestartServer: false,
  });
  await expect(page.locator('.connection-state-banner')).toContainText('Server compatibility unknown');
  await expect(page.getByRole('heading', { name: 'Queue', level: 1 })).toBeVisible();
});

test('surfaces a compatible detached server from another development revision', async ({ page }) => {
  await openWithCompatibility(page, {
    kind: 'compatible',
    revisionMismatch: true,
    sourceStale: false,
    canRestartServer: false,
  });
  const banner = page.locator('.connection-state-banner');
  await expect(banner).toContainText('Different server build is running');
  await expect(banner).toContainText('protocol is compatible');
});

test('keeps a pinned production build connected after workspace source changes', async ({ page }) => {
  await openWithCompatibility(page, {
    kind: 'compatible',
    revisionMismatch: false,
    sourceStale: true,
    canRestartServer: false,
  });
  await expect(page.getByRole('heading', { name: 'Queue', level: 1 })).toBeVisible();
  await expect(page.locator('.connection-state-banner')).toHaveCount(0);
});

test('tells development users to restart a server built from older local source', async ({ page }) => {
  await openWithCompatibility(page, {
    kind: 'compatible',
    detail: 'The running server build differs from this checkout.',
    revisionMismatch: true,
    sourceStale: true,
    canRestartServer: false,
    clientProtocol: { min: 1, max: 1 },
    clientRevision: 'source-sha256:client',
    server: {
      generation: 'hs2',
      application_version: '0.1.0',
      build_revision: 'source-sha256:old',
      source_revision: 'source-sha256:current',
      source_stale: true,
      protocol: { min: 1, max: 1 },
      started_at: '2026-09-02T08:00:00Z',
    },
  });
  const banner = page.locator('.connection-state-banner');
  await expect(banner).toContainText('Different server build is running');
  await expect(banner).toContainText('Rebuild if needed, then restart it to pick up your latest build');
  await expect(page.getByRole('heading', { name: 'Queue', level: 1 })).toBeVisible();
  await banner.getByRole('button', { name: 'View details' }).click();
  const dialog = page.getByRole('dialog', { name: 'Server Build Details' });
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole('term')).toHaveText([
    'Running server version',
    'Running server build',
    'Current server source',
    'Host-selected server build',
    'Loaded client bundle',
    'Served client bundle',
    'Protocol ranges',
    'Server started',
  ]);
  await expect(dialog).toContainText('0.1.0');
  await expect(dialog).toContainText('source-sha256:old');
  await expect(dialog).toContainText('source-sha256:current');
  await expect(dialog).toContainText('source-sha256:client');
  await expect(dialog).toContainText('Client 1–1 · Server 1–1');
  await expect(dialog).toContainText('cargo build -p hotsheet-server');
  await expect(dialog.locator('[data-component="toolbar"]:has(.kui-toolbar-text__description)')).toBeVisible();
  await expect(dialog.locator('[data-component="value-table"]')).toBeVisible();
  await expect(dialog.getByRole('button', { name: 'Close' })).toHaveCount(0);
  await page.screenshot({ path: 'target/visual-captures/hs2-xrs9s4-server-details-wide.png', fullPage: true });
  await page.setViewportSize({ width: 390, height: 844 });
  await page.screenshot({ path: 'target/visual-captures/hs2-xrs9s4-server-details-narrow.png', fullPage: true });
  await page.mouse.click(4, 4);
  await expect(dialog).not.toBeVisible();
});

const staleOnly = (build: string, source: string): CompatibilityAssessment => ({
  kind: 'compatible',
  revisionMismatch: true,
  sourceStale: true,
  canRestartServer: false,
  clientProtocol: { min: 1, max: 1 },
  server: {
    generation: 'hs2',
    build_revision: build,
    source_revision: source,
    source_stale: true,
    protocol: { min: 1, max: 1 },
  },
});

test('presents newer local source as a globally dismissible info notice, not an alert (HS2-B84P1S)', async ({
  page,
}) => {
  let current = { compatibility: staleOnly('source-sha256:old', 'source-sha256:new'), id: 'first' };
  await openWithCompatibility(page, current.compatibility);
  // Registered after the helper's catch-all so reloads see each step's project and build pair.
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({ status: 201, json: openAnswer(current.id, current.compatibility) }),
  );
  const notice = page.locator('[data-component="source-stale-notice-banner"]');
  await expect(page.locator('[data-project-dialog]')).toBeHidden();
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await expect(notice).toContainText('Newer local source is available');
    await expect(notice).toHaveAttribute('data-tone', 'info');
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
    // Let the shell settle into this width's layout before the visual capture.
    await waitForSettledMotion(page);
    await page.screenshot({
      path: `target/visual-captures/hs2-b84p1s-source-stale-notice-${width}.png`,
      animations: 'disabled',
    });
  }
  await page.setViewportSize({ width: 1280, height: 844 });
  // The red "different build" alert no longer appears for this case.
  await expect(page.locator('.connection-state-banner')).toHaveCount(0);
  await notice.getByRole('button', { name: 'Dismiss' }).click();
  await expect(notice).toHaveCount(0);
  // Another project on the same pair stays quiet: the dismissal is global.
  current = { ...current, id: 'second' };
  await page.reload();
  await expect(page.getByRole('heading', { name: 'Queue', level: 1 })).toBeVisible();
  await expect(notice).toHaveCount(0);
  // The source moves again: the new pair is announced.
  current = { ...current, compatibility: staleOnly('source-sha256:old', 'source-sha256:newer') };
  await page.reload();
  await expect(notice).toContainText('Newer local source is available');
});

test('keeps dismissed source differences quiet across project tabs (HS2-P54NS2)', async ({ page }) => {
  const projects = [
    { id: 'first', compatibility: staleOnly('build-one', 'source-one') },
    { id: 'second', compatibility: staleOnly('build-two', 'source-two') },
  ];
  await page.addInitScript(() => {
    if (localStorage.getItem('hs2-p54ns2-seeded')) return;
    localStorage.setItem('hs2-p54ns2-seeded', 'true');
    localStorage.setItem('hotsheet.open-projects', JSON.stringify(['/work/first', '/work/second']));
    localStorage.setItem('hotsheet.workspace.active-project-root.v1', '/work/first');
  });
  const routes = routeInitialization();
  // HS2-RMC4FX: in the app the bridge serves each open project's host and tickets channel sockets.
  // Refused here, every channel fell back to its long poll on the bounded backoff, which a long run
  // of tab switches reached. Serve them (the tickets channel unscoped, so its follower lets it go).
  for (const { id } of projects) {
    await mockHostChannel(page, `/__hotsheet/project-api/${id}/rt/host/ws`);
    await mockHostChannel(page, `/__hotsheet/project-api/${id}/rt/tickets/ws`);
  }
  await page.route(appRequests, async (route) => {
    const path = new URL(route.request().url()).pathname;
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) {
      const root = (route.request().postDataJSON() as { root: string }).root;
      const project = projects.find((entry) => root === `/work/${entry.id}`);
      if (!project) return route.fulfill({ status: 404, json: { error: 'Unknown synthetic project' } });
      return route.fulfill({ status: 201, json: openAnswer(project.id, project.compatibility) });
    }
    if (await routes.handle(route)) return;
    return route.continue();
  });
  await page.setViewportSize({ width: 1280, height: 844 });
  await page.goto('/');
  const desktopTabs = page.locator('.project-tab-bar:not(.project-tab-bar--mobile)'),
    first = desktopTabs.locator('[role="tab"][data-tab-id="first"]'),
    second = desktopTabs.locator('[role="tab"][data-tab-id="second"]'),
    notice = page.locator('[data-component="source-stale-notice-banner"]');
  await expect(first).toHaveAttribute('aria-selected', 'true');
  await expect(second).toBeVisible();
  await expect(notice).toContainText('Newer local source is available');
  await page.screenshot({
    path: 'target/visual-captures/hs2-p54ns2-first-notice-1280.png',
    animations: 'disabled',
    clip: { x: 0, y: 0, width: 1280, height: 230 },
  });
  await notice.getByRole('button', { name: 'Dismiss' }).click();
  await expect(notice).toHaveCount(0);
  await second.click();
  await expect(notice).toContainText('Newer local source is available');
  await page.screenshot({
    path: 'target/visual-captures/hs2-p54ns2-second-notice-1280.png',
    animations: 'disabled',
    clip: { x: 0, y: 0, width: 1280, height: 230 },
  });
  await notice.getByRole('button', { name: 'Dismiss' }).click();
  await expect(notice).toHaveCount(0);
  await first.click();
  await expect(notice).toHaveCount(0);
  await second.click();
  await expect(notice).toHaveCount(0);
  await page.reload();
  await expect(second).toHaveAttribute('aria-selected', 'true');
  await expect(first).toHaveCount(1);
  await expect(notice).toHaveCount(0);
  await first.click();
  await expect(notice).toHaveCount(0);
  for (const width of [960, 390, 1280]) {
    await page.setViewportSize({ width, height: 844 });
    await expect(notice).toHaveCount(0);
    await page.screenshot({
      path: `target/visual-captures/hs2-p54ns2-dismissed-${width}.png`,
      animations: 'disabled',
      clip: { x: 0, y: 0, width, height: 230 },
    });
  }
  // A genuinely new source/build pair is announced once after reopening that project.
  defined(projects[1]).compatibility = staleOnly('build-two', 'source-three');
  await page.reload();
  await second.click();
  await expect(notice).toContainText('Newer local source is available');
});

test('wraps stacked alert and shell banners inside a phone-width viewport (HS2-TM2D7J)', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openWithCompatibility(
    page,
    {
      kind: 'server_too_old',
      detail: 'Server protocol 0–0 is older than client protocol 1–1.',
      revisionMismatch: false,
      sourceStale: false,
      canRestartServer: false,
    },
    {
      setupWarning:
        'The development Hot Sheet CLI does not match the current setup templates and may overwrite newer project guidance. Run cargo build -p hotsheet-cli, then reopen the project.',
    },
  );
  const alert = page.locator('.connection-state-banner'),
    warning = page.locator('[data-component="project-setup-warning-banner"]');
  await expect(alert).toContainText('Server update required');
  await expect(warning).toContainText('Project setup needs attention');
  const overflow = await page.evaluate(() =>
    [...document.querySelectorAll('.app-shell__banner > *')].map((banner) => {
      const box = banner.getBoundingClientRect();
      return { right: box.right, scroll: banner.scrollWidth - banner.clientWidth };
    }),
  );
  for (const banner of overflow) {
    expect(banner.right).toBeLessThanOrEqual(390);
    expect(banner.scroll).toBeLessThanOrEqual(0);
  }
  await expect(alert.getByRole('button', { name: 'View details' })).toBeInViewport();
  // The detail wraps on its own line rather than truncating beside the title.
  expect(
    await alert.evaluate((banner) =>
      [...banner.querySelectorAll('*')].some((node) => node.scrollWidth > node.clientWidth + 1),
    ),
  ).toBe(false);
  await expect(page.locator('[data-project-dialog]')).toBeHidden();
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
  await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute('data-mobile', 'true');
  await waitForSettledMotion(page);
  await page.screenshot({ path: 'target/visual-captures/hs2-tm2d7j-stacked-banners-390.png', animations: 'disabled' });
  await page.setViewportSize({ width: 1280, height: 844 });
  await waitForSettledMotion(page);
  await page.screenshot({ path: 'target/visual-captures/hs2-tm2d7j-stacked-banners-1280.png', animations: 'disabled' });
});
