import { appendFile, mkdir, writeFile } from 'node:fs/promises';
import { join } from 'node:path';

import { type BrowserContext, expect, type Page, test } from '@playwright/test';

import { desktopApp } from './desktop-draft-files-fixture';
import { openMockedProject } from './open-mocked-project';
import { waitForSettledMotion } from './settled-motion';
import { printThenEcho } from './terminal-fixture-command';

// HS2-BM4Y6J: the project tab's attention icon names the AI session that is waiting on the user,
// clicking it presents that session's prompt again after it was dismissed, and the icon clears when
// the question is answered in the terminal itself. Synthetic Codex rollout records only.
const SESSION = '00000000-0000-7000-8000-0000000000e3';
const TERMINAL = 'project-attention-synthetic';

/** Let open/close transitions finish (including shadow roots) so a capture shows the settled surface. */
const settled = (page: Page) => waitForSettledMotion(page);

/** A desktop app whose one project has a Codex session waiting on a synthetic question. */
async function waitingProject(context: BrowserContext, baseURL: string) {
  const app = await desktopApp(context, baseURL);
  try {
    return await waitingProjectIn(app);
  } catch (error) {
    await app.stop();
    throw error;
  }
}

async function waitingProjectIn(app: Awaited<ReturnType<typeof desktopApp>>) {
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
  const ask = () =>
    appendFile(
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
  const answerInTerminal = () =>
    appendFile(
      rollout,
      line({
        timestamp: now(),
        type: 'event_msg',
        payload: { type: 'item_completed', item: { type: 'UserMessage', id: 'synthetic-user-input' } },
      }),
    );
  await ask();
  const popup = page.getByRole('dialog', { name: 'AI waiting for your answer' });
  await expect(popup).toBeVisible({ timeout: 30_000 });
  const session = (await popup.locator('.notification-card__identity').textContent())?.trim() ?? '';
  expect(session).not.toBe('');
  return { app, page, tab, icon, popup, session, answerInTerminal };
}

test('the project attention icon names and reopens the waiting AI session (HS2-BM4Y6J)', async ({
  context,
  baseURL,
  browserName,
}) => {
  test.setTimeout(180_000);
  const { app, page, icon, popup, session, answerInTerminal } = await waitingProject(context, baseURL!);
  try {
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
    await answerInTerminal();
    await expect(popup).toHaveCount(0, { timeout: 30_000 });
    await expect(icon).toHaveCount(0);
  } finally {
    await app.stop();
  }
});

// HS2-QEWM8K: the attention icon is dormant tab decoration, so the keyboard route back to a dismissed
// prompt is the tab's own context menu, opened with Shift+F10 or the context-menu key on the focused tab.
test('the keyboard reaches a dismissed AI session prompt through the project tab menu (HS2-QEWM8K)', async ({
  context,
  baseURL,
  browserName,
}) => {
  test.setTimeout(180_000);
  const { app, page, tab, icon, popup, session, answerInTerminal } = await waitingProject(context, baseURL!);
  try {
    const tabButton = tab.getByRole('tab'),
      menu = page.locator('[data-context-menu="app-tab"]'),
      show = menu.getByRole('menuitem', { name: /Show Waiting Session/ });
    await popup.getByRole('button', { name: 'Dismiss', exact: true }).focus();
    await page.keyboard.press('Enter');
    await expect(popup).toHaveCount(0);
    await expect(icon).toBeVisible();
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [label, width, key] of [
        ['wide', 1600, 'Shift+F10'],
        ['medium', 1280, 'ContextMenu'],
        ['narrow', 1024, 'Shift+F10'],
        ['wide-return', 1600, 'ContextMenu'],
      ] as const) {
        await page.setViewportSize({ width, height: 844 });
        await tabButton.focus();
        await page.keyboard.press(key);
        await expect(menu.getByRole('menu')).toBeVisible();
        // Opening moves focus into the menu on its first command, which names the waiting session.
        await expect(show).toBeFocused();
        await expect(show).toContainText(`${session} is waiting for your answer`);
        await expect(menu.getByRole('menuitem', { name: 'Minimize Tab' })).toBeVisible();
        await expect(menu.getByRole('menu')).toBeInViewport({ ratio: 1 });
        await settled(page);
        await page.screenshot({
          path: `target/visual-captures/hs2-qewm8k-tab-menu-${label}-${scheme}-${browserName}.png`,
        });
        if (label === 'medium') {
          // Escape closes the menu and returns focus to the tab without presenting the prompt.
          await page.keyboard.press('Escape');
          await expect(menu).toHaveCount(0);
          await expect(tabButton).toBeFocused();
          await expect(popup).toHaveCount(0);
          await page.keyboard.press(key);
          await expect(show).toBeFocused();
        }
        await page.keyboard.press('Enter');
        await expect(menu).toHaveCount(0);
        await expect(popup).toBeVisible();
        await expect(popup).toContainText('Which synthetic option?');
        await expect(popup).toBeInViewport({ ratio: 1 });
        await popup.getByRole('button', { name: 'Dismiss', exact: true }).focus();
        await page.keyboard.press('Enter');
        await expect(popup).toHaveCount(0);
      }
    }
    // Answered in the terminal, the session no longer waits and the tab menu stops offering it.
    await page.emulateMedia({ colorScheme: 'light' });
    await answerInTerminal();
    await expect(icon).toHaveCount(0, { timeout: 30_000 });
    await tabButton.focus();
    await page.keyboard.press('Shift+F10');
    await expect(menu.getByRole('menuitem', { name: 'Minimize Tab' })).toBeFocused();
    await expect(show).toHaveCount(0);
    await page.keyboard.press('Escape');
    await expect(menu).toHaveCount(0);
  } finally {
    await app.stop();
  }
});

