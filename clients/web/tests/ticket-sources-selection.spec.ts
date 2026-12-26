import { expect, type Page, test } from '@playwright/test';

import { settingsSelectionModifier } from './engine-input';
import { openMockedProject } from './open-mocked-project';
import { waitForSettledMotion } from './settled-motion';
import { installTerminalFixture } from './terminal-feedback-fixture';

/**
 * HS2-PWVG2Q: Project Settings › Ticket sources rows select like any settings list (HS2-JK2XD0). No row
 * has its own edit or remove action; right-click, Shift+F10 and the workspace toolbar's "…" open one
 * selection menu whose Edit… opens the source and whose Remove from This Project… opens its removal
 * confirmation. Several selected sources see those one-source verbs disabled, double-click edits, and a
 * removed source leaves the selection. All data is synthetic.
 */

const capabilities = {
  create: true,
  update: true,
  close: true,
  notes: true,
  attachments: true,
  up_next: true,
  claims: true,
  query_fields: [],
};

const SOURCES = [
  { connection_id: 'git-local', provider: 'git', display_name: 'Hot Sheet Git', locator: '/work/demo.hs2' },
  { connection_id: 'github-main', provider: 'github', display_name: 'Product issues', locator: 'small-tale/demo' },
  { connection_id: 'jira-ops', provider: 'jira', display_name: 'Ops board', locator: 'OPS' },
];

async function routeSources(page: Page) {
  const state = { linked: SOURCES.map((source) => source.connection_id) };
  const detaches: string[] = [];
  await page.route(
    (url) =>
      url.pathname.endsWith('/providers') ||
      url.pathname.endsWith('/provider-connections') ||
      /\/checkouts\/[^/]+\/sources\/[^/]+$/u.test(url.pathname),
    async (route) => {
      const request = route.request(),
        path = new URL(request.url()).pathname;
      if (request.method() === 'DELETE') {
        const id = decodeURIComponent(path.split('/').pop()!);
        detaches.push(id);
        state.linked = state.linked.filter((linked) => linked !== id);
        return route.fulfill({
          json: { checkout_id: 'demo-checkout', connection_id: id, unlinked: true, removed_connection: true },
        });
      }
      const listed = SOURCES.filter((source) => state.linked.includes(source.connection_id));
      if (path.endsWith('/provider-connections'))
        return route.fulfill({
          json: listed
            .filter((source) => source.provider !== 'git')
            .map((source) => ({
              id: source.connection_id,
              provider: source.provider,
              locator: source.locator,
              name: source.display_name,
              settings: {},
              projects: [],
            })),
        });
      return route.fulfill({
        json: listed.map((source, index) => ({
          ...source,
          default: index === 0,
          capabilities: { ...capabilities, native_store: source.provider === 'git' },
        })),
      });
    },
  );
  return detaches;
}

async function settled(page: Page) {
  await waitForSettledMotion(page);
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
}

