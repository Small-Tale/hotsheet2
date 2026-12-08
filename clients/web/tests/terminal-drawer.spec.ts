import { expect, test } from '@playwright/test';

import { waitForSettledMotion } from './settled-motion';

test('keeps selected terminal-tab shadows inside the horizontal scrollport', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 600 });
  await page.goto('/ux-demo?component=terminal-drawer');

  const drawer = page
    .getByRole('region', { name: 'Interactive', exact: true })
    .locator('[data-component="terminal-drawer"]');
  const gridTab = drawer.getByRole('button', { name: 'Project Grid' });
  const tabs = drawer.locator('.kui-tab-bar__tabs');
  await expect(drawer.locator('[data-tab-kind="terminal"]')).toHaveCount(1);

  const shadowGutter = await tabs.evaluate((node) => {
    const scroller = node.getBoundingClientRect();
    const selected = node
      .querySelector<HTMLElement>('.kui-tab-bar-item[data-selected="true"]')!
      .getBoundingClientRect();
    return { above: selected.top - scroller.top, below: scroller.bottom - selected.bottom };
  });
  expect(shadowGutter.above).toBeGreaterThanOrEqual(2);
  expect(shadowGutter.below).toBeGreaterThanOrEqual(4);
  await tabs.screenshot({ path: 'target/visual-captures/hs2-fhqgjn-terminal-tab-shadow-after.png' });
  await drawer.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-terminal-drawer-wide.png' });

  const gridWidth = (await gridTab.boundingBox())!.width;
  await drawer.evaluate((node) => {
    node.style.width = '520px';
  });
  await drawer.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-terminal-drawer-narrow.png' });
  const overflow = await drawer.evaluate((node) => {
    const tabs = node.querySelector('.kui-tab-bar__tabs')!;
    const source = tabs.querySelector('[data-tab-kind="terminal"]')!;
    for (let index = 0; index < 8; index += 1) tabs.append(source.cloneNode(true));
    return {
      count: tabs.querySelectorAll('[data-tab-kind="terminal"]').length,
      scrollWidth: tabs.scrollWidth,
      clientWidth: tabs.clientWidth,
    };
  });
  expect(overflow.count).toBe(9);
  expect(overflow.scrollWidth).toBeGreaterThan(overflow.clientWidth);
  expect((await gridTab.boundingBox())!.width).toBeCloseTo(gridWidth, 0);
});

test('keeps the hide-drawer action at the trailing edge of the drawer toolbar (HS2-RGF5NE)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 700 });
    await page.goto('/ux-demo?component=terminal-drawer');
    const drawer = page
        .getByRole('region', { name: 'Interactive', exact: true })
        .locator('[data-component="terminal-drawer"]'),
      rail = drawer.locator('.terminal-drawer__rail'),
      hide = drawer.getByRole('button', { name: 'Hide Terminal Drawer' }),
      create = drawer.locator('[data-terminal-drawer-create]');
    await expect(hide).toBeVisible();
    const [railBox, hideBox, createBox] = await Promise.all([
      rail.boundingBox(),
      hide.boundingBox(),
      create.boundingBox(),
    ]);
    // The hide action ends at the rail's trailing edge (within its inset), not beside the tabs.
    expect(railBox!.x + railBox!.width - (hideBox!.x + hideBox!.width)).toBeLessThanOrEqual(16);
    // The create action stays adjacent to the tabs, ahead of the hide action.
    expect(createBox!.x + createBox!.width).toBeLessThan(hideBox!.x);
    await rail.screenshot({ path: test.info().outputPath(`terminal-drawer-hide-trailing-${width}.png`) });
  }
});

