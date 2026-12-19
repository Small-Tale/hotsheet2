import { mkdir } from 'node:fs/promises';
import { dirname, join } from 'node:path';

import { expect, test, type WebSocketRoute } from '@playwright/test';

import { defined } from '../src/test-defined';
import { proxyFetch, realTicketServer } from './real-ticket-server';

// HS2-72HT9Y: the shipped drawer, opened on a read-write remote project. The Rust fixture owns
// the checkouts and ticket reads; only external terminal and AI-tool processes are synthetic.
const BINDING = '01ARZ3NDEKTSV4RRFFQ69G5FAV';

test('creates Terminal, AI shell, and AI Chat on the selected remote checkout (HS2-72HT9Y)', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const otherRoot = join(dirname(server.root), 'other');
    await mkdir(otherRoot);
    const other = await server.request<{ id: string }>('/checkouts', 'POST', {
      root: otherRoot,
      stores: [server.store],
      alias: 'Other',
    });
    const checkouts = [
      { id: server.checkoutId, root: server.root, name: 'Build host · Launch' },
      { id: other.id, root: otherRoot, name: 'Build host · Other' },
    ].map((checkout) => {
      const remoteId = `remote:${BINDING}:${checkout.id}`;
      return { ...checkout, remoteId, apiPath: `/__hotsheet/project-api/${encodeURIComponent(remoteId)}` };
    });
    const sessions: Array<{ id: string; cwd: string; alive: boolean; busy: boolean; tool?: string; name?: string }> =
      [];
    const connections: Array<{
      id: string;
      tool: string;
      project: string;
      role: string;
      busy: boolean;
      actions: string[];
    }> = [];
    const launches: Array<{ project: string; body: Record<string, unknown> }> = [];
    const chats: Array<{ project: string; body: Record<string, unknown> }> = [];
    const turns: Array<{ project: string; content: string }> = [];
    const sockets: string[] = [];
    const changeSockets: WebSocketRoute[] = [];
    const events: Record<string, unknown>[] = [];
    await page.addInitScript(
      (roots) => {
        localStorage.setItem('hotsheet.open-projects', JSON.stringify(roots));
      },
      checkouts.map((item) => item.remoteId),
    );
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) => {
      const root = route.request().postDataJSON().root;
      const item = checkouts.find((candidate) => candidate.remoteId === root);
      if (!item) return route.fulfill({ status: 404, json: { error: 'Unknown synthetic checkout' } });
      return route.fulfill({
        status: 201,
        json: {
          id: item.remoteId,
          root: item.remoteId,
          name: item.name,
          remoteHost: 'Build host',
          stores: [],
          apiPath: item.apiPath,
        },
      });
    });
    await page.route('**/__hotsheet/remotes', (route) => route.fulfill({ json: [] }));
    await page.routeWebSocket(/\/__hotsheet\/project-api\/remote[^/]+\/terminals\/[^/]+\/attach/, (socket) => {
      sockets.push(socket.url());
      const id = /\/terminals\/([^/]+)\/attach/.exec(socket.url())?.[1];
      socket.send(Buffer.from(`Live remote output from ${id}\r\n`));
      socket.onMessage((message) => {
        if (typeof message !== 'string') socket.send(Buffer.from(`Remote echo: ${message.toString()}\r\n`));
      });
    });
    await page.routeWebSocket(/\/__hotsheet\/project-api\/remote[^/]+\/ws\/sync/, (socket) => {
      changeSockets.push(socket);
      socket.onClose(() => {
        const index = changeSockets.indexOf(socket);
        if (index >= 0) changeSockets.splice(index, 1);
      });
    });
    // HS2-5Z8HY5: a remote host delivers turn events on its host channel, never the change stream.
    const hostSockets: WebSocketRoute[] = [];
    let hostSeq = 0;
    await page.routeWebSocket(/\/__hotsheet\/project-api\/remote[^/]+\/rt\/host\/ws/, (socket) => {
      hostSockets.push(socket);
      socket.onMessage((message) => {
        if ((JSON.parse(message.toString()) as { type?: string }).type === 'hello')
          socket.send(
            JSON.stringify({ type: 'welcome', protocol: 1, epoch: 'remote-host', seq: hostSeq, heartbeat_ms: 20_000 }),
          );
      });
      socket.onClose(() => {
        const index = hostSockets.indexOf(socket);
        if (index >= 0) hostSockets.splice(index, 1);
      });
    });
    for (const item of checkouts) {
      await page.context().route(`**${item.apiPath}/**`, async (route) => {
        const request = route.request();
        const incoming = new URL(request.url());
        const path = incoming.pathname
          .slice(item.apiPath.length)
          .replace(`/checkouts/${encodeURIComponent(item.remoteId)}`, `/checkouts/${item.id}`);
        if (path === '/ai-tools')
          return route.fulfill({
            json: [
              {
                id: 'claude',
                display_name: 'Claude',
                models: [{ id: 'test', label: 'Test' }],
                default_model: 'test',
                actions: ['send_turn'],
              },
            ],
          });
        if (path === '/ai-settings') return route.fulfill({ json: { tool: 'claude', model: 'test' } });
        if (path === '/terminals' && request.method() === 'GET')
          return route.fulfill({
            json: sessions
              .filter((session) => session.cwd === item.root)
              .map((session) => ({ ...session, cwd: item.remoteId, launch_cwd: item.remoteId })),
          });
        if (path === '/terminals' && request.method() === 'POST') {
          const body = request.postDataJSON() as Record<string, unknown>;
          // Mirror the bridge's composite-cwd translation before the read-write host receives it.
          if (body.cwd === item.remoteId) body.cwd = item.root;
          launches.push({ project: item.remoteId, body });
          const created = {
            id: String(body.id),
            cwd: String(body.cwd),
            alive: true,
            busy: false,
            // A default launch opens the remote host's saved default (HS2-3NE8RA).
            ...(typeof body.connect === 'string'
              ? { tool: body.connect === 'default' ? 'claude' : body.connect, name: 'Claude' }
              : {}),
          };
          sessions.push(created);
          return route.fulfill({ status: 201, json: { ...created, cwd: item.remoteId, launch_cwd: item.remoteId } });
        }
        if (path === '/connections')
          return route.fulfill({ json: connections.filter((connection) => connection.project === item.root) });
        if (path === '/drive/sessions') return route.fulfill({ json: [] });
        if (path === '/ws/poll') {
          const since = Number(incoming.searchParams.get('since') ?? events.length);
          return route.fulfill({
            json: {
              cursor: events.length,
              events: events.filter((event) => Number(event.cursor) > since),
              overflow: false,
            },
          });
        }
        if (path === '/drive/connections' && request.method() === 'POST') {
          const body = request.postDataJSON() as Record<string, unknown>;
          // HS2-TCJQHX: the host receives its native checkout, never a composite browser id.
          if (body.checkout === item.remoteId) body.checkout = item.id;
          chats.push({ project: item.remoteId, body });
          const created = {
            id: String(body.connection_id),
            // A default launch starts the saved default (HS2-1D2JED).
            tool: body.tool === 'default' ? 'claude' : String(body.tool),
            project: item.root,
            role: 'main',
            busy: false,
            actions: ['send_turn'],
          };
          connections.push(created);
          return route.fulfill({ status: 201, json: created });
        }
        if (/\/drive\/connections\/[^/]+\/turns$/.test(path) && request.method() === 'POST') {
          const body = request.postDataJSON() as { content: string; turn_id?: string };
          turns.push({ project: item.remoteId, content: body.content });
          const connection = connections.find((entry) => path.includes(entry.id));
          await route.fulfill({ status: 202, json: connection });
          for (const event of [
            { type: 'output', content: 'Synthetic answer from remote host.', truncated: false },
            { type: 'done', reason: 'completed' },
          ]) {
            const update = {
              cursor: events.length + 1,
              store: item.root,
              kind: 'turn_event',
              id: connection!.id,
              slug: connection!.tool,
              turn: { connection_id: connection!.id, turn_id: body.turn_id, event },
            };
            events.push(update);
            for (const socket of changeSockets.filter((candidate) => candidate.url().includes(item.apiPath)))
              socket.send(JSON.stringify(update));
            hostSeq++;
            for (const socket of hostSockets.filter((candidate) => candidate.url().includes(item.apiPath)))
              socket.send(JSON.stringify({ type: 'event', seq: hostSeq, topic: `store:${item.root}`, data: update }));
          }
          return;
        }
        try {
          const response = await proxyFetch(route, {
            url: `${server.url}${path}${incoming.search}`,
            headers: { ...request.headers(), 'X-Hotsheet-Secret': server.secret },
            timeout: 60_000,
          });
          await route.fulfill({ response });
        } catch {
          await route.abort().catch(() => undefined);
        }
      });
    }
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    const projectTabs = page.locator('[data-tab-kind="project"][data-location="remote"]');
    await expect(projectTabs).toHaveCount(2);
    await projectTabs.first().click();
    await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
    await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
    const drawer = page.locator('[data-component="terminal-drawer"]');
    const create = async (name: string) => {
      await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
      await drawer.getByRole('menuitem', { name, exact: true }).click();
    };
    await create('Terminal');
    await expect(drawer.locator('[data-tab-kind="terminal"]')).toHaveCount(1);
    await expect(drawer.locator('[data-component="terminal-viewport"]')).toContainText('Live remote output');
    await create('Claude shell');
    await expect(drawer.locator('[data-tab-kind="terminal"]')).toHaveCount(2);
    await expect(drawer.locator('[data-component="terminal-viewport"]')).toContainText('Live remote output');
    await expect(drawer.locator('[data-tab-kind="terminal"]').last().getByRole('tab')).toHaveAttribute(
      'aria-selected',
      'true',
    );
    await expect(drawer.locator('[data-tab-kind="terminal"]').last().getByRole('tab')).toHaveAccessibleName('Claude');
    await page.setViewportSize({ width: 2048, height: 1128 });
    await page.screenshot({
      path: test.info().outputPath('hs2-72ht9y-after-claude-shell-2048.png'),
      animations: 'disabled',
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await create('AI Chat');
    const chat = drawer.locator('[data-component="ai-conversation"]');
    await expect(chat.getByRole('textbox', { name: 'Message Claude' })).toBeVisible();
    await chat.getByRole('textbox', { name: 'Message Claude' }).fill('Synthetic remote chat turn');
    await chat.getByRole('textbox', { name: 'Message Claude' }).press('Enter');
    await expect.poll(() => turns.length).toBe(1);
    await expect(chat).toContainText('Synthetic answer from remote host.');
    expect(launches.map((entry) => entry.body.cwd)).toEqual([server.root, server.root]);
    expect(launches.map((entry) => entry.project)).toEqual([
      defined(checkouts[0]).remoteId,
      defined(checkouts[0]).remoteId,
    ]);
    expect(chats).toMatchObject([
      // No provider was picked, so the remote host starts its own saved default (HS2-1D2JED).
      { project: defined(checkouts[0]).remoteId, body: { checkout: server.checkoutId, tool: 'default' } },
    ]);
    expect(turns).toEqual([{ project: defined(checkouts[0]).remoteId, content: 'Synthetic remote chat turn' }]);
    expect(sockets.length).toBeGreaterThanOrEqual(2);
    await page.setViewportSize({ width: 2048, height: 1128 });
    await page.screenshot({
      path: test.info().outputPath('hs2-72ht9y-after-2048-source-size.png'),
      animations: 'disabled',
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.screenshot({ path: test.info().outputPath('hs2-72ht9y-after-1440.png'), animations: 'disabled' });
    await projectTabs.last().click();
    await expect(drawer.locator('[data-tab-kind="terminal"]')).toHaveCount(0);
    await expect(drawer.locator('[data-tab-kind="ai-chat"]')).toHaveCount(0);
    await projectTabs.first().click();
    await expect(drawer.locator('[data-tab-kind="terminal"]')).toHaveCount(2);
    await expect(drawer.locator('[data-tab-kind="ai-chat"]')).toHaveCount(1);
    for (const width of [1100, 390, 1440]) {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await expect(drawer.locator('[data-tab-kind="ai-chat"]')).toHaveCount(1);
      await page.screenshot({ path: test.info().outputPath(`hs2-72ht9y-after-${width}.png`), animations: 'disabled' });
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await page.screenshot({ path: test.info().outputPath('hs2-72ht9y-after-1440-dark.png'), animations: 'disabled' });
  } finally {
    await server.stop(page).catch(() => undefined);
  }
});

// HS2-NHB2XF: two remote tabs on two servers. This computer has read-write access to one and read-only
// access to the other. The read-only tab's drawer disables every item that starts a terminal, says why, and
// never tries to attach its existing terminal. The read-write tab still creates one; once its server
// revokes the approval, the refused creation re-reads the session and the drawer explains that too.
test('explains read-only and revoked remote access in the drawer (HS2-NHB2XF)', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const writable = {
        binding: '01ARZ3NDEKTSV4RRFFQ69G5FAV',
        host: 'Build host',
        access: 'read_write' as 'read_write' | 'revoked',
      },
      readable = { binding: '01M7S5JGSGWFWB3A2WHJ0P2NTC', host: 'Archive host', access: 'read_only' as const };
    const tabs = [writable, readable].map((remote) => {
      const remoteId = `remote:${remote.binding}:${server.checkoutId}`;
      return {
        remote,
        remoteId,
        name: `${remote.host} · Launch`,
        apiPath: `/__hotsheet/project-api/${encodeURIComponent(remoteId)}`,
      };
    });
    const sessions: Record<string, Array<{ id: string; cwd: string; alive: boolean; busy: boolean }>> = {
      [defined(tabs[0]).remoteId]: [],
      [defined(tabs[1]).remoteId]: [{ id: 'archive-shell', cwd: defined(tabs[1]).remoteId, alive: true, busy: false }],
    };
    const attached: string[] = [];
    const sessionReads: string[] = [];
    await page.addInitScript(
      (roots) => {
        localStorage.setItem('hotsheet.open-projects', JSON.stringify(roots));
      },
      tabs.map((tab) => tab.remoteId),
    );
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) => {
      const root = route.request().postDataJSON().root;
      const tab = tabs.find((candidate) => candidate.remoteId === root);
      if (!tab) return route.fulfill({ status: 404, json: { error: 'Unknown synthetic checkout' } });
      return route.fulfill({
        status: 201,
        json: {
          id: tab.remoteId,
          root: tab.remoteId,
          name: tab.name,
          remoteHost: tab.remote.host,
          stores: [],
          apiPath: tab.apiPath,
        },
      });
    });
    await page.route('**/__hotsheet/remotes', (route) => route.fulfill({ json: [] }));
    // This computer's paired session on each server, as `GET /remotes/{id}/session` passes it through.
    await page.route(/\/__hotsheet\/remotes\/[^/]+\/session$/, (route) => {
      const binding = decodeURIComponent(new URL(route.request().url()).pathname.split('/').at(-2) ?? '');
      sessionReads.push(binding);
      const remote = [writable, readable].find((candidate) => candidate.binding === binding);
      if (!remote) return route.fulfill({ json: { binding_id: binding, failure: 'unreachable' } });
      if (remote.access === 'revoked')
        return route.fulfill({ json: { binding_id: binding, failure: 'session_revoked' } });
      const now = Math.floor(Date.now() / 1000);
      return route.fulfill({
        json: {
          binding_id: binding,
          device: {
            role: remote.access,
            renewed_at: now,
            expires_at: now + 90 * 86_400,
            idle_expires_at: now + 30 * 86_400,
            reminder_day: null,
            renewal_requested_at: null,
          },
        },
      });
    });
    await page.routeWebSocket(/\/__hotsheet\/project-api\/remote[^/]+\/terminals\/[^/]+\/attach/, (socket) => {
      attached.push(socket.url());
      socket.send(Buffer.from('Live remote output\r\n'));
    });
    await page.routeWebSocket(/\/__hotsheet\/project-api\/remote[^/]+\/ws\/sync/, () => undefined);
    for (const tab of tabs) {
      await page.context().route(`**${tab.apiPath}/**`, async (route) => {
        const request = route.request();
        const incoming = new URL(request.url());
        const path = incoming.pathname
          .slice(tab.apiPath.length)
          .replace(`/checkouts/${encodeURIComponent(tab.remoteId)}`, `/checkouts/${server.checkoutId}`);
        if (path === '/terminals' && request.method() === 'GET') return route.fulfill({ json: sessions[tab.remoteId] });
        if (path === '/terminals' && request.method() === 'POST') {
          // The server is the authority: a revoked approval is refused.
          if (tab.remote.access === 'revoked')
            return route.fulfill({ status: 401, json: { error: 'session revoked', code: 'unauthorized' } });
          const body = request.postDataJSON() as Record<string, unknown>;
          const created = { id: String(body.id), cwd: tab.remoteId, alive: true, busy: false };
          defined(sessions[tab.remoteId]).push(created);
          return route.fulfill({ status: 201, json: { ...created, launch_cwd: tab.remoteId } });
        }
        if (path === '/connections' || path === '/drive/sessions') return route.fulfill({ json: [] });
        try {
          const response = await proxyFetch(route, {
            url: `${server.url}${path}${incoming.search}`,
            headers: { ...request.headers(), 'X-Hotsheet-Secret': server.secret },
            timeout: 60_000,
          });
          await route.fulfill({ response });
        } catch {
          await route.abort().catch(() => undefined);
        }
      });
    }
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    const tab = (name: string) => page.locator('[data-tab-kind="project"][data-location="remote"]', { hasText: name });
    await expect(tab('Build host')).toHaveCount(1);
    await expect(tab('Archive host')).toHaveCount(1);
    await expect.poll(() => new Set(sessionReads).size).toBe(2);
    await tab('Archive host').click();
    await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
    const drawer = page.locator('[data-component="terminal-drawer"]');
    const notice = drawer.locator('[data-drawer-access-notice]');
    const readOnly = 'Archive host gave this computer read-only access, so terminals there can’t be started or opened.';
    await expect(notice).toContainText('Read-Only Access');
    await expect(notice).toContainText(readOnly);
    // The existing terminal keeps its tab, but selecting it shows why it can't open instead of attaching.
    const existing = drawer.locator('[data-tab-kind="terminal"]');
    await expect(existing).toHaveCount(1);
    await existing.getByRole('tab').click();
    await expect(notice).toContainText(readOnly);
    await expect(drawer.locator('[data-component="terminal-viewport"]')).toHaveCount(0);
    await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
    for (const name of ['Terminal', 'AI Chat']) {
      const item = page.getByRole('menuitem', { name, exact: true });
      await expect(item).toHaveAttribute('aria-disabled', 'true');
      await expect(item).toHaveAttribute('title', readOnly);
    }
    for (const [width, height] of [
      [1440, 900],
      [1024, 768],
      [390, 844],
      [1440, 900],
    ] as const) {
      await page.setViewportSize({ width, height });
      await expect(notice).toBeVisible();
      await page.screenshot({ path: `target/visual-captures/hs2-nhb2xf-read-only-${width}x${height}.png` });
    }
    await page.keyboard.press('Escape');
    expect(attached).toEqual([]);

    // The read-write tab on the other server still creates and attaches a terminal.
    await tab('Build host').click();
    await expect(notice).toHaveCount(0);
    const create = async () => {
      await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
      await page.getByRole('menuitem', { name: 'Terminal', exact: true }).click();
    };
    await create();
    await expect(drawer.locator('[data-tab-kind="terminal"]')).toHaveCount(1);
    await expect(drawer.locator('[data-component="terminal-viewport"]')).toContainText('Live remote output');
    expect(attached.every((url) => url.includes(encodeURIComponent(defined(tabs[0]).remoteId)))).toBe(true);

    // The server revokes this computer: the refused creation re-reads the session once, and the drawer
    // then explains the revocation and disables starting items.
    writable.access = 'revoked';
    const readsBefore = sessionReads.length;
    await create();
    await expect.poll(() => sessionReads.length).toBe(readsBefore + 1);
    await drawer.locator('[data-item-id="grid"]').click();
    await expect(notice).toContainText('No Access');
    await expect(notice).toContainText('The remote server revoked this computer’s access.');
    await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
    await expect(page.getByRole('menuitem', { name: 'Terminal', exact: true })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
    await page.screenshot({ path: 'target/visual-captures/hs2-nhb2xf-revoked-1440x900.png' });
    await page.keyboard.press('Escape');
  } finally {
    await server.stop(page).catch(() => undefined);
  }
});