// HS2-7G57F8: on a phone the project strip is a Select. Its option names the waiting session in the
// tab icon's words, and the selected project's Project Actions menu presents a dismissed prompt again.
test('the phone project picker names and reopens the waiting AI session (HS2-7G57F8)', async ({
  context,
  baseURL,
  browserName,
}) => {
  test.setTimeout(180_000);
  const { app, page, popup, session, answerInTerminal } = await waitingProject(context, baseURL!);
  try {
    const waiting = `${session} is waiting for your answer`,
      strip = page.locator('.project-tab-bar--mobile'),
      picker = strip.locator('kui-select[name="mobile-project"]'),
      selectedIcon = picker.locator('.project-tab-bar__selected-project').getByLabel(waiting),
      actions = strip.getByRole('button', { name: /Project Actions/ }),
      actionsMenu = page.locator('[data-mobile-project-actions]'),
      show = actionsMenu.getByRole('menuitem', { name: /Show Waiting Session/ });
    await popup.getByRole('button', { name: 'Dismiss', exact: true }).click();
    await expect(popup).toHaveCount(0);
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(picker).toBeVisible();
    await expect(selectedIcon).toBeVisible();
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await picker.locator('.kui-select__trigger').click();
      const option = picker.getByRole('option', { name: `— ${waiting}` });
      await expect(option).toBeVisible();
      await expect(option).toBeInViewport({ ratio: 1 });
      await settled(page);
      await page.screenshot({ path: `target/visual-captures/hs2-7g57f8-phone-option-${scheme}-${browserName}.png` });
      await picker.press('Escape');
      await expect(option).not.toBeVisible();
      await actions.click();
      await expect(show).toBeVisible();
      await expect(show).toContainText(waiting);
      await expect(show).toBeInViewport({ ratio: 1 });
      await settled(page);
      await page.screenshot({ path: `target/visual-captures/hs2-7g57f8-phone-actions-${scheme}-${browserName}.png` });
      await show.click();
      await expect(popup).toBeVisible();
      await expect(popup).toContainText('Which synthetic option?');
      await expect(popup).toBeInViewport({ ratio: 1 });
      await settled(page);
      await page.screenshot({ path: `target/visual-captures/hs2-7g57f8-phone-prompt-${scheme}-${browserName}.png` });
      await popup.getByRole('button', { name: 'Dismiss', exact: true }).click();
      await expect(popup).toHaveCount(0);
    }
    // Phone to wide and back keeps the named attention on each strip.
    await page.emulateMedia({ colorScheme: 'light' });
    await page.setViewportSize({ width: 1600, height: 844 });
    await expect(page.locator('[data-tab-kind="project"] [data-project-attention]')).toHaveAttribute(
      'aria-label',
      waiting,
    );
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(selectedIcon).toBeVisible();
    // Answered in the terminal, the option, the selected icon and the menu command all clear.
    await answerInTerminal();
    await expect(selectedIcon).toHaveCount(0, { timeout: 30_000 });
    await actions.click();
    await expect(actionsMenu.getByRole('menuitem', { name: 'Minimize Tab' })).toBeVisible();
    await expect(show).toHaveCount(0);
    await page.keyboard.press('Escape');
    await picker.locator('.kui-select__trigger').click();
    await expect(picker.getByRole('option', { name: `— ${waiting}` })).toHaveCount(0);
    await picker.press('Escape');
  } finally {
    await app.stop();
  }
});
