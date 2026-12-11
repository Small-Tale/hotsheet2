import { expect, type Page, test } from '@playwright/test';

import { appRequests } from './app-requests';
import { openMockedProject } from './open-mocked-project';
import { openTicketOnPhone, ticketReader } from './phone-stack';

// HS2-ZA7W6E / HS2-J14225: the Timeline tab shows the AI tokens and models recorded in each
// phase gap next to the elapsed time, and the ticket's per-model total below the rail.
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
const project = {
  id: 'demo',
  root: '/work/demo',
  name: 'Demo',
  stores: ['/work/demo.hs2'],
  apiPath: '/__hotsheet/project-api/demo',
};
const row = {
  connection_id: 'git-local',
  native_id: '01',
  qualified_id: 'git-local:01',
  id: '01',
  slug: 'HS2-USAGE1',
  title: 'Measure the phases',
  category: 'feature',
  priority: 'default',
  status: 'started',
  up_next: false,
  feedback_needed: false,
  tags: [],
  blocked_by: [],
  claim_count: 0,
  created_at: '2026-10-01T10:00:00Z',
  updated_at: '2026-10-01T12:00:00Z',
};
const activity = (id: string, created_at: string, text: string) => ({
  id,
  kind: 'activity',
  created_at,
  edited_at: created_at,
  text,
});
const full = {
  store: 'git-local',
  ...row,
  details: 'Timeline usage.',
  blocked_reason: null,
  notes: [
    activity('N1', '2026-10-01T10:30:00Z', 'Status changed from Not Started to Started'),
    activity('N2', '2026-10-01T10:30:00Z', 'Started phase changed from Unspecified to Analyzing'),
    activity('N3', '2026-10-01T11:00:00Z', 'Started phase changed from Analyzing to Working'),
  ],
  attachments: [],
  concurrency_token: 'T1',
};
const usage = {
  events: [
    { ts: '2026-10-01T10:40:00Z', tool: 'claude', model: 'opus', tokens_in: 30_000, tokens_out: 8_000, cost_usd: 0.9 },
    {
      ts: '2026-10-01T11:20:00Z',
      tool: 'claude',
      model: 'sonnet',
      tokens_in: 140_000,
      tokens_out: 22_000,
      cost_usd: 0.6,
    },
    { ts: '2026-10-01T11:40:00Z', tool: 'claude', model: 'opus', tokens_in: 10_000, tokens_out: 4_000, cost_usd: 0.34 },
    {
      ts: '2026-10-01T11:50:00Z',
      tool: 'codex',
      model: 'gpt-5-codex',
      tokens_in: 20_000,
      tokens_out: 5_000,
      cost_usd: 0.1,
    },
  ],
  settled_cost_usd: 0,
  settled_through: '',
};

async function mockProject(page: Page, usageResponse: unknown = usage) {
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname.replace(/\/tickets\/git-local%3A(?=[^/]+)/i, '/tickets/');
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) return route.fulfill({ status: 201, json: project });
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
    if (path.endsWith('/tickets/01/usage'))
      return route.fulfill({ json: typeof usageResponse === 'function' ? usageResponse() : usageResponse });
    if (path.endsWith('/tickets/01')) return route.fulfill({ json: full });
    if (path.endsWith('/tickets')) {
      if (!url.searchParams.has('page_size')) return route.fulfill({ json: [row] });
      return route.fulfill({
        json: {
          items: [row],
          counts: {
            total: 1,
            queued: 1,
            open: 1,
            not_started: 0,
            started: 1,
            completed: 0,
            verified: 0,
            backlog: 0,
            archive: 0,
            trash: 0,
            up_next: 0,
            active: 0,
            feedback_needed: 0,
            completed_today: 0,
            in_progress: 1,
            completion_trend: [0, 0, 0, 0, 0, 0, 0],
          },
          page: { next_cursor: null, total: 1 },
        },
      });
    }
    if (path.endsWith('/ws/poll'))
      return route.fulfill({
        json: { cursor: Number(url.searchParams.get('since') ?? 0), events: [], overflow: false },
      });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (/\/(connections|permissions|commands|command-runs|views|corrupt-tickets|terminals|ai-tools)$/.test(path))
      return route.fulfill({ json: [] });
    if (path.endsWith('/duplicate-backlinks'))
      return route.fulfill({ json: { backlinks: [], inaccessible_projects: [] } });
    if (path.endsWith('/ai-settings')) return route.fulfill({ json: {} });
    return route.continue();
  });
}

