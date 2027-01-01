import { execFile } from 'node:child_process';
import { existsSync } from 'node:fs';
import { mkdir, realpath, rm, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { promisify } from 'node:util';

import { expect, type Page, test } from '@playwright/test';

import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

/**
 * HS2-NAR3Y0: the "Continue with" offer on a chat whose provider hit its limit, through a
 * real server and two synthetic spawn tools in the fixture home (no real AI tool runs). The limited
 * tool writes a typed `RESOURCE_EXHAUSTED` failure line until a marker file exists, so its chat
 * turn records a real capacity limit, the server sends `tool_capacity`, and the client reads the
 * launch availability. All data is synthetic.
 */
const execute = promisify(execFile);
const LIMITED = 'hs-limited-agent',
  BACKUP = 'hs-backup-agent';
/** HS2-99S0ME: the Drive button's tooltip while the default is limited; the server may know a reset. */
const LIMITED_TOOLTIP = /^Drive with Backup Agent\. Limited Agent is at its usage limit(?: until [^.]+)?\.$/u;

async function syntheticDriveTool(home: string, id: string, name: string, script: string, limits: boolean) {
  const plugin = join(home, 'plugins', id);
  await mkdir(plugin, { recursive: true });
  await writeFile(join(plugin, 'instructions.md'), 'Synthetic agent\n');
  await writeFile(
    join(plugin, 'manifest.toml'),
    [
      `id = "${id}"`,
      `display_name = "${name}"`,
      `product_name = "${name}"`,
      'tier = "cli-agent"',
      '[detection]',
      'binaries = ["node"]',
      '[drive]',
      'transport = "spawn"',
      `program = ${JSON.stringify(process.execPath)}`,
      `args = ["-e", ${JSON.stringify(script)}]`,
      'content = "arg"',
      'error_line = "HSLIMIT: "',
      '[instructions]',
      'target = "AGENTS.md"',
      'section = "instructions.md"',
      '[mcp]',
      'target = ".mcp.json"',
      'format = "claude-json"',
      'server_name = "hotsheet"',
      'command = "hotsheet-mcp"',
      'args = ["--path", "{store}"]',
      '[launch]',
      `program = ${JSON.stringify(process.execPath)}`,
      `args = ["-e", "setInterval(() => {}, 1000000)"]`,
      ...(limits
        ? [
            '[capacity]',
            'rate_limit_errors = "reported"',
            'usage_limit_errors = "reported"',
            'reset_times = "unknown"',
            'usage_events = "unknown"',
            'cost = "unknown"',
          ]
        : []),
      '',
    ].join('\n'),
  );
}

async function openRealProject(page: Page, server: Awaited<ReturnType<typeof realTicketServer>>) {
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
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
  await routeProjectChangeSocket(page, server, server.checkoutId);
  // The server names a chat's project by its canonical path (macOS temp roots sit under /private).
  const root = await realpath(server.root);
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({
      status: 201,
      json: { id: server.checkoutId, root, name: 'Synthetic', stores: [server.store], apiPath },
    }),
  );
  await page.goto('/');
  await openMockedProject(page);
}

