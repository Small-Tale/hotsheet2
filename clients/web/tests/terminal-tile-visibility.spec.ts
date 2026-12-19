import { expect, type Page, test } from '@playwright/test';

import { defined } from '../src/test-defined';
import { gridSockets, openGridWorkspace } from './terminal-grid-fixture';

// HS2-3Z0TNH: the Terminal dashboard keeps one I/O socket per visible tile. A tile scrolled out of the
// Workspace Grid detaches its socket and keeps its emulator; scrolling back reattaches it once.
const TERMINALS = Array.from({ length: 24 }, (_, index) => `demo-${String(index + 1).padStart(2, '0')}`);
const first = defined(TERMINALS[0]),
  last = TERMINALS.at(-1)!;

const openSockets = async (page: Page, id: string) =>
  (await gridSockets(page)).filter((socket) => socket.url.includes(`/terminals/${id}/`) && socket.readyState === 1)
    .length;
const attaches = async (page: Page, id: string) =>
  (await gridSockets(page)).filter((socket) => socket.url.includes(`/terminals/${id}/`)).length;

for (const viewport of [
  { width: 1440, height: 900 },
  { width: 390, height: 844 },
])
  test(`a Workspace Grid tile detaches offscreen and reattaches its kept emulator at ${String(viewport.width)}px`, async ({
    page,
  }) => {
    await openGridWorkspace(page, TERMINALS, viewport);
    await page.getByRole('button', { name: 'Workspace Grid' }).first().click();
    const grid = page.getByRole('region', { name: 'Workspace Grid' }),
      placeholder = (id: string) =>
        `[data-component="terminal-viewport"][data-mount-policy="visible-progressive"][data-terminal-id="${id}"]`,
      viewportOf = (id: string) => grid.locator(placeholder(id)),
      tileOf = (id: string) =>
        grid.locator('[data-component="terminal-tile"]').filter({ has: page.locator(placeholder(id)) });
    await expect(viewportOf(first)).toContainText(`output of ${first}`);
    await expect.poll(() => openSockets(page, first)).toBe(1);
    // The last tile starts below the fold: it never attaches while out of view.
    expect(await attaches(page, last)).toBe(0);
    const tag = await viewportOf(first)
      .locator('.xterm')
      .first()
      .evaluate((xterm) => (xterm.dataset.reuseTag = String(Math.random())));

    await tileOf(last).scrollIntoViewIfNeeded();
    await expect(viewportOf(last)).toContainText(`output of ${last}`);
    await expect.poll(() => openSockets(page, last)).toBe(1);
    // The first tile left the page: its socket closed, its emulator stayed.
    await expect.poll(() => openSockets(page, first)).toBe(0);
    const firstLive = tileOf(first).locator('[data-offscreen="true"]');
    await expect(firstLive).toHaveCount(1);
    // Every open socket belongs to a tile on the page.
    const open = (await gridSockets(page)).filter((socket) => socket.readyState === 1).length;
    expect(open).toBeLessThan(TERMINALS.length);
    await page.screenshot({ path: `target/visual-captures/hs2-3z0tnh-grid-scrolled-${String(viewport.width)}.png` });

    const before = await attaches(page, first);
    await tileOf(first).scrollIntoViewIfNeeded();
    await expect.poll(() => openSockets(page, first)).toBe(1);
    expect(await attaches(page, first), 'one fresh attach on return').toBe(before + 1);
    await expect(tileOf(first).locator('[data-offscreen="true"]')).toHaveCount(0);
    await expect(viewportOf(first).locator('.xterm').first()).toHaveAttribute('data-reuse-tag', tag);
    await expect(viewportOf(first)).toContainText(`output of ${first}`);
    await expect.poll(() => openSockets(page, last)).toBe(0);
    await page.screenshot({ path: `target/visual-captures/hs2-3z0tnh-grid-returned-${String(viewport.width)}.png` });
  });