for (const width of [1280, 768, 390]) {
  test(`shows per-phase tokens and the ticket total on the timeline at ${width}px (HS2-ZA7W6E, HS2-J14225)`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 900 });
    await mockProject(page);
    await page.goto('/');
    await openMockedProject(page);
    await page.getByText('Measure the phases').click();
    await page.getByRole('tab', { name: 'Timeline' }).click();
    const timeline = page.locator('[data-component="ticket-timeline"]');
    // Under the rail: each model's tokens (and cost when known), then the ticket total (HS2-J14225).
    const breakdown = timeline.locator('[data-component="value-table"]');
    await expect(breakdown).toContainText('sonnet');
    await expect(breakdown).toContainText('opus');
    await expect(breakdown).toContainText('gpt-5-codex');
    await expect(breakdown).toContainText('Total');
    await expect(breakdown).toContainText('239K tokens · ≈$1.94');
    // The breakdown sits below the rail, not above it.
    const order = await timeline.evaluate(
      (node) =>
        node.querySelector('.ticket-timeline__list')!.getBoundingClientRect().bottom <=
        node.querySelector('[data-component="value-table"]')!.getBoundingClientRect().top,
    );
    expect(order).toBe(true);
    // Elapsed time follows the time column; token/model text follows step names (HS2-XQTCBA).
    const edges = await timeline.evaluate((node) => {
      const left = (element: Element) => Math.round(element.getBoundingClientRect().left);
      return {
        times: [...node.querySelectorAll('.ticket-timeline__list time')].map(left),
        elapsed: [...node.querySelectorAll('.ticket-timeline__elapsed')].map(left),
        titles: [...node.querySelectorAll('.ticket-timeline__list li > div strong')].map(left),
        usage: [...node.querySelectorAll('.ticket-timeline__usage')].map(left),
      };
    });
    expect(new Set([...edges.times, ...edges.elapsed]).size).toBe(1);
    expect(new Set([...edges.titles, ...edges.usage]).size).toBe(1);
    expect(edges.usage[0]).toBeGreaterThan(edges.elapsed[0]);
    // The time reads in the event title's weight, unlike the quiet elapsed-time labels.
    const weights = await timeline.evaluate((node) => ({
      time: Number(getComputedStyle(node.querySelector('.ticket-timeline__list time')!).fontWeight),
      title: Number(getComputedStyle(node.querySelector('.ticket-timeline__list li > div strong')!).fontWeight),
      duration: Number(getComputedStyle(node.querySelector('.ticket-timeline__duration')!).fontWeight),
    }));
    expect(weights.time).toBe(weights.title);
    expect(weights.duration).toBeLessThan(weights.time);
    // The creation gap (10:00 to 10:30) had no usage; Analyzing (10:30 to 11:00) used opus; the
    // open Working phase (since 11:00) used both Claude models and Codex.
    await expect(timeline.locator('[data-entry-id="01-created"] .ticket-timeline__duration')).toHaveText('30m');
    await expect(timeline.locator('[data-entry-id="N2"] .ticket-timeline__elapsed')).toHaveText('30m');
    await expect(timeline.locator('[data-entry-id="N2"] .ticket-timeline__usage')).toHaveText('38K tokens · opus');
    await expect(timeline.locator('[data-entry-id="N3"] .ticket-timeline__usage')).toHaveText(
      '201K tokens · sonnet, gpt-5-codex +1',
    );
    await expect(timeline.locator('[data-entry-id="N3"] .ticket-timeline__duration')).toHaveAttribute(
      'aria-label',
      'AI usage since this event: 201K tokens · sonnet, gpt-5-codex +1',
    );
    // The label stays inside its row rather than overflowing the panel.
    const overflow = await timeline.evaluate((node) => {
      const panel = node.getBoundingClientRect();
      return [...node.querySelectorAll('.ticket-timeline__usage')].some((label) => {
        const box = label.getBoundingClientRect();
        return box.right > panel.right + 1 || box.left < panel.left - 1;
      });
    });
    expect(overflow).toBe(false);
    await page.screenshot({
      path: `target/visual-captures/hs2-j14225-codex-timeline-usage-${width}.png`,
      fullPage: width === 390,
    });
  });
}

