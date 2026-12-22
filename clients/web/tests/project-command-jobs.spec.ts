import { mkdir, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';

import { expect, test } from '@playwright/test';

import type { CommandDefinition, CommandRun, JobsPage, JobView } from '../src/api';
import { isMobileViewport } from '../src/mobile-layout';
import { projectScopedServerPath } from '../src/project-bridge';
import { openMockedProject } from './open-mocked-project';
import { showProjectSidebarAt } from './project-sidebar-layout';
import { seedLocalGitTickets } from './real-ticket-fixture';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

test('HS2-YT619Z program commands use the actual shared Job inspector and cancel path while launches keep history', async ({
  page,
}, testInfo) => {
  const server = await realTicketServer({
    seed: async (fixture) => {
      await seedLocalGitTickets(fixture, [{ status: 'started', count: 1 }]);
      const directory = resolve(fixture.root, '.hotsheet2');
      await mkdir(directory, { recursive: true });
      await writeFile(
        resolve(directory, 'settings.json'),
        JSON.stringify({
          commands: [
            {
              id: 'check',
              title: 'Run synthetic checks',
              kind: 'program',
              program: process.execPath,
              // A real process with a bounded lifetime even if the test fails before cancelling it.
              args: ['-e', 'console.log("Synthetic checks started"); setTimeout(() => {}, 120000)'],
            },
            {
              id: 'quick',
              title: 'Run synthetic failure',
              kind: 'program',
              program: process.execPath,
              args: ['-e', 'console.error("Synthetic nonzero result"); process.exitCode = 7'],
            },
            { id: 'shell', title: 'Open synthetic terminal', kind: 'shell', command: 'echo synthetic' },
          ] satisfies CommandDefinition[],
        }),
      );
    },
  });
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  const checkoutPath = `/checkouts/${server.checkoutId}`;
  const jobs = () => server.request<JobsPage>(`${checkoutPath}/jobs`);
  const runPosts: string[] = [],
    runBodies: Array<string | null> = [],
    cancelPosts: string[] = [],
    legacyDetailReads: string[] = [],
    feedReads: string[] = [];
  try {
    // Keep an actual legacy launch record from the same real server, independent of the program Jobs.
    await server.request<CommandRun>(`${checkoutPath}/commands/shell/launches`, 'POST', {
      kind: 'shell',
      terminal_id: 'synthetic-terminal',
      terminal_label: 'Synthetic terminal',
    });
    const definitions = await server.request<CommandDefinition[]>(`${checkoutPath}/commands`);
    const check = definitions.find((definition) => definition.id === 'check');
    const quick = definitions.find((definition) => definition.id === 'quick');
    expect(check?.job_key).toMatch(/^project-command:[a-f0-9]{64}$/u);
    expect(quick?.job_key).toMatch(/^project-command:[a-f0-9]{64}$/u);
    expect(definitions.find((definition) => definition.id === 'shell')?.job_key).toBeUndefined();
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/u, (route) =>
      route.fulfill({
        status: 201,
        json: {
          id: server.checkoutId,
          root: server.root,
          name: 'Synthetic command Jobs',
          stores: [server.store],
          apiPath,
        },
      }),
    );
    await page.route(`**${apiPath}/**`, async (route) => {
      const request = route.request(),
        incoming = new URL(request.url());
      const path = projectScopedServerPath(
        server.checkoutId,
        `${incoming.pathname.slice(apiPath.length)}${incoming.search}`,
      );
      if (request.method() === 'POST' && /\/commands\/[^/]+\/run$/u.test(path)) {
        runPosts.push(path);
        runBodies.push(request.postData());
      }
      if (request.method() === 'POST' && /\/jobs\/[^/]+\/cancel$/u.test(path)) cancelPosts.push(path);
      if (/\/command-runs\/[^/]+/u.test(path)) legacyDetailReads.push(path);
      if (/\/jobs\/[^/]+\/feed\?/u.test(path)) feedReads.push(path);
      const response = await proxyFetch(route, {
        url: `${server.url}${path}`,
        headers: { ...request.headers(), 'X-Hotsheet-Secret': server.secret },
      });
      await route.fulfill({ response });
    });
    await routeProjectChangeSocket(page, server, server.checkoutId);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await page.locator('[data-ticket-slug]').first().click();
    const command = page.getByRole('button', { name: 'Run synthetic checks', exact: true });
    await expect(command).toBeVisible();
    await expect(command).not.toHaveAttribute('title', /Last run:|Press and hold for Job details/u);
    await command.click();
    const running = page.getByRole('button', { name: 'Running Run synthetic checks', exact: true });
    await expect(running).toBeVisible();
    const started = (await jobs()).jobs.find((job) => job.job_key === check?.job_key)!;
    expect(started.kind).toEqual({ family: 'owned', name: 'project-command' });
    expect(started.ticket ?? null).toBeNull();
    expect(runPosts).toEqual([`${checkoutPath}/commands/check/run`]);
    expect(runBodies).toEqual([null]);
    const summary = page.locator(`[data-component="job-summary"][data-job-id="${started.id}"]`);
    await expect(summary).toBeVisible();

    // Like a Job row, a held program command selects the existing shared inspector. The ending
    // click does not start a second program or offer stop confirmation (HS2-1TXYXS).
    await running.click({ delay: 600 });
    const inspector = page.locator(`[data-job-inspector="${started.id}"]`);
    await expect(inspector.getByRole('heading', { name: 'Run synthetic checks' })).toBeVisible();
    const output = inspector.locator('[data-job-output]');
    await expect(output).toBeAttached();
    await expect(output).not.toHaveAttribute('open');
    expect(feedReads).toEqual([]);
    await output.locator('summary').click();
    await expect(inspector.getByText('Synthetic checks started', { exact: true })).toBeVisible();
    expect(feedReads.length).toBeGreaterThan(0);
    expect(feedReads.every((path) => path.includes(`/jobs/${started.id}/feed?`) && path.includes('limit=100'))).toBe(
      true,
    );
    await waitForSettledMotion(page);
    await page.screenshot({ path: testInfo.outputPath('command-job-1440-running.png') });
    await expect(
      page.locator(
        '[data-dialog-component="command-run-dialog"], [data-dialog-component="command-cancellation-dialog"]',
      ),
    ).toHaveCount(0);
    expect(runPosts).toHaveLength(1);

    // A normal click on the running row still offers stop confirmation, then cancels this Job.
    await running.click();
    const stop = page.getByRole('alertdialog', { name: 'Stop Run synthetic checks?' });
    await expect(stop).toBeVisible();
    await stop.getByRole('button', { name: 'Keep Running' }).click();
    await expect(stop).toHaveCount(0);
    await expect(running).toBeVisible();
    expect(cancelPosts).toEqual([]);
    await running.click();
    await stop.getByRole('button', { name: 'Stop Command' }).click();
    await expect(command).toHaveAttribute('title', /Last run: cancelled/u);
    expect(cancelPosts).toEqual([`${checkoutPath}/jobs/${started.id}/cancel`]);
    await expect(inspector.locator('[data-job-state]')).toHaveText('Cancelled');

    // A second independent launch by another client reaches the sidebar through jobs_changed.
    const second = await server.request<JobView>(`${checkoutPath}/commands/check/run`, 'POST');
    expect(second.id).not.toBe(started.id);
    await expect(running).toBeVisible();
    await running.click({ delay: 600 });
    const nextInspector = page.locator(`[data-job-inspector="${second.id}"]`);
    await expect(nextInspector).toBeVisible();
    await page.getByRole('button', { name: 'Cancel Run synthetic checks', exact: true }).click();
    await expect(command).toHaveAttribute('title', /Last run: cancelled/u);
    expect(cancelPosts).toEqual([
      `${checkoutPath}/jobs/${started.id}/cancel`,
      `${checkoutPath}/jobs/${second.id}/cancel`,
    ]);
    expect(runPosts).toHaveLength(1);

    // A rapid nonzero exit is retained and reflected by real Job status and exit code.
    const failure = page.getByRole('button', { name: 'Run synthetic failure', exact: true });
    await failure.click();
    await expect(failure).toHaveAttribute('title', /Last run: failed \(exit 7\)/u);
    const failed = (await jobs()).jobs.find((job) => job.job_key === quick?.job_key)!;
    expect(failed.status).toBe('failed');
    expect(failed.ticket ?? null).toBeNull();
    const failureInspector = page.locator(`[data-job-inspector="${failed.id}"]`);
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme });
      for (const [index, width] of [1440, 900, 390, 1440].entries()) {
        await showProjectSidebarAt(page, width);
        await waitForSettledMotion(page);
        await failure.click({ delay: 600 });
        await expect(failureInspector.getByRole('heading', { name: 'Run synthetic failure' })).toBeVisible();
        await expect(failureInspector.getByText('Exit code: 7', { exact: true })).toBeVisible();
        const disclosure = failureInspector.locator('[data-job-output]');
        if ((await disclosure.getAttribute('open')) === null) await disclosure.locator('summary').click();
        await expect(failureInspector.getByText('Synthetic nonzero result', { exact: true })).toBeVisible();
        await waitForSettledMotion(page);
        await page.screenshot({
          path: testInfo.outputPath(`command-job-inspector-${colorScheme}-${width}-${index}.png`),
        });
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
        if (isMobileViewport(width)) {
          const back = page.locator('#app-compact-navigation [data-nav-back]').first();
          await expect(back).toBeVisible();
          await back.click();
          await expect(failureInspector).toHaveCount(0);
        }
      }
    }
    expect(runPosts).toEqual([`${checkoutPath}/commands/check/run`, `${checkoutPath}/commands/quick/run`]);
    expect(legacyDetailReads).toEqual([]);

    // Shell/AI launch history stays independent of Jobs. No legacy program run was created.
    const shell = page.getByRole('button', { name: 'Open synthetic terminal', exact: false });
    await shell.click({ delay: 600 });
    const legacy = page.locator('[data-dialog-component="command-run-dialog"]');
    await expect(legacy).toContainText('Opened in terminal Synthetic terminal');
    expect(await server.request<CommandRun[]>(`${checkoutPath}/command-runs`)).toEqual([
      expect.objectContaining({ command_id: 'shell', launch: expect.objectContaining({ kind: 'shell' }) }),
    ]);
  } finally {
    await server.stop(page);
  }
});
