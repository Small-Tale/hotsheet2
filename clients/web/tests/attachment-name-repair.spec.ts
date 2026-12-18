import { execFile } from 'node:child_process';
import { readdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { promisify } from 'node:util';

import { expect, test } from '@playwright/test';

import { defined } from '../src/test-defined';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

const run = promisify(execFile);

async function ticketFiles(directory: string): Promise<string[]> {
  const entries = await readdir(directory, { withFileTypes: true, recursive: true });
  return entries
    .filter((entry) => entry.isFile() && entry.name.endsWith('.md'))
    .map((entry) => join(entry.parentPath, entry.name));
}

// HS2-39CT3J: a synced backslash attachment name (HS2-Z8X4XP) makes a ticket unreadable. The real
// server lists it as the repairable class, and the recovery panel runs the same repair as
// `hotsheet-cli doctor --repair-attachment-names`, after which the ticket reads normally again.
test('repairs an unsafe attachment filename from the ticket recovery panel (HS2-39CT3J)', async ({
  page,
}, testInfo) => {
  test.skip(process.platform === 'win32', 'a backslash is a path separator on Windows');
  const server = await realTicketServer({
    seed: async ({ store, root, env, cli }) => {
      const hs = (...args: string[]) => run(cli, ['-C', store, ...args], { cwd: root, env });
      await hs('new', '--title', 'Synthetic screenshot ticket');
      const proof = join(root, 'screen.png');
      await writeFile(proof, 'synthetic');
      const [file] = await ticketFiles(join(store, 'tickets'));
      const slug = defined(/^slug: (.+)$/m.exec(await readFile(defined(file), 'utf8'))![1]);
      await hs('attach', slug, proof);
      const text = await readFile(defined(file), 'utf8');
      await writeFile(defined(file), text.replace('filename: screen.png', 'filename: shots\\screen.png'));
    },
  });
  try {
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'names', stores: [server.store], apiPath },
      }),
    );
    await page.route(`**${apiPath}/**`, async (route) => {
      const incoming = new URL(route.request().url());
      try {
        const response = await proxyFetch(route, {
          url: `${server.url}${incoming.pathname.slice(apiPath.length)}${incoming.search}`,
          headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
          timeout: 60_000,
        });
        await route.fulfill({ response });
      } catch {
        await route.abort().catch(() => undefined);
      }
    });
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await page.getByRole('button', { name: /Ticket errors/ }).click();
    const row = page.locator('[data-component="corrupt-ticket-row"]');
    await expect(row).toHaveCount(1, { timeout: 30_000 });
    await row.getByRole('button', { name: /^Open recovery for / }).click();
    const inspector = page.locator('[data-component="corrupt-ticket-inspector"]');
    const repair = inspector.getByRole('button', { name: 'Repair Attachment Names' });
    await expect(repair).toBeVisible();
    await expect(inspector).toContainText('has an unsafe filename');
    await waitForSettledMotion(page);
    await page.screenshot({ path: testInfo.outputPath('hs2-39ct3j-recovery-1280.png') });
    await page.setViewportSize({ width: 390, height: 844 });
    await row.getByRole('button', { name: /^Open recovery for / }).click();
    await expect(repair).toBeVisible();
    await waitForSettledMotion(page);
    await expect(repair).toBeInViewport();
    await page.screenshot({ path: testInfo.outputPath('hs2-39ct3j-recovery-390.png') });
    await page.setViewportSize({ width: 1280, height: 900 });
    await expect(repair).toBeVisible();

    await repair.click();
    await expect(page.locator('[data-app-toast]')).toContainText(/Repaired attachment names in HS2-/);
    await expect(row).toHaveCount(0);
    const [file] = await ticketFiles(join(server.store, 'tickets'));
    expect(await readFile(defined(file), 'utf8')).toContain('filename: screen.png');
    await page.screenshot({ path: testInfo.outputPath('hs2-39ct3j-repaired-1280.png') });
  } finally {
    await server.stop(page);
  }
});
