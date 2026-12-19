import { execFile } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, realpath, rm, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { promisify } from 'node:util';

import { expect, type Page, test, type WebSocket } from '@playwright/test';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import { isolateMachineHome } from '../scripts/test-ai-tool-isolation.mjs';
import { type ChangeEvent, type PollResponse } from '../src/api';
import { CHANGE_MUX_PATH, multiplexChangePolls, parseChangeMuxRequest } from '../src/change-mux-bridge';
import { CHANGE_WS_MUX_PATH, parseChangeWsMessage } from '../src/change-ws-mux';
import {
  closeRemoteServerSessions,
  openReviewedRemoteProject,
  proxyProjectRequest,
  toolBinary,
} from '../src/project-bridge';
import { type RemoteServerView, useRemoteRegistryServer } from '../src/remote-projects/host';
import { remoteProjectId } from '../src/remote-projects/identity';
import { installProjectWebSocketBridge } from '../src/terminal-ws-bridge';
import { defined } from '../src/test-defined';
import { realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';
import { printThenEcho } from './terminal-fixture-command';

const execute = promisify(execFile);

async function createCheckout(root: string, privateHome: string) {
  await mkdir(root);
  const env = isolateMachineHome(privateHome, {
    ...withoutGitRepositoryEnv(process.env),
    GIT_AUTHOR_NAME: 'Hot Sheet browser test',
    GIT_AUTHOR_EMAIL: 'browser@example.invalid',
    GIT_COMMITTER_NAME: 'Hot Sheet browser test',
    GIT_COMMITTER_EMAIL: 'browser@example.invalid',
  });
  await execute(toolBinary(), ['init', '--standalone', '--at', `${root}.hs2`, '--prefix', 'CT'], {
    cwd: root,
    env,
  });
}

interface OpenedProject {
  id: string;
  root: string;
  name: string;
  apiPath: string;
  terminalControlServerId?: string;
}

interface ControlSocket {
  socket: WebSocket;
  ready: boolean;
  questions: number;
}

function watchedSockets(page: Page) {
  const control: ControlSocket[] = [];
  const io: WebSocket[] = [];
  page.on('websocket', (socket) => {
    const path = new URL(socket.url()).pathname;
    if (path.endsWith('/terminals/control-shell/attach')) io.push(socket);
    if (!path.endsWith('/rt/terminal/ws')) return;
    const entry: ControlSocket = { socket, ready: false, questions: 0 };
    control.push(entry);
    socket.on('framereceived', ({ payload }) => {
      if (typeof payload !== 'string') return;
      const data = JSON.parse(payload) as { type?: string; data?: { kind?: string; id?: string } };
      if (data.type === 'welcome') entry.ready = true;
      if (data.type === 'event' && data.data?.kind === 'terminal_question' && data.data.id === 'control-shell')
        entry.questions += 1;
    });
  });
  return { control, io };
}

async function withholdLegacyQuestions(page: Page) {
  const withheld = {
    count: 0,
    subscribed: new Set<string>(),
    filter(event: ChangeEvent): ChangeEvent {
      if (event.kind !== 'terminal_question' || event.id !== 'control-shell') return event;
      this.count += 1;
      return { cursor: event.cursor, store: '', kind: 'withheld', id: '', slug: '' };
    },
  };
  await page.routeWebSocket(`**${CHANGE_WS_MUX_PATH}`, (client) => {
    const server = client.connectToServer();
    server.onMessage((payload) => {
      if (typeof payload === 'string') {
        const frame = parseChangeWsMessage(JSON.parse(payload));
        if (frame?.type === 'subscribed') withheld.subscribed.add(frame.project);
        if (frame?.type === 'event') {
          const event = JSON.parse(frame.data) as ChangeEvent;
          const filtered = withheld.filter(event);
          if (filtered !== event) {
            client.send(JSON.stringify({ ...frame, data: JSON.stringify(filtered) }));
            return;
          }
        }
      }
      client.send(payload);
    });
  });
  return withheld;
}

async function terminalRequest(page: Page, project: OpenedProject, path: string, method: string, body?: object) {
  return page.evaluate(
    async ({ url, method, body }) =>
      (
        await fetch(url, {
          method,
          ...(body ? { headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) } : {}),
        })
      ).status,
    { url: `${project.apiPath}${path}`, method, body },
  );
}

