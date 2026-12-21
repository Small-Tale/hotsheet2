import { expect, type Locator, test } from '@playwright/test';

import type { FullTicket } from '../src/api';
import { activateKeepingFocus } from './engine-input';
import { mockLayeredProjects } from './layered-projects-fixture';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

// HS2-1NBJZH: compare the actual painted list/column surfaces with a private real server. HS2-BZQ5V6
// adds a ticket an AI created for a person, which must paint like a person's ticket.
test('quietly paints ordinary AI ticket surfaces without dimming content', async ({ page }, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const create = (title: string, actor?: { role: string; id?: string }, onBehalfOf?: 'human') =>
      server.request<FullTicket>('/tickets', 'POST', {
        title,
        category: 'task',
        tags: ['synthetic'],
        actor,
        on_behalf_of: onBehalfOf,
      });
    const ai = await create('Synthetic agent request', { role: 'ai', id: 'claude-fixture' });
    const human = await create('Synthetic person request', { role: 'human' });
    const unknown = await create('Synthetic legacy request');
    // HS2-BZQ5V6: an AI created this one because a person asked; it paints like the person's ticket.
    const forHuman = await create('Synthetic requested in chat', { role: 'ai', id: 'claude-fixture' }, 'human');
    expect(forHuman.created_by).toEqual({ role: 'ai', id: 'claude-fixture', on_behalf_of: 'human' });
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'synthetic', stores: [server.store], apiPath },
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
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);

    // HS2-RK20BH: a resize can re-render the row after the locator resolves it. A detached node has
    // no computed background, and the canvas then paints its default opaque black (alpha 255), so a
    // reading is only taken from a connected node; the locator re-resolves until it has one.
    const surfaceAlpha = async (row: Locator) => {
      let alpha: number | null = null;
      await expect
        .poll(async () => {
          alpha = await row.locator('[data-component="summary-row"]').evaluate((node) => {
            if (!node.isConnected) return null;
            const canvas = document.createElement('canvas');
            canvas.width = canvas.height = 1;
            const context = canvas.getContext('2d')!;
            context.fillStyle = getComputedStyle(node).backgroundColor;
            context.fillRect(0, 0, 1, 1);
            return context.getImageData(0, 0, 1, 1).data[3] ?? null;
          });
          return alpha;
        })
        .not.toBeNull();
      return alpha;
    };
    for (const presentation of ['list', 'column'] as const) {
      if (presentation === 'column') await page.getByLabel('Columns View').click();
      const view = page.locator(
        presentation === 'list' ? '[data-component="ticket-list"]' : '[data-component="ticket-board"]',
      );
      const row = (slug: string) =>
        view.locator(`[data-component="ticket-list-row-container"]:has([data-ticket-slug="${slug}"])`);
      await expect(row(ai.slug)).toBeVisible();
      for (const theme of ['light', 'dark'] as const) {
        await page.emulateMedia({ colorScheme: theme });
        for (const [index, width] of [1440, 900, 390, 1440].entries()) {
          await page.setViewportSize({ width, height: 900 });
          const agent = row(ai.slug);
          await expect(agent).toBeVisible();
          await expect(agent).toHaveAttribute('data-row-quiet-ai-surface', 'true');
          await expect(row(human.slug)).toHaveAttribute('data-row-quiet-ai-surface', 'false');
          await expect(row(unknown.slug)).toHaveAttribute('data-row-quiet-ai-surface', 'false');
          await expect(row(forHuman.slug)).toHaveAttribute('data-row-quiet-ai-surface', 'false');
          await expect(row(forHuman.slug).locator('strong.ticket-list-row__title')).toHaveCount(1);
          await expect(row(forHuman.slug).getByRole('img', { name: /Created by AI/u })).toHaveCount(0);
          expect(await surfaceAlpha(agent)).toBeGreaterThanOrEqual(126);
          expect(await surfaceAlpha(agent)).toBeLessThanOrEqual(129);
          expect(await surfaceAlpha(row(human.slug))).toBe(255);
          expect(await surfaceAlpha(row(unknown.slug))).toBe(255);
          expect(await surfaceAlpha(row(forHuman.slug))).toBe(255);
          expect(
            await agent.locator('.ticket-list-row__title').evaluate((node) => getComputedStyle(node).opacity),
          ).toBe('1');
          await page.screenshot({
            path: testInfo.outputPath(`hs2-1nbjzh-${presentation}-${theme}-${index}-${width}.png`),
            animations: 'disabled',
          });
        }
      }
    }
    const selectedAi = page
      .locator('[data-component="ticket-board"]')
      .locator(`[data-component="ticket-list-row-container"]:has([data-ticket-slug="${ai.slug}"])`);
    await selectedAi.click();
    await expect(selectedAi).toHaveAttribute('data-row-quiet-ai-surface', 'false');
    expect(await surfaceAlpha(selectedAi)).toBe(255);
    // HS2-BZQ5V6: the inspector's history still says honestly who created the requested ticket.
    await page
      .locator('[data-component="ticket-board"]')
      .locator(`[data-component="ticket-list-row-container"]:has([data-ticket-slug="${forHuman.slug}"])`)
      .click();
    const inspector = page.locator('#app-right-rail');
    await expect(inspector).toContainText('Synthetic requested in chat');
    await inspector.getByRole('tab', { name: 'Timeline' }).click();
    const timeline = inspector.locator('[data-component="ticket-timeline"]');
    await expect(timeline).toContainText('Created by AI (Claude) for you');
    for (const theme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: theme });
      await page.screenshot({ path: testInfo.outputPath(`hs2-bzq5v6-timeline-${theme}.png`), animations: 'disabled' });
    }
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

