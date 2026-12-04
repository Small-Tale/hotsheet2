import { expect, type Page, test } from '@playwright/test';

import { matchesSearchExpression } from '../src/advanced-search';
import type { TicketRow } from '../src/api';
import { appRequests } from './app-requests';
import { openMockedProject } from './open-mocked-project';

/**
 * Wait until the layout's finite animations (the rail-collapse transition after a resize) have
 * finished, so a capture shows the settled layout rather than a half-slid one (HS2-P2YPTS,
 * HS2-2GCMY1). Each read waits two frames first, so a transition that the resize schedules for the
 * next render is already running when it is counted.
 */
async function settleRunningAnimations(page: Page): Promise<void> {
  await expect
    .poll(() =>
      page.evaluate(async () => {
        await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
        return document
          .getAnimations()
          .filter(
            (animation) =>
              animation.playState === 'running' && animation.effect?.getComputedTiming().iterations !== Infinity,
          ).length;
      }),
    )
    .toBe(0);
}

const base = {
  connection_id: 'git',
  native_id: '1',
  qualified_id: 'git:1',
  id: '1',
  slug: 'HS2-ACTIVE',
  title: 'Active parser work',
  category: 'feature',
  priority: 'default',
  status: 'started',
  up_next: true,
  feedback_needed: false,
  tags: ['client'],
  blocked_by: [],
  claim_count: 1,
  claimed_by: 'codex',
  claim_lease_expires_at: '2099-01-01T00:00:00Z',
  created_at: '2026-09-09T00:00:00Z',
  updated_at: '2026-09-09T00:00:00Z',
};
const rows = [
  base,
  {
    ...base,
    native_id: '2',
    qualified_id: 'git:2',
    id: '2',
    slug: 'HS2-DONE',
    title: 'Completed parser docs',
    status: 'completed',
    up_next: false,
    claimed_by: undefined,
    claim_lease_expires_at: undefined,
  },
  {
    ...base,
    native_id: '3',
    qualified_id: 'git:3',
    id: '3',
    slug: 'HS2-VERIFIED',
    title: 'Verified parser docs',
    status: 'verified',
    up_next: false,
    claimed_by: undefined,
    claim_lease_expires_at: undefined,
  },
  {
    ...base,
    native_id: '4',
    qualified_id: 'git:4',
    id: '4',
    slug: 'HS2-BACKLOG',
    title: 'Backlogged parser task',
    status: 'backlog',
    blocked_reason: 'Waits on the synthetic vendor',
    up_next: false,
    claimed_by: undefined,
    claim_lease_expires_at: undefined,
  },
  {
    ...base,
    native_id: '5',
    qualified_id: 'git:5',
    id: '5',
    slug: 'HS2-ARCHIVE',
    title: 'Archived parser task',
    status: 'archive',
    up_next: false,
    claimed_by: undefined,
    claim_lease_expires_at: undefined,
  },
  {
    ...base,
    native_id: '6',
    qualified_id: 'git:6',
    id: '6',
    slug: 'HS2-DUPLICATE',
    title: 'Duplicate parser task',
    status: 'completed',
    close_reason: 'duplicate',
    duplicate_of: 'git:2',
    up_next: false,
    claimed_by: undefined,
    claim_lease_expires_at: undefined,
  },
  // HS2-C7917F: closing a Backlog ticket records the outcome and keeps its status.
  {
    ...base,
    native_id: '7',
    qualified_id: 'git:7',
    id: '7',
    slug: 'HS2-NOT-PLANNED',
    title: 'Not planned parser idea',
    status: 'backlog',
    close_reason: 'not_planned',
    closed_at: '2026-09-09T00:00:00Z',
    up_next: false,
    claimed_by: undefined,
    claim_lease_expires_at: undefined,
  },
];

/**
 * Open the mocked search demo project with the workspace search expanded. Each search test starts
 * here, so no single test carries the whole search tour: one 40-second test ran past its budget on
 * the slower Windows ARM64 runner (HS2-FAP9B8).
 */
