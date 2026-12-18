import { execFile } from 'node:child_process';
import { readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { promisify } from 'node:util';

import { expect, type Locator, type Page, test, type TestInfo } from '@playwright/test';

import { desktopApp } from './desktop-draft-files-fixture';
import { waitForSettledMotion } from './settled-motion';
import { startScreenOpenProject, waitForStartScreen } from './start-screen';

const execute = promisify(execFile);
const KEY = 'ai_setup.refresh_on_open';
const SKILL = '.claude/skills/hotsheet/SKILL.md';
const STALE = '<!-- hotsheet-skill-version: 0 -->\nold\n';

/** Wide, medium and phone, then wide again, in light and dark (HS2-K99RB5 Visual QA). */
async function captureWidths(page: Page, subject: Locator, name: string, testInfo: TestInfo) {
  for (const [width, state, scheme] of [
    [1440, 'wide', 'light'],
    [900, 'medium', 'light'],
    [390, 'phone', 'dark'],
    [1440, 'wide-return', 'dark'],
  ] as const) {
    await page.setViewportSize({ width, height: 900 });
    await page.emulateMedia({ colorScheme: scheme });
    await subject.scrollIntoViewIfNeeded();
    await expect(subject).toBeInViewport();
    await waitForSettledMotion(page);
    await page.screenshot({ path: testInfo.outputPath(`hs2-k99rb5-${name}-${state}-${scheme}.png`) });
  }
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.emulateMedia({ colorScheme: 'light' });
}

test('HS2-K99RB5 asks in a permission card before updating AI tool files on open', async ({
  context,
  baseURL,
}, testInfo) => {
  const app = await desktopApp(context, baseURL!, {
    // Claude's managed setup is in place but one bundled skill is stale, so a refresh would write it.
    seed: async ({ store, root, env, cli }) => {
      await execute(cli, ['--test-fixture-credentials', '-C', store, 'setup', 'claude', '--project', root], {
        cwd: root,
        env,
      });
      await writeFile(join(root, SKILL), STALE);
    },
  });
  const { server } = app;
  try {
    const page = await app.launch();
    await waitForStartScreen(page);
    await startScreenOpenProject(page).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();

    await page.getByLabel('Settings View').click();
    await page.getByRole('button', { name: 'Project guidance', exact: true }).click();
    const select = page.locator('kui-select[name="guidance-refresh-on-open"]');
    await expect(select).toHaveJSProperty('value', 'automatic');
    await select.getByRole('combobox').click();
    await select.getByRole('option', { name: 'Ask First', exact: true }).click();
    const stored = async () =>
      (
        await server.request<{ settings: Array<{ source: string | null; effective: unknown }> }>(
          `/checkouts/${server.checkoutId}/settings?keys=${KEY}`,
        )
      ).settings[0];
    // The app setting: every project on this machine.
    await expect.poll(stored).toMatchObject({ source: 'global', effective: 'ask' });
    await expect(select).toHaveJSProperty('value', 'ask');
    await captureWidths(page, select, 'setting', testInfo);

    // Opening the project again plans the refresh and asks; nothing is written yet.
    await server.request('/projects/open', 'POST', { root: server.root, stores: [server.store] });
    const card = page.locator('[data-component="permission-request-card"]').filter({ hasText: 'Hot Sheet: Update' });
    await expect(card.first()).toBeVisible();
    await expect(card.first()).toContainText(SKILL);
    await expect(card.first().getByRole('button', { name: 'Always Allow' })).toHaveCount(0);
    await expect(card.first().getByRole('button', { name: 'Allow This AI Session' })).toHaveCount(0);
    expect(await readFile(join(server.root, SKILL), 'utf8')).toBe(STALE);
    await captureWidths(page, card.first(), 'card', testInfo);

    await card.first().getByRole('button', { name: 'Allow', exact: true }).click();
    await expect.poll(() => readFile(join(server.root, SKILL), 'utf8')).not.toBe(STALE);
    await expect(card).toHaveCount(0);
  } finally {
    await context.unrouteAll({ behavior: 'ignoreErrors' });
    await app.stop();
  }
});