// HS2-D7QM9D: the wide Create ticket modal once showed the inspector's empty-state text through its
// right side. The panel is opaque and above the backdrop; the text came from captures taken while the
// panel's shadow-root fade-in was still running, which `document.getAnimations()` does not report.
test('captures the wide Create ticket modal opaque over the inspector once its fade-in settles (HS2-D7QM9D)', async ({
  page,
}) => {
  await mockLayeredProjects(page);
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/');
  await openMockedProject(page);
  const empty = page.getByText('Select a ticket to see and edit its details');
  await expect(empty).toBeVisible();
  await page
    .getByRole('button', { name: /New ticket/ })
    .first()
    .click();
  const host = page.locator('[data-dialog-component="quick-ticket-composer"]');
  await expect(page.getByRole('dialog', { name: 'Create ticket' })).toBeVisible();
  const panel = () =>
    host.evaluate((node) => {
      const dialog = node as HTMLDialogElement,
        style = getComputedStyle(dialog),
        canvas = document.createElement('canvas');
      canvas.width = canvas.height = 1;
      const context = canvas.getContext('2d')!;
      context.fillStyle = style.backgroundColor;
      context.fillRect(0, 0, 1, 1);
      const box = dialog.getBoundingClientRect();
      return {
        opacity: style.opacity,
        alpha: context.getImageData(0, 0, 1, 1).data[3],
        right: box.right,
        animating: dialog.getAnimations().some((animation) => animation.playState === 'running'),
      };
    });
  // HS2-CR912H: the Kerf DialogSurface panel in both color schemes, wide to narrow and back.
  for (const scheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    for (const [label, width] of [
      ['wide', 1280],
      ['medium', 900],
      ['narrow', 390],
      ['wide-again', 1280],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      await waitForSettledMotion(page);
      const settled = await panel();
      // The shared settle wait sees the fade-in: the panel is fully opaque when captured.
      expect(settled).toMatchObject({ opacity: '1', alpha: 255, animating: false });
      // The panel keeps a 16px viewport gutter and never exceeds its 928px preferred width.
      const box = (await host.boundingBox())!;
      expect(box.x).toBeGreaterThanOrEqual(15.5);
      expect(box.x + box.width).toBeLessThanOrEqual(width - 15.5);
      expect(box.width).toBeLessThanOrEqual(928.5);
      expect(await host.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
      if (width === 1280) {
        // The wide panel overlaps the inspector's empty state, which it hides rather than shows through.
        const text = (await empty.boundingBox())!;
        expect(settled.right).toBeGreaterThan(text.x);
      }
      const name =
        scheme === 'light'
          ? `hs2-d7qm9d-create-ticket-${label}-${String(width)}`
          : `hs2-cr912h-create-ticket-dark-${label}-${String(width)}`;
      await page.screenshot({ path: `target/visual-captures/${name}.png` });
    }
  }
  await page.emulateMedia({ colorScheme: 'light' });
});

// HS2-CR912H: Kerf DialogSurface close requests. Escape keeps the draft on screen through the exit
// motion, then resets it and returns focus to the launcher; Minimize keeps the draft.
test('closes the Kerf DialogSurface composer by Escape or Cancel and resets its draft only after closing (HS2-CR912H)', async ({
  page,
  browserName,
}) => {
  await mockLayeredProjects(page);
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/');
  await openMockedProject(page);
  const launcher = page.getByRole('button', { name: /New ticket/ }).first(),
    dialog = page.getByRole('dialog', { name: 'Create ticket' }),
    title = dialog.getByRole('textbox', { name: 'Ticket Title' });
  await activateKeepingFocus(launcher, browserName);
  await expect(dialog).toBeVisible();
  await expect(dialog).toHaveJSProperty('open', true);
  expect(await dialog.evaluate((node) => node.matches(':modal')), 'modal').toBe(true);
  await expect(title).toBeFocused();
  await title.fill('A draft to dismiss');
  // Record whether the form was still there, with its draft, when the native dialog closed: a window
  // capture listener runs before the app's own close handler resets the draft.
  await dialog.evaluate((node) => {
    const recordClose = (event: Event) => {
      if (event.target !== node || node.hasAttribute('open')) return;
      (window as typeof window & { __formAtClose?: boolean }).__formAtClose =
        node.querySelector<HTMLInputElement>('[name="new-ticket-title"]')?.value === 'A draft to dismiss';
      window.removeEventListener('close', recordClose, true);
    };
    window.addEventListener('close', recordClose, true);
  });
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  // HS2-WSNWMM: the dialog can be hidden before its queued native close event is delivered.
  await expect
    .poll(() => page.evaluate(() => (window as typeof window & { __formAtClose?: boolean }).__formAtClose), {
      message: 'form at close',
    })
    .toBe(true);
  await expect(page.locator('[data-dialog-component="quick-ticket-composer"] form')).toHaveCount(0);
  await expect(launcher).toBeFocused();
  await launcher.click();
  await expect(title).toHaveValue('');
  await title.fill('Cancelled draft');
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog).toBeHidden();
  await launcher.click();
  await expect(title).toHaveValue('');
  // Kerf's own Close button closes it the same way.
  await title.fill('Closed draft');
  await dialog.getByRole('button', { name: 'Close', exact: true }).click();
  await expect(dialog).toBeHidden();
  await launcher.click();
  await expect(title).toHaveValue('');
});