// HS2-X8E1M2: the remote server changes this computer's role while its tab stays open. Its change stream
// pushes the anonymous grants event; the desktop re-reads its own session (no polling) and the drawer
// follows: an upgrade attaches the existing terminal and offers rename and close, a downgrade disables
// them again with the read-only reason.
test('follows remote role changes live and locks rename and close while read-only (HS2-X8E1M2)', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const binding = '01M7S5JGSGWFWB3A2WHJ0P2NTC',
      remoteId = `remote:${binding}:${server.checkoutId}`,
      apiPath = `/__hotsheet/project-api/${encodeURIComponent(remoteId)}`;
    let role: 'read_only' | 'read_write' = 'read_only';
    const sessions = [{ id: 'archive-shell', cwd: remoteId, alive: true, busy: false }];
    const attached: string[] = [],
      writes: string[] = [],
      sessionReads: number[] = [];
    const changeSockets: WebSocketRoute[] = [];
    let cursor = 0;
    await page.addInitScript((root) => {
      localStorage.setItem('hotsheet.open-projects', JSON.stringify([root]));
    }, remoteId);
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: {
          id: remoteId,
          root: remoteId,
          name: 'Archive host · Launch',
          remoteHost: 'Archive host',
          stores: [],
          apiPath,
        },
      }),
    );
    await page.route('**/__hotsheet/remotes', (route) => route.fulfill({ json: [] }));
    await page.route(/\/__hotsheet\/remotes\/[^/]+\/session$/, (route) => {
      sessionReads.push(sessionReads.length);
      const now = Math.floor(Date.now() / 1000);
      return route.fulfill({
        json: {
          binding_id: binding,
          device: {
            role,
            renewed_at: now,
            expires_at: now + 90 * 86_400,
            idle_expires_at: now + 30 * 86_400,
            reminder_day: null,
            renewal_requested_at: null,
          },
        },
      });
    });
    await page.routeWebSocket(/\/__hotsheet\/project-api\/remote[^/]+\/terminals\/[^/]+\/attach/, (socket) => {
      attached.push(socket.url());
      socket.send(Buffer.from('Live remote output\r\n'));
    });
    await page.routeWebSocket(/\/__hotsheet\/project-api\/remote[^/]+\/ws\/sync/, (socket) => {
      changeSockets.push(socket);
    });
    // The remote server changed some session's grants: the anonymous event it pushes to every subscriber.
    const pushGrantsEvent = () => {
      cursor += 1;
      for (const socket of changeSockets)
        socket.send(JSON.stringify({ cursor, store: '', kind: 'browser_grants', id: '', slug: '' }));
    };
    await page.context().route(`**${apiPath}/**`, async (route) => {
      const request = route.request();
      const incoming = new URL(request.url());
      const path = incoming.pathname
        .slice(apiPath.length)
        .replace(`/checkouts/${encodeURIComponent(remoteId)}`, `/checkouts/${server.checkoutId}`);
      if (path === '/terminals' && request.method() === 'GET') return route.fulfill({ json: sessions });
      // The server is the authority: a read-only session may not rename or end a terminal.
      if (/^\/terminals\/[^/]+/.test(path) && request.method() !== 'GET') {
        writes.push(`${request.method()} ${path}`);
        return route.fulfill({ status: 403, json: { error: 'read-only access' } });
      }
      if (path === '/connections' || path === '/drive/sessions') return route.fulfill({ json: [] });
      if (path === '/ws/poll') return route.fulfill({ json: { cursor, events: [], overflow: false } });
      try {
        const response = await proxyFetch(route, {
          url: `${server.url}${path}${incoming.search}`,
          headers: { ...request.headers(), 'X-Hotsheet-Secret': server.secret },
          timeout: 60_000,
        });
        await route.fulfill({ response });
      } catch {
        await route.abort().catch(() => undefined);
      }
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await expect(page.locator('[data-tab-kind="project"][data-location="remote"]')).toHaveCount(1);
    await expect.poll(() => sessionReads.length).toBe(1);
    await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
    const drawer = page.locator('[data-component="terminal-drawer"]'),
      notice = drawer.locator('[data-drawer-access-notice]'),
      terminalTab = drawer.locator('[data-tab-kind="terminal"]'),
      menu = page.locator('[data-context-menu="app-tab"]'),
      readOnly = 'Archive host gave this computer read-only access, so terminals there can’t be started or opened.';
    await expect(notice).toContainText('Read-Only Access');
    await expect(terminalTab).toHaveCount(1);
    await expect.poll(() => changeSockets.length).toBeGreaterThan(0);

    // Read-only: the terminal tab keeps its close in place but unavailable with the drawer's reason
    // (HS2-JQASYR), and every command in its menu says why and does nothing.
    // Kerf drops the close's data-action while it is unavailable, so find it by its name.
    const close = terminalTab.getByRole('button', { name: /^Close / }),
      tabWidth = async () => Math.round((await terminalTab.boundingBox())!.width);
    const expectLocked = async () => {
      await expect(close).toHaveCount(1);
      await expect(close).toBeDisabled();
      await expect(close).toHaveAccessibleDescription(readOnly);
      await terminalTab.getByRole('tab').focus();
      await page.keyboard.press('Delete');
      await expect(terminalTab).toHaveCount(1);
      await terminalTab.click({ button: 'right' });
      for (const name of ['Rename…', 'Close Tab', 'Close All Tabs']) {
        const item = menu.getByRole('menuitem', { name, exact: true });
        await expect(item).toHaveAttribute('aria-disabled', 'true');
        await expect(item).toHaveAttribute('title', readOnly);
      }
      await menu.getByRole('menuitem', { name: 'Rename…' }).click({ force: true });
      await expect(page.locator('[name="terminal-name"]')).not.toBeVisible();
      await page.keyboard.press('Escape');
    };
    await expectLocked();
    const lockedWidth = await tabWidth();
    await terminalTab.getByRole('tab').click();
    await expect(drawer.locator('[data-component="terminal-viewport"]')).toHaveCount(0);
    for (const [width, height] of [
      [1440, 900],
      [1024, 768],
      [390, 844],
      [1440, 900],
    ] as const) {
      await page.setViewportSize({ width, height });
      await expect(notice).toBeVisible();
      await terminalTab.click({ button: 'right' });
      await expect(page.getByRole('menu', { name: 'Terminal Tab Actions' })).toBeVisible();
      await page.screenshot({
        path: `target/visual-captures/hs2-x8e1m2-read-only-menu-${width}x${height}.png`,
        animations: 'disabled',
      });
      await page.keyboard.press('Escape');
    }

    // The host upgrades this computer while the tab stays open: one grants event, one session read.
    role = 'read_write';
    const before = sessionReads.length;
    pushGrantsEvent();
    await expect(notice).toHaveCount(0);
    expect(sessionReads.length).toBe(before + 1);
    await expect(drawer.locator('[data-component="terminal-viewport"]')).toContainText('Live remote output');
    expect(attached).toHaveLength(1);
    await expect(close).toBeEnabled();
    await expect(terminalTab.locator('[data-action="close-terminal-tab"]')).toHaveCount(1);
    // The close was there all along, so the role change does not resize the tab.
    expect(Math.abs((await tabWidth()) - lockedWidth)).toBeLessThanOrEqual(1);
    await terminalTab.click({ button: 'right' });
    await expect(menu.getByRole('menuitem', { name: 'Rename…' })).not.toHaveAttribute('aria-disabled', 'true');
    await page.screenshot({
      path: 'target/visual-captures/hs2-x8e1m2-upgraded-menu-1440x900.png',
      animations: 'disabled',
    });
    await page.keyboard.press('Escape');

    // And downgrades it again: the drawer locks without a refused action first.
    role = 'read_only';
    pushGrantsEvent();
    await expect(notice).toContainText(readOnly);
    expect(sessionReads.length).toBe(before + 2);
    await expectLocked();
    expect(writes).toEqual([]);
  } finally {
    await server.stop(page).catch(() => undefined);
  }
});