test('shows priced Fable terminal usage in the narrow ticket timeline (HS2-TTYZGX)', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 900 });
  await mockProject(page, {
    events: [
      {
        ts: '2026-10-01T11:20:00Z',
        tool: 'claude',
        model: 'claude-fable-5-1',
        tokens_in: 1037,
        tokens_out: 2,
        cost_usd: 0.00087,
      },
    ],
    settled_cost_usd: 0,
    settled_through: '',
  });
  await page.goto('/');
  await openMockedProject(page);
  await page.getByText('Measure the phases').click();
  await page.getByRole('tab', { name: 'Timeline' }).click();
  const breakdown = page.locator('[data-component="ticket-timeline"] [data-component="value-table"]');
  await expect(breakdown).toContainText('claude-fable-5-1');
  await expect(breakdown).toContainText('≈$0.0009');
  await page.screenshot({ path: 'target/visual-captures/hs2-ttyzgx-fable-timeline-390.png', fullPage: true });
});

test('keeps the timeline unchanged when a ticket has no recorded usage', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await mockProject(page, { events: [], settled_cost_usd: 0, settled_through: '' });
  await page.goto('/');
  await openMockedProject(page);
  await page.getByText('Measure the phases').click();
  await page.getByRole('tab', { name: 'Timeline' }).click();
  const timeline = page.locator('[data-component="ticket-timeline"]');
  await expect(timeline.getByText('Working', { exact: true })).toBeVisible();
  await expect(timeline.locator('[data-component="value-table"]')).toHaveCount(0);
  await expect(timeline.locator('[data-entry-id="N2"] .ticket-timeline__duration')).toHaveText('30m');
  await expect(timeline.locator('[data-entry-id="N3"] .ticket-timeline__duration')).toHaveCount(0);
});

