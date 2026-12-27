import { expect, type Page, test } from '@playwright/test';

import { settingsSelectionModifier } from './engine-input';
import { openMockedProject } from './open-mocked-project';
import { waitForSettledMotion } from './settled-motion';
import { installTerminalFixture } from './terminal-feedback-fixture';

/**
 * HS2-KEMJYW: Project Settings › Permissions › Remembered answers rows select like any settings list
 * (HS2-JK2XD0) on both surfaces. No row has its own menu and the page has no in-page "…": right-click,
 * Shift+F10 and the workspace toolbar's "…" open one selection menu for the recent answers, and the
 * all-answers dialog's own header "…" opens it there. The menu keeps the surfaces' bulk verbs, Kerf paints
 * the pressed rows, double-click edits a match, and a deleted answer leaves the selection. All data is
 * synthetic.
 */

interface Rule {
  project: string;
  tool: string;
  action: string;
  exact_action: string;
  decision: 'allow' | 'deny';
  scope: 'always' | 'session';
  match_type: 'exact';
}

// The API lists the oldest answer first; the page shows the newest three.
const RULES: Rule[] = ['npm test', 'npm run lint', 'git status --short', 'cargo check'].map((action, index) => ({
  project: '/work/terminal-feedback',
  tool: 'Bash',
  action: `hmac-sha256:v2:synthetic:${String(index).repeat(64)}`,
  exact_action: action,
  decision: 'allow',
  scope: 'always',
  match_type: 'exact',
}));

async function routeRules(page: Page) {
  const state = { rules: RULES.map((rule) => ({ ...rule })), changes: [] as string[] };
  await page.route('**/permissions/rules', async (route) => {
    const request = route.request(),
      method = request.method();
    if (method === 'GET') return route.fulfill({ json: state.rules });
    const body = request.postDataJSON() as { action: string; decision?: 'allow' | 'deny' };
    state.changes.push(`${method} ${state.rules.find((rule) => rule.action === body.action)?.exact_action ?? '?'}`);
    if (method === 'DELETE') state.rules = state.rules.filter((rule) => rule.action !== body.action);
    else
      state.rules = state.rules.map((rule) =>
        rule.action === body.action && body.decision ? { ...rule, decision: body.decision } : rule,
      );
    return route.fulfill({ status: 204, body: '' });
  });
  return state;
}

async function settled(page: Page) {
  await waitForSettledMotion(page);
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
}