for (const width of [1280, 390]) {
  test(`shows busy, halted, and Hot Sheet connection states on terminal tabs at ${width}px (HS2-EV1XK3) @ci-webkit`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 700 });
    await page.goto('/ux-demo?component=terminal-drawer');
    const states = page
        .getByRole('region', { name: 'Terminal Tab States' })
        .locator('[data-component="terminal-drawer"]'),
      tab = (id: string) => states.locator(`[data-tab-kind="terminal"][data-terminal-id="${id}"]`);
    await expect(tab('connected')).toHaveAttribute('data-ai-connection', 'connected');
    await expect(tab('connected').locator('[data-lucide="plug"]')).toBeVisible();
    await expect(tab('connected').locator('.terminal-drawer__busy-dot')).toBeVisible();
    await expect(tab('connected').locator('.terminal-drawer__ai-connection title')).toHaveText(
      /connected to Hot Sheet: its permission prompts come to the app and its hotsheet-mcp tools are connected\. Last trusted hook report: SessionStart at 2026-10-05T08:00:00Z/,
    );
    // HS2-670ADP: hooks without hotsheet-mcp are not fully connected. HS2-YHQM67: their permission
    // prompts still reach Hot Sheet, so they keep the plug in the warning tone; unplug means no hooks.
    await expect(tab('mcp-missing')).toHaveAttribute('data-ai-connection', 'mcp_missing');
    await expect(tab('mcp-missing').locator('[data-lucide="plug"]')).toBeVisible();
    await expect(tab('mcp-missing').locator('.terminal-drawer__ai-connection')).toHaveAttribute(
      'aria-label',
      /^Claude is not fully connected to Hot Sheet: MCP not connected\./,
    );
    await expect(tab('missing')).toHaveAttribute('data-ai-connection', 'missing');
    await expect(tab('missing').locator('[data-lucide="unplug"]')).toBeVisible();
    await expect(tab('missing').locator('.terminal-drawer__ai-connection title')).toHaveText(/Run \/hooks in Codex/);
    await expect(tab('missing').locator('.terminal-drawer__ai-connection title')).toHaveText(
      /Run hotsheet-cli hook-diagnose inside this terminal/,
    );
    await expect(tab('halted').locator('.terminal-drawer__halt[data-lucide="triangle-alert"]')).toBeVisible();
    // HS2-G2X7RT: an orchestrator's session whose tool may be on a first-run question waits on a person.
    await expect(tab('tool-waiting').locator('.terminal-drawer__tool-waiting[data-lucide="hand"]')).toBeVisible();
    await expect(tab('tool-waiting').locator('.terminal-drawer__tool-waiting title')).toHaveText(
      'Waiting for an answer in this terminal',
    );
    // HS2-6MSJ4Q: the page holds still before measuring. The Phone Search example above once had no
    // definite height, so its drawer's terminal re-fit taller every frame; WebKit has no scroll
    // anchoring, so these tabs moved 15 px between two separate box reads and looked misaligned.
    await waitForSettledMotion(page);
    const phoneSearchHeights = await page
      .getByRole('region', { name: 'Phone Search', exact: true })
      .evaluate(async (node) => {
        const heights: number[] = [];
        for (let frame = 0; frame < 10; frame += 1) {
          heights.push(node.getBoundingClientRect().height);
          await new Promise((resolve) => requestAnimationFrame(resolve));
        }
        return heights;
      });
    expect(new Set(phoneSearchHeights).size).toBe(1);
    // The status icons sit on the tab label's center line, both read in one frame.
    for (const [id, name] of [
      ['connected', 'Connected'],
      ['missing', 'Not connected'],
      ['mcp-missing', 'MCP not connected'],
    ] as const) {
      await expect(tab(id).getByText(name, { exact: true })).toBeAttached();
      const offset = await tab(id).evaluate((node) => {
        const label = node.querySelector('.kui-tab-bar-item__name')!.getBoundingClientRect(),
          icon = node.querySelector('svg.terminal-drawer__ai-connection')!.getBoundingClientRect();
        return label.y + label.height / 2 - (icon.y + icon.height / 2);
      });
      expect(Math.abs(offset)).toBeLessThanOrEqual(1.5);
    }
    await states.screenshot({ path: test.info().outputPath(`hs2-ev1xk3-tab-states-${width}.png`) });
    await states.screenshot({ path: `target/visual-captures/hs2-9j6myj-tab-states-${width}.png` });
  });
}
