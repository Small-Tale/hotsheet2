import { execFile } from 'node:child_process';
import { writeFile } from 'node:fs/promises';
import { setTimeout as observeInterval } from 'node:timers/promises';
import { promisify } from 'node:util';

import { expect, test, type WebSocketRoute } from '@playwright/test';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import type { JobsPage, JobView } from '../src/api';
import { isMobileViewport } from '../src/mobile-layout';
import { appCommandModifier } from './engine-input';
import { fakeGithubActions } from './fake-github-actions';
import { openMockedProject } from './open-mocked-project';
import { expectProjectSidebarLayout } from './project-sidebar-layout';
import { seedLocalGitTickets } from './real-ticket-fixture';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

const execute = promisify(execFile);

for (const mode of ['List', 'Started'] as const) {
  test(`HS2-KBGVB7 keeps the ${mode} ticket collection when Jobs settles`, async ({ page }, testInfo) => {
    let releaseJobs!: () => void, jobsArrived!: () => void;
    const jobsHeld = new Promise<void>((resolve) => {
      releaseJobs = resolve;
    });
    const jobsRequested = new Promise<void>((resolve) => {
      jobsArrived = resolve;
    });
    const server = await realTicketServer({
      seed: (fixture) => seedLocalGitTickets(fixture, [{ status: 'started', count: 24 }]).then(() => undefined),
    });
    const jobsPath = `/checkouts/${server.checkoutId}/jobs`;
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    try {
      await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
        route.fulfill({
          status: 201,
          json: {
            id: server.checkoutId,
            root: server.root,
            name: 'Synthetic row continuity',
            stores: [server.store],
            apiPath,
          },
        }),
      );
      await page.route(`**${apiPath}/**`, async (route) => {
        const request = route.request();
        const incoming = new URL(request.url());
        const endpoint = incoming.pathname.slice(apiPath.length);
        if (endpoint === jobsPath && request.method() === 'GET') {
          jobsArrived();
          await jobsHeld;
        }
        const response = await proxyFetch(route, {
          url: `${server.url}${endpoint}${incoming.search}`,
          headers: { ...request.headers(), 'X-Hotsheet-Secret': server.secret },
          timeout: 15_000,
        });
        await route.fulfill({ response });
      });
      await routeProjectChangeSocket(page, server, server.checkoutId);
      await page.setViewportSize({ width: 1440, height: 640 });
      await page.goto('/');
      await openMockedProject(page);
      if (mode === 'Started') await page.getByRole('button', { name: 'Columns View', exact: true }).click();

      const scope =
        mode === 'Started'
          ? page.locator('[data-column-id="started"]')
          : page.locator('[data-component="ticket-list"]');
      // HS2-SWRKDM: the first Jobs read shows no placeholder above the tickets; one that appeared and
      // vanished moved every row under an in-progress click.
      const loading = scope.getByText('Loading Jobs…'),
        jobsRegion = scope.locator('[data-jobs-project]');
      const row = scope.getByRole('option').nth(15);
      await jobsRequested;
      await expect(row).toBeVisible();
      await expect(loading).toHaveCount(0);
      await expect(jobsRegion).toHaveCount(0);
      await row.scrollIntoViewIfNeeded();
      await row.focus();
      await expect(row).toBeFocused();
      const slug = await row.getAttribute('data-ticket-slug');
      const before = await row.evaluateHandle((element) => {
        const listbox = element.closest('[role="listbox"]')!;
        const scrollOwner = (row: Element) => {
          let ancestor = row.parentElement;
          while (ancestor && !/(auto|scroll)/.test(getComputedStyle(ancestor).overflowY))
            ancestor = ancestor.parentElement;
          return ancestor;
        };
        const scroller = scrollOwner(element);
        if (!scroller || scroller.scrollTop <= 0) throw new Error('Expected a scrolled ticket collection');
        const focus = { blurred: false };
        element.addEventListener('focusout', () => (focus.blurred = true), { once: true });
        return {
          row: element,
          listbox,
          scroller,
          scrollOwner,
          focus,
          scrollTop: scroller.scrollTop,
          anchorTop: element.getBoundingClientRect().top - scroller.getBoundingClientRect().top,
        };
      });
      try {
        const response = page.waitForResponse(
          (event) => event.request().method() === 'GET' && new URL(event.url()).pathname === apiPath + jobsPath,
        );
        releaseJobs();
        const resolved = await response;
        expect(resolved.ok()).toBe(true);
        expect(await resolved.json()).toMatchObject({ checkout_id: server.checkoutId, jobs: [], unreadable: [] });
        await expect(loading).toHaveCount(0);
        await expect(jobsRegion).toHaveCount(0);
        await expect(row).toBeInViewport({ ratio: 1 });
        const continuity = await row.evaluate((element, snapshot) => {
          const rect = element.getBoundingClientRect();
          const hit = document.elementFromPoint(rect.x + rect.width * 0.5, rect.y + rect.height * 0.5);
          const anchorTop = rect.top - snapshot.scroller.getBoundingClientRect().top;
          return {
            sameRow: element === snapshot.row,
            sameListbox: element.closest('[role="listbox"]') === snapshot.listbox,
            sameScrollOwner: snapshot.scrollOwner(element) === snapshot.scroller,
            scrollTop: snapshot.scroller.scrollTop,
            scrollDelta: Math.abs(snapshot.scroller.scrollTop - snapshot.scrollTop),
            anchorDelta: Math.abs(anchorTop - snapshot.anchorTop),
            focusRetained: document.activeElement === element && !snapshot.focus.blurred,
            pointerHitsRow: hit?.closest('[data-ticket-slug]') === element,
          };
        }, before);
        await testInfo.attach('ticket-continuity.json', {
          body: JSON.stringify(continuity),
          contentType: 'application/json',
        });
        expect(continuity).toMatchObject({
          sameRow: true,
          sameListbox: true,
          sameScrollOwner: true,
          focusRetained: true,
          pointerHitsRow: true,
        });
        expect(continuity.scrollTop).toBeGreaterThan(0);
        expect(continuity.scrollDelta).toBeLessThanOrEqual(1);
        expect(continuity.anchorDelta).toBeLessThanOrEqual(1);
        await page.screenshot({ path: testInfo.outputPath('focused-row-after-jobs.png') });
        await row.click({ button: 'right' });
        await page.locator('[data-context-menu="ticket"] [data-context-action="Open ticket"]').click();
        await expect(page.locator('[data-component="ticket-inspector"]').first()).toHaveAttribute(
          'data-ticket-slug',
          slug!,
        );
      } finally {
        await before.dispose();
      }
    } finally {
      releaseJobs();
      await server.stop(page);
    }
  });
}

