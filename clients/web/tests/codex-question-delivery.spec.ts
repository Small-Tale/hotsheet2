import { appendFile, copyFile, mkdir, writeFile } from 'node:fs/promises';
import { delimiter, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { expect, test } from '@playwright/test';

import type { TerminalInfo } from '../src/api';
import { desktopApp } from './desktop-draft-files-fixture';
import { openMockedProject } from './open-mocked-project';
import { waitForSettledMotion } from './settled-motion';
import { printThenEcho } from './terminal-fixture-command';

// HS2-M6VHW4: the portable fixture exits zero without a Codex queue confirmation.
// The actual adapter, answer route, snapshots, bridge and application handle that outcome.
// No installed provider, customer question or customer answer is used.
test('keeps an unconfirmed Codex answer visible across reconnect without resending (HS2-M6VHW4)', async ({
  context,
  baseURL,
  browserName,
}) => {
  test.setTimeout(120_000);
  const terminal = 'synthetic-uncertain-question',
    session = '00000000-0000-7000-8000-0000000000e4',
    suffix = process.platform === 'win32' ? '.exe' : '',
    repo = fileURLToPath(new URL('../../../', import.meta.url)),
    fixture = resolve(repo, process.env.CARGO_TARGET_DIR ?? 'target', `debug/hs-fake-agent${suffix}`);
  const app = await desktopApp(context, baseURL!, {
    seed: async ({ root, env }) => {
      const bin = join(root, 'synthetic-tools');
      await mkdir(bin);
      await copyFile(fixture, join(bin, `codex${suffix}`));
      const pathKey = Object.keys(env).find((key) => key.toLowerCase() === 'path') ?? 'PATH';
      env[pathKey] = `${bin}${delimiter}${env[pathKey] ?? ''}`;
    },
  });
  try {
    const home = join(app.server.root, 'synthetic-codex-home'),
      day = join(home, 'sessions/2026/12/15'),
      rollout = join(day, `rollout-2026-12-15T00-00-00-${session}.jsonl`),
      line = (value: unknown) => `${JSON.stringify(value)}\n`,
      now = () => new Date().toISOString();
    await mkdir(day, { recursive: true });
    await writeFile(rollout, line({ timestamp: now(), type: 'session_meta', payload: { id: session } }));
    await app.server.request('/terminals', 'POST', {
      id: terminal,
      connect: 'codex',
      ...printThenEcho(''),
      cwd: app.server.root,
    });
    const report = await fetch(`${app.server.url}/terminals/${terminal}/ai-connection`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'X-Hotsheet-Secret': app.server.secret },
      body: JSON.stringify({ agent: 'codex', session_id: session, codex_home: home }),
    });
    expect(report.status).toBe(204);
    const page = await app.launch();
    await openMockedProject(page);
    await appendFile(
      rollout,
      line({
        timestamp: now(),
        type: 'event_msg',
        payload: {
          type: 'item_completed',
          item: {
            type: 'AgentMessage',
            id: 'item_uncertain',
            delivery: 'async',
            questions: [
              {
                title: 'Which synthetic option should this session use for the next verification step?',
                options: ['Alpha', 'Beta'],
              },
            ],
          },
        },
      }),
    );
    const popup = page.locator('[data-component="halted-session-popup"]');
    await expect(popup).toBeVisible({ timeout: 30_000 });
    await popup.getByRole('radio', { name: 'Alpha', exact: true }).check();
    const response = page.waitForResponse(
      (response) =>
        response.request().method() === 'POST' && response.url().endsWith(`/terminals/${terminal}/question/answer`),
    );
    await popup.getByRole('button', { name: 'Send Answer', exact: true }).click();
    expect((await response).status()).toBe(202);
    const question = (await app.server.request<TerminalInfo[]>('/terminals')).find(
      (item) => item.id === terminal,
    )?.question;
    expect(question).toMatchObject({ tool_use_id: 'item_uncertain', delivery: 'uncertain' });
    const duplicate = await fetch(`${app.server.url}/terminals/${terminal}/question/answer`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'X-Hotsheet-Secret': app.server.secret },
      body: JSON.stringify({ tool_use_id: question!.tool_use_id, at: question!.at, native: true }),
    });
    expect(duplicate.status).toBe(409);
    await expect(popup).toContainText('Answer delivery unconfirmed');
    await expect(popup.getByRole('button', { name: 'Send Answer', exact: true })).toHaveCount(0);
    await expect(popup.getByRole('button', { name: 'Answer in terminal', exact: true })).toHaveCount(0);
    await expect(popup.getByRole('button', { name: 'Open Session', exact: true })).toBeVisible();

    // Reload the client, not the server: the question snapshot retains uncertainty.
    await popup.getByRole('button', { name: 'Minimize Question', exact: true }).click();
    const restore = page.locator('[data-minimized-tickets-control="single"]');
    await expect(restore).toHaveAttribute('aria-label', /Delivery unconfirmed/);
    await page.reload();
    await expect(restore).toBeVisible({ timeout: 30_000 });
    await expect(restore).toHaveAttribute('aria-label', /Delivery unconfirmed/);
    await restore.click();
    for (const colorScheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme });
      for (const [label, width] of [
        ['wide', 1280],
        ['medium', 900],
        ['narrow', 390],
        ['wide-return', 1280],
      ] as const) {
        await page.setViewportSize({ width, height: 844 });
        await expect(popup).toContainText('Answer delivery unconfirmed');
        await expect(popup.getByRole('button', { name: 'Open Session', exact: true })).toBeVisible();
        await waitForSettledMotion(page);
        await page.screenshot({ path: `target/visual-captures/hs2-m6vhw4-${browserName}-${colorScheme}-${label}.png` });
      }
    }
    await appendFile(
      rollout,
      line({
        timestamp: now(),
        type: 'event_msg',
        payload: {
          type: 'item_completed',
          item: { type: 'UserMessage', id: 'synthetic-consumed-answer' },
        },
      }),
    );
    await expect(popup).toHaveCount(0, { timeout: 30_000 });
  } finally {
    await app.stop();
  }
});

