import { expect, type Page, test } from '@playwright/test';

import { hostOnlyActionMessage } from '../src/host-only-actions';
import type { MigrationJob, MigrationProgress } from '../src/migration-progress';
import { captureDialogAcrossWidths } from './dialog-surface-captures';
import { routeEmptyJobs } from './empty-jobs-route';
import { openMockedProject } from './open-mocked-project';
import { mockProjectChannels } from './project-channels-fixture';
import { waitForSettledMotion } from './settled-motion';
import { ticketsJson } from './ticket-page-fixture';

async function mockHs1Project(
  page: Page,
  initialState: 'hs1' | 'imported' | 'repair' = 'hs1',
  initialJob?: MigrationJob,
) {
  // The project's Jobs list answers like a server with no Jobs, so no fixture-gap Jobs error
  // shows beside the import banner (HS2-ABJBRB).
  await routeEmptyJobs(page);
  let job = initialJob;
  const listeners = new Set<() => void>();
  const publish = () => {
    if (job) job.revision++;
    for (const listener of listeners) listener();
    listeners.clear();
  };
  const state = {
    imported: initialState !== 'hs1',
    remote: initialState !== 'hs1' && initialJob?.status !== 'failed',
    deleted: initialState === 'repair',
    repair: initialState === 'repair',
    legacyRunning: false,
    providerRequests: 0,
    remoteStatusReads: 0,
    hostWrites: 0,
  };
  // Intercept the fixture API only: routing every Vite module adds thousands of browser/worker
  // round trips to each reload and can exhaust the scenario budget under parallel suite load.
  await page.route('**/__hotsheet/**', async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname;
    if (path === '/__hotsheet/checkouts')
      return route.fulfill({
        json: [{ id: 'legacy', alias: 'Legacy project', root: '/work/legacy', stores: ['/work/legacy.hs2'] }],
      });
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: '/work/other' } });
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path) && request.postDataJSON().root === '/work/other')
      return route.fulfill({
        status: 201,
        json: {
          id: 'other',
          root: '/work/other',
          name: 'Other project',
          stores: ['/work/other.hs2'],
          apiPath: '/__hotsheet/project-api/other',
          needsTicketSetup: false,
        },
      });
    if (path === '/__hotsheet/projects/migration-jobs' || path === '/__hotsheet/remote/projects/migration-jobs') {
      if (request.method() === 'POST') {
        state.hostWrites++;
        const input = request.postDataJSON() as {
          kind: 'import' | 'backup';
          location: string;
          remote?: string;
          retryAttempt?: string;
        };
        expect(input.location).toBe('/work/legacy.hs2');
        if (!job || job.status !== 'running')
          job = {
            id: 'legacy-job',
            attempt: `attempt-${(job?.revision ?? 0) + 1}`,
            revision: (job?.revision ?? 0) + 1,
            projectId: 'legacy',
            root: '/work/legacy',
            store: input.location,
            kind: input.kind,
            remote: input.remote,
            sourceIdentity: 'legacy-db',
            ownerPid: 1,
            updatedAt: '',
            status: 'running',
            warnings: [],
            progress: {
              version: 1,
              phase: input.kind === 'import' ? 'copy_database' : 'push_start',
              ...(input.kind === 'import' ? { completed: 5, total: 10, unit: 'bytes' } : {}),
            },
          };
        return route.fulfill({ status: 202, json: job });
      }
      if (path === '/__hotsheet/remote/projects/migration-jobs') state.remoteStatusReads++;
      if (url.searchParams.get('root') !== '/work/legacy') return route.fulfill({ json: {} });
      if (job?.status === 'running' && Number(url.searchParams.get('after')) >= job.revision)
        await new Promise<void>((resolve) => listeners.add(resolve));
      return route.fulfill({ json: { job } }).catch(() => {});
    }
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path))
      return route.fulfill({
        status: 201,
        json: state.imported
          ? {
              id: 'legacy',
              root: '/work/legacy',
              name: 'Legacy project',
              stores: ['/work/legacy.hs2'],
              apiPath: '/__hotsheet/project-api/legacy',
              needsTicketSetup: false,
              needsHs1Migration: false,
              hs1ImportCompleted: true,
              hs1CleanupEligible: state.remote && !state.deleted,
              hs1RegistrationRepairAvailable: state.repair,
              ...(state.deleted ? {} : { hs1DatabasePath: '/work/legacy/.hotsheet/db', hs1PostgresVersion: '17' }),
            }
          : {
              id: 'legacy',
              root: '/work/legacy',
              name: 'Legacy project',
              stores: [],
              apiPath: '/__hotsheet/project-api/legacy',
              needsTicketSetup: true,
              needsHs1Migration: true,
              hs1ImportCompleted: false,
              hs1CleanupEligible: false,
              hs1DatabasePath: '/work/legacy/.hotsheet/db',
              hs1PostgresVersion: '17',
            },
      });
    if (path.includes('/sources/') && request.method() === 'PUT')
      return route.fulfill({
        json: {
          id: 'legacy',
          root: '/work/legacy',
          alias: 'Legacy project',
          stores: ['/work/legacy.hs2'],
          sources: [{ connection_id: 'git-import', provider: 'git', locator: '/work/legacy.hs2' }],
          default_source: 'git-import',
        },
      });
    if (path === '/__hotsheet/projects/legacy/hs1-data' && request.method() === 'DELETE') {
      state.hostWrites++;
      if (state.legacyRunning)
        return route.fulfill({
          status: 400,
          json: { error: 'Hot Sheet 1 is still running. Quit it, then retry; no files were removed.' },
        });
      state.deleted = true;
      const removed = state.repair ? [] : ['db', 'attachments', 'settings.json'];
      state.repair = false;
      return route.fulfill({ json: { removed } });
    }
    if (path.endsWith('/providers')) {
      state.providerRequests += 1;
      return route.fulfill({
        json: state.imported
          ? [
              {
                connection_id: 'git-import',
                provider: 'git',
                display_name: 'Imported Hot Sheet 1 tickets',
                locator: '/work/legacy.hs2',
                default: true,
                capabilities: {
                  create: true,
                  update: true,
                  atomic_batch: true,
                  notes: true,
                  attachments: true,
                  watch: true,
                  query_fields: [],
                },
              },
            ]
          : [],
      });
    }
    if (path.endsWith('/tickets')) return route.fulfill({ json: ticketsJson(route.request(), []) });
    if (
      path.endsWith('/corrupt-tickets') ||
      path.endsWith('/connections') ||
      path.endsWith('/permissions') ||
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/views') ||
      path.endsWith('/ai-tools') ||
      path.endsWith('/drive/sessions') ||
      path.endsWith('/terminals')
    )
      return route.fulfill({ json: [] });
    if (path.endsWith('/terminal-settings')) return route.fulfill({ json: { inherit_global_shell_history: false } });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    // Earlier routes (the empty Jobs list) answer before the dev bridge does (HS2-ABJBRB).
    return route.fallback();
  });
  // Every project's channels idle as a quiet server's do (HS2-SEZK6F).
  await mockProjectChannels(page, { project: 'legacy', anyProject: true });
  return {
    state,
    advance: (progress: MigrationProgress) => {
      if (job) job.progress = progress;
      publish();
    },
    failImport: () => {
      if (job) {
        job.status = 'failed';
        job.error = 'The destination is full. Free disk space and retry.';
      }
      publish();
    },
    releaseImport: (tickets = 27) => {
      state.imported = true;
      if (job) {
        job.status = 'succeeded';
        job.progress = { version: 1, phase: 'complete' };
        job.result = {
          ticketStore: '/work/legacy.hs2',
          connectionId: 'git-import',
          tickets,
          attachments: 4,
          toolsConfigured: true,
          stores: ['/work/legacy.hs2'],
        };
      }
      publish();
    },
    releaseRemote: () => {
      state.remote = true;
      if (job) {
        job.status = 'succeeded';
        job.progress = { version: 1, phase: 'complete' };
      }
      publish();
    },
  };
}