test('HS2-FGE5TH shows a closing remote terminal tab busy until the host answers', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const binding = '01M7S5JGSGWFWB3A2WHJ0P2NTD',
      remoteId = `remote:${binding}:${server.checkoutId}`,
      apiPath = `/__hotsheet/project-api/${encodeURIComponent(remoteId)}`;
    let sessions = [
      { id: 'slow-shell', cwd: remoteId, alive: true, busy: false },
      { id: 'other-shell', cwd: remoteId, alive: true, busy: false },
    ];
    const deletes: string[] = [];
    let answer: (status: number) => void = () => undefined;
    await page.addInitScript((root) => {
      localStorage.setItem('hotsheet.open-projects', JSON.stringify([root]));
    }, remoteId);
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: {
          id: remoteId,
          root: remoteId,
          name: 'Slow host · Launch',
          remoteHost: 'Slow host',
          stores: [],
          apiPath,
        },
      }),
    );
    await page.route('**/__hotsheet/remotes', (route) => route.fulfill({ json: [] }));
    await page.route(/\/__hotsheet\/remotes\/[^/]+\/session$/, (route) => {
      const now = Math.floor(Date.now() / 1000);
      return route.fulfill({
        json: {
          binding_id: binding,
          device: {
            role: 'read_write',
            renewed_at: now,
            expires_at: now + 90 * 86_400,
            idle_expires_at: now + 30 * 86_400,
            reminder_day: null,
            renewal_requested_at: null,
          },
        },
      });
    });
    await page.routeWebSocket(/\/__hotsheet\/project-api\/remote[^/]+\/terminals\/[^/]+\/attach/, (socket) => {
      socket.send(Buffer.from('Remote output\r\n'));
    });
    await page.routeWebSocket(/\/__hotsheet\/project-api\/remote[^/]+\/ws\/sync/, () => undefined);
    await page.context().route(`**${apiPath}/**`, async (route) => {
      const request = route.request();
      const incoming = new URL(request.url());
      const path = incoming.pathname
        .slice(apiPath.length)
        .replace(`/checkouts/${encodeURIComponent(remoteId)}`, `/checkouts/${server.checkoutId}`);
      if (path === '/terminals' && request.method() === 'GET') return route.fulfill({ json: sessions });
      // The slow host: each close waits until the test answers it.
      if (/^\/terminals\/[^/]+$/.test(path) && request.method() === 'DELETE') {
        deletes.push(path);
        const status = await new Promise<number>((resolve) => {
          answer = resolve;
        });
        if (status === 204) sessions = sessions.filter((item) => `/terminals/${item.id}` !== path);
        return status === 204 ? route.fulfill({ status }) : route.fulfill({ status, json: { error: 'host busy' } });
      }
      if (path === '/connections' || path === '/drive/sessions') return route.fulfill({ json: [] });
      if (path === '/ws/poll') return route.fulfill({ json: { cursor: 0, events: [], overflow: false } });
      try {
        const response = await proxyFetch(route, {
          url: `${server.url}${path}${incoming.search}`,
          headers: { ...request.headers(), 'X-Hotsheet-Secret': server.secret },
          timeout: 60_000,
        });
        await route.fulfill({ response });
      } catch {
        await route.abort().catch(() => undefined);
      }
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
    const drawer = page.locator('[data-component="terminal-drawer"]'),
      slow = drawer.locator('[data-tab-kind="terminal"][data-terminal-id="slow-shell"]'),
      close = slow.getByRole('button', { name: /^Close / });
    await expect(slow).toHaveCount(1);
    await slow.getByRole('tab').click();

    // Asked once: the tab stays, busy, without its close while the host works (Kerf `pending`).
    const expectClosing = async () => {
      await expect(slow).toHaveAttribute('data-closing', 'true');
      await expect(slow).toHaveAttribute('aria-busy', 'true');
      await expect(close).toHaveCount(0);
    };
    const before = Math.round((await slow.boundingBox())!.width);
    await close.click();
    await expectClosing();
    await expect.poll(() => deletes.length).toBe(1);
    // The busy tab keeps its place and width in the strip.
    expect(Math.abs(Math.round((await slow.boundingBox())!.width) - before)).toBeLessThanOrEqual(1);
    for (const [width, height] of [
      [1440, 900],
      [1024, 768],
      [390, 844],
      [1440, 900],
    ] as const) {
      await page.setViewportSize({ width, height });
      await expectClosing();
      await page.screenshot({
        path: `target/visual-captures/hs2-fge5th-closing-${width}x${height}.png`,
        animations: 'disabled',
      });
    }
    // Asking again does not send a second close.
    await slow.getByRole('tab').focus();
    await page.keyboard.press('Delete');
    await expectClosing();
    expect(deletes).toHaveLength(1);

    // Refused: the tab is ordinary again and can be closed again.
    answer(503);
    await expect(slow).not.toHaveAttribute('data-closing', 'true');
    await expect(close).toBeEnabled();
    await close.click();
    await expectClosing();
    await expect.poll(() => deletes.length).toBe(2);

    // Confirmed: the tab leaves the drawer.
    answer(204);
    await expect(slow).toHaveCount(0);
    await expect(drawer.locator('[data-tab-kind="terminal"][data-terminal-id="other-shell"]')).toHaveCount(1);
  } finally {
    await server.stop(page).catch(() => undefined);
  }
});