// HS2-56T9X6: a Codex prompt may ask two questions with the same title. Each keeps its own answer:
// the in-app prompt submits both, and the real answer route accepts them by position. Synthetic only.
test('answers a Codex prompt that repeats a question title (HS2-56T9X6)', async ({ context, baseURL }) => {
  test.setTimeout(120_000);
  const terminal = 'synthetic-repeated-titles',
    session = '00000000-0000-7000-8000-0000000000e5',
    suffix = process.platform === 'win32' ? '.exe' : '',
    repo = fileURLToPath(new URL('../../../', import.meta.url)),
    fixture = resolve(repo, process.env.CARGO_TARGET_DIR ?? 'target', `debug/hs-fake-agent${suffix}`);
  const app = await desktopApp(context, baseURL!, {
    seed: async ({ root, env }) => {
      const bin = join(root, 'synthetic-tools');
      await mkdir(bin);
      await copyFile(fixture, join(bin, `codex${suffix}`));
      const pathKey = Object.keys(env).find((key) => key.toLowerCase() === 'path') ?? 'PATH';
      env[pathKey] = `${bin}${delimiter}${env[pathKey] ?? ''}`;
    },
  });
  try {
    const home = join(app.server.root, 'synthetic-codex-home'),
      day = join(home, 'sessions/2026/12/17'),
      rollout = join(day, `rollout-2026-12-17T00-00-00-${session}.jsonl`),
      line = (value: unknown) => `${JSON.stringify(value)}\n`,
      now = () => new Date().toISOString();
    await mkdir(day, { recursive: true });
    await writeFile(rollout, line({ timestamp: now(), type: 'session_meta', payload: { id: session } }));
    await app.server.request('/terminals', 'POST', {
      id: terminal,
      connect: 'codex',
      ...printThenEcho(''),
      cwd: app.server.root,
    });
    const report = await fetch(`${app.server.url}/terminals/${terminal}/ai-connection`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'X-Hotsheet-Secret': app.server.secret },
      body: JSON.stringify({ agent: 'codex', session_id: session, codex_home: home }),
    });
    expect(report.status).toBe(204);
    const page = await app.launch();
    await openMockedProject(page);
    const title = 'Which synthetic option fits this step?';
    await appendFile(
      rollout,
      line({
        timestamp: now(),
        type: 'event_msg',
        payload: {
          type: 'item_completed',
          item: {
            type: 'AgentMessage',
            id: 'item_repeated',
            delivery: 'async',
            questions: [
              { title, options: ['Alpha', 'Beta'] },
              { title, options: ['Alpha', 'Beta'] },
            ],
          },
        },
      }),
    );
    const popup = page.locator('[data-component="halted-session-popup"]');
    await expect(popup).toBeVisible({ timeout: 30_000 });
    const groups = popup.getByRole('radiogroup');
    await expect(groups).toHaveCount(2);
    await groups.nth(0).getByRole('radio', { name: 'Alpha', exact: true }).check();
    await groups.nth(1).getByRole('radio', { name: 'Beta', exact: true }).check();
    const request = page.waitForRequest(
      (request) => request.method() === 'POST' && request.url().endsWith(`/terminals/${terminal}/question/answer`),
    );
    const response = page.waitForResponse(
      (response) =>
        response.request().method() === 'POST' && response.url().endsWith(`/terminals/${terminal}/question/answer`),
    );
    await popup.getByRole('button', { name: 'Send Answer', exact: true }).click();
    expect((await request).postDataJSON()).toMatchObject({ answer_list: ['Alpha', 'Beta'] });
    // The fixture's queue exits without confirming, so delivery is accepted but unconfirmed.
    expect((await response).status()).toBe(202);
    await expect(popup).toContainText('Answer delivery unconfirmed');
    await expect(popup.locator('.halted-session-popup__answer-error')).toBeHidden();
  } finally {
    await app.stop();
  }
});
