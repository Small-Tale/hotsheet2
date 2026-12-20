import { expect, type Page, test } from '@playwright/test';

import { defined } from '../src/test-defined';
import { appRequests } from './app-requests';
import { routeEmptyJobs } from './empty-jobs-route';
import { routeAllFeaturesOn } from './feature-areas-route';
import { mockProjectChannels } from './project-channels-fixture';
import { realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

// HS2-WGTQ6X and HS2-3Z0TNH: switching back to a project paints the same warmed emulator on
// the first frame while its I/O resumes from the server.

const projects = ['a', 'b'].map((id) => ({
  id,
  root: `/work/${id}`,
  name: `Project ${id.toUpperCase()}`,
  stores: [`/work/${id}.hs2`],
  apiPath: `/__hotsheet/project-api/${id}`,
  needsTicketSetup: false,
  needsHs1Migration: false,
}));
const capabilities = {
  create: true,
  update: true,
  close: true,
  notes: true,
  up_next: true,
  claims: true,
  query_fields: [],
};

type SocketState = { url: string; readyState: number; closed: boolean };
type SwitchWindow = typeof window & {
  __switchSockets: SocketState[];
  __frames?: Array<{ project?: string; tagged: boolean; text: string }>;
};

async function installWorkspace(page: Page, movedShell = false, projectAAttach?: string) {
  await page.addInitScript(
    ({ roots, ids, projectAAttach }) => {
      localStorage.setItem('hotsheet.open-projects', JSON.stringify(roots));
      localStorage.setItem('hotsheet.workspace.active-project-root.v1', roots[0]!);
      localStorage.setItem('hotsheet.terminals.drawer-open', 'true');
      for (const id of ids) localStorage.setItem(`hotsheet.project.${id}.terminal-drawer-selection`, 'shell');
      const sockets: SocketState[] = [];
      class FakeSocket extends EventTarget {
        static CONNECTING = 0;
        static OPEN = 1;
        static CLOSING = 2;
        static CLOSED = 3;
        readyState = 0;
        binaryType = 'blob';
        state: SocketState;
        constructor(public url: string) {
          super();
          this.state = { url, readyState: 0, closed: false };
          sockets.push(this.state);
          setTimeout(() => {
            if (this.readyState === FakeSocket.CLOSED) return;
            this.readyState = this.state.readyState = FakeSocket.OPEN;
            this.dispatchEvent(new Event('open'));
            const project = /project-api\/([^/]+)\//.exec(url)?.[1] ?? '?';
            this.dispatchEvent(
              new MessageEvent('message', {
                data: new TextEncoder().encode(`project ${project} shell ready\r\n${project}$ `).buffer,
              }),
            );
          });
        }
        send(value: unknown) {
          if (typeof value !== 'string') return;
          try {
            const resize = (JSON.parse(value) as { resize?: { cols: number; rows: number; viewer_id: string } }).resize;
            if (resize)
              this.dispatchEvent(
                new MessageEvent('message', {
                  data: JSON.stringify({
                    pty_size: { cols: resize.cols, rows: resize.rows },
                    driven_by: resize.viewer_id,
                  }),
                }),
              );
          } catch {
            /* input */
          }
        }
        close() {
          this.readyState = this.state.readyState = FakeSocket.CLOSED;
          this.state.closed = true;
          this.dispatchEvent(new CloseEvent('close'));
        }
      }
      const NativeWebSocket = window.WebSocket;
      const WorkspaceSocket = new Proxy(FakeSocket, {
        construct(target, args: [string]) {
          const [url] = args;
          const incoming = new URL(url);
          if (!projectAAttach || !incoming.pathname.endsWith('/a/terminals/shell/attach')) return new target(url);
          const upstream = new URL(projectAAttach);
          for (const [key, value] of incoming.searchParams) upstream.searchParams.set(key, value);
          const socket = new NativeWebSocket(upstream);
          const state = { url, readyState: socket.readyState, closed: false };
          sockets.push(state);
          socket.addEventListener('open', () => {
            state.readyState = socket.readyState;
          });
          socket.addEventListener('close', () => {
            state.readyState = socket.readyState;
            state.closed = true;
          });
          return socket;
        },
      });
      Object.assign(window, { WebSocket: WorkspaceSocket, __switchSockets: sockets });
    },
    { roots: projects.map((item) => item.root), ids: projects.map((item) => item.id), projectAAttach },
  );
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      path = decodeURIComponent(new URL(request.url()).pathname);
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path) && request.method() === 'POST') {
      const root = (request.postDataJSON() as { root: string }).root;
      return route.fulfill({ status: 201, json: projects.find((item) => item.root === root) ?? projects[0] });
    }
    const api = /\/__hotsheet\/project-api\/([^/]+)(\/.*)$/.exec(path);
    if (!api) {
      if (path.startsWith('/__hotsheet/')) return route.fulfill({ json: [] });
      return route.continue();
    }
    const [, id, rest] = api,
      project = projects.find((item) => item.id === id)!;
    if (defined(rest).endsWith('/providers'))
      return route.fulfill({
        json: [
          {
            connection_id: 'git',
            provider: 'git',
            display_name: 'Hot Sheet Git',
            locator: project.stores[0],
            default: true,
            capabilities,
          },
        ],
      });
    if (defined(rest).endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (defined(rest).endsWith('/terminal-settings'))
      return route.fulfill({ json: { inherit_global_shell_history: false } });
    if (defined(rest).endsWith('/terminals') && request.method() === 'GET')
      return route.fulfill({
        json: [
          {
            id: 'shell',
            alive: true,
            busy: false,
            cwd: movedShell ? '/work/b' : project.root,
            launch_cwd: project.root,
          },
        ],
      });
    if (defined(rest).endsWith('/tickets') && request.method() === 'GET')
      return route.fulfill({
        json: {
          items: [],
          counts: {
            total: 0,
            queued: 0,
            backlog: 0,
            archive: 0,
            trash: 0,
            open: 0,
            up_next: 0,
            active: 0,
            started: 0,
            completed_today: 0,
            completion_trend: [],
          },
        },
      });
    if (request.method() === 'GET') return route.fulfill({ json: [] });
    return route.fulfill({ status: 204 });
  });
  // HS2-SEZK6F: the project's change events arrive on its mocked channels.
  await mockProjectChannels(page, { project: 'a', sockets: false });
  await mockProjectChannels(page, { project: 'b', sockets: false });
  await routeAllFeaturesOn(page);
  await routeEmptyJobs(page);
}

