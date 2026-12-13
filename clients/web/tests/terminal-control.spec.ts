import { execFile } from 'node:child_process';
import { mkdir, mkdtemp, realpath, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { promisify } from 'node:util';

import { expect, type Page, test, type WebSocket } from '@playwright/test';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import { isolateMachineHome } from '../scripts/test-ai-tool-isolation.mjs';
import { CHANGE_WS_MUX_PATH, parseChangeWsMessage } from '../src/change-ws-mux';
import { toolBinary } from '../src/project-bridge';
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
  const withheld = { count: 0 };
  await page.routeWebSocket(`**${CHANGE_WS_MUX_PATH}`, (client) => {
    const server = client.connectToServer();
    server.onMessage((payload) => {
      if (typeof payload === 'string') {
        const frame = parseChangeWsMessage(JSON.parse(payload));
        if (frame?.type === 'event') {
          const event = JSON.parse(frame.data) as { kind?: string; id?: string; cursor?: number };
          if (event.kind === 'terminal_question' && event.id === 'control-shell') {
            withheld.count += 1;
            client.send(
              JSON.stringify({
                ...frame,
                data: JSON.stringify({ cursor: event.cursor, store: '', kind: 'withheld', id: '', slug: '' }),
              }),
            );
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
      localStorage.setItem('hotsheet.workspace.active-project-root.v1', remembered[0]);
      localStorage.setItem('hotsheet.terminals.drawer-open', 'true');
    }, roots);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await expect.poll(() => opened.size).toBe(2);
    const first = opened.get(roots[0])!;
    const second = opened.get(roots[1])!;
    await expect(tab(page, first)).toBeVisible();
    await expect(tab(page, second)).toBeVisible();
    await expect(page.getByRole('dialog', { name: 'Set up ticket support' })).toBeHidden();
    expect(first.terminalControlServerId).toBeTruthy();
    expect(second.terminalControlServerId).toBe(first.terminalControlServerId);
    await expect.poll(() => control.filter((entry) => entry.ready && !entry.socket.isClosed())).toHaveLength(1);

    const original = control[0];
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