test('HS2-KEMJYW selects remembered answers and acts on them from one selection menu on both surfaces @ci-webkit', async ({
  page,
  browserName,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await installTerminalFixture(page);
  const state = await routeRules(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByLabel('Settings View').click();
  await page.getByRole('button', { name: 'Permissions', exact: true }).click();
  const settings = page.locator('[data-component="permission-rules-settings"]'),
    preview = settings.getByRole('list', { name: 'Recent Remembered Answers' }),
    rows = preview.locator('[data-settings-page="permissions"]'),
    row = (action: string) =>
      preview
        .locator('[data-permission-rule]')
        .filter({ hasText: action })
        .locator('[data-permission-rule-row="true"]'),
    pressed = preview.locator('[data-settings-page="permissions"][aria-pressed="true"]'),
    more = page.getByRole('button', { name: 'More Actions for Selected Answers' }),
    menus = page.locator('[data-permission-rules-menu] [role="menu"]:visible'),
    toggle = await settingsSelectionModifier(page),
    capture = (name: string) =>
      page.screenshot({ path: test.info().outputPath(`hs2-kemjyw-${browserName}-${name}.png`) });
  await expect(rows).toHaveCount(3);
  await settled(page);

  // No per-row menu, no in-page "…", Clear or count; nothing selected, so the toolbar "…" is disabled.
  await expect(settings.locator('[data-permission-rule-menu], [data-permission-bulk-menu]')).toHaveCount(0);
  await expect(settings.getByRole('button', { name: 'Selected Answer Actions' })).toHaveCount(0);
  await expect(more).toBeDisabled();

  // Plain click selects, Shift extends, Cmd/Ctrl toggles; Kerf paints each pressed row.
  await row('cargo check').click();
  await expect(row('cargo check')).toHaveAttribute('aria-pressed', 'true');
  await row('npm run lint').click({ modifiers: ['Shift'] });
  await expect(pressed).toHaveCount(3);
  await row('cargo check').click({ modifiers: [toggle] });
  await expect(row('cargo check')).toHaveAttribute('aria-pressed', 'false');
  await expect(pressed).toHaveCount(2);
  await expect(more).toBeEnabled();
  const selectedFill = await row('npm run lint').evaluate((node) => getComputedStyle(node).backgroundColor),
    restingFill = await row('cargo check').evaluate((node) => getComputedStyle(node).backgroundColor);
  expect(selectedFill).not.toBe(restingFill);
  await settled(page);
  await capture('two-selected-wide');

  // Shift+F10 on a selected row keeps the group: one menu, with Edit Match only for one answer.
  await row('git status --short').focus();
  await page.keyboard.press('Shift+F10');
  const several = page.getByRole('menu', { name: 'Actions for 2 Selected Answers' });
  await expect(several.getByRole('menuitem', { name: 'Edit Match' })).toBeDisabled();
  await expect(several.getByRole('menuitem', { name: 'Deny Selected' })).toBeEnabled();
  await expect(menus).toHaveCount(1);
  await page.keyboard.press('Escape');
  await expect(several).toBeHidden();

  // The workspace toolbar's "…" opens the same menu; Deny Selected changes both answers.
  await more.click();
  await expect(several).toBeVisible();
  await settled(page);
  await capture('toolbar-menu-wide');
  await several.getByRole('menuitem', { name: 'Deny Selected' }).click();
  await expect(preview.locator('[data-permission-rule-decision="deny"]')).toHaveCount(2);
  expect(state.changes.sort()).toEqual(['PATCH git status --short', 'PATCH npm run lint']);

  // A right-click outside the selection selects just that row; Delete Selected confirms, then the
  // deleted answer leaves the selection and the toolbar "…" disables.
  await row('cargo check').click({ button: 'right' });
  const one = page.getByRole('menu', { name: 'Actions for Bash' });
  await expect(one.getByRole('menuitem', { name: 'Edit Match' })).toBeEnabled();
  await expect(pressed).toHaveCount(1);
  await one.getByRole('menuitem', { name: 'Delete Selected' }).click();
  const confirm = settings.getByRole('group', { name: 'Confirm preview deletion' });
  await confirm.getByRole('button', { name: 'Confirm Delete' }).click();
  await expect(preview).not.toContainText('cargo check');
  await expect(rows).toHaveCount(3);
  await expect(pressed).toHaveCount(0);
  await expect(more).toBeDisabled();

  // Double-click edits one answer's match.
  await row('npm test').dblclick();
  const editor = page.getByRole('dialog', { name: 'Edit Remembered Answer', exact: true });
  await expect(editor.getByRole('textbox', { name: 'Exact Action', exact: true })).toHaveValue('npm test');
  await editor.getByRole('button', { name: 'Cancel', exact: true }).click();
  await expect(editor).toHaveCount(0);

  // The all-answers dialog takes the preview's selection; its own header "…" opens its menu.
  await row('npm test').click();
  await settings.getByRole('button', { name: 'Show all 3 answers' }).click();
  const dialog = page.getByRole('dialog', { name: 'Remembered answers', exact: true }),
    dialogMore = dialog.getByRole('button', { name: 'More Actions for Selected Answers' });
  await expect(dialog.locator('[data-settings-page="permission-answers"][aria-pressed="true"]')).toHaveCount(1);
  await expect(dialog).toContainText('1 selected');
  await dialogMore.click();
  const dialogMenu = page.locator('[data-permission-rules-menu][data-permission-selection-surface="dialog"]');
  await expect(dialogMenu.getByRole('menuitem', { name: 'Copy Selected Actions' })).toBeVisible();
  await settled(page);
  await capture('dialog-menu-wide');
  await page.keyboard.press('Escape');
  await expect(dialogMenu.getByRole('menuitem', { name: 'Copy Selected Actions' })).toBeHidden();
  await dialog.getByRole('button', { name: 'Clear' }).click();
  await expect(dialogMore).toBeDisabled();
  await dialog.locator('[data-dialog-close]').click();
  await expect(dialog).toHaveCount(0);

  // Wide to narrow to wide keeps the answers inside the workspace. The delete's toast leaves first, so it
  // never covers a row. HS2-2PZNTH: wait for it to leave rather than press its Close: a toast whose
  // lifetime ends after a visibility check turns inert and is removed, and a click on it then waits
  // for a button that never returns until the test timeout.
  await expect(page.locator('[data-app-toast]')).toHaveCount(0);
  await row('npm test').click();
  for (const width of [820, 390, 1280]) {
    await page.setViewportSize({ width, height: 900 });
    await settled(page);
    const fits = await settings.evaluate((node) => node.scrollWidth <= node.clientWidth + 1);
    expect(fits, `remembered answers fit at ${String(width)}px`).toBe(true);
    await row('npm test').scrollIntoViewIfNeeded();
    await settled(page);
    await capture(`selected-${String(width)}`);
  }
});

// HS2-KEMJYW: the catalog demo wires the production selection over the production component.
test('HS2-KEMJYW demos selectable remembered answers and their selection menu', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=permission-rules-settings');
  const example = page.locator('[data-demo-permission-rules]'),
    first = example
      .getByRole('list', { name: 'Recent Remembered Answers' })
      .locator('[data-settings-page="permissions"]')
      .first();
  await first.click({ button: 'right' });
  await expect(first).toHaveAttribute('aria-pressed', 'true');
  const menu = page.locator('[data-permission-rules-menu]');
  await expect(menu.getByRole('menuitem', { name: 'Copy Selected Actions' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(menu).toHaveCount(0);
});