const tab = (page: Page, id: string) =>
  page.locator(`[data-tab-kind="project"][data-project-id="${id}"]`).getByRole('tab');
const narrow = (page: Page) => page.viewportSize()!.width < 1024;
// Wide layouts switch projects with tabs; phones use the project Select.
async function switchTo(page: Page, id: string) {
  if (!narrow(page)) return tab(page, id).click();
  const select = page.locator('kui-select[name="mobile-project"]');
  await select.click();
  await select.locator(`.kui-select__option[data-value="${id}"]`).click();
}
async function expectActive(page: Page, id: string) {
  if (narrow(page)) await expect(page.locator('kui-select[name="mobile-project"]')).toHaveJSProperty('value', id);
  else await expect(tab(page, id)).toHaveAttribute('aria-selected', 'true');
}
const dedicated = (page: Page, id: string) =>
  page.locator(
    `[data-component="terminal-drawer"] [data-component="terminal-viewport"][data-project-id="${id}"][data-terminal-id="shell"]`,
  );
const attachSockets = (page: Page, id: string) =>
  page.evaluate(
    (project) =>
      (window as SwitchWindow).__switchSockets.filter((socket) =>
        socket.url.includes(`/project-api/${project}/terminals/shell/attach`),
      ),
    id,
  );

test('a hidden drawer terminal detaches and resumes real PTY output once (HS2-3Z0TNH)', async ({ page }, testInfo) => {
  const server = await realTicketServer({ terminalBroker: true });
  try {
    const printer = [
      'import os, sys',
      "print('BEFORE-PARK', flush=True)",
      'for line in sys.stdin:',
      '    cols, rows = os.get_terminal_size()',
      "    print(f'OUTPUT:{line.strip()}:{cols}x{rows}', flush=True)",
    ].join('\n');
    const terminal = await server.request<{ id: string }>('/terminals', 'POST', {
      command: 'python3',
      args: ['-u', '-c', printer],
      cwd: server.root,
    });
    const path = `/terminals/${encodeURIComponent(terminal.id)}`;
    const socketUrl = new URL(`${path}/attach`, server.url);
    socketUrl.protocol = 'ws:';
    socketUrl.searchParams.set('secret', server.secret);
    await page.setViewportSize({ width: 1440, height: 900 });
    await installWorkspace(page, false, socketUrl.href);
    await page.goto('/');
    await expectActive(page, 'a');

    const surface = dedicated(page, 'a');
    const rows = surface.locator('.xterm-rows');
    await expect(rows).toContainText('BEFORE-PARK');
    await expect(surface).toHaveAttribute('data-connection', 'connected');
    await expect(surface).toHaveAttribute('data-geometry-ready', 'true');
    const original = await surface.elementHandle();
    const initialGrid = await surface.getAttribute('data-grid-size');

    for (const [width, height] of [
      [1024, 900],
      [390, 844],
      [1440, 900],
    ]) {
      const visibleSocketCount = (await attachSockets(page, 'a')).length;
      await switchTo(page, 'b');
      await expectActive(page, 'b');
      const parked = page.locator('[data-terminal-viewport-parking] [data-project-id="a"][data-parked="true"]');
      await expect(parked).toHaveCount(1);
      await expect.poll(async () => (await attachSockets(page, 'a')).filter((socket) => !socket.closed)).toEqual([]);

      const marker = `hidden-${width}`;
      const input = await fetch(`${server.url}${path}/input`, {
        method: 'POST',
        headers: { 'content-type': 'application/json', 'X-Hotsheet-Secret': server.secret },
        body: JSON.stringify({ data: `${marker}\r` }),
      });
      expect(input.status).toBe(204);
      await expect
        .poll(async () => (await server.request<{ scrollback?: string }>(path)).scrollback ?? '')
        .toContain(`OUTPUT:${marker}:`);
      await page.setViewportSize({ width: defined(width), height: defined(height) });
      await expectActive(page, 'b');
      await expect(parked.locator('.xterm-rows')).not.toContainText(`OUTPUT:${marker}:`);
      expect(await attachSockets(page, 'a')).toHaveLength(visibleSocketCount);

      await switchTo(page, 'a');
      await expectActive(page, 'a');
      await expect(surface).toHaveAttribute('data-connection', 'connected');
      await expect(rows).toContainText(`OUTPUT:${marker}:`);
      expect(await surface.evaluate((element, first) => element === first, original)).toBe(true);
      expect((await rows.innerText()).split(`OUTPUT:${marker}:`)).toHaveLength(2);
      const sockets = await attachSockets(page, 'a');
      expect(sockets).toHaveLength(visibleSocketCount + 1);
      expect(new URL(sockets.at(-1)!.url).searchParams.get('resume_from')).toMatch(/^[0-9a-f]{16}:[1-9]\d*$/);
      await expect(surface.locator('.xterm-helper-textarea')).not.toBeFocused();

      // Explicit input retakes sizing ownership. The real PTY echoes its current grid.
      await surface.click();
      await expect(surface).toHaveAttribute('data-driving', 'true');
      const nextGrid = await surface.getAttribute('data-grid-size');
      expect(nextGrid).toMatch(/^\d+x\d+$/);
      if (width === 390) expect(nextGrid).not.toBe(initialGrid);
      // HS2-QY2JA1: type once the server reports the PTY at this grid. `data-driving` can still read
      // true from before the park, so the echo could run before the resize reached the PTY.
      await expect(surface).toHaveAttribute('data-pty-size', nextGrid!);
      await page.keyboard.type(`shown-${width}`);
      await page.keyboard.press('Enter');
      await expect(rows).toContainText(`OUTPUT:shown-${width}:${nextGrid}`);
      if (width === 390) {
        const exit = page.getByRole('button', { name: 'Exit terminal focus', exact: true });
        await expect(exit).toBeVisible();
        await exit.click();
      }
      await page.screenshot({ path: testInfo.outputPath(`hs2-3z0tnh-return-${width}.png`) });
    }
  } finally {
    await server.stop();
  }
});