test('HS2-JR20NM real Jobs stream, List/Started placement and actions @ci-webkit', async ({ page }, testInfo) => {
  test.setTimeout(180_000);
  page.setDefaultTimeout(15_000);
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  const server = await realTicketServer({
    seed: (fixture) =>
      seedLocalGitTickets(fixture, [
        { status: 'started', count: 2 },
        { status: 'not_started', count: 4 },
      ]).then(() => undefined),
  });
  try {
    const path = `/checkouts/${server.checkoutId}/jobs`;
    const report = (body: unknown) =>
      server.request<JobView & { producer_token: { owner: string; generation: number } }>(
        `${path}/report`,
        'POST',
        body,
      );
    const job = await report({
      action: 'start',
      title: 'Check synthetic workspace',
      job_key: 'synthetic-checks',
      cancel_hook: [process.execPath, '-e', 'process.exit(0)'],
    });
    const producer = { id: job.id, producer_token: job.producer_token };
    await report({
      action: 'step',
      ...producer,
      step: { id: 'checks', parent: null, label: 'Checks', status: 'active', weight: 1 },
    });
    await report({
      action: 'step',
      ...producer,
      step: {
        id: 'unit',
        parent: 'checks',
        label: 'Unit tests',
        status: 'active',
        done: 4,
        total: 10,
        unit: 'tests',
        weight: 1,
      },
    });
    await report({ action: 'feed', ...producer, stream: 'out', text: 'Synthetic checks started' });
    const failed = await report({
      action: 'start',
      title: 'A long synthetic verification job title with several checks and an unavailable dependency',
      job_key: 'synthetic-failure',
    });
    await report({
      action: 'finish',
      id: failed.id,
      producer_token: failed.producer_token,
      status: 'failed',
      summary: 'Synthetic dependency failure',
    });
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    let reads = 0;
    let feedReads = 0;
    let refuseCancel = false;
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: {
          id: server.checkoutId,
          root: server.root,
          name: 'Synthetic Jobs workspace',
          stores: [server.store],
          apiPath,
        },
      }),
    );
    await page.route(`**${apiPath}/**`, async (route) => {
      const incoming = new URL(route.request().url());
      const endpoint = incoming.pathname.slice(apiPath.length);
      if (endpoint === path && route.request().method() === 'GET') reads++;
      if (endpoint.endsWith('/feed')) feedReads++;
      if (endpoint.endsWith('/cancel') && refuseCancel) {
        await route.fulfill({ status: 403, json: { error: 'Synthetic permission refusal', code: 'forbidden' } });
        return;
      }
      const response = await proxyFetch(route, {
        url: `${server.url}${endpoint}${incoming.search}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      await route.fulfill({ response });
    });
    let socket: WebSocketRoute | undefined;
    await routeProjectChangeSocket(page, server, server.checkoutId, (route) => {
      socket = route;
    });
    await page.clock.install();
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await expect(
      page.getByRole('button', { name: 'Open Project' }),
      'Application starts without a blank screen',
    ).toBeVisible({ timeout: 15_000 });
    const started = await page.evaluate(() => performance.now());
    await openMockedProject(page);
    await expect(page.locator('[data-ticket-slug]').first()).toBeVisible({ timeout: 60_000 });
    const firstTicketMs = await page.evaluate((start) => performance.now() - start, started);
    await writeFile(testInfo.outputPath('first-render.json'), JSON.stringify({ tickets: 6, firstTicketMs }));
    await testInfo.attach('first-render.json', {
      body: JSON.stringify({ tickets: 6, firstTicketMs }),
      contentType: 'application/json',
    });
    const summary = page.locator(`[data-component="job-summary"][data-job-id="${job.id}"]`);
    await expect(summary).toBeVisible();
    await expect(summary).toContainText('40%');
    await expect(summary.locator('[data-job-start-age]')).toHaveCount(0);
    expect(feedReads).toBe(0);
    // HS2-XNTFMT: a Job is a single-select option in its own Jobs listbox, above the tickets' one.
    const option = summary.getByRole('option');
    await expect(option).toHaveAttribute('aria-selected', 'false');
    expect(await summary.locator('[draggable="true"], [data-ticket-slug], button').count()).toBe(0);
    expect(await summary.evaluate((node) => node.closest('[role="listbox"]')?.getAttribute('aria-label'))).toBe('Jobs');
    const list = page.locator('[data-component="ticket-list"]');
    expect(
      await list.evaluate((node) => {
        const jobs = node.querySelector('[data-jobs-project]')!;
        const tickets = node.querySelector('[data-ticket-selection-root]')!;
        return Boolean(jobs.compareDocumentPosition(tickets) & Node.DOCUMENT_POSITION_FOLLOWING);
      }),
    ).toBe(true);
    const settleLayout = async (width: number) => {
      await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute(
        'data-mobile',
        String(isMobileViewport(width)),
      );
      await waitForSettledMotion(page);
      if (width === 1440) await expectProjectSidebarLayout(page, true);
    };
    for (const width of [1440, 900, 390, 1440]) {
      await page.setViewportSize({ width, height: 900 });
      await expect(summary).toBeVisible();
      await settleLayout(width);
      expect(
        await summary.locator('[data-job-title]').evaluate((node) => node.getBoundingClientRect().width),
      ).toBeGreaterThan(30);
      await page.screenshot({ path: testInfo.outputPath(`list-${width}.png`) });
      await testInfo.attach(`list-${width}.png`, {
        path: testInfo.outputPath(`list-${width}.png`),
        contentType: 'image/png',
      });
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    }
    // Enter selects it, as on a ticket row; its details open in the Job Inspector, never inline.
    await option.focus();
    await option.press('Enter');
    await expect(option).toHaveAttribute('aria-selected', 'true');
    const inspector = page.locator(`[data-job-inspector="${job.id}"]`);
    await expect(inspector.getByRole('heading', { name: 'Check synthetic workspace' })).toBeVisible();
    await expect(inspector.getByText('Checks / Unit tests', { exact: true })).toBeVisible();
    await expect(summary.getByText('Checks / Unit tests', { exact: true })).toHaveCount(0);
    // HS2-JYXWZ1: Output is a counted disclosure, collapsed until opened.
    const output = inspector.locator('[data-job-output]');
    await expect(output).not.toHaveAttribute('open');
    await expect(inspector.getByText('Synthetic checks started', { exact: true })).toBeHidden();
    await output.locator('summary').click();
    await expect(inspector.getByText('Synthetic checks started', { exact: true })).toBeVisible();
    await option.focus();
    await report({ action: 'progress', ...producer, step: 'unit', done: 7, total: 10 });
    await expect(summary).toContainText('70%');
    await report({ action: 'feed', ...producer, stream: 'out', text: 'Synthetic stream update delivered' });
    await expect(inspector.getByText('Synthetic stream update delivered', { exact: true })).toBeVisible();
    await expect(option).toBeFocused();
    const previousSocket = socket;
    expect(previousSocket).toBeDefined();
    await previousSocket!.close();
    await report({ action: 'feed', ...producer, stream: 'out', text: 'Synthetic reconnect output' });
    await expect.poll(() => socket !== previousSocket).toBe(true);
    await expect(inspector.getByText('Synthetic reconnect output', { exact: true })).toBeVisible();
    // Measure idle request rate over a real two-second observation window. This is
    // the measurement itself, not a stabilization delay; fake browser clocks also
    // freeze the application renderer and cannot establish real stream idleness.
    const idleReads = reads;
    await observeInterval(2_000);
    expect(reads).toBe(idleReads);
    await page.screenshot({ path: testInfo.outputPath('job-inspector-1440.png') });
    await testInfo.attach('job-inspector-1440.png', {
      path: testInfo.outputPath('job-inspector-1440.png'),
      contentType: 'image/png',
    });
    // On a phone the selected Job is pushed as a page with Back, as a selected ticket is.
    await page.setViewportSize({ width: 390, height: 900 });
    await settleLayout(390);
    // Entering the phone layout closes the rail; tapping the selected Job pushes it.
    await expect(inspector).toHaveCount(0);
    await option.click();
    await expect(inspector.getByRole('heading', { name: 'Check synthetic workspace' })).toBeVisible();
    const back = page.locator('#app-compact-navigation [data-nav-back]').first();
    await expect(back).toBeVisible();
    await waitForSettledMotion(page);
    await page.screenshot({ path: testInfo.outputPath('job-inspector-390.png') });
    await testInfo.attach('job-inspector-390.png', {
      path: testInfo.outputPath('job-inspector-390.png'),
      contentType: 'image/png',
    });
    await back.click();
    await expect(summary).toBeVisible();
    await page.setViewportSize({ width: 1440, height: 900 });
    await settleLayout(1440);
    await page.getByRole('button', { name: 'Columns View', exact: true }).click();
    const column = page.locator('[data-component="ticket-board-column"][data-column-id="started"]');
    await expect(column.locator(`[data-job-id="${job.id}"]`)).toBeVisible();
    const age = summary.locator('[data-job-start-age]');
    // HS2-WXRQCX: even the finished Job continues to age using the local clock.
    const failedCard = column.locator(`[data-job-id="${failed.id}"]`);
    const failedAge = failedCard.locator('[data-job-start-age]');
    await expect(failedAge).toHaveText('Now');
    const readsBeforeClockTick = reads;
    await page.clock.fastForward(61_000);
    await expect(failedAge).toHaveText(/^[1-9]\d*m ago$/u);
    expect(reads).toBe(readsBeforeClockTick);
    expect(await column.locator('[data-ticket-scroll-owner]').count()).toBe(1);
    // Selecting a ticket clears the Job selection, and selecting the Job clears the ticket's.
    const ticketOption = column.getByRole('listbox', { name: 'Started tickets' }).getByRole('option').first();
    await ticketOption.click();
    await expect(ticketOption).toHaveAttribute('aria-selected', 'true');
    await expect(option).toHaveAttribute('aria-selected', 'false');
    await expect(inspector).toHaveCount(0);
    // A modified click selects only the Job: Jobs join no multi-selection.
    await option.click({ modifiers: [await appCommandModifier(page)] });
    await expect(option).toHaveAttribute('aria-selected', 'true');
    await expect(ticketOption).toHaveAttribute('aria-selected', 'false');
    await expect(inspector).toBeVisible();
    // HS2-JR20NM: the one-line title survives the narrow real parent; an ARIA name alone did not
    // catch the original invisible title. HS2-HN4TZJ: with the inspector open at 1440 px the card is
    // narrow; the state text reads on the metadata line below the title.
    await settleLayout(1440);
    const fit = await summary.evaluate((node) => {
      const title = node.querySelector('[data-job-title]')!.getBoundingClientRect();
      const state = node.querySelector('[data-job-state]')!.getBoundingClientRect();
      const startAge = node.querySelector('[data-job-start-age]')!.getBoundingClientRect();
      const row = node.querySelector('[data-component="summary-row"]')!.getBoundingClientRect();
      return {
        title: title.width,
        row: row.width,
        below: state.top >= title.bottom - 0.5,
        ageAtRight: startAge.left > state.right && row.right - startAge.right < 24,
        sameLine: Math.abs(state.top - startAge.top) < 1,
      };
    });
    expect(fit.below).toBe(true);
    expect(fit.ageAtRight).toBe(true);
    expect(fit.sameLine).toBe(true);
    expect(fit.title).toBeGreaterThan(fit.row * 0.4);
    await page.screenshot({ path: testInfo.outputPath('board-inspector-1440.png') });
    await testInfo.attach('board-inspector-1440.png', {
      path: testInfo.outputPath('board-inspector-1440.png'),
      contentType: 'image/png',
    });
    await column.getByRole('button', { name: 'Select all Started tickets' }).click();
    await expect(
      column.getByRole('listbox', { name: 'Started tickets' }).locator('[role="option"][aria-selected="true"]'),
    ).toHaveCount(2);
    await expect(option).toHaveAttribute('aria-selected', 'false');
    await page.screenshot({ path: testInfo.outputPath('board-wide.png') });
    await testInfo.attach('board-wide.png', { path: testInfo.outputPath('board-wide.png'), contentType: 'image/png' });
    for (const width of [900, 390, 1440]) {
      await page.setViewportSize({ width, height: 900 });
      await settleLayout(width);
      await summary.scrollIntoViewIfNeeded();
      await expect.poll(() => summary.evaluate((node) => node.getBoundingClientRect().left)).toBeGreaterThanOrEqual(0);
      await expect
        .poll(() => summary.evaluate((node) => node.getBoundingClientRect().right))
        .toBeLessThanOrEqual(width);
      await expect(age).toBeInViewport();
      await failedCard.screenshot({ path: testInfo.outputPath(`started-job-${width}.png`) });
      await page.screenshot({ path: testInfo.outputPath(`board-${width}.png`) });
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await settleLayout(1440);
    await option.click();
    await expect(inspector).toBeVisible();
    await page.screenshot({ path: testInfo.outputPath('board-dark.png') });
    await testInfo.attach('board-dark.png', { path: testInfo.outputPath('board-dark.png'), contentType: 'image/png' });
    refuseCancel = true;
    await page.getByRole('button', { name: 'Cancel Check synthetic workspace', exact: true }).click();
    await expect(page.locator('[data-app-toast]')).toContainText('Synthetic permission refusal');
    refuseCancel = false;
    await page.getByRole('button', { name: 'Cancel Check synthetic workspace', exact: true }).click();
    const dismiss = page.getByRole('button', { name: 'Dismiss Check synthetic workspace', exact: true });
    await expect(dismiss).toBeVisible();
    await expect(summary).toContainText('Cancelled');
    await dismiss.click();
    await expect(summary).toHaveCount(0);
    // The dismissed Job leaves the selection, as a ticket that leaves the view does.
    await expect(inspector).toHaveCount(0);
    expect(errors).toEqual([]);
  } finally {
    await testInfo.attach('page-errors.json', { body: JSON.stringify(errors), contentType: 'application/json' });
    await server.stop(page);
  }
});

// HS2-R31A38 (docs/33 §33.7): a real CI watch started with `--no-cancel` cannot be cancelled, but its
// Job Inspector offers Stop Watching. The real server ends the Job as cancelled with stopped_watching,
// the shared monitor confirms it, and the fake provider is only ever read: the CI run is left alone.
test('HS2-R31A38 stops watching a real CI watch Job without cancelling the run', async ({ page }, testInfo) => {
  test.setTimeout(180_000);
  page.setDefaultTimeout(15_000);
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  const provider = await fakeGithubActions();
  const repo = 'acme/synthetic-widgets';
  let commit = '';
  const server = await realTicketServer({
    env: provider.env(),
    seed: async ({ root, env: inherited }) => {
      const env = withoutGitRepositoryEnv(inherited);
      await execute('git', ['init', '-q', '-b', 'main'], { cwd: root, env });
      await execute('git', ['commit', '-q', '--allow-empty', '-m', 'Synthetic base'], { cwd: root, env });
      commit = (await execute('git', ['rev-parse', 'HEAD'], { cwd: root, env })).stdout.trim();
    },
  });
  const cli = (...args: string[]) =>
    execute(server.cli, ['-C', server.store, ...args], { cwd: server.root, env: server.env });
  try {
    provider.run(repo, { id: 7, sha: commit, status: 'in_progress' });
    await cli(
      'job',
      'watch',
      'ci',
      '--commit',
      commit,
      '--repo',
      repo,
      '--checkout',
      server.root,
      '--no-cancel',
      '--poll-ms',
      '100',
    );
    const path = `/checkouts/${server.checkoutId}/jobs`;
    // The watch Job is listed once the command returns; its monitor attaches and keeps it active.
    const listed = async () => (await server.request<JobsPage>(path, 'GET')).jobs;
    await expect
      .poll(async () => JSON.stringify((await listed()).map((item) => [item.kind.family, item.status])), {
        timeout: 30_000,
      })
      .toMatch(/\["watch","(running|waiting)"\]/u);
    const job = (await listed()).find((item) => item.kind.family === 'watch')!;
    expect(job.kind.family).toBe('watch');
    expect(job.capabilities.cancel).toBe(false);

    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'Synthetic CI watch', stores: [server.store], apiPath },
      }),
    );
    await page.route(`**${apiPath}/**`, async (route) => {
      const incoming = new URL(route.request().url());
      const response = await proxyFetch(route, {
        url: `${server.url}${incoming.pathname.slice(apiPath.length)}${incoming.search}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      await route.fulfill({ response });
    });
    await routeProjectChangeSocket(page, server, server.checkoutId);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    const summary = page.locator(`[data-component="job-summary"][data-job-id="${job.id}"]`);
    await expect(summary).toBeVisible({ timeout: 60_000 });
    await summary.getByRole('option').click();
    const inspector = page.locator(`[data-job-inspector="${job.id}"]`);
    await expect(inspector).toBeVisible();
    const stopWatching = page.getByRole('button', { name: `Stop Watching ${job.title}`, exact: true });
    await expect(stopWatching).toBeEnabled();
    await expect(page.getByRole('button', { name: `Cancel ${job.title}`, exact: true })).toHaveCount(0);
    for (const width of [1440, 900, 390, 1440]) {
      await page.setViewportSize({ width, height: 900 });
      await waitForSettledMotion(page);
      if (width === 390) {
        // The phone layout closes the rail; selecting the Job pushes its inspector as a page.
        await summary.getByRole('option').click();
        await expect(page.locator('#app-compact-navigation [data-nav-back]').first()).toBeVisible();
        await waitForSettledMotion(page);
      }
      // At 900 px the shell closes the inspector rail; the Job row itself stays whole.
      if (width === 900) await expect(summary).toBeVisible();
      else await expect(stopWatching).toBeVisible();
      await page.screenshot({ path: testInfo.outputPath(`stop-watching-${width}.png`) });
      await testInfo.attach(`stop-watching-${width}.png`, {
        path: testInfo.outputPath(`stop-watching-${width}.png`),
        contentType: 'image/png',
      });
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
      if (width === 390) {
        await page.locator('#app-compact-navigation [data-nav-back]').first().click();
        await expect(summary).toBeVisible();
      }
    }
    await expect(inspector).toBeVisible();
    await stopWatching.click();
    await expect(summary).toContainText('Cancelled', { timeout: 30_000 });
    await expect(stopWatching).toHaveCount(0);
    await expect(page.getByRole('button', { name: `Dismiss ${job.title}`, exact: true })).toBeVisible();
    const ended = await server.request<JobView & { outcome?: { refs?: Record<string, string> } }>(
      `${path}/${job.id}`,
      'GET',
    );
    expect(ended.status).toBe('cancelled');
    expect(ended.outcome?.refs?.cancel).toBe('stopped_watching');
    // HS2-SHB5Q0: the finished Job shows no active step; the open step closed as cancelled.
    expect(ended.steps.length).toBeGreaterThan(0);
    expect(ended.steps.map((step) => step.status)).not.toContain('active');
    await expect(inspector).not.toContainText('· active');
    await expect(inspector).toContainText('· cancelled');
    // The provider was only read: nothing asked GitHub to cancel the run.
    expect(provider.requests.filter((request) => !request.startsWith('GET '))).toEqual([]);
    await page.screenshot({ path: testInfo.outputPath('stopped-watching-1440.png') });
    await testInfo.attach('stopped-watching-1440.png', {
      path: testInfo.outputPath('stopped-watching-1440.png'),
      contentType: 'image/png',
    });
    expect(errors).toEqual([]);
  } finally {
    await server.stop(page);
    await provider.close();
  }
});
