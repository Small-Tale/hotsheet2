import { mkdirSync, writeFileSync } from 'node:fs';

import { type BrowserContext, expect, type Locator, type Page, test } from '@playwright/test';

import { realTicketServer } from './real-ticket-server';

// HS2-MYFVBA: the PTY and every viewer's emulator are sized for the most recently active viewer of
// a terminal, identically on every platform. Real server PTY, production viewports in two pages of
// different sizes. The program answers each line with a full-screen repaint in absolute rows sized
// to the PTY, the way Windows ConPTY repaints (`CSI H`, one erased row per PTY row joined by CRLF,
// then an absolute cursor move). On an emulator shorter than the PTY those CRLFs scroll the top rows
// away, which is how a second Windows viewer lost `echo:after-clear`. Because this program does it
// on a Unix PTY as well, the regression reproduces on every platform.

const PROGRAM = [
  'import os, sys',
  "sys.stdout.write('PROMPT$ ')",
  'sys.stdout.flush()',
  'for line in sys.stdin:',
  '    text = line.strip()',
  '    try:',
  '        size = os.get_terminal_size(sys.stdout.fileno())',
  '        cols, rows = size.columns, size.lines',
  '    except OSError:',
  '        cols, rows = 80, 24',
  "    body = ['REPAINT-TOP ' + text, 'echo:' + text, 'PROMPT$ ']",
  "    body += [''] * max(0, rows - len(body))",
  "    frame = '\\x1b[?25l\\x1b[H' + '\\r\\n'.join(row[:cols] + '\\x1b[K' for row in body[:rows])",
  "    frame += '\\x1b[3;9H\\x1b[?25h'",
  '    sys.stdout.write(frame)',
  '    sys.stdout.flush()',
].join('\n');

type Server = Awaited<ReturnType<typeof realTicketServer>>;

/** A page whose shared clear posts to the real server from the test runner (no browser CORS). */
async function clientPage(context: BrowserContext, server: Server, width: number, height: number) {
  const page = await context.newPage();
  await page.setViewportSize({ width, height });
  // Record terminal sockets so a test can drop one and watch the viewport reconnect.
  await page.addInitScript(() => {
    const sockets: WebSocket[] = [];
    (window as unknown as { __gridSockets: WebSocket[] }).__gridSockets = sockets;
    const NativeWebSocket = window.WebSocket;
    window.WebSocket = class extends NativeWebSocket {
      constructor(url: string | URL, protocols?: string | string[]) {
        super(url, protocols ?? []);
        if (String(url).includes('/terminals/')) sockets.push(this);
      }
    };
  });
  await page.exposeFunction('__shareClear', async (terminalId: string) => {
    const response = await fetch(`${server.url}/terminals/${encodeURIComponent(terminalId)}/clear`, {
      method: 'POST',
      headers: { 'X-Hotsheet-Secret': server.secret },
    });
    if (!response.ok) throw new Error(`clear failed: ${String(response.status)}`);
    return response.status;
  });
  await page.goto('/');
  return page;
}

/** Mount the production terminal viewport with the identity the drawer gives it, without focus. */
async function mountViewport(page: Page, server: Server, terminalId: string): Promise<Locator> {
  const url = `${server.url.replace(/^http/, 'ws')}/terminals/${encodeURIComponent(terminalId)}/attach?secret=${encodeURIComponent(server.secret)}`;
  await page.evaluate(
    async ({ socketUrl, id }) => {
      const element = document.createElement('div');
      element.className = 'terminal-viewport terminal-viewport--dedicated';
      element.dataset.component = 'terminal-viewport';
      element.dataset.displayMode = 'interactive';
      element.dataset.projectId = 'project';
      element.dataset.terminalId = id;
      element.style.cssText = 'position:fixed;inset:0;z-index:2147483647;background:#111;box-sizing:border-box;';
      document.body.append(element);
      const modulePath = '/src/terminal-viewport.ts';
      const { mountTerminalViewport } = await import(/* @vite-ignore */ modulePath);
      mountTerminalViewport(element, { url: socketUrl, autoFocus: false });
    },
    { socketUrl: url, id: terminalId },
  );
  const surface = page.locator('[data-component="terminal-viewport"]').last();
  await expect(surface).toHaveAttribute('data-connection', 'connected');
  return surface;
}

/** Clear as the drawer's Clear Terminal does: this page's viewports first, then the server. */
function clearEverywhere(page: Page, terminalId: string) {
  return page.evaluate(async (id) => {
    const modulePath = '/src/terminal-clear.ts';
    const { clearTerminalEverywhere } = await import(/* @vite-ignore */ modulePath);
    const share = (window as unknown as { __shareClear: (id: string) => Promise<number> }).__shareClear;
    return clearTerminalEverywhere(document, { projectId: 'project', terminalId: id }, () => share(id));
  }, terminalId);
}

/**
 * Interact with a viewport as a user moving to that device does: a tap or click, then a typed line.
 * The press is the interaction that makes it the active viewer; the keys keep it fresh.
 */
async function typeLine(page: Page, surface: Locator, text: string) {
  await surface.click({ position: { x: 20, y: 20 } });
  await surface.locator('.xterm-helper-textarea').focus();
  await page.keyboard.type(text);
  await page.keyboard.press('Enter');
}

const attr = (surface: Locator, name: string) => surface.getAttribute(name);

/** The server-reported PTY grid, once every viewer agrees on it. */
async function expectAgreedGrid(active: Locator, passive: Locator) {
  await expect(active).toHaveAttribute('data-driving', 'true');
  await expect(active).toHaveAttribute('data-mirroring', 'false');
  const grid = (await attr(active, 'data-grid-size'))!;
  await expect(active).toHaveAttribute('data-pty-size', grid);
  await expect(passive).toHaveAttribute('data-driving', 'false');
  await expect(passive).toHaveAttribute('data-mirroring', 'true');
  await expect(passive).toHaveAttribute('data-pty-size', grid);
  await expect(passive).toHaveAttribute('data-grid-size', grid);
  return grid;
}

