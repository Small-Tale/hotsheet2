import { expect, test } from '@playwright/test';

import { defined } from '../src/test-defined';
import { appRequests } from './app-requests';
import { routeEmptyJobs } from './empty-jobs-route';
import { openMockedProject } from './open-mocked-project';
import { mockProjectChannels } from './project-channels-fixture';
import { ticketsJson } from './ticket-page-fixture';

const sourceProject = {
  id: 'source-project',
  root: '/work/source',
  name: 'Kerf',
  stores: ['/work/source.hs2'],
  apiPath: '/__hotsheet/project-api/source-project',
};
const targetProject = {
  id: 'target-project',
  root: '/work/target',
  name: 'Hot Sheet 2',
  stores: ['/work/target.hs2'],
  apiPath: '/__hotsheet/project-api/target-project',
};
const source = {
  connection_id: 'git-source',
  native_id: 'source',
  qualified_id: 'git-source:source',
  id: 'source',
  slug: 'KF-1AAYP9',
  title: 'Repeated stability report',
  category: 'bug',
  priority: 'default',
  status: 'started',
  up_next: false,
  feedback_needed: false,
  tags: ['client'],
  blocked_by: [],
  claim_count: 0,
  created_at: '2026-09-09T00:00:00Z',
  updated_at: '2026-09-09T01:00:00Z',
};
const canonical = {
  ...source,
  connection_id: 'git-target',
  native_id: 'canonical',
  qualified_id: 'git-target:canonical',
  id: 'canonical',
  slug: 'HS2-1S6DS9',
  title: 'Canonical checkout registry repair',
  status: 'completed',
};
const linkedCanonical = {
  ...canonical,
  connection_id: 'git-linked',
  qualified_id: 'git-linked:canonical',
};
const historicalDuplicate = {
  ...source,
  native_id: 'historical',
  qualified_id: 'git-source:historical',
  id: 'historical',
  slug: 'KF-HISTORY',
  title: 'Historical duplicate of a ticket in another project',
};
const targetVisible = {
  ...canonical,
  native_id: 'visible',
  qualified_id: 'git-target:visible',
  id: 'visible',
  slug: 'HS2-VISIBLE',
  title: 'Visible target project ticket',
};
const collision = {
  ...source,
  native_id: 'collision',
  qualified_id: 'git-source:collision',
  id: 'collision',
  slug: 'HS2-1S6DS9',
  title: 'Different local ticket with the same slug',
};
const titleMatches = Array.from({ length: 498 }, (_, index) => ({
  ...collision,
  id: `title-${index}`,
  native_id: `title-${index}`,
  qualified_id: `git-source:title-${index}`,
  slug: `HS2-TITLE-${index}`,
  title: `Mentions HS2-1S6DS9 in title ${index}`,
}));
const full = (ticket: typeof source, extra: Record<string, unknown> = {}) => ({
  ...ticket,
  details: 'Diagnostic report.',
  blocked_reason: null,
  concurrency_token: `token-${ticket.id}`,
  notes: [],
  attachments: [],
  ...extra,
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

test('closes a duplicate within its project and opens a historical cross-project target (HS2-G0X8KH)', async ({
  page,
}) => {
  const searchedProjects: string[] = [];
  let sourceRows = [source, collision, historicalDuplicate],
    linkedOpened = false,
    closeBody: Record<string, unknown> | undefined,
    canonicalOpened = false;
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = decodeURIComponent(url.pathname);
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) {
      const root = (request.postDataJSON() as { root: string }).root;
      return route.fulfill({ status: 201, json: root === '/work/target' ? targetProject : sourceProject });
    }
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: '/work/target' } });
    const target = path.includes('/target-project/'),
      rows = target
        ? canonicalOpened
          ? [canonical]
          : [targetVisible]
        : linkedOpened
          ? [...sourceRows, linkedCanonical]
          : sourceRows,
      provider = target ? 'git-target' : 'git-source';
    if (path.endsWith('/providers'))
      return route.fulfill({
        json: [
          {
            connection_id: provider,
            provider: 'git',
            display_name: target ? 'Hot Sheet Git' : 'Kerf git',
            locator: target ? '/work/target.hs2' : '/work/source.hs2',
            default: true,
            capabilities,
          },
          ...(target
            ? []
            : [
                {
                  connection_id: 'git-linked',
                  provider: 'git',
                  display_name: 'Kerf linked Git',
                  locator: '/work/linked.hs2',
                  default: false,
                  capabilities,
                },
              ]),
        ],
      });
    if (path.endsWith('/provider-connections')) return route.fulfill({ json: [] });
    if (path.endsWith('/corrupt-tickets')) return route.fulfill({ json: [] });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (
      path.endsWith('/commands') ||
      path.endsWith('/terminals') ||
      path.endsWith('/permissions') ||
      path.endsWith('/connections') ||
      path.endsWith('/drive/sessions')
    )
      return route.fulfill({ json: [] });
    if (path.endsWith('/terminal-settings')) return route.fulfill({ json: { inherit_global_shell_history: false } });
    if (path.endsWith('/duplicate-backlinks')) {
      const sameProject = path.endsWith('/tickets/git-linked:canonical/duplicate-backlinks');
      return route.fulfill({
        json: {
          backlinks: sameProject
            ? [
                {
                  reference: '@source-project/git-source:source',
                  project_id: 'source-project',
                  project_name: 'Kerf',
                  connection_id: 'git-source',
                  native_id: 'source',
                  qualified_id: 'git-source:source',
                  slug: source.slug,
                  title: source.title,
                },
                {
                  // An older server still returns this other project's backlink.
                  reference: '@target-project/git-target:historical',
                  project_id: 'target-project',
                  project_name: targetProject.name,
                  connection_id: 'git-target',
                  native_id: 'historical',
                  qualified_id: 'git-target:historical',
                  slug: 'HS2-HISTORY',
                  title: 'Historical foreign backlink',
                },
              ]
            : [],
          inaccessible_projects: sameProject
            ? [{ project_id: 'target-project', project_name: targetProject.name }]
            : [],
        },
      });
    }
    if (path.endsWith('/tickets/git-source:source/close') && request.method() === 'POST') {
      closeBody = request.postDataJSON();
      sourceRows = sourceRows.map((item) => (item.id === source.id ? { ...item, status: 'completed' } : item));
      return route.fulfill({
        json: {
          store: 'git-source',
          ...full(
            { ...source, status: 'completed' },
            {
              closed_at: '2026-09-09T02:00:00Z',
              close_reason: 'duplicate',
              duplicate_of: '@source-project/git-linked:canonical',
            },
          ),
        },
      });
    }
    if ((path.endsWith('/tickets/git-source:source') || path.endsWith('/tickets/source')) && request.method() === 'GET')
      return route.fulfill({ json: { store: 'git-source', ...full(defined(sourceRows[0])) } });
    if (path.endsWith('/tickets/git-source:historical') && request.method() === 'GET')
      return route.fulfill({
        json: {
          store: 'git-source',
          ...full(
            { ...historicalDuplicate, status: 'completed' },
            {
              closed_at: '2026-09-09T02:00:00Z',
              close_reason: 'duplicate',
              duplicate_of: '@target-project/git-target:canonical',
            },
          ),
        },
      });
    if (path.endsWith('/tickets/git-linked:canonical') && request.method() === 'GET') {
      linkedOpened = true;
      return route.fulfill({ json: { store: 'git-linked', ...full(linkedCanonical) } });
    }
    if (path.endsWith('/tickets/git-source:collision') && request.method() === 'GET')
      return route.fulfill({ json: { store: 'git-source', ...full(collision) } });
    if (
      (path.endsWith('/tickets/git-target:canonical') || path.endsWith('/tickets/canonical')) &&
      request.method() === 'GET'
    ) {
      canonicalOpened = true;
      return route.fulfill({
        json: {
          store: 'git-target',
          ...full(canonical, {
            closed_at: '2026-09-09T02:00:00Z',
            close_reason: 'duplicate',
            duplicate_of: '@source-project/git-source:collision',
          }),
        },
      });
    }
    if (path.endsWith('/tickets') && request.method() === 'GET') {
      const query = url.searchParams.get('text');
      if (query) searchedProjects.push(target ? 'target-project' : 'source-project');
      const truncated = query === 'hs2-1s6ds9',
        titles = truncated ? titleMatches : titleMatches.slice(0, 21),
        results = query ? (target ? [canonical] : [...titles, linkedCanonical, collision]) : rows;
      return route.fulfill({
        headers:
          !target && query && !url.searchParams.has('page_size')
            ? { [truncated ? 'x-hotsheet-truncated' : 'x-hotsheet-partial']: 'true' }
            : undefined,
        json: ticketsJson(request, results),
      });
    }
    if (!path.startsWith('/__hotsheet/')) return route.continue();
    return route.fulfill({ status: 404, json: { error: `Unhandled ${request.method()} ${path}` } });
  });
  // HS2-SEZK6F: the project's change events arrive on its mocked channels.
  await mockProjectChannels(page, { project: 'source-project' });
  await mockProjectChannels(page, { project: 'target-project' });
  await routeEmptyJobs(page);

  await page.setViewportSize({ width: 1080, height: 1190 });
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Add Project' }).click();
  await page.getByRole('button', { name: 'Local Project' }).click();
  await expect(page.getByRole('tab', { name: 'Hot Sheet 2' })).toHaveAttribute('aria-selected', 'true');
  await page.getByRole('tab', { name: 'Kerf' }).click();
  await page.locator('[data-ticket-slug="KF-1AAYP9"]').click({ button: 'right' });
  await page.locator('[data-context-menu="ticket"]').getByText('Close ticket…').click();
  const dialog = page.locator('[data-dialog-component="ticket-close-dialog"]').last();
  await expect(dialog).toHaveJSProperty('open', true);
  const reason = dialog.locator('kui-select[name="ticket-close-reason"]');
  await reason.click();
  await reason.locator('.kui-select__option[data-value="duplicate"]').click();
  const search = dialog.getByRole('textbox', { name: 'Existing Ticket' });
  await search.fill('HS2-1S6DS9');
  const candidate = dialog.getByRole('button', { name: /HS2-1S6DS9.*Kerf.*Canonical checkout registry repair/ });
  await expect(dialog.getByRole('button', { name: /HS2-1S6DS9.*Kerf.*Different local ticket/ })).toBeVisible();
  await expect(candidate).toBeVisible();
  expect(searchedProjects).toEqual(['source-project']);
  await expect(dialog.getByRole('button', { name: /HS2-1S6DS9.*Hot Sheet 2/ })).toHaveCount(0);
  await expect(dialog.getByRole('alert')).toContainText('Search results may be incomplete for Kerf');

  // A full bounded response can omit matches even when the source itself is healthy (HS2-34GBG0).
  const truncated = page.waitForResponse((response) => {
    const url = new URL(response.url());
    return url.pathname.endsWith('/tickets') && url.searchParams.get('text') === 'hs2-1s6ds9';
  });
  await search.fill('hs2-1s6ds9');
  const boundedResponse = await truncated;
  expect(new URL(boundedResponse.url()).searchParams.get('limit')).toBe('500');
  expect((await boundedResponse.json()) as unknown[]).toHaveLength(500);
  expect(searchedProjects).toEqual(['source-project', 'source-project']);
  await expect(candidate).toBeVisible();
  await expect(dialog.getByRole('alert')).toContainText('Search results may be incomplete for Kerf');
  await expect(dialog.locator('form > [data-component="list"]')).toHaveCSS('row-gap', '16px');
  // Kerf's framed result picker: a 4px inset, 1px frame, and the 68px/224px bounds (KF-SHW2J9, HS2-Z46VA7).
  const results = dialog.locator('[aria-label="Matching tickets"]');
  await expect(results.getByRole('button').first()).toContainText('HS2-1S6DS9');
  await expect(results.getByRole('button').nth(1)).toContainText('HS2-1S6DS9');
  await expect(results.getByRole('button')).toHaveCount(20);
  await expect(results.getByRole('button').nth(2)).toContainText('HS2-TITLE-0');
  await expect(results).toHaveCSS('padding', '4px');
  await expect(results).toHaveCSS('border-top-width', '1px');
  await expect(results).toHaveCSS('min-height', '68px');
  await expect(results).toHaveCSS('max-height', '224px');
  for (const viewport of [
    { width: 1080, height: 900 },
    { width: 640, height: 760 },
    { width: 390, height: 844 },
    { width: 1080, height: 900 },
  ]) {
    await page.setViewportSize(viewport);
    await expect(candidate).toBeVisible();
    await page.screenshot({
      path: `target/visual-captures/hs2-g0x8kh-${page.context().browser()?.browserType().name()}-${viewport.width}.png`,
      fullPage: true,
    });
  }
  await page.setViewportSize({ width: 390, height: 844 });
  await candidate.click();
  await expect(dialog.getByText('Kerf', { exact: true })).toBeVisible();
  const submit = dialog.getByRole('button', { name: 'Mark as duplicate' });
  await expect(submit).toBeInViewport();
  await page.screenshot({
    path: `target/visual-captures/hs2-g0x8kh-${page.context().browser()?.browserType().name()}-390-selected.png`,
    fullPage: true,
  });
  await page.emulateMedia({ colorScheme: 'dark' });
  await expect(submit).toBeInViewport();
  await page.screenshot({
    path: `target/visual-captures/hs2-g0x8kh-${page.context().browser()?.browserType().name()}-390-dark.png`,
    fullPage: true,
  });
  await page.emulateMedia({ colorScheme: 'light' });
  await page.setViewportSize({ width: 1080, height: 900 });
  await submit.click();
  await expect
    .poll(() => closeBody)
    .toEqual({
      reason: 'duplicate',
      duplicate_of: { project_id: 'source-project', connection_id: 'git-linked', native_id: 'canonical' },
      // The web client identifies itself as the human actor on closes (HS2-XF81CJ, HS2-62G365).
      actor: { role: 'human' },
    });
  const inspector = page.locator('#app-right-rail'),
    outcome = inspector.locator('[data-component="ticket-duplicate-target"]');
  await expect(outcome).toContainText('Duplicate Of');
  await expect(outcome).toContainText('Kerf · HS2-1S6DS9');
  await expect(outcome).toContainText(linkedCanonical.title);
  await expect(outcome).not.toContainText(linkedCanonical.qualified_id);
  await outcome.getByRole('button', { name: 'Open duplicate target HS2-1S6DS9 from Kerf' }).click();
  const reader = page.locator('[data-component="ticket-inspector"][data-presentation="reader"]'),
    backlinks = inspector.locator('[data-component="ticket-duplicate-backlinks"]'),
    count = backlinks.locator('.kui-list-header .kui-badge');
  await expect(reader).toHaveAttribute('data-ticket-slug', 'HS2-1S6DS9');
  await expect(reader.getByRole('heading', { name: linkedCanonical.title })).toBeVisible();
  await reader.getByRole('button', { name: 'Close Ticket Reader' }).click();

  // The workspace fetches backlinks when its own selected ticket changes.
  await page.getByRole('tab', { name: 'Hot Sheet 2' }).click();
  await page.getByRole('tab', { name: 'Kerf' }).click();
  await page.getByRole('option', { name: /HS2-1S6DS9: Canonical checkout registry repair/ }).click();
  await expect(backlinks.locator('h2')).toHaveAttribute('aria-label', 'Duplicates, 1 duplicate');
  await expect(count).toHaveText('1');
  await expect(count).toHaveAttribute('aria-hidden', 'true');
  expect(await count.evaluate((element) => getComputedStyle(element).backgroundColor)).not.toBe('rgba(0, 0, 0, 0)');
  await expect(backlinks.getByRole('button', { name: 'Open duplicate KF-1AAYP9 from Kerf' })).toBeVisible();
  await expect(backlinks).not.toContainText('Historical foreign backlink');
  await expect(backlinks).not.toContainText('Could not check');

  await page.locator('[data-ticket-slug="KF-HISTORY"]').click();
  await expect(outcome).toContainText('Hot Sheet 2 · HS2-1S6DS9');
  await outcome.getByRole('button', { name: 'Open duplicate target HS2-1S6DS9 from Hot Sheet 2' }).click();
  const historicalTarget = reader.filter({ has: page.getByRole('heading', { name: canonical.title }) });
  await expect(historicalTarget).toHaveAttribute('data-ticket-slug', 'HS2-1S6DS9');
  expect(canonicalOpened).toBe(true);
  await historicalTarget.getByRole('button', { name: 'Open duplicate target HS2-1S6DS9 from Kerf' }).click();
  const nested = reader.filter({ has: page.getByRole('heading', { name: collision.title }) });
  await expect(nested).toBeVisible();
  await nested.getByRole('button', { name: 'Close Ticket Reader' }).click();
  await historicalTarget.getByRole('button', { name: 'Close Ticket Reader' }).click();
  await page.getByRole('tab', { name: 'Hot Sheet 2' }).click();
  await page.getByRole('option', { name: /HS2-1S6DS9: Canonical checkout registry repair/ }).click();
  await expect(inspector.getByRole('heading', { name: canonical.title })).toBeVisible();
  await expect(backlinks).toHaveCount(0);
});