for (const width of [1280, 390])
  test(`refreshes active usage when the timeline opens and retains it after reload at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 });
    let currentUsage = { events: [] as typeof usage.events, settled_cost_usd: 0, settled_through: '' };
    await mockProject(page, () => currentUsage);
    await page.goto('/');
    await openMockedProject(page);
    await page.getByText('Measure the phases').click();
    await page.getByRole('tab', { name: 'Timeline' }).click();
    const timeline = page.locator('[data-component="ticket-timeline"]');
    await expect(timeline.locator('[data-component="value-table"]')).toHaveCount(0);

    currentUsage = { ...currentUsage, events: [usage.events[3]] };
    await page.getByRole('tab', { name: 'Info' }).click();
    await page.getByRole('tab', { name: 'Timeline' }).click();
    await expect(timeline.locator('[data-component="value-table"]')).toContainText('25K tokens');
    await page.screenshot({
      path: `target/visual-captures/hs2-nfq1nk-active-usage-${width}.png`,
      fullPage: width === 390,
    });

    currentUsage = { ...currentUsage, events: [usage.events[3], usage.events[0]] };
    await page.getByRole('tab', { name: 'Info' }).click();
    await page.getByRole('tab', { name: 'Timeline' }).click();
    await expect(timeline.locator('[data-component="value-table"]')).toContainText('63K tokens');
    await page.screenshot({
      path: `target/visual-captures/hs2-nfq1nk-refreshed-usage-${width}.png`,
      fullPage: width === 390,
    });
    await page.reload();
    if (width === 390) {
      const reader = await openTicketOnPhone(page, row.slug);
      await reader.getByRole('tab', { name: 'Timeline' }).click();
    }
    await expect(timeline.locator('[data-component="value-table"]')).toContainText('63K tokens');
    if (width === 1280) {
      await page.getByRole('button', { name: 'Open Ticket Reader' }).click();
      const reader = ticketReader(page, `Read and edit ${row.slug}`);
      await reader.getByRole('tab', { name: 'Timeline' }).click();
      const breakdown = reader.locator('[data-component="ticket-timeline"] [data-component="value-table"]');
      for (const [view, size] of [
        ['wide', 1280],
        ['medium', 768],
        ['narrow', 390],
        ['wide-again', 1280],
      ] as const) {
        await page.setViewportSize({ width: size, height: 900 });
        await page.emulateMedia({ colorScheme: view === 'narrow' ? 'dark' : 'light' });
        await expect(breakdown.getByText('63K tokens').last()).toBeInViewport({ ratio: 1 });
        await breakdown.screenshot({
          path: `target/visual-captures/hs2-nq1w4q-${test.info().project.name}-${view}.png`,
          animations: 'disabled',
        });
      }
    }
  });

/** Open the Timeline of a ticket a worker is actively on: Working for 10 minutes, a 25-minute
 * Working median in the phase report (HS2-ST6RN1, HS2-TE86WX). */
async function openLiveTimeline(page: Page, width: number) {
  await page.setViewportSize({ width, height: 900 });
  await mockProject(page);
  const now = Date.now(),
    at = (minutes: number) => new Date(now + minutes * 60_000).toISOString(),
    claimed = {
      ...row,
      started_phase: 'working',
      started_phase_since: at(-10),
      claimed_by: 'claude-worker',
      claim_lease_expires_at: at(60),
      claim_started_at: at(-40),
      claim_eta_at: at(120),
    },
    phaseReports: string[] = [];
  await page.route('**/tickets', (route) =>
    new URL(route.request().url()).searchParams.has('page_size')
      ? route.fallback()
      : route.fulfill({ json: [claimed] }),
  );
  await page.route(/\/tickets\/(git-local%3A)?01$/i, (route) =>
    route.fulfill({
      json: {
        ...full,
        ...claimed,
        created_at: at(-45),
        notes: [
          activity('N1', at(-40), 'Status changed from Not Started to Started'),
          activity('N2', at(-40), 'Started phase changed from Unspecified to Analyzing'),
          activity('N3', at(-10), 'Started phase changed from Analyzing to Working'),
        ],
      },
    }),
  );
  // The project's phase medians come from the phase report: Working typically takes 25 minutes.
  await page.route('**/phase-report', (route) => {
    phaseReports.push(new URL(route.request().url()).pathname);
    return route.fulfill({
      json: {
        completed_tickets: 4,
        tickets_with_phases: 4,
        phases: [
          {
            phase: 'working',
            label: 'Working',
            tickets: 4,
            wall: { median_ms: 25 * 60_000, p75_ms: 0, p90_ms: 0, total_ms: 0 },
            active: { median_ms: 0, p75_ms: 0, p90_ms: 0, total_ms: 0 },
          },
        ],
        tickets: [],
      },
    });
  });
  await page.goto('/');
  await openMockedProject(page);
  await page.getByText('Measure the phases').click();
  await page.getByRole('tab', { name: 'Timeline' }).click();
  return { timeline: page.locator('[data-component="ticket-timeline"]'), phaseReports };
}

for (const width of [1280, 390]) {
  test(`shows a spinner and the phase estimate on the stage under way at ${width}px (HS2-ST6RN1)`, async ({ page }) => {
    const { timeline, phaseReports } = await openLiveTimeline(page, width);
    const stage = timeline.locator('[data-entry-id="N3"]');
    await expect(stage).toHaveAttribute('data-in-progress', 'true');
    await expect(timeline.locator('[data-in-progress="true"]')).toHaveCount(1);
    await expect(stage.locator('.ticket-timeline__progress [data-component="loading-spinner"]')).toBeVisible();
    await expect(stage.locator('.ticket-timeline__elapsed')).toHaveText('~15m left');
    await expect(stage.locator('.ticket-timeline__elapsed')).toHaveAttribute(
      'title',
      'This phase typically takes about 25m',
    );
    // The report loads once for the project, through the checkout-scoped route.
    expect(phaseReports).toEqual(['/__hotsheet/project-api/demo/checkouts/demo/phase-report']);
    // The spinner sits on the rail where the dot was, inside the panel.
    const placement = await stage.evaluate((node) => {
      const spinner = node.querySelector('.ticket-timeline__progress')!.getBoundingClientRect(),
        item = node.getBoundingClientRect(),
        panel = node.closest('[data-component="ticket-timeline"]')!.getBoundingClientRect();
      return {
        centered: Math.abs(spinner.left + spinner.width / 2 - item.left) <= 1,
        inside: spinner.left >= panel.left && spinner.right <= panel.right,
        dot: getComputedStyle(node, '::before').content,
      };
    });
    expect(placement).toEqual({ centered: true, inside: true, dot: 'none' });
    await timeline.screenshot({ path: `target/visual-captures/hs2-st6rn1-timeline-in-progress-${width}.png` });
  });
}

for (const width of [1280, 390]) {
  test(`draws each step's share of the estimated total time at ${width}px (HS2-TE86WX)`, async ({ page }) => {
    const { timeline } = await openLiveTimeline(page, width);
    const bars = timeline.locator('.ticket-timeline__share');
    await expect(bars).toHaveCount(4);
    // 45 minutes so far plus the Working stage's 15 estimated minutes make a 60-minute estimated total.
    expect(await bars.evaluateAll((nodes) => nodes.map((node) => node.getAttribute('aria-label')))).toEqual([
      '8% of the total time',
      '0% of the total time',
      '50% of the total time',
      '17% of the estimated total time so far, about 25% more estimated',
    ]);
    const geometry = await timeline.evaluate((node) =>
      [...node.querySelectorAll<HTMLElement>('.ticket-timeline__share')].map((bar) => {
        const track = bar.getBoundingClientRect(),
          own = bar.querySelector('.ticket-timeline__share-own')!.getBoundingClientRect(),
          estimate = bar.querySelector('.ticket-timeline__share-estimate')?.getBoundingClientRect(),
          row = bar.closest('li')!.getBoundingClientRect(),
          relative = (value: number) => (value - track.left) / track.width;
        return {
          start: relative(own.left),
          end: relative(own.right),
          estimate: estimate ? [relative(estimate.left), relative(estimate.right)] : undefined,
          inside: track.left >= row.left && track.right <= row.right + 0.5,
        };
      }),
    );
    // Slices follow one another along the track, and the estimate continues where the elapsed slice ends.
    for (const [index, bar] of geometry.entries()) {
      expect(bar.inside).toBe(true);
      if (index > 0) expect(bar.start).toBeGreaterThanOrEqual(geometry[index - 1].start - 0.01);
    }
    expect(geometry[2].start).toBeCloseTo(5 / 60, 1);
    expect(geometry[2].end).toBeCloseTo(35 / 60, 1);
    expect(geometry[3].estimate![0]).toBeCloseTo(45 / 60, 1);
    expect(geometry[3].estimate![1]).toBeCloseTo(1, 1);
    // Every bar shares one right edge, beside its step title.
    expect(
      new Set(await bars.evaluateAll((nodes) => nodes.map((node) => Math.round(node.getBoundingClientRect().right))))
        .size,
    ).toBe(1);
    await timeline.screenshot({ path: `target/visual-captures/hs2-te86wx-timeline-shares-${width}.png` });
  });
}