/** Every row of a repaint is visible: nothing scrolled above the viewport. */
async function expectRepaintVisible(surface: Locator, text: string) {
  const rows = surface.locator('.xterm-rows');
  await expect(rows).toContainText(`REPAINT-TOP ${text}`);
  await expect(rows).toContainText(`echo:${text}`);
  // The first visible row is the repaint's top row.
  await expect(rows.locator(':scope > div').first()).toContainText(`REPAINT-TOP ${text}`);
}

test.describe('terminal grid follows the most recently active viewer (HS2-MYFVBA)', () => {
  test('single, second attach, clear then repaint, switch, resize, alternation, reconnect, detach', async ({
    context,
  }, testInfo) => {
    test.setTimeout(150_000);
    const server = await realTicketServer();
    try {
      const terminal = await server.request<{ id: string }>('/terminals', 'POST', {
        command: 'python3',
        args: ['-u', '-c', PROGRAM],
        cwd: server.root,
      });

      // Single viewer: interacting with it makes it the active viewer at its own fit.
      const big = await clientPage(context, server, 1280, 800);
      const large = await mountViewport(big, server, terminal.id);
      await typeLine(big, large, 'one');
      await expect(large).toHaveAttribute('data-driving', 'true');
      await expect(large).toHaveAttribute('data-mirroring', 'false');
      const largeGrid = (await attr(large, 'data-grid-size'))!;
      await expect(large).toHaveAttribute('data-pty-size', largeGrid);
      await expectRepaintVisible(large, 'one');

      // A second, smaller viewer attaches passively: it mirrors the large viewer's PTY grid.
      const small = await clientPage(context, server, 900, 700);
      const compact = await mountViewport(small, server, terminal.id);
      expect(await expectAgreedGrid(large, compact)).toBe(largeGrid);
      // Scaled down into its own viewport, never cropped.
      expect(Number(await attr(compact, 'data-scale'))).toBeLessThan(1);

      // Clear, then the large viewer types: the repaint covers the whole PTY and the second client
      // still shows `echo:after-clear` at the top (the original terminal-shared-clear case).
      expect(await clearEverywhere(big, terminal.id)).toBe('shared');
      for (const surface of [large, compact])
        await expect(surface.locator('.xterm-rows')).not.toContainText('echo:one');
      await typeLine(big, large, 'after-clear');
      for (const surface of [large, compact]) await expectRepaintVisible(surface, 'after-clear');
      mkdirSync('target/visual-captures', { recursive: true });
      const capture = 'target/visual-captures/hs2-myfvba-second-viewer-mirrors.png';
      writeFileSync(capture, await small.screenshot({ animations: 'disabled' }));
      await testInfo.attach('second-viewer-mirrors.png', { path: capture, contentType: 'image/png' });

      // Interaction switches the active viewer: the small viewer refits, and the large one mirrors.
      await typeLine(small, compact, 'two');
      const compactGrid = await expectAgreedGrid(compact, large);
      expect(compactGrid).not.toBe(largeGrid);
      // A smaller PTY is shown unscaled in the larger viewer.
      await expect(large).toHaveAttribute('data-scale', '1');
      for (const surface of [large, compact]) await expectRepaintVisible(surface, 'two');

      // Both resize: only the active viewer's resize moves the PTY; the other keeps mirroring it.
      await big.setViewportSize({ width: 1100, height: 760 });
      await small.setViewportSize({ width: 820, height: 640 });
      await expect.poll(() => attr(compact, 'data-pty-size')).not.toBe(compactGrid);
      const resizedGrid = await expectAgreedGrid(compact, large);
      await typeLine(small, compact, 'resized');
      for (const surface of [large, compact]) await expectRepaintVisible(surface, 'resized');
      expect(await attr(large, 'data-pty-size')).toBe(resizedGrid);

      // Rapid alternation ends with the last viewer interacted with as the active one.
      for (let round = 0; round < 3; round += 1) {
        await typeLine(big, large, `desk-${String(round)}`);
        await typeLine(small, compact, `phone-${String(round)}`);
      }
      await typeLine(big, large, 'last');
      await expectAgreedGrid(large, compact);
      for (const surface of [large, compact]) await expectRepaintVisible(surface, 'last');

      // Reconnect: the passive viewer's socket drops and reattaches without taking the size.
      const largeActiveGrid = (await attr(large, 'data-grid-size'))!;
      const attaches = await small.evaluate(
        () => (window as unknown as { __gridSockets: WebSocket[] }).__gridSockets.length,
      );
      await small.evaluate(() => {
        (window as unknown as { __gridSockets: WebSocket[] }).__gridSockets.at(-1)?.close();
      });
      await expect
        .poll(() => small.evaluate(() => (window as unknown as { __gridSockets: WebSocket[] }).__gridSockets.length))
        .toBeGreaterThan(attaches);
      await expect(compact).toHaveAttribute('data-connection', 'connected');
      expect(await expectAgreedGrid(large, compact)).toBe(largeActiveGrid);

      // The active viewer detaches: the remaining viewer becomes active at once and refits.
      await big.close();
      await expect(compact).toHaveAttribute('data-driving', 'true');
      await expect(compact).toHaveAttribute('data-mirroring', 'false');
      const alone = (await attr(compact, 'data-grid-size'))!;
      await expect(compact).toHaveAttribute('data-pty-size', alone);
      await typeLine(small, compact, 'alone');
      await expectRepaintVisible(compact, 'alone');
    } finally {
      await server.stop();
    }
  });
});