test('HS2-NAR3Y0 a chat at its limit offers Continue, keeps the original, and hides it once the provider recovers', async ({
  page,
}, testInfo) => {
  test.setTimeout(240_000);
  let marker = '';
  const server = await realTicketServer({
    seed: async ({ env }) => {
      const home = env.HOTSHEET_HOME!;
      marker = join(home, 'limited-agent-recovered');
      await syntheticDriveTool(
        home,
        LIMITED,
        'Limited Agent',
        [
          `if (require('fs').existsSync(${JSON.stringify(marker)})) { process.stdout.write('Synthetic answer.'); }`,
          `else { process.stderr.write('HSLIMIT: ' + JSON.stringify({ status: 'RESOURCE_EXHAUSTED', retryable: false, short_error: 'Synthetic quota reached.' }) + '\\n'); process.exit(3); }`,
        ].join(' '),
        true,
      );
      await syntheticDriveTool(home, BACKUP, 'Backup Agent', "process.stdout.write('Backup answer.');", false);
    },
  });
  try {
    // A driven chat needs the project set up for its tool (HS2-103 MCP isolation), headless as a person would.
    for (const tool of [LIMITED, BACKUP])
      await execute(server.cli, ['-C', server.store, 'setup', tool, '--project', server.root], {
        cwd: server.root,
        env: server.env,
        timeout: 60_000,
      });
    await server.request('/ai-settings', 'PUT', { tool: LIMITED, fallback_tools: [BACKUP] });
    const availabilityReads: string[] = [];
    page.on('request', (request) => {
      if (new URL(request.url()).pathname.endsWith('/ai/launch-availability')) availabilityReads.push(request.url());
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await openRealProject(page, server);
    // HS2-99S0ME: the sidebar's Drive button walks the saved order (no provider override), so its
    // project is read once when it shows; nothing is blocked yet, so it names the default.
    const sidebar = page.locator('#app-left-rail'),
      drive = sidebar.locator('[data-action="toggle-drive"]');
    await expect.poll(() => availabilityReads.length).toBe(1);
    await expect(drive).toHaveAccessibleName('Drive with Limited Agent');
    await expect(drive).toHaveAttribute('title', 'Drive with Limited Agent');

    await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
    await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
    const drawer = page.locator('[data-component="terminal-drawer"]');
    await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
    const created = page.waitForResponse(
      (response) =>
        response.request().method() === 'POST' && new URL(response.url()).pathname.endsWith('/drive/connections'),
    );
    await drawer.locator('[data-terminal-drawer-create]').getByText('AI Chat', { exact: true }).click();
    // The chat accepts a message once the server has started it.
    expect((await created).status()).toBe(201);
    const original = drawer.getByRole('tab', { name: 'Limited Agent chat' });
    await expect(original).toHaveAttribute('aria-selected', 'true');
    const chat = drawer.locator('[data-component="ai-conversation"]');
    await chat.getByLabel('Message Limited Agent', { exact: true }).fill('Summarize the synthetic plan.');
    await chat.getByRole('button', { name: 'Send Message to Limited Agent' }).click();

    // The turn hit a typed limit: the banner offers the next available provider as a secondary action.
    const banner = chat.locator('.ai-conversation__error');
    await expect(banner).toContainText('Conversation Unavailable');
    const continueButton = banner.getByRole('button', { name: 'Continue with Backup Agent', exact: true });
    await expect(continueButton).toBeVisible();
    await expect.poll(() => availabilityReads.length).toBeGreaterThan(1);
    // HS2-99S0ME: the limit's `tool_capacity` re-read moves the Drive button to the backup the walk
    // will use, and its tooltip (the accessible description) says why.
    await expect(drive).toHaveAccessibleName('Drive with Backup Agent');
    await expect(drive).toHaveAttribute('title', LIMITED_TOOLTIP);
    await expect(drive).toHaveAccessibleDescription(LIMITED_TOOLTIP);
    // The failed chat also surfaces as a halt episode with the same offer, never acted on automatically.
    const halted = page.getByRole('dialog', { name: 'AI session halted', exact: true });
    await expect(halted).toBeVisible();
    await expect(halted.getByRole('button', { name: 'Continue with Backup Agent', exact: true })).toBeVisible();
    // Visual QA captures: wide, medium and narrow, the wide-to-narrow-to-wide transition, both schemes.
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of [1440, 900, 390, 1440].entries()) {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
        await waitForSettledMotion(page);
        await page.screenshot({ path: testInfo.outputPath(`continue-limited-${scheme}-${step}-${width}.png`) });
      }
    }
    await page.emulateMedia({ colorScheme: 'light' });
    await halted.getByRole('button', { name: 'Dismiss', exact: true }).click();
    await expect(halted).toBeHidden();
    // HS2-99S0ME: the Drive button's captures with the default at its limit, wide, medium, narrow and
    // back, both schemes, and the person's pick in both directions: a named provider never falls
    // back, so the button names it; Default walks to the backup again.
    const driveControl = sidebar.locator('[data-component="drive-control"]');
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of [1440, 900, 390, 1440].entries()) {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
        await waitForSettledMotion(page);
        await page.screenshot({ path: testInfo.outputPath(`hs2-99s0me-drive-backup-${scheme}-${step}-${width}.png`) });
        // Medium and narrow widths collapse the sidebar: open it to see the button, then close it again.
        const show = page.getByRole('button', { name: 'Show Project Sidebar' }),
          collapsed = await show.isVisible();
        if (collapsed) {
          await show.click();
          await expect(page.getByRole('button', { name: 'Hide Project Sidebar' })).toBeVisible();
          await waitForSettledMotion(page);
          await page.screenshot({
            path: testInfo.outputPath(`hs2-99s0me-drive-sidebar-${scheme}-${step}-${width}.png`),
          });
        }
        await expect(drive).toHaveAccessibleName('Drive with Backup Agent');
        await driveControl.screenshot({
          path: testInfo.outputPath(`hs2-99s0me-drive-button-${scheme}-${step}-${width}.png`),
        });
        if (collapsed) {
          await page.getByRole('button', { name: 'Hide Project Sidebar' }).click();
          await expect(show).toBeVisible();
        }
      }
    }
    await page.emulateMedia({ colorScheme: 'light' });
    const options = sidebar.getByRole('button', { name: 'Choose Drive Provider, Model, and Effort' });
    await options.click();
    await expect(sidebar.locator('[data-context-menu="drive-options"]')).toContainText(
      'Destination: New Backup Agent Drive chat',
    );
    await sidebar.locator('.kui-popup-menu__item').filter({ hasText: 'Provider' }).first().hover();
    await sidebar.locator(`[data-action="select-drive-tool"][data-value="${LIMITED}"]`).click();
    await expect(drive).toHaveAccessibleName('Drive with Limited Agent');
    await expect(drive).toHaveAttribute('title', 'Drive with Limited Agent');
    // The menu stays open after a pick (HS2-S010QF), so Default is the next pick in it.
    const menu = sidebar.locator('[data-context-menu="drive-options"]');
    await menu.locator('[data-action="select-drive-default"]').click();
    await expect(drive).toHaveAccessibleName('Drive with Backup Agent');
    await expect(drawer.getByRole('tab')).toHaveCount(1);
    // Retrying the original chat is never blocked.
    await expect(chat.getByLabel('Message Limited Agent', { exact: true })).toBeEnabled();

    // Continue opens a new chat on the backup, seeded with the transcript; the original stays.
    const turns: string[] = [];
    page.on('request', (request) => {
      if (request.method() === 'POST' && /\/drive\/connections\/[^/]+\/turns$/.test(new URL(request.url()).pathname))
        turns.push(String((request.postDataJSON() as { content?: string }).content));
    });
    await continueButton.click();
    const continued = drawer.getByRole('tab', { name: 'Backup Agent chat' });
    await expect(continued).toHaveAttribute('aria-selected', 'true');
    await expect.poll(() => turns.length).toBe(1);
    expect(turns[0]).toContain('transcript of my earlier conversation with Limited Agent');
    expect(turns[0]).toContain('Summarize the synthetic plan.');
    await expect(page.locator('[data-app-toast]')).toContainText(
      'Continued on Backup Agent with the Limited Agent transcript.',
    );
    await expect(original).toBeVisible();

    // Back on the original chat the offer is still there while its provider reads Limited.
    await original.click();
    await expect(continueButton).toBeVisible();

    // The provider recovers (tokens added outside Hot Sheet): the person retries the original chat,
    // the turn succeeds, and the limit failure and Continue hide.
    await writeFile(marker, 'recovered\n');
    expect(existsSync(marker)).toBe(true);
    await chat.getByLabel('Message Limited Agent', { exact: true }).fill('Try again.');
    await chat.getByRole('button', { name: 'Send Message to Limited Agent' }).click();
    await expect(chat.locator('.ai-conversation__error')).toHaveCount(0);
    await expect(chat.getByRole('button', { name: /^Continue with / })).toHaveCount(0);
    await expect(halted).toBeHidden();
    // HS2-99S0ME: it reads Available again, so the Drive button names the default once more.
    await expect(drive).toHaveAccessibleName('Drive with Limited Agent');
    await expect(drive).toHaveAttribute('title', 'Drive with Limited Agent');

    // It reaches its limit again: the button moves to the backup again.
    await rm(marker);
    await chat.getByLabel('Message Limited Agent', { exact: true }).fill('One more try.');
    await chat.getByRole('button', { name: 'Send Message to Limited Agent' }).click();
    await expect(chat.locator('.ai-conversation__error')).toContainText('Conversation Unavailable');
    await expect(drive).toHaveAccessibleName('Drive with Backup Agent');
    await expect(drive).toHaveAttribute('title', LIMITED_TOOLTIP);
  } finally {
    await server.stop(page);
  }
});