test('HS2-S46J0W keeps a moved shell tab in its launch project', async ({ page }, testInfo) => {
  await installWorkspace(page, true);
  await page.goto('/');
  for (const width of [1440, 900, 390, 1440]) {
    await page.setViewportSize({ width, height: 900 });
    await expect(dedicated(page, 'a')).toBeVisible();
    await expect(
      page.locator('[data-component="terminal-drawer"] [data-tab-kind="terminal"][data-terminal-id="shell"]'),
    ).toBeVisible();
    await page.screenshot({ path: testInfo.outputPath(`moved-shell-${width}.png`) });
  }
});

for (const [width, height] of [
  [1440, 900],
  [390, 844],
] as const)
  test(`returning to a project shows its live drawer terminal on the first frame at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await installWorkspace(page);
    await page.goto('/');
    await expectActive(page, 'a');
    await expect(dedicated(page, 'a')).toHaveAttribute('data-connection', 'connected');
    await expect(dedicated(page, 'a')).toHaveAttribute('data-geometry-ready', 'true');
    await dedicated(page, 'a').evaluate((element) => {
      (element as HTMLElement & { __switchTag?: string }).__switchTag = 'a';
    });

    await switchTo(page, 'b');
    await expect(dedicated(page, 'b')).toHaveAttribute('data-connection', 'connected');
    await expect(dedicated(page, 'a')).toHaveCount(0);
    // A's viewport is parked out of the page with its I/O detached.
    const parked = page.locator('[data-terminal-viewport-parking] [data-project-id="a"][data-parked="true"]');
    await expect(parked).toHaveCount(1);
    await expect(parked).toHaveAttribute('data-renderer', 'dom');
    expect(await attachSockets(page, 'a')).toEqual([expect.objectContaining({ readyState: 3, closed: true })]);

    // Sample every frame from the click on: the first frame showing project A must already show
    // the same live terminal with its content.
    await page.evaluate(() => {
      const state = window as SwitchWindow;
      state.__frames = [];
      const sample = () => {
        const viewport = document.querySelector<HTMLElement & { __switchTag?: string }>(
          '[data-component="terminal-drawer"] [data-component="terminal-viewport"]:not([data-parked="true"])',
        );
        state.__frames!.push({
          project: viewport?.dataset.projectId,
          tagged: viewport?.__switchTag === 'a',
          text: viewport?.querySelector('.xterm-rows')?.textContent ?? '',
        });
        if (state.__frames!.length < 30) requestAnimationFrame(sample);
      };
      requestAnimationFrame(sample);
    });
    await switchTo(page, 'a');
    await expectActive(page, 'a');
    await expect.poll(() => page.evaluate(() => (window as SwitchWindow).__frames!.length)).toBe(30);
    const frames = await page.evaluate(() => (window as SwitchWindow).__frames!);
    const first = frames.find((frame) => frame.project === 'a');
    expect(first, JSON.stringify(frames)).toMatchObject({ tagged: true });
    expect(first!.text).toContain('project a shell ready');
    await page.screenshot({ path: `test-results/hs2-wgtq6x-return-${width}.png` });

    // Only the active terminal reconnects; B is parked warm in turn.
    expect(await attachSockets(page, 'a')).toEqual([
      expect.objectContaining({ readyState: 3, closed: true }),
      expect.objectContaining({ readyState: 1, closed: false }),
    ]);
    expect(await attachSockets(page, 'b')).toEqual([expect.objectContaining({ readyState: 3, closed: true })]);
    await expect(dedicated(page, 'a')).toHaveAttribute('data-connection', 'connected');
    await expect(dedicated(page, 'a')).not.toHaveAttribute('data-parked', 'true');
    if (width > 1024) await expect(dedicated(page, 'a')).toHaveAttribute('data-renderer', 'dom');

    // Typing still reaches the kept-alive terminal after the round trip.
    await dedicated(page, 'a').click();
    await expect(dedicated(page, 'a')).toHaveAttribute('data-viewport-visible', 'true');

    // Closing the other project evicts its already-detached parked terminal.
    if (width <= 1024) return; // phones switch projects through a picker without tab close buttons
    await tab(page, 'b').hover();
    await page.getByRole('button', { name: 'Close Project B' }).click();
    const dialog = page.locator('[data-dialog-component="project-close-dialog"]');
    await expect(dialog).toHaveJSProperty('open', true);
    // The production presenter opens the dialog on its safe Cancel action (HS2-9YGNMX).
    await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeFocused();
    await dialog
      .getByRole('button', { name: /^(Close Project|Keep Running)$/ })
      .first()
      .click();
    await expect(tab(page, 'b')).toHaveCount(0);
    await expect.poll(async () => (await attachSockets(page, 'b')).every((socket) => socket.closed)).toBe(true);
    await expect(page.locator('[data-terminal-viewport-parking] [data-project-id="b"]')).toHaveCount(0);
    await expect(dedicated(page, 'a')).toHaveAttribute('data-connection', 'connected');
  });

// HS2-C7GMQN: phones have no project tab close button, so Project Settings offers Close Project…,
// which opens the same running-resources confirmation as the tab and closes the project the same way.
for (const [width, height] of [
  [390, 844],
  [1440, 900],
] as const)
  test(`closes the project from Project Settings through the tab close flow at ${width}px (HS2-C7GMQN)`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await installWorkspace(page);
    await page.goto('/');
    await expectActive(page, 'a');
    await expect(dedicated(page, 'a')).toHaveAttribute('data-connection', 'connected');
    const dialog = page.locator('[data-dialog-component="project-close-dialog"]');
    const running = dialog.getByRole('complementary', { name: 'Running Terminals and AI Chats' });

    // Desktop: the tab close button still opens the same confirmation, which Cancel dismisses.
    if (!narrow(page)) {
      await tab(page, 'a').hover();
      await page.getByRole('button', { name: 'Close Project A' }).click();
      await expect(dialog).toHaveJSProperty('open', true);
      await expect(dialog).toHaveAttribute('data-project-id', 'a');
      await expect(running).toContainText('Shell');
      await dialog.getByRole('button', { name: 'Cancel' }).click();
      await expect(dialog).toHaveCount(0);
      await expect(tab(page, 'a')).toHaveCount(1);
    }

    await page.getByLabel('Settings View').click();
    if (narrow(page)) await page.getByRole('button', { name: 'Show Settings Sidebar' }).click();
    const close = page.getByRole('button', { name: 'Close Project…' });
    await expect(close).toBeVisible();
    // A command beside the categories, not one of them.
    await expect(
      page.getByRole('navigation', { name: 'Project Settings', exact: true }).getByRole('button', {
        name: 'Close Project…',
      }),
    ).toHaveCount(0);
    // Let the phone sidebar finish sliding in before the capture.
    await waitForSettledMotion(page);
    await expect(close).toBeInViewport({ ratio: 1 });
    await page.screenshot({ path: `target/visual-captures/hs2-c7gmqn-settings-close-action-${width}.png` });
    await close.click();

    await expect(dialog).toHaveJSProperty('open', true);
    await expect(dialog).toHaveAttribute('data-project-id', 'a');
    await expect(dialog).toHaveAttribute('data-has-resources', 'true');
    await expect(running).toContainText('Shell');
    await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeFocused();
    await expect
      .poll(() =>
        dialog.evaluate((element) => {
          const box = element.getBoundingClientRect();
          return box.left >= 0 && box.right <= innerWidth + 1 && document.documentElement.scrollWidth <= innerWidth;
        }),
      )
      .toBe(true);
    await expect
      .poll(() =>
        dialog.evaluate(
          (element) =>
            (element instanceof HTMLDialogElement ? element : element.shadowRoot!.querySelector('dialog')!)
              .getAnimations()
              .filter((animation) => animation.playState === 'running').length,
        ),
      )
      .toBe(0);
    await page.screenshot({ path: `target/visual-captures/hs2-c7gmqn-settings-close-dialog-${width}.png` });

    await dialog.getByRole('button', { name: 'Keep Running' }).click();
    await expect(dialog).toHaveCount(0);
    // The project is closed: B is active, A is gone from the switcher, and A's terminal socket closed.
    await expectActive(page, 'b');
    if (narrow(page))
      await expect(page.locator('kui-select[name="mobile-project"] .kui-select__option[data-value="a"]')).toHaveCount(
        0,
      );
    else await expect(tab(page, 'a')).toHaveCount(0);
    await expect.poll(async () => (await attachSockets(page, 'a')).every((socket) => socket.closed)).toBe(true);
    await expect
      .poll(() => page.evaluate(() => JSON.parse(localStorage.getItem('hotsheet.open-projects') ?? '[]') as string[]))
      .toEqual(['/work/b']);
  });
