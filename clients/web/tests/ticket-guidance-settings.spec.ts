import { mkdirSync } from 'node:fs';
import { join } from 'node:path';

import { expect, type Page, test } from '@playwright/test';

import type { FullTicket } from '../src/api';
import { openMockedProject } from './open-mocked-project';
import { expectProjectSidebarLayout, setLeftRail } from './project-sidebar-layout';
import { proxyFetch, realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

/**
 * HS2-6HNKGA: Project Settings › Ticket guidance edits the core `auto_context` setting through the
 * HS2-Y3D3SW registry routes of a private real server. The page lists the project's categories with
 * their built-in guidance and every configured tag; Edit Guidance… writes only on Save Guidance, Add Tag
 * Guidance… refuses a duplicate tag in any case, Turn Off writes empty text, Reset and Delete remove the
 * entry, and new tickets receive exactly what the page shows. Synthetic guidance only. The captures are
 * the ticket's after images across wide, medium, narrow and back to wide, light and dark.
 */
type Server = Awaited<ReturnType<typeof realTicketServer>>;
const captures = join('target', 'visual-captures', 'hs2-6hnkga');
mkdirSync(captures, { recursive: true });

async function openProject(page: Page, server: Server) {
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  await page.routeWebSocket(/.*/, (route) => {
    void route.close();
  });
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({
      status: 201,
      json: { id: server.checkoutId, root: server.root, name: 'Launchpad', stores: [server.store], apiPath },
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
  await page.goto('/');
  await openMockedProject(page);
  await expect(page.locator('[data-component="ticket-list"] [data-ticket-slug]').first()).toBeVisible();
  await expect(page.locator('#app-loading-indicator')).toHaveCount(0);
}

async function openTicketGuidance(page: Page) {
  await page.getByLabel('Settings View').click();
  await page
    .getByRole('navigation', { name: 'Project Settings' })
    .getByRole('button', { name: 'Ticket guidance', exact: true })
    .click();
  const settings = page.getByRole('region', { name: 'Ticket guidance Settings' });
  await expect(settings.locator('[data-ticket-guidance-row]').first()).toBeVisible();
  return settings;
}

async function rowMenu(page: Page, label: string, item: string | RegExp) {
  await page.getByRole('button', { name: `${label} Guidance Actions` }).click();
  await page.getByRole('menuitem', { name: item }).click();
}

test('HS2-6HNKGA Ticket guidance edits auto_context per category and tag in the real app', async ({ page }) => {
  test.setTimeout(180_000);
  const server = await realTicketServer();
  const guidanceWrites: string[] = [];
  page.on('request', (request) => {
    if (/\/settings\/auto_context/.test(request.url()) && request.method() !== 'GET')
      guidanceWrites.push(`${request.method()} ${new URL(request.url()).search}`);
  });
  const layers = async () =>
    (
      await server.request<{ settings: { source: string | null; layers: Record<string, unknown> }[] }>(
        `/checkouts/${server.checkoutId}/settings?keys=auto_context`,
      )
    ).settings[0];
  let created = 0;
  const guidanceFor = async (category: string, tags: string[]) =>
    (
      await server.request<FullTicket & { auto_context: { key: string; text: string }[] }>(
        `/checkouts/${server.checkoutId}/tickets`,
        'POST',
        { title: `Guidance probe ${String(++created)}`, category, tags },
      )
    ).auto_context;
  try {
    await guidanceFor('task', []);
    await page.setViewportSize({ width: 1440, height: 1000 });
    await openProject(page, server);
    const settings = await openTicketGuidance(page);
    const row = (key: string) => settings.locator(`[data-ticket-guidance-row][data-guidance-key="${key}"]`);

    // Choice A: the project's six categories, each from its built-in guidance; no design categories.
    await expect(settings.locator('[data-guidance-type="category"][data-ticket-guidance-row]')).toHaveCount(6);
    await expect(row('concept')).toHaveCount(0);
    await expect(row('bug')).toContainText('Reproduce the bug first');
    await expect(row('bug').locator('[data-guidance-source="builtin"]')).toContainText('Built-in');
    await expect(row('investigation')).toContainText('primary source or a reproducible observation');
    expect(await guidanceFor('investigation', [])).toEqual([
      expect.objectContaining({
        key: 'investigation',
        text: expect.stringContaining('primary source or a reproducible observation'),
      }),
    ]);
    await expect(settings).toContainText('No tag has guidance yet.');

    // Edit Guidance…: typing writes nothing; Save Guidance writes Shared with project and toasts.
    await rowMenu(page, 'Bug', 'Edit Guidance…');
    const edit = page.getByRole('dialog', { name: 'Edit Bug Guidance' });
    await expect(edit.getByRole('textbox', { name: 'Built-In Guidance It Replaces' })).toHaveValue(
      /Reproduce the bug first/,
    );
    const text = edit.getByRole('textbox', { name: 'Guidance', exact: true });
    await text.fill('');
    // A typing pause reports a Kerf commit (the draft), never a write.
    await page.evaluate(() => {
      const counter = window as unknown as { guidanceCommits: number };
      counter.guidanceCommits = 0;
      document.addEventListener('kui-commit', () => {
        counter.guidanceCommits += 1;
      });
    });
    await text.pressSequentially('Reproduce with synthetic data first.', { delay: 5 });
    await page.waitForFunction(() => (window as unknown as { guidanceCommits: number }).guidanceCommits > 0);
    expect(guidanceWrites).toEqual([]);
    await expect(text).toHaveValue('Reproduce with synthetic data first.');
    await expect(text).toBeFocused();
    await edit.getByRole('button', { name: 'Save Guidance' }).click();
    await expect(edit).toBeHidden();
    await expect(row('bug')).toContainText('Reproduce with synthetic data first.');
    await expect(row('bug').locator('[data-guidance-source="shared"]')).toContainText('Shared with project');
    await expect(page.getByText(/Teammates get it after you commit and push/).first()).toBeVisible();
    expect(guidanceWrites).toEqual(['PUT ']);
    expect((await layers())?.layers.shared).toEqual([
      { type: 'category', key: 'bug', text: 'Reproduce with synthetic data first.' },
    ]);
    expect((await guidanceFor('bug', []))[0]?.text).toBe('Reproduce with synthetic data first.');

    // Add Tag Guidance… from the heading, saved only on this machine.
    await page.getByRole('button', { name: 'Add Tag Guidance…' }).click();
    const add = page.getByRole('dialog', { name: 'Add Tag Guidance' });
    await add.getByRole('textbox', { name: 'Tag' }).fill('security');
    await add.getByRole('textbox', { name: 'Guidance', exact: true }).fill('Name the trust boundary first.');
    await add.getByRole('combobox', { name: 'Save To' }).click();
    await page.getByRole('option', { name: /^Only on / }).click();
    await expect(add.getByRole('combobox', { name: 'Save To' })).toHaveAccessibleDescription(/not committed/);
    await add.getByRole('button', { name: 'Add Guidance' }).click();
    await expect(add).toBeHidden();
    await expect(row('security')).toContainText('Name the trust boundary first.');
    await expect(row('security').locator('[data-guidance-source="local"]')).toContainText('Only on');
    expect((await layers())?.layers.local).toEqual([
      { type: 'tag', key: 'security', text: 'Name the trust boundary first.' },
    ]);
    expect((await guidanceFor('feature', ['SECURITY'])).map((entry) => entry.key)).toEqual(['feature', 'security']);

    // A duplicate tag in another case is refused, pointing at the entry; Add Guidance stays disabled.
    await page.getByRole('button', { name: 'Add Tag Guidance…' }).click();
    await add.getByRole('textbox', { name: 'Tag' }).fill('Security');
    await add.getByRole('textbox', { name: 'Guidance', exact: true }).fill('Duplicate');
    await expect(add).toContainText('security already has guidance');
    await expect(add.getByRole('button', { name: 'Add Guidance' })).toBeDisabled();
    await waitForSettledMotion(page);
    await page.screenshot({ path: join(captures, 'add-tag-duplicate-1440-light.png') });
    await add.getByRole('button', { name: 'Cancel' }).click();
    await expect(add).toBeHidden();

    // Turn Off for This Project: an empty shared entry, shown Off, and new tickets get no feature guidance.
    await rowMenu(page, 'Feature', 'Turn Off for This Project');
    await expect(row('feature').locator('[data-guidance-off]')).toBeVisible();
    await expect(row('feature')).toContainText('No guidance is added to these tickets.');
    expect((await guidanceFor('feature', [])).map((entry) => entry.key)).toEqual([]);

    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const width of [1440, 1024, 390, 1440]) {
        await page.setViewportSize({ width, height: 1000 });
        if (width === 390) {
          // HS2-XDHTSR: a one-shot read of the rail right after the resize can still see the
          // desktop layout (not collapsed), whose Hide toggle the phone layout then removes, so an
          // unbounded click on it waited out the test. Wait for the shell's phone layout and close
          // the Settings sidebar only while its Show toggle is missing (HS2-N7HB3E).
          await setLeftRail(page, false, 'Settings Sidebar');
          await expectProjectSidebarLayout(page, false);
        }
        await expect(row('bug')).toBeVisible();
        await page.mouse.move(0, 0);
        await waitForSettledMotion(page);
        const box = await settings.boundingBox();
        expect(box?.width ?? 0).toBeLessThanOrEqual(width);
        await page.screenshot({ path: join(captures, `ticket-guidance-${String(width)}-${scheme}.png`) });
      }
    }
    await page.emulateMedia({ colorScheme: 'light' });
    await rowMenu(page, 'Bug', 'Edit Guidance…');
    await expect(edit).toBeVisible();
    await waitForSettledMotion(page);
    await page.screenshot({ path: join(captures, 'edit-dialog-1440-light.png') });
    await page.keyboard.press('Escape');
    await expect(edit).toBeHidden();
    await page.getByRole('button', { name: 'Bug Guidance Actions' }).click();
    await expect(page.getByRole('menuitem', { name: 'Reset to Built-in' })).toBeVisible();
    await waitForSettledMotion(page);
    await page.screenshot({ path: join(captures, 'row-menu-1440-light.png') });

    // Reset to Built-in removes the shared entry; the built-in text applies again.
    await page.getByRole('menuitem', { name: 'Reset to Built-in' }).click();
    await expect(row('bug').locator('[data-guidance-source="builtin"]')).toBeVisible();
    await expect(row('bug')).toContainText('Reproduce the bug first');

    // Delete… asks first, then removes the tag guidance.
    await rowMenu(page, 'security', 'Delete…');
    await page.getByRole('button', { name: 'Delete Guidance' }).click();
    await expect(row('security')).toHaveCount(0);
    await expect(settings).toContainText('No tag has guidance yet.');

    // Reload: the page reads the saved state again (Feature still Off).
    // The app restores the open project in the Settings view; the page reads the saved state again.
    await page.reload();
    await page
      .getByRole('navigation', { name: 'Project Settings' })
      .getByRole('button', { name: 'Ticket guidance', exact: true })
      .click();
    const reloaded = page.getByRole('region', { name: 'Ticket guidance Settings' });
    await expect(reloaded.locator('[data-guidance-key="feature"] [data-guidance-off]')).toBeVisible();
    expect((await layers())?.layers.shared).toEqual([{ type: 'category', key: 'feature', text: '' }]);
  } finally {
    await server.stop(page);
  }
});