test('closes the HS1 import Kerf dialog by Escape and Close, reopens from Import…, and refuses while importing (HS2-9HDSJB)', async ({
  page,
}, testInfo) => {
  const { releaseImport } = await mockHs1Project(page);
  // Hold the import start so the dialog stays busy while the close requests arrive.
  let releaseStart!: () => void,
    startRequested = false;
  const startHeld = new Promise<void>((resolve) => {
    releaseStart = resolve;
  });
  await page.route('**/__hotsheet/projects/migration-jobs', async (route) => {
    if (route.request().method() !== 'POST') return route.fallback();
    startRequested = true;
    await startHeld;
    return route.fallback();
  });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/');
  await openMockedProject(page);
  const dialog = page.locator('[data-dialog-component="hs1-migration-dialog"]'),
    importAction = page.locator('[data-component="hs1-migration-banner"]').getByRole('button', { name: 'Import…' });
  await expect(dialog).toHaveJSProperty('open', true);
  expect(await dialog.evaluate((node) => node.matches(':modal'))).toBe(true);
  await captureDialogAcrossWidths(page, dialog, 'hs2-9hdsjb-hs1-import', testInfo);
  // A dismissed prompt unmounts at once, as the raw wa-dialog did; focus never stays behind in it.
  const expectDismissed = async () => {
    await expect(dialog).toHaveCount(0);
    await expect(importAction).toBeVisible();
    expect(
      await page.evaluate(() => {
        const active = document.activeElement;
        return !active || (active.isConnected && !active.closest('[data-dialog-component="hs1-migration-dialog"]'));
      }),
    ).toBe(true);
  };
  await page.keyboard.press('Escape');
  await expectDismissed();
  const reopen = async () => {
    await importAction.focus();
    await page.keyboard.press('Enter');
    await expect(dialog).toHaveJSProperty('open', true);
    await waitForSettledMotion(page);
    expect(await dialog.evaluate((node) => node.contains(document.activeElement))).toBe(true);
  };
  await reopen();
  await dialog.getByRole('button', { name: 'Close', exact: true }).click();
  await expectDismissed();
  await reopen();
  await page.keyboard.press('Escape');
  await expectDismissed();

  await reopen();
  await dialog.getByRole('button', { name: 'Import project' }).click();
  await expect.poll(() => startRequested).toBe(true);
  await expect(dialog.getByRole('button', { name: 'Importing…' })).toBeVisible();
  // While the import starts, Escape and Close are refused: the panel pulses and the dialog stays.
  await page.keyboard.press('Escape');
  await dialog.getByRole('button', { name: 'Close', exact: true }).click();
  await waitForSettledMotion(page);
  await expect(dialog).toHaveJSProperty('open', true);
  await expect(dialog).toHaveAttribute('data-controlled-open', 'true');
  await expect(dialog.getByRole('button', { name: 'Importing…' })).toBeVisible();
  releaseStart();
  await expect(page.locator('[data-component="hs1-job-banner"]')).toContainText('Copying database');
  releaseImport(1);
  await expect(page.locator('[data-component="hs1-job-banner"]')).toContainText('1 ticket imported');
});