async function openSearchDemo(page: Page) {
  const ticketQueries: URL[] = [];
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      path = new URL(request.url()).pathname;
    if (!path.startsWith('/__hotsheet/')) return route.continue();
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path))
      return route.fulfill({
        status: 201,
        json: {
          id: 'demo',
          root: '/work/demo',
          name: 'Search demo',
          stores: ['/work/demo.hs2'],
          apiPath: '/__hotsheet/project-api/demo',
          needsTicketSetup: false,
          needsHs1Migration: false,
          hs1ImportCompleted: false,
          hs1CleanupEligible: false,
        },
      });
    if (path.endsWith('/tickets') && request.method() === 'GET') {
      const url = new URL(request.url());
      ticketQueries.push(url);
      // HS2-VGPV7R: the server filters `is=` states in its index; the mock applies the same definitions.
      const states = url.searchParams.get('is')?.split(',') ?? [],
        indexed = rows.filter((ticket) =>
          states.every((state) => matchesSearchExpression(ticket as TicketRow, `is:${state}`)),
        ),
        structuredRows = url.searchParams.has('has_attachment')
          ? [rows[1]]
          : url.searchParams.has('created_after')
            ? [rows[0]]
            : indexed;
      return route.fulfill({
        json: url.searchParams.has('page_size')
          ? {
              items: structuredRows,
              counts:
                url.searchParams.get('counts') === 'false'
                  ? null
                  : {
                      total: rows.length,
                      queued: 3,
                      backlog: 1,
                      archive: 2,
                      open: 1,
                      up_next: 1,
                      active: 1,
                      started: 1,
                      completed_today: 0,
                    },
            }
          : structuredRows,
      });
    }
    if (path.endsWith('/providers'))
      return route.fulfill({
        json: [
          {
            connection_id: 'git',
            provider: 'git',
            display_name: 'Hot Sheet Git',
            locator: '/work/demo.hs2',
            default: true,
            capabilities: { create: true, update: true, notes: true, attachments: true, watch: true, query_fields: [] },
          },
        ],
      });
    if (
      path.endsWith('/connections') ||
      path.endsWith('/permissions') ||
      path.endsWith('/commands') ||
      path.endsWith('/terminals') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (path.endsWith('/terminal-settings')) return route.fulfill({ json: { inherit_global_shell_history: false } });
    if (path.endsWith('/ws/poll')) return route.fulfill({ json: { cursor: 0, events: [], overflow: false } });
    return route.fulfill({ status: 404, json: { error: 'not mocked' } });
  });
  await page.setViewportSize({ width: 1800, height: 800 });
  await page.goto('/');
  await openMockedProject(page);
  await expect(page.locator('[data-component="global-search-overlay"]')).toHaveCount(0);
  await page.getByRole('button', { name: 'Search tickets' }).click();
  return { search: page.getByRole('searchbox', { name: 'Search tickets' }), ticketQueries };
}