function tab(page: Page, project: OpenedProject) {
  return page.locator(`[data-tab-kind="project"][data-project-id="${project.id}"]`).getByRole('tab');
}

async function closeProject(page: Page, project: OpenedProject) {
  await tab(page, project).click({ button: 'right' });
  await page
    .getByRole('menu', { name: 'Project Tab Actions' })
    .getByRole('menuitem', { name: 'Close Tab', exact: true })
    .click();
  await page
    .getByRole('dialog', { name: `Close ${project.name}?` })
    .getByRole('button', { name: 'Close Project' })
    .click();
  await expect(tab(page, project)).toHaveCount(0);
}

// The ordinary Vite bridge starts its native bootstrap server in a private home. Both checkouts
// and their terminal use that server. The harness withholds only this terminal's legacy questions.
test('shares terminal control while I/O is parked and hands off the closed project route (HS2-3Z0TNH)', async ({
  page,
}, testInfo) => {
  const parent = await realpath(await mkdtemp(join(tmpdir(), 'hs2-terminal-control-')));
  const roots = ['Control Alpha', 'Control Beta'].map((name) => join(parent, name));
  const opened = new Map<string, OpenedProject>();
  const { control, io } = watchedSockets(page);
  let terminalProject: OpenedProject | undefined;

  try {
    await Promise.all(roots.map((root, index) => createCheckout(root, join(parent, `seed-home-${index}`))));
    const legacy = await withholdLegacyQuestions(page);
    page.on('response', async (response) => {
      if (new URL(response.url()).pathname !== '/__hotsheet/projects/open' || !response.ok()) return;
      const result = (await response.json()) as OpenedProject;
      opened.set(result.root, result);
    });
    await page.addInitScript((remembered) => {
      localStorage.setItem('hotsheet.open-projects', JSON.stringify(remembered));
      localStorage.setItem('hotsheet.workspace.active-project-root.v1', remembered[0]!);
      localStorage.setItem('hotsheet.terminals.drawer-open', 'true');
    }, roots);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await expect.poll(() => opened.size).toBe(2);
    const first = opened.get(defined(roots[0]))!;
    const second = opened.get(defined(roots[1]))!;
    await expect(tab(page, first)).toBeVisible();
    await expect(tab(page, second)).toBeVisible();
    await expect(page.getByRole('dialog', { name: 'Set up ticket support' })).toBeHidden();
    expect(first.terminalControlServerId).toBeTruthy();
    expect(second.terminalControlServerId).toBe(first.terminalControlServerId);
    await expect.poll(() => control.filter((entry) => entry.ready && !entry.socket.isClosed())).toHaveLength(1);

    const original = defined(control[0]);
    const ownerPath = new URL(original.socket.url()).pathname;
    const owner = [first, second].find((project) => ownerPath === `${project.apiPath}/rt/terminal/ws`);
    if (!owner) throw new Error('The control socket did not follow either opened checkout.');
    const survivor = owner === first ? second : first;
    await tab(page, owner).click();
    await expect(tab(page, owner)).toHaveAttribute('aria-selected', 'true');
    terminalProject = survivor;
    expect(
      await terminalRequest(page, survivor, '/terminals', 'POST', {
        ...printThenEcho('CONTROL READY\\r\\n'),
        id: 'control-shell',
        cwd: survivor.root,
      }),
    ).toBe(200);
    await tab(page, survivor).click();
    // Open the drawer fresh so its ordinary read finds the shell started through the fixture API.
    await page.getByRole('button', { name: 'Hide Terminal Drawer', exact: true }).click();
    await page.getByRole('button', { name: 'Show Terminal Drawer', exact: true }).click();
    const shell = page.locator(
      '[data-component="terminal-drawer"] [data-tab-kind="terminal"][data-terminal-id="control-shell"]',
    );
    await expect(shell).toBeVisible();
    await shell.click();
    const surface = page.locator(
      `[data-component="terminal-viewport"][data-project-id="${survivor.id}"][data-terminal-id="control-shell"]`,
    );
    await expect(surface.locator('.xterm-rows')).toContainText('CONTROL READY');
    await expect.poll(() => io.filter((socket) => !socket.isClosed())).toHaveLength(1);
    await tab(page, owner).click();
    await expect(tab(page, owner)).toHaveAttribute('aria-selected', 'true');
    await expect(
      page.locator('[data-terminal-viewport-parking] [data-terminal-id="control-shell"][data-parked="true"]'),
    ).toHaveCount(1);
    await expect.poll(() => io.filter((socket) => !socket.isClosed())).toHaveLength(0);

    const firstQuestion = 'Which synthetic path should the hidden session use?';
    expect(
      await terminalRequest(page, survivor, '/terminals/control-shell/question', 'POST', {
        question: firstQuestion,
        tool_use_id: 'synthetic-control-first',
      }),
    ).toBe(204);
    await expect.poll(() => original.questions).toBe(1);
    await expect.poll(() => legacy.count).toBeGreaterThan(0);
    const popup = page.getByRole('dialog', { name: 'AI waiting for your answer' });
    for (const [label, width] of [
      ['wide', 1440],
      ['medium', 1024],
      ['narrow', 390],
      ['wide-again', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      await expect(popup).toBeVisible();
      await expect(popup).toContainText(firstQuestion);
      await waitForSettledMotion(page);
      await page.screenshot({ path: testInfo.outputPath(`hs2-3z0tnh-control-${label}.png`) });
      if (label === 'narrow') {
        await page.emulateMedia({ colorScheme: 'dark' });
        await waitForSettledMotion(page);
        await expect(popup).toContainText(firstQuestion);
        await page.screenshot({ path: testInfo.outputPath('hs2-3z0tnh-control-narrow-dark.png') });
        await page.emulateMedia({ colorScheme: 'light' });
      }
    }
    expect(control.filter((entry) => entry.ready && !entry.socket.isClosed())).toEqual([original]);
    expect(io.filter((socket) => !socket.isClosed())).toHaveLength(0);
    await popup.getByRole('button', { name: 'Minimize Question', exact: true }).click();

    await closeProject(page, owner);
    await expect.poll(() => original.socket.isClosed()).toBe(true);
    await expect.poll(() => control.filter((entry) => entry.ready && !entry.socket.isClosed())).toHaveLength(1);
    const remaining = control.find((entry) => entry.ready && !entry.socket.isClosed())!;
    expect(new URL(remaining.socket.url()).pathname).toBe(`${survivor.apiPath}/rt/terminal/ws`);
    await expect(tab(page, survivor)).toHaveAttribute('aria-selected', 'true');
    const secondQuestion = 'Can the surviving checkout receive another question?';
    expect(
      await terminalRequest(page, survivor, '/terminals/control-shell/question', 'POST', {
        question: secondQuestion,
        tool_use_id: 'synthetic-control-after-close',
      }),
    ).toBe(204);
    await expect.poll(() => remaining.questions).toBe(1);
    await expect(popup).toContainText(secondQuestion);
    expect(await terminalRequest(page, survivor, '/terminals/control-shell', 'DELETE')).toBe(204);
    terminalProject = undefined;
    await expect(popup).toBeHidden();
    await closeProject(page, survivor);
    await expect.poll(() => remaining.socket.isClosed()).toBe(true);
    expect(control.filter((entry) => !entry.socket.isClosed())).toHaveLength(0);
  } finally {
    if (terminalProject)
      await terminalRequest(page, terminalProject, '/terminals/control-shell', 'DELETE').catch(() => {});
    await rm(parent, { recursive: true, force: true });
  }
});

test('shares authenticated remote terminal control and hands off to the other reviewed checkout (HS2-3Z0TNH)', async ({
  page,
}, testInfo) => {
  const peer = await realTicketServer({ canonicalRoot: true });
  const legacy = await withholdLegacyQuestions(page);
  const bridge = createServer((request, response) => {
    if (request.url !== CHANGE_MUX_PATH) {
      response.writeHead(404).end();
      return;
    }
    const headers = {
      'access-control-allow-origin': '*',
      'access-control-allow-headers': 'content-type',
      'access-control-allow-methods': 'POST, OPTIONS',
      'content-type': 'application/json',
    };
    if (request.method === 'OPTIONS') {
      response.writeHead(204, headers).end();
      return;
    }
    const closed = new AbortController();
    response.once('close', () => {
      closed.abort();
    });
    void (async () => {
      request.setEncoding('utf8');
      let json = '';
      for await (const part of request) json += String(part);
      const requested = parseChangeMuxRequest(JSON.parse(json));
      if (typeof requested === 'string') {
        response.writeHead(400, headers).end(JSON.stringify({ error: requested }));
        return;
      }
      const result = await multiplexChangePolls(
        requested,
        (project, path, signal) =>
          proxyProjectRequest(project, path, new Request('http://bridge.invalid' + path), signal),
        closed.signal,
      );
      if (closed.signal.aborted) return;
      for (const reply of result.results) {
        const body = reply.body as PollResponse | undefined;
        if (reply.status !== 200 || !Array.isArray(body?.events)) continue;
        legacy.subscribed.add(reply.project);
        body.events = body.events.map((event) => legacy.filter(event));
      }
      response.writeHead(200, headers).end(JSON.stringify(result));
    })().catch(() => {
      response.destroy();
    });
  });
  installProjectWebSocketBridge({ httpServer: bridge });
  const home = await mkdtemp(join(tmpdir(), 'hs2-remote-control-'));
  const previousHome = process.env.HOTSHEET_HOME;
  const bindingId = '01ARZ3NDEKTSV4RRFFQ69G5FAV';
  const { control, io } = watchedSockets(page);

  try {
    const otherRoot = join(home, 'Other checkout');
    await mkdir(otherRoot);
    const other = await peer.request<{ id: string }>('/checkouts', 'POST', {
      root: otherRoot,
      stores: [peer.store],
    });
    const checkouts = [
      { id: peer.checkoutId, name: 'Alpha', state: 'available', sources: [] },
      { id: other.id, name: 'Beta', state: 'available', sources: [] },
    ];
    const origin = 'http://127.0.0.1:4999';
    const post = (path: string, body: object, headers: Record<string, string> = { origin }) =>
      fetch(peer.url + '/remote-auth/' + path, {
        method: 'POST',
        headers: { 'content-type': 'application/json', ...headers },
        body: JSON.stringify(body),
      });
    const pair = await post('pair', { label: 'Synthetic terminal control client' });
    expect(pair.status).toBe(201);
    const { id, challenge } = (await pair.json()) as { id: string; challenge: string };
    expect((await post('owner/approve', { id, role: 'read_write' }, { 'x-hotsheet-secret': peer.secret })).status).toBe(
      204,
    );
    const redeem = await post('redeem', { id, challenge });
    expect(redeem.status).toBe(200);
    const proof = (name: string) =>
      defined(
        redeem.headers
          .getSetCookie()
          .find((value) => value.startsWith(name + '='))
          ?.split(';')[0],
      ).slice(name.length + 1);
    const token = proof('hs2_remote_session'),
      csrf = proof('hs2_remote_csrf');
    if (!token || !csrf) throw new Error('Synthetic peer did not issue pairing proof.');
    const { server_id } = (await redeem.json()) as { server_id: string };
    const binding: RemoteServerView = {
      id: bindingId,
      label: 'Synthetic host',
      origin: peer.url,
      identity: { server_id, ca_fingerprint: null },
      revision: 1,
      revoked: false,
      last_failure: null,
      last_confirmed_checkouts: [],
      stale: false,
    };
    process.env.HOTSHEET_HOME = home;
    await writeFile(join(home, 'remotes.json'), JSON.stringify({ servers: [binding] }));
    // The browser uses a private Node bridge with stock route and session handling. Replace only
    // its OS credential store reads with the session issued by this real fixture server.
    useRemoteRegistryServer(async (_method, path) => {
      if (path.endsWith('/checkouts')) return Response.json({ remote: binding, host_name: binding.label, checkouts });
      if (path.endsWith('/bridge-connection'))
        return Response.json({
          binding,
          credentials: { bearer_secret: 'session:' + token, session_origin: origin, session_csrf: csrf },
        });
      return new Response(null, { status: 404 });
    });
    bridge.listen(0, '127.0.0.1');
    await once(bridge, 'listening');
    const address = bridge.address();
    if (!address || typeof address === 'string') throw new Error('Private remote bridge did not bind.');
    const base = `http://127.0.0.1:${address.port}`;
    const projects = await Promise.all(
      checkouts.map(async (checkout) => {
        const project = await openReviewedRemoteProject(bindingId, checkout.id);
        if (!project.changeMuxPath) throw new Error('The fixture did not advertise its change multiplexer.');
        return { ...project, apiPath: base + project.apiPath, changeMuxPath: base + project.changeMuxPath };
      }),
    );
    expect(projects[0]?.remoteTerminalControlId).toBeTruthy();
    expect(projects[0]?.remoteTerminalControlId).toBe(defined(projects[1]).remoteTerminalControlId);

    await page.route('**/__hotsheet/remotes**', (route) => {
      const path = new URL(route.request().url()).pathname;
      if (path === '/__hotsheet/remotes') return route.fulfill({ json: [binding] });
      if (path === '/__hotsheet/remotes/selected-projects')
        return route.fulfill({
          json: checkouts.map((checkout) => ({ binding_id: bindingId, checkout_id: checkout.id })),
        });
      if (path.endsWith('/checkouts')) return route.fulfill({ json: { remote: binding, checkouts } });
      if (path.endsWith('/session'))
        return route.fulfill({ json: { binding_id: bindingId, device: { role: 'read_write' } } });
      const checkout = /\/projects\/([^/]+)\/open$/.exec(path)?.[1];
      const opened = checkout && projects.find((project) => project.id === remoteProjectId(bindingId, checkout));
      if (opened) return route.fulfill({ status: 201, json: opened });
      return route.fulfill({ json: { selected: false } });
    });
    // The app's Fetch requests still use the production project proxy, while its WebSockets reach
    // the private bridge directly. Browser CORS is limited to this one disposable loopback peer.
    await page.route(base + '/__hotsheet/project-api/**', async (route) => {
      const incoming = route.request();
      const url = new URL(incoming.url());
      const project = projects.find((item) => incoming.url().startsWith(item.apiPath + '/'));
      const cors = {
        'access-control-allow-origin': '*',
        'access-control-allow-headers': 'content-type',
        'access-control-allow-methods': 'GET, POST, DELETE, OPTIONS',
      };
      if (incoming.method() === 'OPTIONS') return route.fulfill({ status: 204, headers: cors });
      if (!project) return route.fulfill({ status: 404, headers: cors });
      const path = incoming.url().slice(project.apiPath.length);
      const response = await proxyProjectRequest(
        project.id,
        path,
        new Request(url, { method: incoming.method(), headers: incoming.headers(), body: incoming.postData() }),
      );
      await route
        .fulfill({
          status: response.status,
          headers: { ...cors, 'content-type': response.headers.get('content-type') ?? 'application/json' },
          body: Buffer.from(await response.arrayBuffer()),
        })
        .catch(() => undefined);
    });
    await page.goto('/');
    await expect(page.locator('[data-tab-kind="project"]')).toHaveCount(2);
    for (const project of projects) await expect(tab(page, project)).toBeVisible();
    await expect.poll(() => projects.every((project) => legacy.subscribed.has(project.id))).toBe(true);
    await expect.poll(() => control.filter((entry) => entry.ready && !entry.socket.isClosed())).toHaveLength(1);
    const representative = control.find((entry) => entry.ready && !entry.socket.isClosed())!;
    const opened = projects.find((project) =>
      representative.socket.url().startsWith(project.apiPath.replace(/^http:/, 'ws:') + '/'),
    );
    if (!opened) throw new Error('Terminal control did not use an admitted remote route.');
    const survivor = projects.find((project) => project !== opened)!;
    await tab(page, opened).click();

    expect(
      await terminalRequest(page, survivor, '/terminals', 'POST', {
        ...printThenEcho('REMOTE CONTROL READY'),
        id: 'control-shell',
        cwd: survivor.root,
      }),
    ).toBe(200);
    expect(
      await terminalRequest(page, survivor, '/terminals/control-shell/question', 'POST', {
        question: 'Which synthetic path should the remote terminal use?',
        tool_use_id: 'synthetic-remote-question',
      }),
    ).toBe(204);
    await expect.poll(() => representative.questions).toBe(1);
    await expect.poll(() => legacy.count).toBeGreaterThan(0);
    const popup = page.getByRole('dialog', { name: 'AI waiting for your answer' });
    const reconnectFailure = page.getByText(/^Could not reconnect Synthetic host/);
    for (const [label, width] of [
      ['wide', 1440],
      ['medium', 1024],
      ['phone', 390],
      ['wide-again', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      await expect(popup).toContainText('Which synthetic path should the remote terminal use?');
      await expect(reconnectFailure).toHaveCount(0);
      await waitForSettledMotion(page);
      await page.screenshot({ path: testInfo.outputPath('hs2-3z0tnh-remote-control-' + label + '.png') });
      if (label === 'phone') {
        await page.emulateMedia({ colorScheme: 'dark' });
        await waitForSettledMotion(page);
        await page.screenshot({ path: testInfo.outputPath('hs2-3z0tnh-remote-control-phone-dark.png') });
        await page.emulateMedia({ colorScheme: 'light' });
      }
    }
    await popup.getByRole('button', { name: 'Minimize Question', exact: true }).click();
    expect(control.filter((entry) => !entry.socket.isClosed())).toEqual([representative]);
    expect(io).toHaveLength(0);

    await closeProject(page, opened);
    await expect.poll(() => representative.socket.isClosed()).toBe(true);
    await expect.poll(() => control.filter((entry) => entry.ready && !entry.socket.isClosed())).toHaveLength(1);
    const remaining = control.find((entry) => entry.ready && !entry.socket.isClosed())!;
    expect(new URL(remaining.socket.url()).pathname).toBe(
      `${new URL(survivor.apiPath).pathname}/terminal-control/${survivor.remoteTerminalControlId!}/rt/terminal/ws`,
    );
    expect(
      await terminalRequest(page, survivor, '/terminals/control-shell/question', 'POST', {
        question: 'Did the surviving remote route receive this question?',
        tool_use_id: 'synthetic-remote-handoff',
      }),
    ).toBe(204);
    await expect.poll(() => remaining.questions).toBe(1);
    await expect(popup).toContainText('Did the surviving remote route receive this question?');
    await expect(reconnectFailure).toHaveCount(0);
    expect(io).toHaveLength(0);
    expect(await terminalRequest(page, survivor, '/terminals/control-shell', 'DELETE')).toBe(204);
    await closeProject(page, survivor);
    await expect.poll(() => remaining.socket.isClosed()).toBe(true);
  } finally {
    closeRemoteServerSessions(bindingId);
    await page.close();
    if (bridge.listening)
      await new Promise<void>((resolve) => {
        bridge.close(() => {
          resolve();
        });
      });
    useRemoteRegistryServer(undefined);
    if (previousHome === undefined) delete process.env.HOTSHEET_HOME;
    else process.env.HOTSHEET_HOME = previousHome;
    await rm(home, { recursive: true, force: true });
    await peer.stop();
  }
});
