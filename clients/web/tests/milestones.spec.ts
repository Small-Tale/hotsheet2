import { expect, type Page, test } from '@playwright/test';

import type { FullTicket, MilestoneListing, MilestoneSummary, MilestoneWrite } from '../src/api';
import { openMilestoneSettings } from './milestone-settings-entry';
import { openMockedProject } from './open-mocked-project';
import { orchestrateSelf, scheduler, TARGET } from './orchestration-real-fixtures';
import { expectPhoneLayoutSettled } from './phone-stack';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

const day = (offset: number) => new Date(Date.now() + offset * 86_400_000).toISOString().slice(0, 10);

async function connectProject(page: Page, browserName: string, server: Awaited<ReturnType<typeof realTicketServer>>) {
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  if (browserName === 'webkit') {
    // Use real long-poll replay in WebKit. Stub the host-session WebSocket as well.
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
  } else {
    await routeProjectChangeSocket(page, server, server.checkoutId);
  }
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/u, (route) =>
    route.fulfill({
      status: 201,
      json: { id: server.checkoutId, root: server.root, name: 'Launchpad', stores: [server.store], apiPath },
    }),
  );
  await page.route(`**${apiPath}/**`, async (route) => {
    const incoming = new URL(route.request().url());
    try {
      const response = await proxyFetch(route, {
        url: `${server.url}${incoming.pathname.slice(apiPath.length)}${incoming.search}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      await route.fulfill({ response });
    } catch {
      await route.abort().catch(() => undefined);
    }
  });
  await page.goto('/', { waitUntil: 'domcontentloaded' });
  await test.step('open the isolated checkout', () => openMockedProject(page), { timeout: 35_000 });
}

for (const colorScheme of ['light', 'dark'] as const) {
  test(`manages milestones through the real checkout workspace (${colorScheme}) (HS2-NSVKGE)`, async ({
    page,
    browserName,
  }, testInfo) => {
    test.setTimeout(150_000);
    const server = await realTicketServer(),
      checkout = `/checkouts/${server.checkoutId}`,
      milestonePath = `${checkout}/milestones`;
    const createMilestone = (title: string, dueOn?: string) =>
      server.request<MilestoneWrite>(milestonePath, 'POST', { title, due_on: dueOn });
    const createTicket = (title: string, milestone?: string) =>
      server.request<FullTicket>(`${checkout}/tickets`, 'POST', { title, milestone });
    const findMilestone = async (id: string) =>
      (await server.request<MilestoneListing>(`${milestonePath}?all=true`)).milestones.find((entry) => entry.id === id);
    try {
      const beta = (await createMilestone('Public Beta', day(-2))).milestone,
        stable = (await createMilestone('Stable Release', day(10))).milestone;
      await createMilestone('Documentation Refresh');
      const open = await createTicket('Sign the release installer', beta.id);
      const done = await createTicket('Publish the preview', beta.id);
      const untouched = await createTicket('Unrelated ticket');
      await server.request(`${checkout}/tickets/${done.id}`, 'PATCH', { status: 'completed' });

      await page.emulateMedia({ colorScheme });
      await page.setViewportSize({ width: 1440, height: 900 });
      await connectProject(page, browserName, server);
      await expect(page.locator(`[data-ticket-slug="${untouched.slug}"]`).first()).toBeVisible();
      await expect(page.locator('#app-loading-indicator')).toHaveCount(0);

      const enter = () => openMilestoneSettings(page),
        card = (id: string) => page.locator(`[data-settings-card-id="${id}"]`),
        capture = (name: string) =>
          page.screenshot({
            path: testInfo.outputPath(`milestones-${name}-${colorScheme}.png`),
            animations: 'disabled',
          }),
        // The title row's first glyph and the due line start on the progress track's left edge (HS2-C3F826).
        expectHeaderOnBar = async (id: string) => {
          const edges = await card(id).evaluate((root) => {
            const left = (selector: string) => root.querySelector(selector)?.getBoundingClientRect().left ?? Number.NaN;
            return {
              header: left('[data-milestone-card-header] > :first-child > :first-child'),
              due: left('[data-milestone-card-due]'),
              bar: left('.kui-progress-bar__track'),
            };
          });
          expect(Math.abs(edges.header - edges.bar), JSON.stringify(edges)).toBeLessThanOrEqual(1);
          expect(Math.abs(edges.due - edges.bar), JSON.stringify(edges)).toBeLessThanOrEqual(1);
        };
      await enter();
      await expect(card(beta.id)).toContainText('1 of 2 finished');
      expect(
        await page
          .locator('[data-settings-card-id]')
          .evaluateAll((cards) => cards.map((item) => item.getAttribute('data-settings-card-id'))),
      ).toEqual([beta.id, stable.id, expect.any(String)]);
      await card(beta.id).click();
      await expect(page.getByRole('heading', { name: beta.title, exact: true })).toBeVisible();
      await expect(page.locator('[data-key="Completed"]')).toContainText('1');
      await expect(page.locator('[data-key="Verified"]')).toContainText('0');
      await expectHeaderOnBar(beta.id);
      await capture('inspector-1440');
      await page.setViewportSize({ width: 1100, height: 900 });
      await expect(card(beta.id)).toBeVisible();
      await expectHeaderOnBar(beta.id);
      await capture('inspector-1100');
      await page.setViewportSize({ width: 390, height: 844 });
      await expect(card(beta.id)).toBeVisible();
      await expectHeaderOnBar(beta.id);
      await capture('workspace-390');
      await card(beta.id).click();
      await expect(page.getByRole('heading', { name: beta.title, exact: true })).toBeVisible();
      await capture('inspector-390');
      await page.setViewportSize({ width: 1440, height: 900 });
      await expect(card(beta.id)).toBeVisible();
      await expect(page.getByRole('heading', { name: beta.title, exact: true })).toBeVisible();
      await expectHeaderOnBar(beta.id);
      await expectHeaderOnBar(stable.id);
      await capture('workspace-1440-return');

      // The registry and roll-up reflect external writes through the replayable change stream.
      await server.request(`${milestonePath}/${beta.id}`, 'PATCH', { title: 'Preview Release' });
      await expect(card(beta.id)).toContainText('Preview Release');
      await server.request(`${checkout}/tickets/${done.id}`, 'PATCH', { status: 'started' });
      await expect(card(beta.id)).toContainText('0 of 2 finished');
      await server.request(`${checkout}/tickets/${done.id}`, 'PATCH', { status: 'completed' });
      await expect(card(beta.id)).toContainText('1 of 2 finished');

      await page.getByRole('button', { name: 'New Milestone…' }).click();
      let dialog = page.getByRole('dialog', { name: 'New Milestone' });
      await dialog.getByLabel('Title').fill('Future Work');
      await dialog.getByLabel('Due Date', { exact: true }).fill(day(15));
      await dialog.getByLabel('Description').fill('Prepare the future update.');
      await dialog.getByRole('button', { name: 'Create Milestone' }).click();
      await expect(dialog).toHaveCount(0);
      await expect(page.getByText('Future Work', { exact: true }).first()).toBeVisible();

      await card(beta.id).click();
      await card(beta.id).click({ button: 'right' });
      await page
        .getByRole('menu', { name: 'Actions for Preview Release' })
        .getByRole('menuitem', { name: 'Edit…' })
        .click();
      dialog = page.getByRole('dialog', { name: 'Edit Milestone' });
      await expect(dialog.getByLabel('Title')).toHaveValue('Preview Release');
      await capture('edit-1440');
      await dialog.getByRole('button', { name: 'Clear Due Date' }).click();
      await expect(dialog.getByLabel('Due Date', { exact: true })).toHaveValue('');
      await dialog.getByRole('button', { name: 'Save Changes' }).click();
      await expect(dialog).toHaveCount(0);
      await expect(card(beta.id)).toContainText('No due date');

      await page.getByRole('button', { name: 'Edit Milestone…', exact: true }).click();
      await dialog.getByRole('button', { name: 'Close Milestone…' }).click();
      const close = page.getByRole('dialog', { name: 'Close Milestone' });
      await expect(close.getByText(open.title)).toBeVisible();
      await close.getByRole('button', { name: 'Close Milestone', exact: true }).click();
      const move = page.getByRole('dialog', { name: 'Move Open Tickets' });
      await move.getByRole('combobox', { name: 'Destination Milestone' }).click();
      await page.getByRole('option', { name: stable.title, exact: true }).click();
      await move.getByRole('button', { name: 'Move Tickets' }).click();
      await expect(move).toHaveCount(0);
      await expect
        .poll(async () => (await findMilestone(stable.id))?.rollup.open_members.map(({ id }) => id))
        .toEqual([open.id]);
      await expect(card(beta.id)).toHaveCount(0);

      // Settings › Milestones reopens and shows tickets from the inspector (HS2-5528EM).
      await page.getByRole('button', { name: /Closed Milestones/u }).click();
      await card(beta.id).click();
      await page.getByRole('button', { name: 'More Milestone Actions' }).click();
      await page.getByRole('menuitem', { name: 'Reopen Milestone' }).click();
      await expect.poll(async () => (await findMilestone(beta.id))?.state).toBe('open');
      await page.getByRole('button', { name: 'Show Tickets', exact: true }).click();
      await expect(page.locator(`[data-ticket-slug="${done.slug}"]`).first()).toBeVisible();
      await expect(page.locator(`[data-ticket-slug="${untouched.slug}"]`)).toHaveCount(0);

      await enter();
      await card(beta.id).click();
      await page.getByRole('button', { name: 'More Milestone Actions' }).click();
      await page.getByRole('menuitem', { name: 'Delete Milestone…', exact: true }).click();
      const deleting = page.getByRole('alertdialog', { name: 'Delete Milestone' });
      await deleting.getByRole('button', { name: 'Delete Milestone', exact: true }).click();
      await expect(card(beta.id)).toHaveCount(0);
      await expect.poll(async () => (await server.request<FullTicket>(`/tickets/${done.id}`)).milestone).toBeFalsy();
    } finally {
      await server.stop(page);
    }
  });
}

test('refreshes an open milestone when a direct run gate becomes red and clears (HS2-FVRRQ4)', async ({
  page,
  browserName,
}, testInfo) => {
  test.setTimeout(150_000);
  const server = await realTicketServer();
  const checkout = `/checkouts/${server.checkoutId}`;
  const base = `${checkout}/orchestration`;
  try {
    await orchestrateSelf(server);
    const { milestone } = await server.request<MilestoneWrite>(`${checkout}/milestones`, 'POST', {
      title: 'Release Review',
    });
    const goal = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', { title: 'Coordinate the release' });
    const member = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
      title: 'Ship the installer',
      details: 'Synthetic release check.',
      milestone: milestone.id,
    });
    const run = await server.request<{ run_id: string }>(`${base}/runs`, 'POST', {
      ticket: { native_id: goal.id },
      target_id: TARGET,
      connection_id: member.connection_id,
      native_id: member.id,
      operation_id: 'direct-milestone-run',
      worker_id: 'browser-worker',
      actor: scheduler,
    });
    const review = (state: string, commit?: string) =>
      server.request<{ gate: { state: string } }>(`${base}/runs/${run.run_id}/reviews`, 'POST', {
        actor: scheduler,
        review: state,
        commit,
      });
    expect((await review('requested', 'a'.repeat(40))).gate.state).toBe('awaiting_approval');

    await page.setViewportSize({ width: 1440, height: 900 });
    await connectProject(page, browserName, server);
    await openMilestoneSettings(page);
    const card = page.locator(`[data-settings-card-id="${milestone.id}"]`);
    const heading = page.getByRole('heading', { name: milestone.title, exact: true });
    const risk = page.getByText("Its latest orchestration run's gates failed", { exact: true });
    await card.click();
    await expect(heading).toBeVisible();
    await expect(risk).toHaveCount(0);

    // This mutates only the standing review and journal, leaving the member ticket untouched.
    expect((await review('changes_requested')).gate.state).toBe('failed');
    const listed = await server.request<MilestoneListing>(`${checkout}/milestones`);
    expect(listed.milestones[0]?.rollup.risk.map(({ code }) => code)).toContain('red_gate');
    await expect(card).toContainText('1 at risk');
    await expect(risk).toBeVisible();
    for (const [label, width, height] of [
      ['wide', 1440, 900],
      ['medium', 1100, 820],
      ['narrow', 390, 844],
      ['wide-after-narrow', 1440, 900],
    ] as const) {
      await page.setViewportSize({ width, height });
      if (width === 390) await card.click();
      // Resizing can replace the inspector while Playwright waits for the old row to settle (HS2-Z89CG3).
      await expect(async () => {
        await expect(risk).toBeVisible({ timeout: 1_000 });
        await risk.scrollIntoViewIfNeeded({ timeout: 1_000 });
        await expect(risk).toBeInViewport({ ratio: 1, timeout: 1_000 });
      }).toPass({ timeout: 5_000 });
      await page.screenshot({ path: testInfo.outputPath(`milestone-red-gate-${label}.png`), animations: 'disabled' });
    }

    expect((await review('requested', 'b'.repeat(40))).gate.state).toBe('awaiting_approval');
    expect((await review('approved')).gate.state).toBe('passed');
    await expect(heading).toBeVisible();
    await expect(risk).toHaveCount(0);
    await expect(card).not.toContainText('at risk');
  } finally {
    await server.stop(page);
  }
});

test('keeps an open milestone red on a refused dispatch and clears it on admission (HS2-TKQXYQ)', async ({
  page,
  browserName,
}, testInfo) => {
  const server = await realTicketServer();
  const checkout = `/checkouts/${server.checkoutId}`;
  const runs = `${checkout}/orchestration/runs`;
  try {
    await orchestrateSelf(server);
    const { milestone } = await server.request<MilestoneWrite>(`${checkout}/milestones`, 'POST', {
      title: 'Release Readiness',
    });
    const goal = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', { title: 'Coordinate the release' });
    const member = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
      title: 'Publish the installer',
      milestone: milestone.id,
    });
    const memberPath = `${checkout}/tickets/${member.connection_id}:${member.id}`;
    const dispatch = (operation: string, worker?: string) =>
      server.request<{ run_id: string; state: string }>(runs, 'POST', {
        ticket: { native_id: goal.id },
        target_id: TARGET,
        connection_id: member.connection_id,
        native_id: member.id,
        operation_id: operation,
        mode: worker ? 'direct' : 'dispatcher',
        worker_id: worker,
        actor: scheduler,
      });
    const old = await dispatch('older-red-run', 'original-worker');
    expect(old.state).toBe('dispatched');
    const review = (state: string, commit?: string) =>
      server.request(`${runs}/${old.run_id}/reviews`, 'POST', { actor: scheduler, review: state, commit });
    await review('requested', 'a'.repeat(40));
    await review('changes_requested');
    await server.request(`${runs}/${old.run_id}/cancel`, 'POST', { actor: scheduler });
    const competing = { worker: 'other-worker' };
    await server.request(`${memberPath}/claim`, 'POST', competing);

    await page.setViewportSize({ width: 1440, height: 900 });
    await connectProject(page, browserName, server);
    await openMilestoneSettings(page);
    const card = page.locator(`[data-settings-card-id="${milestone.id}"]`);
    const heading = page.getByRole('heading', { name: milestone.title, exact: true });
    const risk = page.getByText("Its latest orchestration run's gates failed", { exact: true });
    await card.click();
    await expect(risk).toBeVisible();

    const assertFreshRisk = async (expected: boolean) => {
      const shown = await server.request<MilestoneSummary>(`${checkout}/milestones/${milestone.id}`);
      const listed = await server.request<MilestoneListing>(`${checkout}/milestones`);
      const row = listed.milestones.find(({ id }) => id === milestone.id);
      if (!row) throw new Error('The active milestone is missing from its listing');
      for (const summary of [shown, row]) {
        expect(summary.rollup.risk.some(({ code }) => code === 'red_gate')).toBe(expected);
      }
    };
    const refusalSnapshot = await server.request<FullTicket>(memberPath);
    await expect(dispatch('blocked-by-other-worker', 'refused-worker')).rejects.toThrow(/: 409 /);
    expect(await server.request<FullTicket>(memberPath)).toEqual(refusalSnapshot);
    await assertFreshRisk(true);
    await expect(heading).toBeVisible();
    await expect(card).toContainText('1 at risk');
    await expect(risk).toBeVisible();
    for (const [label, width, height] of [
      ['wide', 1440, 900],
      ['medium', 1100, 820],
      ['narrow', 390, 844],
      ['wide-return', 1440, 900],
    ] as const) {
      await page.setViewportSize({ width, height });
      if (width === 390) await card.click();
      await expect(async () => {
        await expect(risk).toBeVisible({ timeout: 1_000 });
        await risk.scrollIntoViewIfNeeded({ timeout: 1_000 });
        await expect(risk).toBeInViewport({ ratio: 1, timeout: 1_000 });
      }).toPass({ timeout: 5_000 });
      await page.screenshot({ path: testInfo.outputPath(`milestone-refusal-${label}.png`), animations: 'disabled' });
    }

    await server.request(`${memberPath}/release`, 'POST', competing);
    await server.request(memberPath, 'PATCH', { up_next: true });
    await expect(risk).toBeVisible();
    const admissionSnapshot = await server.request<FullTicket>(memberPath);
    const admitted = await dispatch('acknowledged-placement');
    expect(admitted.state).toBe('queued');
    expect(await server.request<FullTicket>(memberPath)).toEqual(admissionSnapshot);
    await assertFreshRisk(false);
    await expect(heading).toBeVisible();
    await expect(risk).toHaveCount(0);
    await expect(card).not.toContainText('at risk');
    await page.screenshot({ path: testInfo.outputPath('milestone-admitted-clear.png'), animations: 'disabled' });
  } finally {
    await server.stop(page);
  }
});

test('opens tickets activated in the milestone inspector (HS2-Q4BW16)', async ({ page, browserName }, testInfo) => {
  test.setTimeout(150_000);
  const server = await realTicketServer();
  const checkout = `/checkouts/${server.checkoutId}`;
  try {
    const { milestone } = await server.request<MilestoneWrite>(`${checkout}/milestones`, 'POST', {
      title: 'Inspector Release',
    });
    const blocker = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', { title: 'Sign the installer' });
    const blocked = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
      title: 'Publish the release notes',
      details: 'Synthetic blocked member.',
      milestone: milestone.id,
      blocked_by: [blocker.id],
    });
    // A second blocked member; the inspector opens it by keyboard.
    const parked = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
      title: 'Record the launch video',
      details: 'Synthetic parked member.',
      milestone: milestone.id,
      blocked_by: [blocker.id],
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await connectProject(page, browserName, server);
    await openMilestoneSettings(page);
    const card = page.locator(`[data-settings-card-id="${milestone.id}"]`);
    await card.click();
    // Signals render as the shared ticket cards once the member rows load (HS2-TB9YAR).
    const row = (ticket: FullTicket) =>
      page.locator(`[data-milestone-signals="true"] [data-ticket-slug="${ticket.slug}"]`);
    // Wide: the linked reader is a dialog. Phone: it is pushed onto the compact navigation stack (HS2-AZTESX).
    const dialogReader = page.locator('dialog[data-reader-active="true"]');
    const phoneView = page.locator(
      '#app-compact-navigation [data-nav-key^="reader:"][data-nav-active="true"]:not([data-nav-exiting]):not([data-nav-chrome-copy])',
    );
    const phone = () => (page.viewportSize()?.width ?? 1440) < 600;
    const open = async (ticket: FullTicket, keyboard: boolean) => {
      await expect(row(ticket)).toBeVisible();
      if (keyboard) {
        await row(ticket).focus();
        await page.keyboard.press('Enter');
      } else await row(ticket).click();
      const reader = phone() ? phoneView : dialogReader;
      // The source-qualified ticket opens with its own identity.
      await expect(reader).toBeVisible();
      await expect(reader.getByText(ticket.title).first()).toBeVisible();
      return reader;
    };
    const close = async () => {
      if (phone()) {
        await page.locator('#app-compact-navigation [data-nav-back]').first().click();
        await expect(phoneView).toHaveCount(0);
      } else {
        await dialogReader.getByRole('button', { name: 'Close Ticket Reader' }).click();
        await expect(dialogReader).toHaveCount(0);
      }
      // The milestone stays inspected once the reader closes.
      await expect(page.getByRole('heading', { name: milestone.title, exact: true })).toBeVisible();
    };
    for (const [label, width, height] of [
      ['wide', 1440, 900],
      ['narrow', 390, 844],
      ['wide-after-narrow', 1440, 900],
    ] as const) {
      await test.step(label, async () => {
        await page.setViewportSize({ width, height });
        if (width === 390) await card.click();
        const reader = await open(blocked, false);
        // Let the reader finish presenting before the capture.
        await expect(async () => {
          const before = await reader.boundingBox();
          await page.waitForTimeout(150);
          expect(await reader.boundingBox()).toEqual(before);
        }).toPass({ timeout: 5_000 });
        await page.screenshot({ path: testInfo.outputPath(`milestone-inspector-open-${label}.png`) });
        await close();
        // Another ticket, by keyboard, then close again.
        await open(parked, true);
        await close();
      });
    }
  } finally {
    await server.stop(page);
  }
});

test('re-selecting the current project tab from Milestones returns to its ticket view (HS2-QZZ4JB)', async ({
  page,
  browserName,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  const checkout = `/checkouts/${server.checkoutId}`;
  try {
    const { milestone } = await server.request<MilestoneWrite>(`${checkout}/milestones`, 'POST', {
      title: 'Tab Return Release',
    });
    await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
      title: 'Draft the changelog',
      milestone: milestone.id,
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await connectProject(page, browserName, server);
    const tab = page.getByRole('tab', { name: 'Launchpad' }),
      board = page.locator('[data-component="ticket-board"]'),
      milestonesView = page.getByRole('heading', { name: 'Milestones', level: 1 }),
      inspected = page.getByRole('heading', { name: milestone.title, exact: true });
    // Columns is the remembered ticket view; Milestones with an inspected milestone is the detour.
    await page.getByLabel('Columns View').click();
    await expect(board).toBeVisible();
    for (const activation of ['click', 'keyboard'] as const) {
      await openMilestoneSettings(page);
      await expect(milestonesView).toBeVisible();
      await page.locator(`[data-settings-card-id="${milestone.id}"]`).click();
      await expect(inspected).toBeVisible();
      if (activation === 'click') await tab.click();
      else {
        await tab.focus();
        await page.keyboard.press('Enter');
      }
      await expect(milestonesView).toHaveCount(0);
      await expect(board).toBeVisible();
      await expect(page.getByLabel('Columns View')).toHaveAttribute('aria-pressed', 'true');
      // No stale milestone inspector stays over the ticket workspace.
      await expect(inspected).toHaveCount(0);
    }
    // Re-selecting the tab on the ticket view itself stays put.
    await tab.click();
    await expect(board).toBeVisible();
  } finally {
    await server.stop(page);
  }
});

test('shows inspector signal tickets as the shared ticket cards and opens them (HS2-TB9YAR)', async ({
  page,
  browserName,
}, testInfo) => {
  test.setTimeout(180_000);
  const server = await realTicketServer();
  const checkout = `/checkouts/${server.checkoutId}`;
  try {
    const { milestone } = await server.request<MilestoneWrite>(`${checkout}/milestones`, 'POST', {
      title: 'Card Release',
    });
    const blocker = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', { title: 'Sign the installer' });
    const blocked = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
      title: 'Publish the release notes with a long title that has to wrap inside the narrow inspector card',
      details: 'Synthetic card member.',
      milestone: milestone.id,
      priority: 'high',
      tags: ['release'],
      blocked_by: [blocker.id],
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await connectProject(page, browserName, server);
    await openMilestoneSettings(page);
    const milestoneCard = page.locator(`[data-settings-card-id="${milestone.id}"]`);
    await milestoneCard.click();
    const signals = page.getByRole('listbox', { name: 'Blocked Tickets' });
    const card = signals.getByRole('option', { name: `${blocked.slug}: ${blocked.title}` });
    const dialogReader = page.locator('dialog[data-reader-active="true"]');
    const phoneReader = page.locator(
      '#app-compact-navigation [data-nav-key^="reader:"][data-nav-active="true"]:not([data-nav-exiting]):not([data-nav-chrome-copy])',
    );
    const close = async (phone: boolean) => {
      if (phone) {
        await page.locator('#app-compact-navigation [data-nav-back]').first().click();
        await expect(phoneReader).toHaveCount(0);
      } else {
        await dialogReader.getByRole('button', { name: 'Close Ticket Reader' }).click();
        await expect(dialogReader).toHaveCount(0);
      }
    };
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [label, width, height] of [
        ['1440', 1440, 900],
        ['1100', 1100, 800],
        ['390', 390, 844],
        ['1440-after-390', 1440, 900],
      ] as const) {
        await test.step(`${scheme} ${label}`, async () => {
          await page.setViewportSize({ width, height });
          const phone = width < 600;
          if (phone) {
            // HS2-R2XQ47: right after the resize the desktop inspector can still be laid out, so a
            // one-shot visibility check skipped the tap and the phone stack then showed the list.
            // Decide only once the compact stack's settled top view exists, and retry the tap if
            // the stack replaces the view while it lands. The settled phone layout, not the stack's
            // root view alone, which exists at every width (HS2-N9Z0HR).
            await expectPhoneLayoutSettled(page);
            await expect(async () => {
              // Sub-budget action cap (HS2-4DCFMG): bounds one toPass attempt so a tap the stack
              // replaced is retried instead of waiting out the test budget (HS2-R2XQ47).
              if (!(await card.isVisible())) await milestoneCard.click({ timeout: 2_000 });
              await expect(card).toBeVisible({ timeout: 2_000 });
            }).toPass();
          }
          // The shared card: its identity, the source's status and priority, and the signal's reason.
          await expect(card).toBeVisible();
          // Let the shell finish its responsive transition (the rail slides back in) before the capture.
          if (!phone) await expect.poll(async () => (await page.locator('#app-left-rail').boundingBox())?.x).toBe(0);
          await expect(async () => {
            const before = await card.boundingBox();
            await page.waitForTimeout(150);
            expect(await card.boundingBox()).toEqual(before);
          }).toPass();
          await expect(card.locator('[data-context-line-part="state"]')).toHaveText('Waiting on 1 unfinished ticket');
          await expect(card).toHaveAttribute('data-status', 'not_started');
          await expect(card).toContainText(blocked.slug);
          await expect(signals.locator('[data-component="ticket-list-row-container"]')).toHaveCount(1);
          // No Up Next star in the inspector; the ticket views own it.
          await expect(card.locator('[data-action="toggle-row-up-next"]')).toHaveCount(0);
          await page.screenshot({ path: testInfo.outputPath(`milestone-inspector-cards-${label}-${scheme}.png`) });
          // Click opens the linked reader without selecting a workspace ticket.
          await card.click();
          const reader = phone ? phoneReader : dialogReader;
          await expect(reader).toBeVisible();
          await expect(reader.getByText(blocked.title).first()).toBeVisible();
          await close(phone);
          await expect(card).toHaveAttribute('aria-selected', 'false');
          // Enter opens it again from the keyboard.
          await card.focus();
          await page.keyboard.press('Enter');
          await expect(reader).toBeVisible();
          await close(phone);
          await expect(page.getByRole('heading', { name: milestone.title, exact: true })).toBeVisible();
        });
      }
    }
  } finally {
    await server.stop(page);
  }
});

test('switching milestones paints no interim signal item before the cards (HS2-F4GWJY)', async ({
  page,
  browserName,
}, testInfo) => {
  test.setTimeout(180_000);
  const server = await realTicketServer();
  const checkout = `/checkouts/${server.checkoutId}`;
  try {
    const blocker = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', { title: 'Sign the installer' });
    const make = async (title: string, member: string) => {
      const { milestone } = await server.request<MilestoneWrite>(`${checkout}/milestones`, 'POST', { title });
      const ticket = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
        title: member,
        details: 'Synthetic blocked member.',
        milestone: milestone.id,
        blocked_by: [blocker.id],
      });
      return { milestone, ticket };
    };
    const alpha = await make('Alpha Release', 'Publish the alpha notes');
    const beta = await make('Beta Release', 'Publish the beta notes');
    await page.setViewportSize({ width: 1440, height: 900 });
    await connectProject(page, browserName, server);
    await openMilestoneSettings(page);
    // Hold a milestone's member-row read until released, so the loading state stays on screen.
    let held: { milestoneId: string; release: () => void } | undefined;
    await page.route(/\/tickets\?/u, async (route) => {
      const milestoneId = new URL(route.request().url()).searchParams.get('milestone');
      if (held && milestoneId === held.milestoneId) {
        const gate = held;
        await new Promise<void>((resolve) => {
          gate.release = resolve;
        });
      }
      await route.fallback();
    });
    const hold = (milestoneId: string) => {
      const gate: { milestoneId: string; release: () => void } = { milestoneId, release: () => undefined };
      held = gate;
      return () => {
        held = undefined;
        gate.release();
      };
    };
    const signals = page.locator('[data-milestone-signals="true"]');
    const cardOf = (ticket: FullTicket) => signals.locator(`[data-ticket-slug="${ticket.slug}"]`);
    const heading = (title: string) => page.getByRole('heading', { name: title, exact: true });
    const inspect = async (target: { milestone: { id: string; title: string } }, phone: boolean) => {
      const settingsCard = page.locator(`[data-settings-card-id="${target.milestone.id}"]`);
      if (phone) {
        // The phone stack shows the inspected milestone over the cards; go back to choose another.
        const back = page.locator('#app-compact-navigation [data-nav-back]').first();
        await expect(async () => {
          // Sub-budget action cap (HS2-4DCFMG): each attempt is a short probe that toPass retries.
          if (await back.isVisible()) await back.click({ timeout: 2_000 });
          await settingsCard.click({ timeout: 2_000 });
          await expect(heading(target.milestone.title)).toBeVisible({ timeout: 2_000 });
        }).toPass();
      } else await settingsCard.click();
    };
    // Every plain signal item ever painted in the inspector; with every row readable there must be none.
    await page.evaluate(() => {
      const seen: string[] = [];
      (window as unknown as { __hs2F4gwjyInterim: string[] }).__hs2F4gwjyInterim = seen;
      const check = (node: Node) => {
        if (!(node instanceof Element)) return;
        for (const item of [node, ...node.querySelectorAll('*')])
          if (item.matches('[data-milestone-signals="true"] [data-milestone-ticket-slug]'))
            seen.push(item.getAttribute('data-milestone-ticket-slug') ?? '');
      };
      new MutationObserver((records) => {
        for (const record of records) record.addedNodes.forEach(check);
      }).observe(document.body, { childList: true, subtree: true });
    });
    const interim = () =>
      page.evaluate(() => (window as unknown as { __hs2F4gwjyInterim: string[] }).__hs2F4gwjyInterim);
    await inspect(alpha, false);
    await expect(cardOf(alpha.ticket)).toBeVisible();
    let first = true;
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [label, width, height] of [
        ['1440', 1440, 900],
        ['1100', 1100, 800],
        ['390', 390, 844],
        ['1440-after-390', 1440, 900],
      ] as const) {
        await test.step(`${scheme} ${label}`, async () => {
          await page.setViewportSize({ width, height });
          const phone = width < 600;
          if (phone) await expectPhoneLayoutSettled(page);
          else await expect.poll(async () => (await page.locator('#app-left-rail').boundingBox())?.x).toBe(0);
          const [from, to] = label.endsWith('390') || label === '1100' ? [beta, alpha] : [alpha, beta];
          await inspect(from, phone);
          await expect(cardOf(from.ticket)).toBeVisible();
          // First visit of a session's milestone or not, hold its read: the column keeps its title and
          // count and shows its loading status; no plain item stands in for the card.
          const release = hold(to.milestone.id);
          await inspect(to, phone);
          await expect(heading(to.milestone.title)).toBeVisible();
          const blocked = signals.locator('[data-column-id="signal-blocked"]');
          await expect(blocked.locator('.ticket-board-column__count')).toHaveText('1');
          await expect(signals.locator('[data-milestone-ticket-slug]')).toHaveCount(0);
          if (first) await expect(blocked.locator('[data-ticket-progressive-loading]')).toBeVisible();
          // A milestone inspected before shows its cached card at once while its read is held.
          else await expect(cardOf(to.ticket)).toBeVisible();
          first = false;
          await page.screenshot({ path: testInfo.outputPath(`hs2-f4gwjy-switch-${label}-${scheme}.png`) });
          release();
          await expect(cardOf(to.ticket)).toBeVisible();
          await expect(signals.locator('[data-ticket-progressive-loading]')).toHaveCount(0);
          await page.screenshot({ path: testInfo.outputPath(`hs2-f4gwjy-cards-${label}-${scheme}.png`) });
        });
      }
    }
    await test.step('rapid repeated switches', async () => {
      await page.setViewportSize({ width: 1440, height: 900 });
      await expect.poll(async () => (await page.locator('#app-left-rail').boundingBox())?.x).toBe(0);
      for (const target of [alpha, beta, alpha, beta, alpha]) await inspect(target, false);
      await expect(heading(alpha.milestone.title)).toBeVisible();
      await expect(cardOf(alpha.ticket)).toBeVisible();
      await expect(signals.locator('[data-ticket-slug]')).toHaveCount(1);
    });
    expect(await interim()).toEqual([]);
  } finally {
    await server.stop(page);
  }
});

test('a phone tap on an inspector card reaches the ticket actions through the reader (HS2-NVS12M)', async ({
  browser,
  browserName,
}, testInfo) => {
  test.setTimeout(180_000);
  // iOS Safari fires no contextmenu on long-press, so the maintainer chose the reader as the touch
  // route to a card's actions (docs/ui-design-philosophy.md, HS2-NVS12M). Tap, never right-click.
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, hasTouch: true });
  const page = await context.newPage();
  const server = await realTicketServer();
  const checkout = `/checkouts/${server.checkoutId}`;
  try {
    const { milestone } = await server.request<MilestoneWrite>(`${checkout}/milestones`, 'POST', {
      title: 'Touch Release',
    });
    const blocker = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', { title: 'Sign the installer' });
    const blocked = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
      title: 'Publish the release notes',
      milestone: milestone.id,
      priority: 'high',
      blocked_by: [blocker.id],
    });
    await connectProject(page, browserName, server);
    // Enter Milestones where its rail entry is shown, then narrow to the phone layout, as the other
    // inspector-card tests do; at 390 px the inspector opens from the milestone card.
    await openMilestoneSettings(page, { tap: true });
    const milestoneCard = page.locator(`[data-settings-card-id="${milestone.id}"]`);
    await milestoneCard.tap();
    await page.setViewportSize({ width: 390, height: 844 });
    const card = page
      .getByRole('listbox', { name: 'Blocked Tickets' })
      .getByRole('option', { name: `${blocked.slug}: ${blocked.title}` });
    if (!(await card.isVisible())) await milestoneCard.tap();
    await expect(card).toBeVisible();
    // No card-level "…" button: the route is the reader (maintainer choice, HS2-NVS12M).
    await expect(card.getByRole('button', { name: /actions/i })).toHaveCount(0);
    await card.tap();
    const reader = page.locator(
      '#app-compact-navigation [data-nav-key^="reader:"][data-nav-active="true"]:not([data-nav-exiting]):not([data-nav-chrome-copy])',
    );
    await expect(reader).toBeVisible();
    await expect(reader.getByText(blocked.title).first()).toBeVisible();
    // The reader offers the card menu's single-ticket actions as its own controls: the status field
    // and the Category and Priority selects.
    const statusField = reader.locator('.ticket-info-panel__status-field');
    await statusField.scrollIntoViewIfNeeded();
    await expect(statusField.getByRole('heading', { name: 'Status' })).toBeVisible();
    for (const name of ['Category', 'Priority']) {
      const control = reader.getByRole('combobox', { name });
      await control.scrollIntoViewIfNeeded();
      await expect(control).toBeVisible();
      await expect(control).toBeEnabled();
    }
    await page.screenshot({ path: testInfo.outputPath(`hs2-nvs12m-reader-390-${browserName}.png`) });
    await page.locator('#app-compact-navigation [data-nav-back]').first().tap();
    await expect(reader).toHaveCount(0);
    await expect(card).toHaveAttribute('aria-selected', 'false');
  } finally {
    await server.stop(page);
    await context.close();
  }
});

test('offers the ticket context menu on inspector cards for that ticket alone (HS2-9WXBGF)', async ({
  page,
  browserName,
}, testInfo) => {
  test.setTimeout(180_000);
  const server = await realTicketServer();
  const checkout = `/checkouts/${server.checkoutId}`;
  try {
    const { milestone } = await server.request<MilestoneWrite>(`${checkout}/milestones`, 'POST', {
      title: 'Menu Release',
    });
    const blocker = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
      title: 'Sign the installer',
      priority: 'default',
    });
    const blocked = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
      title: 'Publish the release notes',
      milestone: milestone.id,
      priority: 'high',
      blocked_by: [blocker.id],
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await connectProject(page, browserName, server);
    // A different ticket is selected in the list; the inspector's menu must not act on it.
    const blockerRow = page.locator(`[data-component="summary-row"][data-ticket-slug="${blocker.slug}"]`);
    await blockerRow.click();
    await expect(blockerRow).toHaveAttribute('data-selected', 'true');
    await openMilestoneSettings(page);
    const milestoneCard = page.locator(`[data-settings-card-id="${milestone.id}"]`);
    await milestoneCard.click();
    const card = page
      .getByRole('listbox', { name: 'Blocked Tickets' })
      .getByRole('option', { name: `${blocked.slug}: ${blocked.title}` });
    const menu = page.locator('[data-context-menu="ticket"]');
    const menuList = menu.getByRole('menu', { name: 'Ticket Actions' });
    await expect(card.locator('.ticket-list-row__priority')).toHaveAttribute('aria-label', 'high priority');
    const priorityOf = async (id: string) => (await server.request<FullTicket>(`/tickets/${id}`)).priority;
    // Each step picks a display priority; the source stores its wire value.
    for (const [label, width, height, value, shown] of [
      ['1440', 1440, 900, 'low', 'low'],
      ['390', 390, 844, 'highest', 'urgent'],
      ['1440-after-390', 1440, 900, 'default', 'default'],
    ] as const) {
      await test.step(label, async () => {
        await page.setViewportSize({ width, height });
        if (width < 600) {
          // HS2-N9Z0HR: right after the resize the desktop inspector can still be laid out, so a
          // one-shot visibility check skipped the tap and the phone stack then showed the list. Wait
          // for the settled phone layout, then tap while the card is hidden (HS2-R2XQ47).
          await expectPhoneLayoutSettled(page);
          await expect(async () => {
            // Sub-budget action cap (HS2-4DCFMG): bounds one toPass attempt so a tap the stack
            // replaced is retried instead of waiting out the test budget (HS2-N9Z0HR).
            if (!(await card.isVisible())) await milestoneCard.click({ timeout: 2_000 });
            await expect(card).toBeVisible({ timeout: 2_000 });
          }).toPass();
        } else if (!(await card.isVisible())) await milestoneCard.click();
        await expect(card).toBeVisible();
        await card.click({ button: 'right' });
        await expect(menuList).toBeVisible();
        // The card's own ticket: no Up Next, Duplicate disabled with its reason, the rest enabled.
        await expect(menu.getByRole('menuitem', { name: /Up Next/ })).toHaveCount(0);
        await expect(menu.getByRole('menuitem', { name: 'Duplicate ticket' })).toBeDisabled();
        await expect(menu.getByRole('menuitem', { name: 'Archive ticket' })).toBeEnabled();
        await page.screenshot({ path: testInfo.outputPath(`milestone-card-menu-${label}.png`) });
        await menu.locator('.kui-popup-menu__item', { hasText: 'Change priority' }).hover();
        await menu.locator(`[data-context-field="priority"][data-context-value="${shown}"]`).click();
        await expect(menuList).toHaveCount(0);
        await expect.poll(() => priorityOf(blocked.id)).toBe(value);
        expect(await priorityOf(blocker.id)).toBe('default');
        // The card shows the change once the milestone refreshes its members.
        await expect(card.locator('.ticket-list-row__priority')).toHaveAttribute('aria-label', `${shown} priority`);
      });
    }
    // A keyboard-invoked menu (the context-menu key) arrives without pointer coordinates and opens at
    // the card; headless browsers do not synthesize it from a key press, so dispatch that event.
    await card.focus();
    await card.dispatchEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 0, clientY: 0 });
    await expect(menuList).toBeVisible();
    await menu.getByRole('menuitem', { name: 'Open ticket' }).click();
    const reader = page.locator('dialog[data-reader-active="true"]');
    await expect(reader).toBeVisible();
    await expect(reader.getByText(blocked.title).first()).toBeVisible();
    await reader.getByRole('button', { name: 'Close Ticket Reader' }).click();
    // The list selection was never touched.
    await page.getByLabel('List View').click();
    await expect(blockerRow).toHaveAttribute('data-selected', 'true');
  } finally {
    await server.stop(page);
  }
});

/** The board's horizontal geometry: each column's leading edge from the track's, and the scroll offset. */
async function signalTrack(board: ReturnType<Page['locator']>) {
  return board.locator('[data-component="column-track"]').evaluate((track) => ({
    scrollLeft: Math.round(track.scrollLeft),
    width: track.getBoundingClientRect().width,
    insets: [...track.querySelectorAll('[data-component="ticket-board-column"]')].map((column) =>
      Math.round(column.getBoundingClientRect().left - track.getBoundingClientRect().left),
    ),
    widths: [...track.querySelectorAll('[data-component="ticket-board-column"]')].map(
      (column) => column.getBoundingClientRect().width,
    ),
  }));
}

/** A partial horizontal wheel past half a column snaps the next column flush with the track's edge. */
async function swipeSignalColumns(page: Page, board: ReturnType<Page['locator']>) {
  const track = board.locator('[data-component="column-track"]');
  const { widths } = await signalTrack(board);
  const inset = async (index: number) => (await signalTrack(board)).insets[index];
  await track.hover();
  await page.mouse.wheel(Math.round(widths[0] * 0.7), 0);
  await expect.poll(() => inset(1), { timeout: 5_000 }).toBe(0);
  await page.mouse.wheel(Math.round(widths[0] * 0.7), 0);
  await expect.poll(() => inset(2), { timeout: 5_000 }).toBeLessThanOrEqual(24);
  // A short wheel back settles on the previous column start again, and a long one on the first.
  await page.mouse.wheel(-Math.round(widths[0] * 0.8), 0);
  await expect.poll(() => inset(1), { timeout: 5_000 }).toBe(0);
  await page.mouse.wheel(-Math.round(widths[0] * 1.5), 0);
  await expect.poll(async () => (await signalTrack(board)).scrollLeft, { timeout: 5_000 }).toBe(0);
  await expect.poll(() => inset(0), { timeout: 5_000 }).toBe(0);
}

test('shows milestone signals as swipeable columns on the inspector surface (HS2-MSQQVP)', async ({
  page,
  browserName,
}, testInfo) => {
  test.setTimeout(300_000);
  const server = await realTicketServer();
  const checkout = `/checkouts/${server.checkoutId}`;
  try {
    // Past due, so every open member is also At Risk (overdue); members without details Need Answers.
    const { milestone } = await server.request<MilestoneWrite>(`${checkout}/milestones`, 'POST', {
      title: 'Column Release',
      due_on: day(-2),
    });
    const blocker = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
      title: 'Sign the installer',
      details: 'Synthetic blocker outside the milestone.',
    });
    const blocked = await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
      title: 'Publish the release notes',
      details: 'Synthetic blocked member.',
      milestone: milestone.id,
      blocked_by: [blocker.id],
    });
    const questions: FullTicket[] = [];
    for (let index = 1; index <= 6; index += 1)
      questions.push(
        await server.request<FullTicket>(`${checkout}/tickets`, 'POST', {
          title: `Answer launch question ${index}`,
          milestone: milestone.id,
        }),
      );
    await page.setViewportSize({ width: 1440, height: 900 });
    await connectProject(page, browserName, server);
    await openMilestoneSettings(page);
    const milestoneCard = page.locator(`[data-settings-card-id="${milestone.id}"]`);
    await milestoneCard.click();
    const heading = page.getByRole('heading', { name: milestone.title, exact: true });
    const board = page.getByRole('group', { name: 'Milestone Signals' });
    const column = (id: string) => board.locator(`[data-column-id="signal-${id}"]`);
    const count = (id: string) => column(id).locator('.ticket-board-column__count');
    const card = (ticket: FullTicket) => board.getByRole('option', { name: `${ticket.slug}: ${ticket.title}` }).first();
    const dialogReader = page.locator('dialog[data-reader-active="true"]');
    const phoneReader = page.locator(
      '#app-compact-navigation [data-nav-key^="reader:"][data-nav-active="true"]:not([data-nav-exiting]):not([data-nav-chrome-copy])',
    );

    const verify = async (label: string, scheme: string, phone: boolean) => {
      await expect(board).toBeVisible();
      // One column per category in order, each headed by its title and count only.
      await expect(board.locator('[data-component="ticket-board-column"]')).toHaveCount(3);
      await expect(board).toHaveAttribute('data-layout', 'paged');
      for (const [id, title, total] of [
        ['blocked', 'Blocked', 1],
        ['at-risk', 'At Risk', 7],
        ['needs-answers', 'Needs Answers', 6],
      ] as const) {
        await expect(column(id).locator('.ticket-board-column__title')).toHaveText(title);
        await expect(count(id)).toHaveText(String(total));
        await expect(column(id).getByRole('option')).toHaveCount(total);
      }
      await expect(board.getByRole('button', { name: /Select all/ })).toHaveCount(0);
      // No sunken panel: the columns sit on the inspector's own surface.
      await expect(page.locator('.kui-sunken-panel', { has: board })).toHaveCount(0);
      await expect(board).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
      await expect(card(blocked).locator('[data-context-line-part="state"]')).toContainText(
        'Waiting on 1 unfinished ticket',
      );
      // One column nearly fills the inspector while the next one peeks in.
      const geometry = await signalTrack(board);
      expect(geometry.widths[0]).toBeGreaterThan(geometry.width * 0.8);
      expect(geometry.widths[0]).toBeLessThan(geometry.width);
      expect(geometry.insets[1]).toBeLessThan(geometry.width);

      // The whole inspector scrolls: columns are as tall as their cards, and the milestone header
      // scrolls away with them.
      const columnsScroll = await board
        .locator('.ticket-board-column__tickets')
        .evaluateAll((scrollers) => scrollers.map((scroller) => scroller.scrollHeight - scroller.clientHeight));
      expect(columnsScroll.every((overflow) => overflow <= 1)).toBe(true);
      const scrolled = await board.evaluate((element) => {
        let owner = element.parentElement;
        while (
          owner &&
          !(owner.scrollHeight > owner.clientHeight + 1 && /auto|scroll/.test(getComputedStyle(owner).overflowY))
        )
          owner = owner.parentElement;
        if (!owner) return undefined;
        owner.scrollTop = owner.scrollHeight;
        return { top: owner.getBoundingClientRect().top, scrollTop: owner.scrollTop };
      });
      expect(scrolled?.scrollTop).toBeGreaterThan(0);
      await expect.poll(async () => (await heading.boundingBox())?.y ?? 0).toBeLessThan(scrolled?.top ?? 0);
      await expect(column('at-risk').getByRole('option').last()).toBeInViewport();
      await waitForSettledMotion(page);
      await page.screenshot({ path: testInfo.outputPath(`hs2-msqqvp-${label}-${scheme}-scrolled.png`) });
      await heading.scrollIntoViewIfNeeded();
      await expect(heading).toBeInViewport();
      await waitForSettledMotion(page);
      await page.screenshot({ path: testInfo.outputPath(`hs2-msqqvp-${label}-${scheme}.png`) });

      await swipeSignalColumns(page, board);
      // Swipe to the At Risk column, capture it, and open one of its cards in the reader.
      await board.locator('[data-component="column-track"]').evaluate((track) => {
        track.scrollTo({
          left:
            track.querySelectorAll('[data-component="ticket-board-column"]')[1].getBoundingClientRect().left -
            track.getBoundingClientRect().left +
            track.scrollLeft,
          behavior: 'instant',
        });
      });
      await expect.poll(async () => (await signalTrack(board)).insets[1]).toBe(0);
      await waitForSettledMotion(page);
      await page.screenshot({ path: testInfo.outputPath(`hs2-msqqvp-${label}-${scheme}-at-risk.png`) });
      await card(questions[0]).scrollIntoViewIfNeeded();
      await card(questions[0]).click();
      const reader = phone ? phoneReader : dialogReader;
      await expect(reader).toBeVisible();
      await expect(reader.getByText(questions[0].title).first()).toBeVisible();
      if (phone) {
        await page.locator('#app-compact-navigation [data-nav-back]').first().click();
        await expect(phoneReader).toHaveCount(0);
      } else {
        await dialogReader.getByRole('button', { name: 'Close Ticket Reader' }).click();
        await expect(dialogReader).toHaveCount(0);
      }
      await expect(card(questions[0])).toHaveAttribute('aria-selected', 'false');
      await board.locator('[data-component="column-track"]').evaluate((track) => {
        track.scrollTo({ left: 0, behavior: 'instant' });
      });
    };

    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [label, width, height] of [
        ['1440', 1440, 900],
        ['1100', 1100, 800],
        ['390', 390, 844],
        ['1440-after-390', 1440, 900],
      ] as const) {
        await test.step(`${scheme} ${label}`, async () => {
          await page.setViewportSize({ width, height });
          const phone = width < 600;
          if (phone) {
            // As the other inspector specs do: wait until the phone layout has settled (HS2-N9Z0HR:
            // WebKit closes the desktop inspector after the resize returns), then open the inspector
            // from the milestone card, retrying a tap the stack replaced (HS2-R2XQ47).
            await expectPhoneLayoutSettled(page);
            await expect(async () => {
              // Sub-budget action cap (HS2-4DCFMG): bounds one toPass attempt so a replaced tap retries.
              if (!(await board.isVisible())) await milestoneCard.click({ timeout: 2_000 });
              await expect(board).toBeVisible({ timeout: 2_000 });
            }).toPass();
          } else await expect.poll(async () => (await page.locator('#app-left-rail').boundingBox())?.x).toBe(0);
          await verify(label, scheme, phone);
        });
      }
    }
  } finally {
    await server.stop(page);
  }
});

test('ends a signal column with plain items for tickets whose rows were not read (HS2-MSQQVP)', async ({
  page,
}, testInfo) => {
  for (const [label, width] of [
    ['wide', 1440],
    ['narrow', 390],
  ] as const) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=milestone-inspector');
    const example = page.getByRole('region', { name: 'Signal Columns' });
    const board = example.getByRole('group', { name: 'Milestone Signals' });
    const blocked = board.locator('[data-column-id="signal-blocked"]');
    await expect(board.locator('[data-component="ticket-board-column"]')).toHaveCount(3);
    // Blocked counts its card and the unread ticket; the unread one is a plain item after the card,
    // outside the column's listbox.
    await expect(blocked.locator('.ticket-board-column__count')).toHaveText('2');
    await expect(blocked.getByRole('option')).toHaveCount(1);
    const plain = blocked.locator('[data-milestone-ticket-slug="LP-5"]');
    await expect(plain).toContainText('Archive the beta feedback board');
    await expect(plain).toContainText('Waiting on 1 unfinished ticket');
    await expect(blocked.getByRole('listbox').locator('[data-milestone-ticket-slug]')).toHaveCount(0);
    // The unread ticket is counted, not shown as a ticket still loading.
    await expect(board.locator('[data-ticket-progressive-loading]')).toHaveCount(0);
    const [cardBottom, plainTop] = await Promise.all([blocked.getByRole('option').boundingBox(), plain.boundingBox()]);
    expect(plainTop!.y).toBeGreaterThan(cardBottom!.y + cardBottom!.height - 1);
    await expect(board.locator('[data-column-id="signal-at-risk"] .ticket-board-column__count')).toHaveText('2');
    await expect(board.locator('[data-column-id="signal-needs-answers"] .ticket-board-column__count')).toHaveText('1');
    await swipeSignalColumns(page, board);
    // While the member rows load no signal paints as a plain item; the column counts it and shows
    // its loading status until the card arrives (HS2-F4GWJY).
    const loading = page.getByRole('region', { name: 'Member Rows Loading' });
    await expect(loading.getByRole('option')).toHaveCount(0);
    await expect(loading.locator('[data-milestone-ticket-slug]')).toHaveCount(0);
    await expect(loading.locator('[data-ticket-progressive-loading]')).toBeVisible();
    await expect(loading.locator('.ticket-board-column__count')).toHaveText('1');
    await example.scrollIntoViewIfNeeded();
    await waitForSettledMotion(page);
    await example.screenshot({ path: testInfo.outputPath(`hs2-msqqvp-demo-${label}.png`) });
  }
});