test('HS2-PWVG2Q selects sources, opens the selection menu from the keyboard and the toolbar, and prunes a removed source @ci-webkit', async ({
  page,
  browserName,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await installTerminalFixture(page);
  const detaches = await routeSources(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByLabel('Settings View').click();
  const settings = page.locator('[data-component="ticket-sources-settings"]');
  const rows = settings.locator('[data-settings-page="sources"]');
  const row = (name: string) => settings.getByRole('button', { name, exact: true });
  const more = page.getByRole('button', { name: 'More Actions for Selected Sources' });
  const dialog = page.locator('[data-ticket-source-setup-dialog]');
  const capture = (name: string) =>
    page.screenshot({ path: test.info().outputPath(`hs2-pwvg2q-${browserName}-${name}.png`) });
  await expect(rows).toHaveCount(3);
  await settled(page);

  // No per-row edit or remove action; nothing selected, so the toolbar "…" is disabled.
  await expect(settings.locator('[data-action="remove-project-source"]')).toHaveCount(0);
  await expect(settings.locator('[data-action="edit-provider-connection"]')).toHaveCount(0);
  await expect(more).toBeDisabled();
  await expect(page.getByRole('button', { name: 'Data Source…', exact: true })).toBeVisible();

  // Plain click selects without opening the editor; Shift extends, Cmd/Ctrl toggles.
  await row('Hot Sheet Git').click();
  await expect(row('Hot Sheet Git')).toHaveAttribute('aria-pressed', 'true');
  await expect(dialog).not.toHaveJSProperty('open', true);
  await row('Ops board').click({ modifiers: ['Shift'] });
  await expect(settings.locator('[data-settings-page="sources"][aria-pressed="true"]')).toHaveCount(3);
  await row('Hot Sheet Git').click({ modifiers: [await settingsSelectionModifier(page)] });
  await expect(row('Hot Sheet Git')).toHaveAttribute('aria-pressed', 'false');
  await expect(more).toBeEnabled();
  await settled(page);
  await capture('two-selected-wide');

  // Shift+F10 on a selected row keeps both: the one-source verbs show disabled.
  await row('Ops board').focus();
  await page.keyboard.press('Shift+F10');
  const several = page.getByRole('menu', { name: 'Actions for 2 Selected Sources' });
  await expect(several.getByRole('menuitem', { name: 'Edit…' })).toBeDisabled();
  await expect(several.getByRole('menuitem', { name: 'Remove from This Project…' })).toBeDisabled();
  await page.keyboard.press('Escape');
  await expect(several).toBeHidden();

  // The toolbar's "…" opens the same menu.
  await more.click();
  await expect(several).toBeVisible();
  await settled(page);
  await capture('toolbar-menu-wide');
  await page.keyboard.press('Escape');
  await expect(several).toBeHidden();

  // A right-click outside the selection selects just that row; a Git source has no Remove.
  await row('Hot Sheet Git').click({ button: 'right' });
  const git = page.getByRole('menu', { name: 'Actions for Hot Sheet Git' });
  await expect(git.getByRole('menuitem', { name: 'Edit…' })).toBeEnabled();
  await expect(git.getByRole('menuitem', { name: 'Remove from This Project…' })).toHaveCount(0);
  await expect(settings.locator('[data-settings-page="sources"][aria-pressed="true"]')).toHaveCount(1);
  await git.getByRole('menuitem', { name: 'Edit…' }).click();
  await expect(dialog).toHaveJSProperty('open', true);
  await expect(dialog.getByRole('textbox', { name: 'Location' })).toHaveValue('/work/demo.hs2');
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveJSProperty('open', false);

  // Double-click edits a source.
  await row('Product issues').dblclick();
  await expect(dialog).toHaveJSProperty('open', true);
  await expect(dialog.locator('input[name="connection-locator"]')).toHaveValue('small-tale/demo');
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveJSProperty('open', false);

  // Remove from This Project… opens the editor at its confirmation; removing prunes the selection.
  await row('Product issues').click();
  await row('Ops board').click({ modifiers: [await settingsSelectionModifier(page)] });
  await row('Product issues').click({ modifiers: [await settingsSelectionModifier(page)] });
  await expect(settings.locator('[data-settings-page="sources"][aria-pressed="true"]')).toHaveCount(1);
  await row('Ops board').focus();
  await page.keyboard.press('Shift+F10');
  await page
    .getByRole('menu', { name: 'Actions for Ops board' })
    .getByRole('menuitem', { name: 'Remove from This Project…' })
    .click();
  await expect(dialog).toHaveJSProperty('open', true);
  const footer = dialog.locator('[data-transition-region="footer"] [data-side="b"]');
  await expect(footer.getByRole('alert')).toContainText('Remove Ops board from');
  await footer.getByRole('button', { name: 'Remove', exact: true }).click();
  await expect(dialog).toHaveJSProperty('open', false);
  expect(detaches).toEqual(['jira-ops']);
  await expect(rows).toHaveCount(2);
  await expect(settings.locator('[data-settings-page="sources"][aria-pressed="true"]')).toHaveCount(0);
  await expect(more).toBeDisabled();

  // Wide to narrow to wide keeps the list inside the workspace.
  await row('Product issues').click();
  for (const width of [820, 390, 1280]) {
    await page.setViewportSize({ width, height: 860 });
    await settled(page);
    const fits = await settings.evaluate((node) => node.scrollWidth <= node.clientWidth + 1);
    expect(fits, `ticket sources settings fit at ${String(width)}px`).toBe(true);
    await capture(`selected-${String(width)}`);
  }
});

// HS2-PWVG2Q: the catalog demo wires the production selection over the production component.
test('HS2-PWVG2Q demos selectable sources and their selection menu', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=ticket-sources-settings');
  const connected = page.locator('[data-component="ticket-sources-settings"]').first();
  const first = connected.locator('[data-settings-page="sources"]').first();
  await first.click({ button: 'right' });
  await expect(first).toHaveAttribute('aria-pressed', 'true');
  await expect(page.locator('[data-ticket-sources-menu]').getByRole('menuitem', { name: 'Edit…' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.locator('[data-ticket-sources-menu]')).toBeHidden();
});
