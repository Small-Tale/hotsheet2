import { appendFile, mkdir, writeFile } from 'node:fs/promises';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

import { desktopApp } from './desktop-draft-files-fixture';
import { openMockedProject } from './open-mocked-project';
import { printThenEcho } from './terminal-fixture-command';

// HS2-BM4Y6J: the project tab's attention icon names the AI session that is waiting on the user,
// clicking it presents that session's prompt again after it was dismissed, and the icon clears when
// the question is answered in the terminal itself. Synthetic Codex rollout records only.
const SESSION = '00000000-0000-7000-8000-0000000000e3';
const TERMINAL = 'project-attention-synthetic';

test('the project attention icon names and reopens the waiting AI session (HS2-BM4Y6J)', async ({
  context,
  baseURL,
  browserName,
}) => {
  test.setTimeout(180_000);
  const app = await desktopApp(context, baseURL!);
  try {
    const home = join(app.server.root, 'synthetic-codex-home');
    const day = join(home, 'sessions/2026/11/12');
    await mkdir(day, { recursive: true });
    const rollout = join(day, `rollout-2026-11-12T00-00-00-${SESSION}.jsonl`);
    const line = (value: unknown) => `${JSON.stringify(value)}\n`;
    const now = () => new Date().toISOString();
    await writeFile(rollout, line({ timestamp: now(), type: 'session_meta', payload: { id: SESSION } }));
    await app.server.request('/terminals', 'POST', {
      id: TERMINAL,
      connect: 'codex',
      ...printThenEcho(''),
      cwd: app.server.root,
    });
    const report = await fetch(`${app.server.url}/terminals/${TERMINAL}/ai-connection`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'X-Hotsheet-Secret': app.server.secret },
      body: JSON.stringify({ agent: 'codex', session_id: SESSION, codex_home: home }),
    });
    expect(report.status).toBe(204);
    const page = await app.launch();
    await openMockedProject(page);
    const tab = page.locator('[data-tab-kind="project"]').first(),
      icon = tab.locator('[data-project-attention]');
    await expect(tab).toBeVisible();
    await expect(icon).toHaveCount(0);

    await appendFile(
      rollout,
      line({
        timestamp: now(),
        type: 'event_msg',
        payload: {
          type: 'item_completed',
          item: {
            type: 'AgentMessage',
            id: 'item_synthetic_attention',
            delivery: 'async',
            questions: [{ title: 'Which synthetic option?', options: ['Alpha', 'Beta'] }],
          },
        },
      }),
    );
    const popup = page.getByRole('dialog', { name: 'AI waiting for your answer' });
    await expect(popup).toBeVisible({ timeout: 30_000 });
    const session = (await popup.locator('.notification-card__identity').textContent())?.trim() ?? '';
    expect(session).not.toBe('');
    // The icon names the waiting session rather than a generic "an AI session".
    await expect(icon).toHaveAttribute('aria-label', `${session} is waiting for your answer`);
    await expect(icon).toHaveAttribute('title', `${session} is waiting for your answer`);

    // Dismissed, the prompt is gone but the icon stays; clicking the icon presents it again.
    await popup.getByRole('button', { name: 'Dismiss', exact: true }).click();
    await expect(popup).toHaveCount(0);
    await expect(icon).toBeVisible();
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [label, width] of [
        ['wide', 1600],
        ['medium', 1280],
        ['narrow', 1024],
        ['wide-return', 1600],
      ] as const) {
        await page.setViewportSize({ width, height: 844 });
        await expect(icon).toBeVisible();
        await expect(popup).toHaveCount(0);
        await icon.click();
        await expect(popup).toBeVisible();
        await expect(popup).toContainText('Which synthetic option?');
        await expect(popup).toBeInViewport({ ratio: 1 });
        await page.screenshot({
          path: `target/visual-captures/hs2-bm4y6j-attention-${label}-${scheme}-${browserName}.png`,
        });
        await popup.getByRole('button', { name: 'Dismiss', exact: true }).click();
        await expect(popup).toHaveCount(0);
      }
    }
    await page.emulateMedia({ colorScheme: 'light' });
    // The phone strip's selected-project row names the same session on its attention icon.
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(
      page.locator('[data-component="project-tab-bar"]').getByLabel(`${session} is waiting for your answer`),
    ).toBeVisible();
    await page.screenshot({ path: `target/visual-captures/hs2-bm4y6j-attention-phone-${browserName}.png` });
    await page.setViewportSize({ width: 1600, height: 844 });

    // Revealed again, then answered in the terminal itself: the prompt and the icon both clear.
    await icon.click();
    await expect(popup).toBeVisible();
    await appendFile(
      rollout,
      line({
        timestamp: now(),
        type: 'event_msg',
        payload: { type: 'item_completed', item: { type: 'UserMessage', id: 'synthetic-user-input' } },
      }),
    );
    await expect(popup).toHaveCount(0, { timeout: 30_000 });
    await expect(icon).toHaveCount(0);
  } finally {
    await app.stop();
  }
});
