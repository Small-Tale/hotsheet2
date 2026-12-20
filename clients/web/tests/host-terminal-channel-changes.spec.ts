import { execFile } from 'node:child_process';
import { mkdir, mkdtemp, realpath, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { promisify } from 'node:util';

import { expect, type Locator, type Page, test, type TestInfo } from '@playwright/test';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import { isolateMachineHome } from '../scripts/test-ai-tool-isolation.mjs';
import { type ChangeEvent } from '../src/api';
import { CHANGE_WS_MUX_PATH, parseChangeWsMessage } from '../src/change-ws-mux';
import { toolBinary } from '../src/project-bridge';
import { defined } from '../src/test-defined';
import { waitForSettledMotion } from './settled-motion';
import { printThenEcho } from './terminal-fixture-command';

// HS2-C47C43: an open project takes the host latest-value kinds from its host channel and terminal
// renames from Terminal control's terminal channel. The ordinary Vite bridge starts its native
// bootstrap server in a private home; the harness withholds these kinds from the legacy change
// stream, so only the channels can deliver them. Synthetic checkout, terminal and names only.

const execute = promisify(execFile);
const WITHHELD = new Set(['terminal_renamed', 'feature_settings']);

interface OpenedProject {
  id: string;
  root: string;
  name: string;
  apiPath: string;
  terminalControlServerId?: string;
}

async function createCheckout(root: string, privateHome: string) {
  await mkdir(root);
  const env = isolateMachineHome(privateHome, {
    ...withoutGitRepositoryEnv(process.env),
    GIT_AUTHOR_NAME: 'Hot Sheet browser test',
    GIT_AUTHOR_EMAIL: 'browser@example.invalid',
    GIT_COMMITTER_NAME: 'Hot Sheet browser test',
    GIT_COMMITTER_EMAIL: 'browser@example.invalid',
  });
  await execute(toolBinary(), ['init', '--standalone', '--at', `${root}.hs2`, '--prefix', 'HC'], {
    cwd: root,
    env,
  });
}

/**
 * Replace the withheld kinds on the legacy change stream with `withheld`, keeping its cursor. The
 * client runs that stream only until HS2-S17XGB removes it; `ran` says whether it opened (HS2-SEZK6F).
 */
async function withholdLegacyKinds(page: Page) {
  const withheld: string[] = [];
  let opened = false;
  await page.routeWebSocket(`**${CHANGE_WS_MUX_PATH}`, (client) => {
    opened = true;
    const server = client.connectToServer();
    server.onMessage((payload) => {
      if (typeof payload === 'string') {
        const frame = parseChangeWsMessage(JSON.parse(payload));
        if (frame?.type === 'event') {
          const event = JSON.parse(frame.data) as ChangeEvent;
          if (WITHHELD.has(event.kind)) {
            withheld.push(event.kind);
            const hidden: ChangeEvent = { cursor: event.cursor, store: '', kind: 'withheld', id: '', slug: '' };
            client.send(JSON.stringify({ ...frame, data: JSON.stringify(hidden) }));
            return;
          }
        }
      }
      client.send(payload);
    });
  });
  return { withheld, ran: () => opened };
}

/** The channel frames this page receives, by kind. */
function watchChannels(page: Page) {
  const frames: { channel: string; type: string; kind?: string; epoch?: unknown }[] = [];
  page.on('websocket', (socket) => {
    const channel = /\/rt\/(host|terminal)\/ws$/u.exec(new URL(socket.url()).pathname)?.[1];
    if (!channel) return;
    socket.on('framereceived', ({ payload }) => {
      if (typeof payload !== 'string') return;
      const frame = JSON.parse(payload) as { type?: string; data?: { kind?: string; epoch?: unknown } };
      frames.push({ channel, type: frame.type ?? '', kind: frame.data?.kind, epoch: frame.data?.epoch });
    });
  });
  return frames;
}

async function projectRequest(page: Page, project: OpenedProject, path: string, method: string, body?: object) {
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

async function captureWidths(page: Page, target: Locator, name: string, testInfo: TestInfo) {
  for (const [width, state] of [
    [1440, 'wide'],
    [900, 'medium'],
    [390, 'narrow'],
    [1440, 'wide-again'],
  ] as const) {
    await page.setViewportSize({ width, height: 900 });
    await page.emulateMedia({ colorScheme: state === 'narrow' ? 'dark' : 'light' });
    await expect(target).toBeVisible();
    await waitForSettledMotion(page);
    await page.screenshot({ path: testInfo.outputPath(`hs2-c47c43-${name}-${state}.png`) });
  }
  await page.emulateMedia({ colorScheme: 'light' });
}

test('HS2-C47C43 applies terminal renames and feature settings from their channels', async ({ page }, testInfo) => {
  test.setTimeout(180_000);
  const parent = await realpath(await mkdtemp(join(tmpdir(), 'hs2-host-terminal-channels-')));
  const root = join(parent, 'Channel Alpha');
  let opened: OpenedProject | undefined;
  let terminalStarted = false;
  try {
    await createCheckout(root, join(parent, 'seed-home'));
    const legacy = await withholdLegacyKinds(page);
    const frames = watchChannels(page);
    page.on('response', async (response) => {
      if (new URL(response.url()).pathname !== '/__hotsheet/projects/open' || !response.ok()) return;
      opened = (await response.json()) as OpenedProject;
    });
    await page.addInitScript((remembered) => {
      localStorage.setItem('hotsheet.open-projects', JSON.stringify([remembered]));
      localStorage.setItem('hotsheet.workspace.active-project-root.v1', remembered);
      localStorage.setItem('hotsheet.terminals.drawer-open', 'true');
    }, root);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await expect.poll(() => opened).toBeDefined();
    const project = defined(opened);
    expect(project.terminalControlServerId).toBeTruthy();
    await expect(page.getByRole('dialog', { name: 'Set up ticket support' })).toBeHidden();
    await expect
      .poll(() =>
        frames
          .filter((frame) => frame.type === 'welcome')
          .map((frame) => frame.channel)
          .sort(),
      )
      .toEqual(expect.arrayContaining(['host', 'terminal']));

    // A terminal rename reaches the drawer tab over the terminal channel.
    expect(
      await projectRequest(page, project, '/terminals', 'POST', {
        ...printThenEcho('CHANNEL READY\\r\\n'),
        id: 'channel-shell',
        cwd: project.root,
      }),
    ).toBe(200);
    terminalStarted = true;
    await page.getByRole('button', { name: 'Hide Terminal Drawer', exact: true }).click();
    await page.getByRole('button', { name: 'Show Terminal Drawer', exact: true }).click();
    const shell = page.locator(
      '[data-component="terminal-drawer"] [data-tab-kind="terminal"][data-terminal-id="channel-shell"]',
    );
    await expect(shell).toBeVisible();
    const name = 'Synthetic release shell';
    expect(await projectRequest(page, project, '/terminals/channel-shell/name', 'PUT', { name })).toBe(200);
    await expect(shell).toContainText(name);
    // While the legacy stream runs it withholds the kind, so only the channel delivered it.
    if (legacy.ran()) expect(legacy.withheld).toContain('terminal_renamed');
    expect(frames.some((frame) => frame.channel === 'terminal' && frame.kind === 'terminal_renamed')).toBe(true);
    await captureWidths(page, shell, 'terminal-renamed', testInfo);

    // A feature setting saved elsewhere reaches App Settings › Features over the host channel.
    await page.setViewportSize({ width: 1440, height: 1100 });
    await page.getByLabel('Settings View').click();
    await page.getByRole('navigation', { name: 'App Settings' }).getByRole('button', { name: 'Features' }).click();
    const drive = page.locator('[data-settings-category="features"]').getByRole('switch', { name: 'Drive with AI' });
    await expect(drive).toBeVisible();
    const before = await drive.isChecked();
    expect(await projectRequest(page, project, '/feature-settings', 'PUT', { drive: !before })).toBe(200);
    if (before) await expect(drive).not.toBeChecked();
    else await expect(drive).toBeChecked();
    // While the legacy stream runs it withholds the kind, so only the channel delivered it.
    if (legacy.ran()) expect(legacy.withheld).toContain('feature_settings');
    const latest = frames.find((frame) => frame.channel === 'host' && frame.kind === 'feature_settings');
    expect(latest?.type).toBe('latest');
    expect(latest?.epoch).toEqual(expect.any(String));
    await captureWidths(page, drive, 'feature-settings', testInfo);
    // Restore the machine choice.
    expect(await projectRequest(page, project, '/feature-settings', 'PUT', { drive: null })).toBe(200);
  } finally {
    if (opened && terminalStarted)
      await projectRequest(page, opened, '/terminals/channel-shell', 'DELETE').catch(() => undefined);
    await rm(parent, { recursive: true, force: true });
  }
});