test('turns typed search terms into editable chips without moving the toolbar', async ({ page }) => {
  const { search } = await openSearchDemo(page),
    toolbar = page
      .locator('[data-component="toolbar"][aria-label="Workspace Toolbar"]')
      .filter({ has: page.locator('.ticket-search-field') }),
    searchGroup = toolbar.locator('.ticket-search-field'),
    geometry = () =>
      page.evaluate(() => {
        const rect = (selector: string) => {
            const value = document.querySelector<HTMLElement>(selector)!.getBoundingClientRect();
            return { top: value.top, bottom: value.bottom, height: value.height };
          },
          group = document.querySelector<HTMLElement>(
            '[data-component="toolbar"][aria-label="Workspace Toolbar"] .ticket-search-field',
          )!;
        return {
          group: rect('[data-component="toolbar"][aria-label="Workspace Toolbar"] .ticket-search-field'),
          mode: rect('[data-component="toolbar"][aria-label="Workspace Toolbar"] .view-mode-switcher'),
          sort: rect('[data-component="toolbar"][aria-label="Workspace Toolbar"] .workspace-header__sort-group'),
          toolbar: rect('[data-component="toolbar"][aria-label="Workspace Toolbar"]'),
          tabs: rect('.app-shell__main > .project-tab-bar'),
          radius: getComputedStyle(group.querySelector<HTMLElement>('.kui-search-field')!).borderRadius,
        };
      });
  await searchGroup.evaluate(async (node) => {
    // A cancelled animation's `finished` rejects; it is settled, not a failure (HS2-QVHFMX).
    await Promise.all(node.getAnimations().map((animation) => animation.finished.catch(() => undefined)));
  });
  const single = await geometry();
  expect(Number.parseFloat(single.radius)).toBeGreaterThan(16);
  await page.screenshot({ path: 'target/visual-captures/hs2-z4t3j0-single-line-search-wide.png', fullPage: true });
  await page.screenshot({ path: 'target/visual-captures/hs2-0094cq-inline-search-wide.png', fullPage: true });
  await search.pressSequentially('tag:h', { delay: 30 });
  await expect(page.locator('[data-component="search-field-token"]')).toHaveCount(0);
  await expect(search).toContainText('tag:h');
  await search.pressSequentially('ello ');
  const hello = page.locator('[data-component="search-field-token"][data-token-value="tag:hello"]');
  await expect(hello).toBeVisible();
  expect(Math.abs((await geometry()).group.height - single.group.height)).toBeLessThanOrEqual(0.5);
  await page.getByRole('button', { name: 'Clear search' }).click();
  await search.pressSequentially('tag:"hello ');
  await expect(page.locator('[data-component="search-field-token"]')).toHaveCount(0);
  await expect(search).toContainText('tag:"hello ');
  await search.pressSequentially('world" ');
  await expect(page.getByRole('button', { name: 'Edit tag:hello world' })).toBeVisible();
  await page.getByRole('button', { name: 'Clear search' }).click();
  await search.pressSequentially('tag:client ');
  const trailingChip = page.locator('[data-component="search-field-token"][data-token-value="tag:client"]');
  await expect(trailingChip).toBeVisible();
  await trailingChip.evaluate((node) => {
    const text = node.querySelector('button')!.firstChild!,
      range = document.createRange(),
      selection = getSelection()!;
    range.setStart(text, Math.min(2, text.textContent?.length ?? 0));
    range.collapse(true);
    selection.removeAllRanges();
    selection.addRange(range);
  });
  await search.press('ArrowRight');
  expect(
    await search.evaluate((node) => {
      const selection = getSelection(),
        container = selection?.anchorNode;
      return Boolean(
        container &&
        node.contains(container) &&
        !(container instanceof Element ? container : container.parentElement)?.closest(
          '[data-component="search-field-token"]',
        ),
      );
    }),
  ).toBe(true);
  await page.keyboard.type('after');
  expect(
    await search.evaluate((node) =>
      Array.from(node.childNodes)
        .map((child) =>
          child instanceof HTMLElement && child.matches('[data-component="search-field-token"]')
            ? `[${child.dataset.tokenValue}]`
            : child.textContent,
        )
        .join('')
        .replaceAll('\u200b', '')
        .replaceAll(/\s+/g, ' ')
        .trim(),
    ),
  ).toBe('[tag:client]after');
  await search.press('Home');
  await page.keyboard.type('before ');
  await expect(page.getByRole('button', { name: 'Edit tag:client' })).toBeVisible();
  expect(
    await search.evaluate((node) =>
      Array.from(node.childNodes)
        .map((child) =>
          child instanceof HTMLElement && child.matches('[data-component="search-field-token"]')
            ? `[${child.dataset.tokenValue}]`
            : child.textContent,
        )
        .join('')
        .replaceAll('\u200b', '')
        .replaceAll(/\s+/g, ' ')
        .trim(),
    ),
  ).toBe('before [tag:client]after');
  await page.setViewportSize({ width: 680, height: 720 });
  await searchGroup.screenshot({ path: 'target/visual-captures/hs2-4rd940-search-chip-caret-narrow.png' });
  await page.setViewportSize({ width: 1728, height: 971 });
  await searchGroup.screenshot({ path: 'target/visual-captures/hs2-4rd940-search-chip-caret-wide.png' });
  await page.setViewportSize({ width: 1800, height: 800 });
  await page.getByRole('button', { name: 'Clear search' }).click();
  await expect(page.locator('[data-component="search-field-token"]')).toHaveCount(0);
  await expect(search).toHaveText('');
  await search.pressSequentially('NOT tag:client');
  await search.press('Enter');
  const inlineTag = page.locator('[data-component="search-field-token"][data-token-value="tag:client"]');
  await expect(search).toHaveAttribute('data-token-count', '1');
  await expect(inlineTag).toBeVisible();
  await search.pressSequentially(' AND parser');
  await expect(page.getByText('Searching tickets')).toHaveCount(0);
  expect(
    await search.evaluate((node) =>
      Array.from(node.childNodes)
        .map((child) =>
          child instanceof HTMLElement && child.matches('[data-component="search-field-token"]')
            ? `[${child.dataset.tokenValue}]`
            : child.textContent,
        )
        .join('')
        .replaceAll('\u200b', '')
        .replaceAll(/\s+/g, ' ')
        .trim(),
    ),
  ).toBe('NOT [tag:client] AND parser');
  await expect(page.getByText(/No tickets match/)).toContainText('NOT tag:client AND parser');
  const inline = await geometry();
  expect(Number.parseFloat(inline.radius)).toBeCloseTo(Number.parseFloat(single.radius), 2);
  // Peer controls stay exactly in place while the search wraps (HS2-W843B4; exact since HS2-KMDJRH).
  expect(Math.abs(inline.mode.top - single.mode.top)).toBeLessThanOrEqual(0.5);
  expect(Math.abs(inline.sort.top - single.sort.top)).toBeLessThanOrEqual(0.5);
  await page.screenshot({ path: 'target/visual-captures/hs2-mz9dmf-inline-search-wide.png', fullPage: true });
  await page.getByRole('button', { name: 'Edit tag:client' }).click();
  await expect(inlineTag).toHaveCount(0);
  await expect(search).toContainText('NOT tag:client AND parser');
  await search.press('Enter');
  await expect(inlineTag).toBeVisible();
  await page.getByRole('button', { name: 'Remove tag:client' }).click();
  await expect(inlineTag).toHaveCount(0);
  await expect(search).toBeFocused();
  await page.getByRole('button', { name: 'Clear search' }).click();
  await search.pressSequentially('tag:cl');
  await expect(page.getByRole('button', { name: 'tag:client', exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'tag:client', exact: true }).click();
  await expect(inlineTag).toBeVisible();
  await search.pressSequentially(' AND a-very-long-character-level-search-value-that-wraps-without-clipping');
  await page.setViewportSize({ width: 680, height: 720 });
  await expect
    .poll(() => searchGroup.evaluate((node) => node.getBoundingClientRect().height))
    .toBeGreaterThan(single.group.height);
  await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  await settleRunningAnimations(page);
  await page.screenshot({ path: 'target/visual-captures/hs2-mz9dmf-inline-search-narrow.png', fullPage: true });
  await page.setViewportSize({ width: 1024, height: 600 });
  await expect(page.getByText('Searching tickets')).toHaveCount(0);
  await page.screenshot({ path: 'target/visual-captures/hs2-0094cq-inline-search-narrow.png', fullPage: true });
});

test('evaluates is: filters and boolean expressions in the workspace search', async ({ page }) => {
  const { search, ticketQueries } = await openSearchDemo(page);
  await search.fill('is:up-next ');
  await expect(page.locator('[data-component="search-field-token"][data-token-value="is:up-next"]')).toBeVisible();
  await page.getByRole('button', { name: 'Clear search' }).click();
  await search.fill('is:active');
  await page.getByRole('button', { name: 'Search Syntax Help' }).click();
  await expect(page.locator('[data-component="search-field-token"][data-token-value="is:active"]')).toHaveCount(0);
  await search.press('Enter');
  await expect(page.locator('[data-component="search-field-token"][data-token-value="is:active"]')).toBeVisible();
  await page.getByRole('button', { name: 'Clear search' }).click();
  await search.fill('updated-after:4h ago ');
  await expect(
    page.locator('[data-component="search-field-token"][data-token-value=\'updated-after:"4h ago"\']'),
  ).toBeVisible();
  await page.getByRole('button', { name: 'Clear search' }).click();
  await search.fill('updated-after:2026/09/07');
  await page.getByRole('button', { name: 'Columns View' }).focus();
  await expect(
    page.locator('[data-component="search-field-token"][data-token-value="updated-after:2026/09/07"]'),
  ).toHaveCount(0);
  await search.press('Enter');
  await expect(
    page.locator('[data-component="search-field-token"][data-token-value="updated-after:2026/09/07"]'),
  ).toBeVisible();
  await search.fill('is:active ');
  await expect(page.locator('[data-component="search-field-token"][data-token-value="is:active"]')).toBeVisible();
  await expect(page.getByText('Searching tickets')).toHaveCount(0);
  await page.screenshot({ path: 'target/visual-captures/hs2-vx1v88-search-token-chips-wide.png', fullPage: true });
  await page.setViewportSize({ width: 680, height: 720 });
  await settleRunningAnimations(page);
  await page.screenshot({ path: 'target/visual-captures/hs2-vx1v88-search-token-chips-narrow.png', fullPage: true });
  await page.setViewportSize({ width: 1800, height: 800 });
  await page.getByRole('button', { name: 'Clear search' }).click();
  await search.fill('is:active OR (is:completed AND NOT is:verified)');
  await expect(page.locator('[data-ticket-slug="HS2-ACTIVE"]')).toBeVisible();
  await expect(page.locator('[data-ticket-slug="HS2-DONE"]')).toBeVisible();
  await expect(page.locator('[data-ticket-slug="HS2-VERIFIED"]')).toHaveCount(0);
  await page.screenshot({ path: 'target/visual-captures/hs2-3cnnjm-boolean-search-wide.png', fullPage: true });
  await search.fill('is:archived OR is:backlogged');
  await expect(page.locator('[data-ticket-slug="HS2-ARCHIVE"]')).toBeVisible();
  await expect(page.locator('[data-ticket-slug="HS2-BACKLOG"]')).toBeVisible();
  // HS2-2GCMY1: is:blocked follows the blocked reason, alone and composed, and a typed
  // is:blocked becomes a search chip like every other is: value.
  await page.getByRole('button', { name: 'Clear search' }).click();
  await search.pressSequentially('is:blocked ');
  const blockedChip = page.locator('[data-component="search-field-token"][data-token-value="is:blocked"]');
  await expect(blockedChip).toBeVisible();
  await expect(page.locator('[data-ticket-slug="HS2-BACKLOG"]')).toBeVisible();
  await expect(page.locator('[data-ticket-slug="HS2-ACTIVE"]')).toHaveCount(0);
  await expect(page.locator('[data-ticket-slug="HS2-NOT-PLANNED"]')).toHaveCount(0);
  await expect(page.getByText('Searching tickets')).toHaveCount(0);
  await page.screenshot({ path: 'target/visual-captures/hs2-2gcmy1-is-blocked-chip-wide.png', fullPage: true });
  await page.setViewportSize({ width: 680, height: 720 });
  await expect(blockedChip).toBeVisible();
  await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  // Capture after the rail-collapse transition settles, not mid-flight.
  await settleRunningAnimations(page);
  await page.screenshot({ path: 'target/visual-captures/hs2-2gcmy1-is-blocked-chip-narrow.png', fullPage: true });
  await page.setViewportSize({ width: 1800, height: 800 });
  await expect(blockedChip).toBeVisible();
  await page.getByRole('button', { name: 'Clear search' }).click();
  await search.fill('is:blocked');
  await expect(page.locator('[data-ticket-slug="HS2-BACKLOG"]')).toBeVisible();
  await expect(page.locator('[data-ticket-slug="HS2-ACTIVE"]')).toHaveCount(0);
  await search.fill('is:active OR is:blocked');
  await expect(page.locator('[data-ticket-slug="HS2-ACTIVE"]')).toBeVisible();
  await expect(page.locator('[data-ticket-slug="HS2-BACKLOG"]')).toBeVisible();
  await expect(page.locator('[data-ticket-slug="HS2-DONE"]')).toHaveCount(0);
  await search.fill('is:open ');
  await expect(page.locator('[data-component="search-field-token"][data-token-value="is:open"]')).toBeVisible();
  await expect(page.locator('[data-ticket-slug="HS2-ACTIVE"]')).toBeVisible();
  await expect(page.locator('[data-ticket-slug="HS2-DONE"]')).toHaveCount(0);
  await expect(page.locator('[data-ticket-slug="HS2-VERIFIED"]')).toHaveCount(0);
  await page.getByRole('button', { name: 'Clear search' }).click();
  await search.fill('is:closed ');
  await expect(page.locator('[data-component="search-field-token"][data-token-value="is:closed"]')).toBeVisible();
  await expect(page.locator('[data-ticket-slug="HS2-ACTIVE"]')).toHaveCount(0);
  for (const slug of ['HS2-DONE', 'HS2-VERIFIED', 'HS2-ARCHIVE', 'HS2-DUPLICATE', 'HS2-NOT-PLANNED'])
    await expect(page.locator(`[data-ticket-slug="${slug}"]`)).toBeVisible();
  await expect(page.locator('[data-ticket-slug="HS2-BACKLOG"]')).toHaveCount(0);
  expect(ticketQueries.at(-1)?.searchParams.get('text') ?? '').toBe('');
  await page.screenshot({ path: 'target/visual-captures/hs2-m2zxjc-0y96fm-closed-wide.png', fullPage: true });
  await page.getByRole('button', { name: 'Clear search' }).click();
  await search.fill('is:duplicate ');
  await expect(page.locator('[data-component="search-field-token"][data-token-value="is:duplicate"]')).toBeVisible();
  await expect(page.locator('[data-ticket-slug="HS2-DUPLICATE"]')).toBeVisible();
  for (const slug of ['HS2-ACTIVE', 'HS2-DONE', 'HS2-VERIFIED', 'HS2-ARCHIVE'])
    await expect(page.locator(`[data-ticket-slug="${slug}"]`)).toHaveCount(0);
  expect(ticketQueries.at(-1)?.searchParams.get('text') ?? '').toBe('');
});

test('evaluates has: and date filters and lists them in the search syntax help', async ({ page }) => {
  const { search, ticketQueries } = await openSearchDemo(page);
  await search.fill('NOT has:attachment');
  await expect(page.locator('[data-ticket-slug="HS2-ACTIVE"]')).toBeVisible();
  await expect(page.locator('[data-ticket-slug="HS2-DONE"]')).toHaveCount(0);
  expect(ticketQueries.some((url) => url.searchParams.get('has_attachment') === 'true')).toBe(true);
  await search.fill('has:attachment OR is:open');
  await page.getByRole('button', { name: 'All Tickets' }).click();
  await expect(page.locator('[data-ticket-slug="HS2-DONE"]')).toBeVisible();
  await expect(page.locator('[data-ticket-slug="HS2-ACTIVE"]')).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-de9cmp-structured-wide.png', fullPage: true });
  await page.setViewportSize({ width: 1024, height: 720 });
  await expect(page.locator('[data-ticket-slug="HS2-DONE"]')).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-de9cmp-structured-medium.png', fullPage: true });
  await page.setViewportSize({ width: 680, height: 720 });
  await expect(page.locator('[data-ticket-slug="HS2-DONE"]')).toBeVisible();
  await page.evaluate(() => {
    window.scrollTo(0, 0);
  });
  await page.evaluate(async () => {
    await Promise.all(
      document
        .getAnimations()
        .filter((animation) => animation.effect?.getComputedTiming().endTime !== Infinity)
        .map((animation) => animation.finished.catch(() => {})),
    );
  });
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  await page.screenshot({ path: 'target/visual-captures/hs2-de9cmp-structured-narrow.png' });
  await page.setViewportSize({ width: 1800, height: 800 });
  await expect(page.locator('[data-ticket-slug="HS2-DONE"]')).toBeVisible();
  await search.fill('created-after:2026-01-01 AND is:open');
  await expect(page.locator('[data-ticket-slug="HS2-ACTIVE"]')).toBeVisible();
  await expect(page.locator('[data-ticket-slug="HS2-DONE"]')).toHaveCount(0);
  expect(ticketQueries.some((url) => url.searchParams.has('created_after'))).toBe(true);
  await page.getByRole('button', { name: 'Clear search' }).click();
  await page.setViewportSize({ width: 680, height: 720 });
  await page.screenshot({ path: 'target/visual-captures/hs2-m2zxjc-0y96fm-duplicate-narrow.png', fullPage: true });
  await page.getByRole('button', { name: 'Search Syntax Help' }).click();
  const help = page.getByRole('dialog', { name: 'Search syntax' });
  await expect(help.locator('[data-syntax-group]')).toHaveText([
    'Tags',
    'Groups',
    'Types',
    'Milestones',
    'Git Branches',
    'Content',
    'Workflow',
    'Dates',
  ]);
  await expect(help).toContainText('NOT binds before AND, and AND before OR');
  await expect(help).toContainText('is:active');
  await expect(help).toContainText('is:closed');
  await expect(help).toContainText('is:duplicate');
  await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  await page.screenshot({ path: 'target/visual-captures/hs2-7efj3e-search-help-compact.png', fullPage: true });
});

test('keeps the project identity readable beside expanded search at 680px', async ({ page }) => {
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      path = new URL(request.url()).pathname;
    if (!path.startsWith('/__hotsheet/')) return route.continue();
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path))
      return route.fulfill({
        status: 201,
        json: {
          id: 'demo',
          root: '/work/demo',
          name: 'Search demo',
          stores: ['/work/demo.hs2'],
          apiPath: '/__hotsheet/project-api/demo',
          needsTicketSetup: false,
          needsHs1Migration: false,
          hs1ImportCompleted: false,
          hs1CleanupEligible: false,
        },
      });
    if (path.endsWith('/tickets') && request.method() === 'GET')
      return route.fulfill({
        json: {
          items: rows,
          counts: {
            total: rows.length,
            queued: 3,
            backlog: 1,
            archive: 2,
            open: 1,
            up_next: 1,
            active: 1,
            started: 1,
            completed_today: 0,
          },
        },
      });
    if (path.endsWith('/providers'))
      return route.fulfill({
        json: [
          {
            connection_id: 'git',
            provider: 'git',
            display_name: 'Hot Sheet Git',
            locator: '/work/demo.hs2',
            default: true,
            capabilities: { create: true, update: true, notes: true, attachments: true, watch: true, query_fields: [] },
          },
        ],
      });
    if (
      path.endsWith('/connections') ||
      path.endsWith('/permissions') ||
      path.endsWith('/commands') ||
      path.endsWith('/terminals') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (path.endsWith('/terminal-settings')) return route.fulfill({ json: { inherit_global_shell_history: false } });
    if (path.endsWith('/ws/poll')) return route.fulfill({ json: { cursor: 0, events: [], overflow: false } });
    return route.fulfill({ status: 404, json: { error: 'not mocked' } });
  });
  await page.setViewportSize({ width: 680, height: 720 });
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Search tickets' }).click();
  const search = page.getByRole('searchbox', { name: 'Search tickets' });
  await search.fill('a wrapped production search query that leaves the project identity readable');
  await search.evaluate((node) => {
    (node as HTMLElement).blur();
  });
  await page.evaluate(() => {
    scrollTo(0, 0);
  });
  await expect.poll(() => page.evaluate(() => scrollX)).toBe(0);
  const geometry = await page.evaluate(() => {
    const bounds = (node: HTMLElement) => {
        const rect = node.getBoundingClientRect();
        return {
          top: rect.top,
          bottom: rect.bottom,
          left: rect.left,
          right: rect.right,
          width: rect.width,
          clientWidth: node.clientWidth,
          scrollWidth: node.scrollWidth,
        };
      },
      toolbar = document.querySelector<HTMLElement>(
        '[data-component="toolbar"][aria-label="Workspace Toolbar"]:has(.ticket-search-field)',
      )!,
      trailing = toolbar.querySelector<HTMLElement>('.kui-toolbar__trailing')!,
      search = toolbar.querySelector<HTMLElement>('.ticket-search-field')!,
      projectBar = document.querySelector<HTMLElement>('.app-shell__main > [data-component="project-tab-bar"]')!,
      identity = projectBar.querySelector<HTMLElement>('kui-select[name="mobile-project"]')!;
    return {
      toolbar: bounds(toolbar),
      trailing: bounds(trailing),
      search: bounds(search),
      projectBar: bounds(projectBar),
      identity: bounds(identity),
      identityValue: (identity as HTMLElement & { value: string }).value,
    };
  });
  expect(geometry.identityValue).toBe('demo');
  expect(geometry.identity.scrollWidth).toBeLessThanOrEqual(geometry.identity.clientWidth);
  expect(geometry.identity.width).toBeGreaterThan(80);
  expect(geometry.identity.left).toBeGreaterThanOrEqual(0);
  expect(geometry.trailing.left).toBeGreaterThanOrEqual(geometry.toolbar.left);
  expect(geometry.trailing.right).toBeLessThanOrEqual(geometry.toolbar.right);
  expect(geometry.search.left).toBeGreaterThanOrEqual(3);
  expect(geometry.toolbar.bottom).toBeLessThanOrEqual(geometry.projectBar.top);
  await expect
    .poll(() =>
      page.evaluate(
        () => JSON.parse(localStorage.getItem('hotsheet.workspace.project-session.v1.demo') ?? '{}').searchOpen,
      ),
    )
    .toBe(true);
  await page.screenshot({
    path: 'target/visual-captures/hs2-q0tg43-expanded-search-narrow-after.png',
    clip: {
      x: 0,
      y: 0,
      width: Math.min(680, Math.max(geometry.toolbar.right, geometry.projectBar.right)),
      height: geometry.projectBar.bottom,
    },
  });
  await page.screenshot({
    path: 'target/visual-captures/hs2-vt4r56-search-expanded-680.png',
    clip: {
      x: 0,
      y: 0,
      width: Math.min(680, Math.max(geometry.toolbar.right, geometry.projectBar.right)),
      height: geometry.projectBar.bottom,
    },
  });
  // Kerf beta.102: clearing with focus outside the field collapses it without reclaiming the caret.
  await page.getByRole('button', { name: 'Clear search' }).click();
  await expect(search).toHaveCount(0);
  const trigger = page.getByRole('button', { name: 'Search tickets' });
  await expect(trigger).toBeVisible();
  await trigger.click();
  await expect(search).toBeFocused();
  await search.press('Escape');
  await expect(search).toHaveCount(0);
  await expect(trigger).toBeFocused();
  await expect.poll(() => page.evaluate(() => scrollX)).toBe(0);
  await expect
    .poll(() =>
      page.evaluate(
        () => JSON.parse(localStorage.getItem('hotsheet.workspace.project-session.v1.demo') ?? '{}').searchOpen,
      ),
    )
    .toBe(false);
  await page.screenshot({ path: 'target/visual-captures/hs2-vt4r56-search-collapsed-680.png', fullPage: true });
});
