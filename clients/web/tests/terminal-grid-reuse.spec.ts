import { expect, type Page, test } from '@playwright/test';

import { gridSockets, openGridWorkspace } from './terminal-grid-fixture';

// HS2-AMNNBR / HS2-TBQQ00: switching from a project's terminal grid into the workspace grid, and
// toggling the workspace grid's full screen, reuses the mounted terminals instead of recreating them.
const TERMINALS = ['one', 'two', 'three', 'four', 'five', 'six'].map((name) => `demo-${name}`);

/** Tags each mounted xterm so a later step can tell a reused emulator from a recreated one. */
function tagTerminals(page: Page) {
  return page.evaluate(() => {
    const tags: Record<string, string> = {};
    for (const xterm of document.querySelectorAll<HTMLElement>('[data-component="terminal-viewport"] .xterm')) {
      const viewport = xterm.closest<HTMLElement>('[data-component="terminal-viewport"]');
      if (!viewport?.dataset.terminalId) continue;
      xterm.dataset.reuseTag ??= `${viewport.dataset.terminalId}:${Math.random()}`;
      tags[viewport.dataset.terminalId] = xterm.dataset.reuseTag;
    }
    return tags;
  });
}
const socketCount = async (page: Page) => (await gridSockets(page)).length;

async function settledGrid(page: Page, region: string) {
  const viewports = page
    .getByRole('region', { name: region })
    .locator('[data-component="terminal-viewport"][data-display-mode="scaled-preview"]');
  await expect(viewports).toHaveCount(6);
  await expect(viewports.and(page.locator('[data-geometry-ready="true"]'))).toHaveCount(6);
  for (const id of TERMINALS)
    await expect(viewports.and(page.locator(`[data-terminal-id="${id}"]`))).toContainText(`output of ${id}`);
}

test('project grid -> workspace grid -> full screen -> exit -> project grid reuses every terminal', async ({
  page,
}) => {
  await openGridWorkspace(page, TERMINALS);
  const drawer = page.locator('[data-component="terminal-drawer"]');
  await expect(drawer).toHaveAttribute('data-mode', 'grid');
  // Maximize the drawer so all six tiles are in view and mount.
  await page.getByRole('button', { name: 'Project Grid' }).dblclick();
  await settledGrid(page, 'demo Terminal Drawer');
  const tags = await tagTerminals(page),
    sockets = await socketCount(page);
  expect(Object.keys(tags)).toHaveLength(6);
  expect(sockets).toBeGreaterThanOrEqual(6);
  const timings: Record<string, number> = {};
  const step = async (name: string, action: () => Promise<void>, region: string) => {
    const started = Date.now();
    await action();
    await settledGrid(page, region);
    timings[name] = Date.now() - started;
    expect(await tagTerminals(page), name).toEqual(tags);
    expect(await socketCount(page), name).toBe(sockets);
  };
  await step(
    'workspace grid',
    () => page.getByRole('button', { name: 'Workspace Grid' }).first().click(),
    'Workspace Grid',
  );
  await step(
    'full screen',
    () => page.getByRole('button', { name: 'Enter workspace grid full screen' }).click(),
    'Workspace Grid',
  );
  await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute('data-grid-fullscreen', 'true');
  await page.screenshot({ path: 'target/visual-captures/hs2-tbqq00-fullscreen-reused.png' });
  await step(
    'exit full screen',
    () => page.getByRole('button', { name: 'Exit workspace grid full screen' }).click(),
    'Workspace Grid',
  );
  await page.screenshot({ path: 'target/visual-captures/hs2-amnnbr-workspace-grid-reused.png' });
  await step('project grid', () => page.getByRole('tab', { name: /demo/ }).click(), 'demo Terminal Drawer');
  test.info().annotations.push({ type: 'grid-switch-ms', description: JSON.stringify(timings) });
  console.log('grid switch timings (ms)', JSON.stringify(timings));
});
