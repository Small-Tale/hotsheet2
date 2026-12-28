import { expect, type Page, test } from '@playwright/test';
import WebSocket from 'ws';

import { openMockedProject } from './open-mocked-project';
import { openUpstreamSocket, proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { printThenEcho } from './terminal-fixture-command';

type Server = Awaited<ReturnType<typeof realTicketServer>>;
const TERMINAL_ID = 'bulk-input';
/**
 * The emulator's own reports to the program, never typed input: focus in/out, cursor position and
 * device attributes. Windows ConPTY enables focus reporting (DECSET 1004) at startup, so opening the
 * Prepare Terminal Text dialog sends `ESC [ O` to the PTY there (HS2-955F0Z, HS2-0GZZHV).
 */
const ESC = String.fromCharCode(0x1b);
const EMULATOR_REPORT = new RegExp(`^(?:${ESC}\\[[IO]|${ESC}\\[\\??[\\d;]*[Rcn])+$`, 'u');

async function routeProject(page: Page, server: Server, input: string[]) {
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({
      status: 201,
      json: { id: server.checkoutId, root: server.root, name: 'Bulk input', stores: [server.store], apiPath },
    }),
  );
  await page.route(`**${apiPath}/**`, async (route) => {
    const incoming = new URL(route.request().url());
    try {
      const response = await proxyFetch(route, {
        url: `${server.url}${incoming.pathname.slice(apiPath.length)}${incoming.search}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
      });
      await route.fulfill({ response });
    } catch {
      await route.abort().catch(() => undefined);
    }
  });
  await routeProjectChangeSocket(page, server, server.checkoutId);
  await page.routeWebSocket(
    (url) => url.pathname.endsWith(`/terminals/${TERMINAL_ID}/attach`),
    (route) => {
      const incoming = new URL(route.url());
      const target = new URL(`/terminals/${TERMINAL_ID}/attach${incoming.search}`, server.url);
      target.protocol = 'ws:';
      target.searchParams.set('secret', server.secret);
      const upstream = openUpstreamSocket(route, target);
      if (!upstream) return;
      const pending: (string | Buffer)[] = [];
      route.onMessage((message) => {
        if (typeof message === 'string' && !message.startsWith('{') && !EMULATOR_REPORT.test(message))
          input.push(message);
        if (upstream.readyState === WebSocket.OPEN) upstream.send(message);
        else pending.push(message);
      });
      upstream.on('open', () => {
        for (const message of pending.splice(0)) upstream.send(message);
      });
      upstream.on('message', (data: Buffer, binary) => {
        route.send(binary ? data : data.toString('utf8'));
      });
    },
  );
}

test('restores a terminal draft on reload and sends one paste to the real PTY (HS2-HT9ESB)', async ({
  page,
}, testInfo) => {
  test.setTimeout(90_000);
  const server = await realTicketServer({ canonicalRoot: true });
  const input: string[] = [];
  try {
    await server.request('/terminals', 'POST', {
      id: TERMINAL_ID,
      ...printThenEcho('BULK INPUT READY\\r\\n'),
      cwd: server.root,
    });
    await routeProject(page, server, input);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    const drawer = page.locator('[data-component="terminal-drawer"]');
    const viewport = drawer.locator(`[data-terminal-id="${TERMINAL_ID}"][data-display-mode="interactive"]`);
    const prepare = drawer.getByRole('button', { name: 'Prepare Terminal Text…' });
    const dialog = page.getByRole('dialog', { name: 'Prepare Terminal Text' });
    const field = dialog.getByRole('textbox');

    const selectTerminal = async () => {
      const show = page.getByRole('button', { name: 'Show Terminal Drawer' });
      if (await show.isVisible()) await show.click();
      await drawer.locator(`[data-tab-kind="terminal"][data-terminal-id="${TERMINAL_ID}"]`).click();
      await expect(viewport.locator('.xterm-rows')).toContainText('BULK INPUT READY');
      await expect(viewport).toHaveAttribute('data-connection', 'connected');
    };
    await selectTerminal();
    await prepare.click();
    const text = 'first prepared line\nsecond prepared line\n';
    await field.fill(text);
    await expect(field).toBeFocused();
    for (const [step, width] of [1440, 760, 390, 1440].entries()) {
      await page.setViewportSize({ width, height: 844 });
      await page.emulateMedia({ colorScheme: width === 390 ? 'dark' : 'light' });
      await expect(dialog).toBeInViewport({ ratio: 1 });
      await expect(field).toHaveValue(text);
      await expect(dialog.getByRole('button', { name: 'Save Draft' })).toBeInViewport({ ratio: 1 });
      await page.screenshot({ path: testInfo.outputPath(`bulk-input-${step}-${width}.png`), animations: 'disabled' });
    }
    await dialog.getByRole('button', { name: 'Save Draft' }).click();
    await expect(dialog).toBeHidden();
    expect(input).toEqual([]);

    await page.reload();
    await selectTerminal();
    await prepare.click();
    await expect(field).toHaveValue(text);
    await dialog.getByRole('button', { name: 'Send Text' }).click();
    await expect(dialog).toBeHidden();
    await expect.poll(() => input).toEqual(['first prepared line\rsecond prepared line\r']);
    await expect(viewport.locator('.xterm-rows')).toContainText('second prepared line');
    await prepare.click();
    await expect(field).toHaveValue('');
    // HS2-VX4PW6: the text reaches app state at typing pauses. Send right after fast typing sends
    // every key, and the first key enables Send at once.
    await field.click();
    await page.keyboard.type('typed fast then sent');
    await dialog.getByRole('button', { name: 'Send Text' }).click();
    await expect(dialog).toBeHidden();
    await expect.poll(() => input.at(-1)).toBe('typed fast then sent');
  } finally {
    await server.stop(page);
  }
});