test('uses singular copy for one imported ticket at every banner width (HS2-M0SBKV)', async ({ page }, testInfo) => {
  const { releaseImport } = await mockHs1Project(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/');
  await openMockedProject(page);
  const dialog = page.locator('[data-dialog-component="hs1-migration-dialog"]');
  await dialog.getByRole('button', { name: 'Import project' }).click();
  const banner = page.locator('[data-component="hs1-job-banner"]');
  await expect(banner).toContainText('Copying database');
  releaseImport(1);

  for (const [width, name] of [
    [1440, 'wide'],
    [920, 'medium'],
    [390, 'phone'],
    [1440, 'return-wide'],
  ] as const) {
    await page.setViewportSize({ width, height: 900 });
    await expect(banner).toContainText('1 ticket imported. Connect a backup before removing the old files.');
    await expect(banner.getByRole('button', { name: 'Details' })).toBeVisible();
    await expect(banner.getByRole('button', { name: 'Connect backup…' })).toBeVisible();
    await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
    await banner.screenshot({ path: testInfo.outputPath(`one-hs1-ticket-${name}.png`), animations: 'disabled' });
  }
});

test('explains and disables HS1 import at each width on a remote device (HS2-14RX3G)', async ({ page }, testInfo) => {
  const { state } = await mockHs1Project(page);
  await page.setViewportSize({ width: 1280, height: 844 });
  await page.goto('/?device=remote&store=legacy');

  const dialog = page.locator('[data-dialog-component="hs1-migration-dialog"]');
  const reason = hostOnlyActionMessage('hs1-migration');
  const submit = dialog.getByRole('button', { name: 'Import project' });
  await expect(dialog).toHaveJSProperty('open', true);
  await expect(dialog.getByRole('textbox', { name: 'Ticket Repository Folder' })).toBeDisabled();
  await expect(dialog.getByRole('button', { name: 'Choose…' })).toBeDisabled();
  for (const { width, name } of [
    { width: 1280, name: 'wide' },
    { width: 768, name: 'medium' },
    { width: 390, name: 'narrow' },
    { width: 1280, name: 'return-wide' },
  ]) {
    await page.setViewportSize({ width, height: 844 });
    await expect(submit).toBeInViewport({ ratio: 1 });
    await expect(dialog.getByRole('button', { name: 'Not Now' })).toBeInViewport({ ratio: 1 });
    await expect(submit).toBeDisabled();
    await expect(submit).toHaveAttribute('title', reason);
    await expect(dialog.getByText(reason, { exact: true })).toBeVisible();
    await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
    await page.screenshot({ path: testInfo.outputPath(`hs1-remote-import-${name}.png`), animations: 'disabled' });
  }
  await dialog.locator('form').dispatchEvent('submit');
  await expect(dialog.getByRole('alert')).toHaveText(reason);
  await dialog.getByRole('button', { name: 'Not Now' }).click();
  const banner = page.locator('[data-component="hs1-migration-banner"]');
  const importAction = banner.getByRole('button', { name: 'Import…' });
  await expect(importAction).toBeDisabled();
  await expect(banner).toContainText(reason);
  expect(state.hostWrites).toBe(0);
});

test('keeps remote HS1 job details readable while backup writes are host-only (HS2-14RX3G)', async ({
  page,
}, testInfo) => {
  const failedBackup: MigrationJob = {
    id: 'legacy-backup',
    attempt: 'backup-attempt',
    revision: 1,
    projectId: 'legacy',
    root: '/work/legacy',
    store: '/work/legacy.hs2',
    kind: 'backup',
    remote: 'https://example.invalid/backup.git',
    sourceIdentity: 'legacy-db',
    ownerPid: 1,
    updatedAt: '',
    status: 'failed',
    warnings: [],
    error: 'Synthetic backup check failed.',
    progress: { version: 1, phase: 'push_start' },
  };
  const { state } = await mockHs1Project(page, 'imported', failedBackup);
  await page.setViewportSize({ width: 1280, height: 844 });
  await page.goto('/?device=remote&store=legacy');
  const reason = hostOnlyActionMessage('hs1-migration');
  const job = page.locator('[data-component="hs1-job-banner"]');
  await expect(job).toContainText('Synthetic backup check failed.');
  for (const control of [
    job.getByRole('button', { name: 'Retry' }),
    job.getByRole('button', { name: 'Change backup…' }),
  ]) {
    await expect(control).toBeDisabled();
    await expect(control).toHaveAttribute('title', reason);
  }
  await job.getByRole('button', { name: 'Details' }).click();
  const details = page.getByRole('dialog', { name: 'Backup Details' });
  await expect(details).toContainText('Synthetic backup check failed.');
  await page.keyboard.press('Escape');
  await expect(details).toHaveCount(0);
  await page.setViewportSize({ width: 390, height: 844 });
  await page.emulateMedia({ colorScheme: 'dark' });
  await expect(job.getByRole('button', { name: 'Retry' })).toBeVisible();
  await expect(job).toContainText(reason);
  await page.screenshot({ path: testInfo.outputPath('hs1-remote-backup-dark.png'), animations: 'disabled' });
  expect(state.remoteStatusReads).toBeGreaterThan(0);
  expect(state.hostWrites).toBe(0);
});

test('wraps a long unbroken path in a failed import banner at every width (HS2-3BAZPF)', async ({ page }, testInfo) => {
  // Synthetic temporary path only. Its long segment has no break opportunity (no "/", "-" or space), so
  // only break-anywhere wrapping keeps it inside a phone-width banner.
  const error = `/private/var/folders/T/hotsheetstablehome${'0123456789abcdef'.repeat(6)}/legacy.sqlite could not be read. Retry after closing Hot Sheet 1.`;
  const failedImport: MigrationJob = {
    id: 'legacy-import',
    attempt: 'import-attempt',
    revision: 1,
    projectId: 'legacy',
    root: '/work/legacy',
    store: '/work/legacy.hs2',
    kind: 'import',
    sourceIdentity: 'legacy-db',
    ownerPid: 1,
    updatedAt: '',
    status: 'failed',
    warnings: [],
    error,
    progress: { version: 1, phase: 'copy_tickets' },
  };
  await mockHs1Project(page, 'hs1', failedImport);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/?store=legacy');
  const job = page.locator('[data-component="hs1-job-banner"]');
  await expect(job).toContainText('could not be read');
  // Kerf 5.0.0-beta.151 wraps long unbroken tokens in StateBanner copy (KF-JJV8GS): nothing in the banner
  // scrolls or spills past its edge, wide, at medium, at phone width and back.
  /** How far any part of the banner's content reaches past the banner's own edge, or scrolls inside it. */
  const overflow = () =>
    job.evaluate((banner) => {
      const edge = banner.getBoundingClientRect().right;
      let worst = Math.max(0, banner.scrollWidth - banner.clientWidth);
      for (const node of banner.querySelectorAll<HTMLElement>('*'))
        worst = Math.max(worst, node.scrollWidth - node.clientWidth, node.getBoundingClientRect().right - edge);
      return Math.round(worst);
    });
  for (const [width, scheme] of [
    [1440, 'light'],
    [1024, 'light'],
    [390, 'light'],
    [390, 'dark'],
    [1440, 'dark'],
  ] as const) {
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
    await page.emulateMedia({ colorScheme: scheme });
    await expect(job).toContainText('legacy.sqlite');
    await expect.poll(overflow, `${width} ${scheme}`).toBe(0);
    await job.screenshot({
      path: testInfo.outputPath(`hs1-import-failed-long-path-${width}-${scheme}.png`),
      animations: 'disabled',
    });
  }
});

test('keeps diagnostic import warnings in Details without offering Retry (HS2-22SYSB)', async ({ page }, testInfo) => {
  const unmapped = 'warning: unmapped HS1 status "other" (1); using Not Started';
  const succeeded = (warnings: string[], actionableWarnings: string[]): MigrationJob => ({
    id: 'legacy-job',
    attempt: 'import-attempt',
    revision: 1,
    projectId: 'legacy',
    root: '/work/legacy',
    store: '/work/legacy.hs2',
    kind: 'import',
    sourceIdentity: 'legacy-db',
    ownerPid: 1,
    updatedAt: '',
    status: 'succeeded',
    warnings,
    actionableWarnings,
    result: {
      ticketStore: '/work/legacy.hs2',
      connectionId: 'git-import',
      tickets: 1,
      attachments: 0,
      toolsConfigured: true,
    },
    progress: { version: 1, phase: 'complete' },
  });
  await mockHs1Project(page, 'imported', succeeded([unmapped], []));
  await page.setViewportSize({ width: 1100, height: 800 });
  await page.goto('/');
  const jobsRead = page.waitForResponse((response) => /\/checkouts\/[^/]+\/jobs(?:\?|$)/u.test(response.url()));
  await openMockedProject(page);
  // The Jobs list answers, so the only banner beside the list is the import's own (HS2-ABJBRB).
  const jobsResponse = await jobsRead;
  expect(jobsResponse.status()).toBe(200);
  expect(await jobsResponse.json()).toMatchObject({ jobs: [] });
  const jobsError = page.locator('[data-jobs-error]');
  await expect(jobsError).toHaveCount(0);
  const job = page.locator('[data-component="hs1-job-banner"]');
  await expect(job).toContainText('1 ticket imported');
  await expect(job.getByRole('button', { name: 'Retry', exact: true })).toHaveCount(0);
  await job.getByRole('button', { name: 'Details' }).click();
  const details = page.getByRole('dialog', { name: 'Import Details' });
  await expect(details).toContainText('unmapped HS1 status');
  await page.screenshot({ path: testInfo.outputPath('hs2-22sysb-details.png'), animations: 'disabled' });
  await page.keyboard.press('Escape');
  await expect(details).toHaveCount(0);
  // The persisted record reads the same after a reload.
  await page.reload();
  await expect(job).toContainText('1 ticket imported');
  await expect(job.getByRole('button', { name: 'Retry', exact: true })).toHaveCount(0);
  await job.getByRole('button', { name: 'Details' }).click();
  await expect(details).toContainText('unmapped HS1 status');
  await page.keyboard.press('Escape');
  await expect(details).toHaveCount(0);
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(job).toContainText('1 ticket imported');
  await expect(job.getByRole('button', { name: 'Retry', exact: true })).toHaveCount(0);
  await expect(jobsError).toHaveCount(0);
  expect(page.viewportSize()).toEqual({ width: 390, height: 844 });
  await page.screenshot({ path: testInfo.outputPath('hs2-22sysb-narrow.png'), animations: 'disabled' });
  await page.setViewportSize({ width: 1100, height: 800 });
  await expect(job).toContainText('1 ticket imported');
  await expect(job.getByRole('button', { name: 'Retry', exact: true })).toHaveCount(0);
  await expect(jobsError).toHaveCount(0);
  expect(page.viewportSize()).toEqual({ width: 1100, height: 800 });
  await page.screenshot({ path: testInfo.outputPath('hs2-22sysb-wide-return.png'), animations: 'disabled' });
});

test('offers Retry when a successful import also has a warning a retry can resolve (HS2-22SYSB)', async ({ page }) => {
  const setup = 'AI-tool setup needs attention: synthetic';
  await mockHs1Project(page, 'imported', {
    id: 'legacy-job',
    attempt: 'import-attempt',
    revision: 1,
    projectId: 'legacy',
    root: '/work/legacy',
    store: '/work/legacy.hs2',
    kind: 'import',
    sourceIdentity: 'legacy-db',
    ownerPid: 1,
    updatedAt: '',
    status: 'succeeded',
    warnings: ['warning: unmapped HS1 status "other" (1); using Not Started', setup],
    actionableWarnings: [setup],
    progress: { version: 1, phase: 'complete' },
  });
  await page.goto('/');
  await openMockedProject(page);
  const job = page.locator('[data-component="hs1-job-banner"]');
  await expect(job.getByRole('button', { name: 'Retry', exact: true })).toBeVisible();
});

for (const { stage, action } of [
  { stage: 'imported', action: 'Delete Old Files…' },
  { stage: 'repair', action: 'Repair Old App Registration…' },
] as const) {
  test(`disables ${action} on a remote device (HS2-14RX3G)`, async ({ page }, testInfo) => {
    const { state } = await mockHs1Project(page, stage);
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto('/?device=remote&store=legacy');
    const banner = page.locator('[data-component="hs1-cleanup-banner"]');
    const control = banner.getByRole('button', { name: action });
    const reason = hostOnlyActionMessage('hs1-migration');
    await expect(control).toBeDisabled();
    await expect(control).toHaveAttribute('title', reason);
    await expect(banner).toContainText(reason);
    await page.screenshot({ path: testInfo.outputPath(`hs1-remote-${stage}.png`), animations: 'disabled' });
    await banner.getByRole('button', { name: 'Dismiss' }).click();
    await expect(banner).toHaveCount(0);
    expect(state.hostWrites).toBe(0);
  });
}

async function reloadRestoredProject(page: Page) {
  await page.reload({ waitUntil: 'domcontentloaded' });
  // A missing banner alone can pass while the page is still restoring its remembered project.
  // Wait for both the owning project and its completed ticket load before testing persistence.
  await expect(page.locator('.project-tab-bar')).toContainText('Legacy project');
  await expect(page.locator('.ticket-empty-state--project')).toBeVisible();
  await expect(page.locator('.app-error')).toHaveCount(0);
}

test('imports an HS1 project, then offers cleanup only after remote backup', async ({ page }, testInfo) => {
  test.setTimeout(60_000);
  const { state, releaseImport, releaseRemote, advance, failImport } = await mockHs1Project(page);
  await page.setViewportSize({ width: 1100, height: 800 });
  await page.goto('/');
  await openMockedProject(page);
  const dialog = page.locator('[data-dialog-component="hs1-migration-dialog"]');
  await expect(dialog).toHaveJSProperty('open', true);
  await expect(dialog).toContainText('tickets, notes, attachments, settings, and AI-tool setup');
  await expect(dialog.getByRole('textbox', { name: 'Ticket Repository Folder' })).toHaveValue('/work/legacy.hs2');
  await waitForSettledMotion(page);
  await page.screenshot({ path: testInfo.outputPath('hs1-import-wide.png'), fullPage: true, animations: 'disabled' });
  await page.setViewportSize({ width: 520, height: 720 });
  await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  await page.screenshot({ path: testInfo.outputPath('hs1-import-narrow.png'), fullPage: true, animations: 'disabled' });
  await dialog.getByRole('button', { name: 'Import project' }).click();
  await expect(dialog).toHaveCount(0);
  const jobBanner = page.locator('[data-component="hs1-job-banner"]');
  await expect(jobBanner).toContainText('Copying database');
  // HS2-FY0D9M: Kerf ProgressBar's native progress element; an indeterminate one reports position -1.
  await expect(jobBanner.getByRole('progressbar', { name: 'Copying database progress' })).toHaveJSProperty('value', 50);
  await page.screenshot({
    path: testInfo.outputPath('hs1-background-measured-narrow.png'),
    fullPage: true,
    animations: 'disabled',
  });
  advance({ version: 1, phase: 'open_database' });
  await expect(jobBanner.getByRole('progressbar')).toHaveJSProperty('position', -1);
  await page.setViewportSize({ width: 1100, height: 800 });
  await page.screenshot({
    path: testInfo.outputPath('hs1-background-unknown-wide.png'),
    fullPage: true,
    animations: 'disabled',
  });
  releaseImport();
  await expect(jobBanner).toContainText('27 tickets imported');
  await expect(page.locator('[data-ticket-source-setup-dialog]')).toHaveJSProperty('open', false);
  await jobBanner.getByRole('button', { name: 'Connect backup…' }).click();
  await expect(page.locator('[data-ticket-source-setup-dialog]')).toHaveJSProperty('open', true);
  expect(state.providerRequests).toBeGreaterThanOrEqual(2);
  const banner = page.locator('[data-component="hs1-cleanup-banner"] [data-component="state-banner"]');
  await expect(banner).toHaveCount(0);
  await page.getByRole('textbox', { name: 'Remote URL' }).fill('git@example.com:team/legacy.hs2.git');
  await page.getByRole('button', { name: 'Connect & push' }).click();
  await expect(page.locator('[data-ticket-source-setup-dialog]')).toHaveJSProperty('open', false);
  await expect(jobBanner).toContainText('Connecting backup');
  await expect(jobBanner.getByRole('progressbar')).toHaveJSProperty('position', -1);
  await expect(banner).toHaveCount(0);
  await page.reload({ waitUntil: 'domcontentloaded' });
  await expect(jobBanner).toContainText('Connecting backup');
  await expect(banner).toHaveCount(0);
  failImport();
  await expect(jobBanner).toContainText('Backup needs attention');
  await jobBanner.getByRole('button', { name: 'Change backup…' }).click();
  await page.getByRole('textbox', { name: 'Remote URL' }).fill('git@example.com:team/corrected.hs2.git');
  await page.getByRole('button', { name: 'Connect & push' }).click();
  await expect(jobBanner).toContainText('Connecting backup');
  releaseRemote();
  await expect(banner).toBeVisible();
  expect(state.remote).toBe(true);
  await expect(banner).toHaveAttribute('data-component', 'state-banner');
  await expect(banner).toHaveAttribute('data-tone', 'success');
  await expect(banner).toHaveAttribute('role', 'status');
  await expect(banner).toHaveAttribute('aria-live', 'polite');
  await expect(banner).toContainText('safely backed up');
  state.remote = false;
  await page.reload({ waitUntil: 'domcontentloaded' });
  await expect(page.locator('[data-project-id="legacy"]')).toBeVisible();
  await expect(banner).toHaveCount(0);
  await expect(jobBanner).toContainText('Backup needs attention');
  await expect(jobBanner).toHaveAttribute('data-status', 'succeeded');
  await expect(jobBanner.getByRole('button', { name: 'Change backup…' })).toBeVisible();
  await jobBanner.screenshot({
    path: testInfo.outputPath('hs1-backup-reverification-wide.png'),
    animations: 'disabled',
  });
  await expect(page.locator('.project-tab__operation')).toHaveAttribute(
    'aria-label',
    'Legacy project: Migration needs attention',
  );
  await page.setViewportSize({ width: 520, height: 720 });
  await expect(page.locator('.project-tab-bar__operation')).toContainText('Attention');
  await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  await page.screenshot({
    path: testInfo.outputPath('hs1-backup-reverification-narrow.png'),
    fullPage: true,
    animations: 'disabled',
  });
  await jobBanner.getByRole('button', { name: 'Retry', exact: true }).click();
  await expect(jobBanner).toContainText('Connecting backup');
  await expect(banner).toHaveCount(0);
  releaseRemote();
  await expect(banner).toBeVisible();
  // Both controls sit directly in Kerf's action zone, without a Row wrapper (HS2-W77711).
  await expect(banner.locator('.kui-state-banner__action > button')).toHaveCount(2);
  await expect(banner.locator('.kui-state-banner__action .kui-row')).toHaveCount(0);
  await page.setViewportSize({ width: 2048, height: 900 });
  await banner.screenshot({ path: testInfo.outputPath('hs1-cleanup-banner-wide.png'), animations: 'disabled' });
  await page.setViewportSize({ width: 760, height: 720 });
  await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  await banner.screenshot({ path: testInfo.outputPath('hs1-cleanup-banner-narrow.png'), animations: 'disabled' });
  await banner.getByRole('button', { name: 'Delete Old Files…' }).click();
  await page
    .getByRole('alertdialog', { name: 'Delete the old Hot Sheet 1 files?' })
    .getByRole('button', { name: 'Delete Old Files' })
    .click();
  await expect(banner).toHaveCount(0);
  expect(state.deleted).toBe(true);
  await expect(jobBanner).toHaveCount(0);
  await expect(page.locator('.app-error')).toHaveCount(0);
  await expect(page.locator('[data-app-toast]')).toContainText('Removed 3 old Hot Sheet 1 items');
  await page.setViewportSize({ width: 2048, height: 1280 });
  await page.screenshot({
    path: testInfo.outputPath('hs1-project-owned-cleanup-wide.png'),
    fullPage: true,
    animations: 'disabled',
  });
  await reloadRestoredProject(page);
  await expect(banner).toHaveCount(0);
  await expect(jobBanner).toHaveCount(0);
});

// Persistence has its own scenario so unrelated module navigations do not consume the import/
// backup/delete flow's timeout budget. Both tests still restore through the real application.
test('persists HS1 cleanup dismissal until the saved dismissal is cleared', async ({ page }) => {
  test.setTimeout(60_000);
  const { state } = await mockHs1Project(page, 'imported');
  await page.setViewportSize({ width: 760, height: 720 });
  await page.goto('/');
  await openMockedProject(page);
  const banner = page.locator('[data-component="hs1-cleanup-banner"] [data-component="state-banner"]');
  await expect(banner).toBeVisible();
  await banner.getByRole('button', { name: 'Dismiss' }).click();
  await expect(banner).toHaveCount(0);
  await reloadRestoredProject(page);
  await expect(banner).toHaveCount(0);
  await page.evaluate(() => {
    for (const key of Object.keys(localStorage))
      if (key.startsWith('hotsheet.workspace.hs1-cleanup-dismissed.')) localStorage.removeItem(key);
  });
  await reloadRestoredProject(page);
  await expect(banner).toBeVisible();
  expect(state.deleted).toBe(false);
});

test('repairs preexisting HS1 registrations after an older cleanup, then stays repaired on restore', async ({
  page,
}, testInfo) => {
  const { state } = await mockHs1Project(page, 'repair');
  await page.setViewportSize({ width: 760, height: 720 });
  await page.goto('/');
  await openMockedProject(page);
  const banner = page.locator('[data-component="hs1-cleanup-banner"] [data-component="state-banner"]');
  await expect(banner).toContainText('Hot Sheet 1 may reopen this imported project');
  await expect(banner).toHaveAttribute('data-tone', 'warning');
  await banner.screenshot({ path: testInfo.outputPath('hs1-registration-repair-banner.png'), animations: 'disabled' });

  state.legacyRunning = true;
  await banner.getByRole('button', { name: 'Repair Old App Registration…' }).click();
  await page
    .getByRole('alertdialog', { name: 'Repair the old Hot Sheet 1 registration?' })
    .getByRole('button', { name: 'Repair Registration' })
    .click();
  await expect(page.locator('.app-error')).toContainText('Hot Sheet 1 is still running');
  await expect(banner).toBeVisible();
  expect(state.repair).toBe(true);

  state.legacyRunning = false;
  await banner.getByRole('button', { name: 'Repair Old App Registration…' }).click();
  await page
    .getByRole('alertdialog', { name: 'Repair the old Hot Sheet 1 registration?' })
    .getByRole('button', { name: 'Repair Registration' })
    .click();
  await expect(banner).toHaveCount(0);
  await expect(page.locator('[data-app-toast]')).toContainText('Repaired the old Hot Sheet 1 project registration');
  await reloadRestoredProject(page);
  await expect(banner).toHaveCount(0);
});

test('keeps background import failure and retry owned by its project across navigation and reload', async ({
  page,
}, testInfo) => {
  test.setTimeout(60_000);
  const controls = await mockHs1Project(page);
  await page.setViewportSize({ width: 1100, height: 800 });
  await page.goto('/');
  await page.getByRole('button', { name: 'Open Project', exact: true }).click();
  await page.getByRole('button', { name: 'Local Project' }).click();
  await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();
  await page
    .locator('[data-dialog-component="hs1-migration-dialog"]')
    .getByRole('button', { name: 'Import project' })
    .click();
  await expect(page.locator('[data-component="hs1-job-banner"]')).toContainText('Copying database');
  await page.getByRole('button', { name: 'Add Project', exact: true }).click();
  await page.getByRole('button', { name: 'Local Project' }).click();
  await expect(page.locator('[data-project-id="other"]')).toHaveAttribute('data-selected', 'true');
  await expect(page.locator('[data-component="hs1-job-banner"]')).toHaveCount(0);
  await expect(page.locator('[data-project-id="legacy"] .project-tab__operation')).toBeVisible();
  controls.failImport();
  await expect(page.locator('[data-project-id="legacy"] .project-tab__operation')).toHaveAttribute(
    'data-state',
    'failed',
  );
  await expect(page.locator('[data-ticket-source-setup-dialog]')).toHaveJSProperty('open', false);
  await page.screenshot({
    path: testInfo.outputPath('hs1-background-other-project-wide.png'),
    fullPage: true,
    animations: 'disabled',
  });
  await page.reload({ waitUntil: 'domcontentloaded' });
  await expect(page.locator('[data-project-id="legacy"]')).toBeVisible();
  await page.locator('[data-project-id="legacy"]').click();
  const banner = page.locator('[data-component="hs1-job-banner"]');
  await expect(banner).toContainText('destination is full');
  // HS2-GXJTSE: inset like every shell banner, 8px from the slot's sides, top, and bottom.
  for (const width of [1100, 420, 1100]) {
    await page.setViewportSize({ width, height: 800 });
    await expect
      .poll(() =>
        banner.evaluate((host) => {
          const slot = host.closest('.app-shell__banner')!.getBoundingClientRect(),
            box = host.querySelector('[data-component="state-banner"]')!.getBoundingClientRect();
          return [box.left - slot.left, slot.right - box.right, box.top - slot.top].map(Math.round);
        }),
      )
      .toEqual([8, 8, 8]);
  }
  // HS2-EEBM4W: Details opens a modal dialog instead of expanding text under the banner.
  const details = page.locator('[data-hs1-job-details="true"]');
  // The dialog's own Close: Kerf hosts a toast over an open modal, inside it, and the toast has its
  // own Close (HS2-9BP195).
  const detailsClose = details.getByRole('button', { name: 'Close' }).and(page.locator(':not([data-app-toast-close])'));
  for (const [width, close] of [
    [1100, 'escape'],
    [390, 'button'],
  ] as const) {
    await page.setViewportSize({ width, height: 800 });
    await banner.getByRole('button', { name: 'Details' }).click();
    await expect(details).toBeVisible();
    await expect(details).toHaveJSProperty('open', true);
    expect(await details.evaluate((node) => node.matches(':modal'))).toBe(true);
    await expect(details).toContainText('Import destination');
    await expect(details).toContainText('destination is full');
    await expect(banner).not.toContainText('Import destination');
    // Let the viewport change and the dialog's enter motion finish so the capture shows the settled state.
    await waitForSettledMotion(page);
    await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
    await page.screenshot({ path: `target/visual-captures/hs2-eebm4w-details-${width}.png` });
    if (close === 'escape') await page.keyboard.press('Escape');
    else await detailsClose.click();
    await expect(details).toHaveCount(0);
  }
  await page.setViewportSize({ width: 1100, height: 800 });
  await page.screenshot({
    path: testInfo.outputPath('hs1-background-retry-wide.png'),
    fullPage: true,
    animations: 'disabled',
  });
  await page.setViewportSize({ width: 520, height: 720 });
  await banner.getByRole('button', { name: 'Details', exact: true }).click();
  await expect(details).toContainText('/work/legacy.hs2');
  await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  await page.screenshot({
    path: testInfo.outputPath('hs1-background-retry-details-narrow.png'),
    fullPage: true,
    animations: 'disabled',
  });
  await detailsClose.click();
  await expect(details).toHaveCount(0);
  await page.setViewportSize({ width: 1100, height: 800 });
  await banner.getByRole('button', { name: 'Retry', exact: true }).click();
  await expect(banner).toHaveAttribute('data-status', 'running');
  await page.locator('[data-project-id="other"]').click();
  controls.releaseImport();
  await expect(page.locator('[data-project-id="legacy"] .project-tab__operation')).toHaveAttribute(
    'data-state',
    'succeeded',
  );
  await expect(page.locator('[data-project-id="other"]')).toHaveAttribute('data-selected', 'true');
  await expect(page.locator('[data-ticket-source-setup-dialog]')).toHaveJSProperty('open', false);
  await page.locator('[data-project-id="legacy"]').click();
  await expect(banner).toContainText('27 tickets imported');
  await expect(page.locator('[data-component="hs1-cleanup-banner"] [data-component="state-banner"]')).toHaveCount(0);
  // Every project's mocked stream stays open, so no project ever looks lost to host-restart recovery (HS2-9BP195).
  await expect(page.locator('[data-app-toast]', { hasText: 'after the host restarted' })).toHaveCount(0);
  await page.screenshot({
    path: testInfo.outputPath('hs1-background-import-success-wide.png'),
    fullPage: true,
    animations: 'disabled',
  });
});
