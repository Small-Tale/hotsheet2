import { execFileSync } from 'node:child_process';
import { mkdirSync } from 'node:fs';
import { join } from 'node:path';

import { expect, type Locator, type Page, test } from '@playwright/test';

import type { AutomationRule, FullTicket } from '../src/api';
import { isMobileViewport } from '../src/mobile-layout';
import { defined } from '../src/test-defined';
import { settingsSelectionModifier } from './engine-input';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { expectTrailingSwitch } from './switch-geometry';
import { resizeToLayout } from './viewport-layout';

/**
 * HS2-Q60S9A: Project Settings › Automation on a real isolated server. The built-in Group new
 * tickets rule comes first; New Rule… creates instructions and session rules through Edit Automation
 * Rule, which writes only on Save Changes (HS2-RE1PS6). Rule rows are selectable (HS2-549969): their
 * selection menu (right-click, Shift+F10, or the toolbar "…") holds Edit…, Customize…, Turn On or Turn
 * Off, and Delete…, and each row shows an On or Off badge; Turn On / Turn Off, drag or Alt+Shift+Arrow
 * reorder (HS2-6ZC49J) and Delete write the whole list; a server refusal shows in the dialog.
 */
type Server = Awaited<ReturnType<typeof realTicketServer>>;
const captures = join('target', 'visual-captures', 'hs2-q60s9a');
mkdirSync(captures, { recursive: true });
const COMMANDS = [
  { id: 'cmd-ux', title: 'Process UX review intake', kind: 'ai', prompt: 'Process the intake ticket.' },
  { id: 'cmd-queue', title: 'Work the Up Next queue', kind: 'ai', prompt: 'Work the queue.' },
];

async function openProject(page: Page, server: Server, puts: string[], builtInPuts: string[] = []) {
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  await page.routeWebSocket(/.*/, (route) => {
    void route.close();
  });
  // HS2-SEZK6F: the project's change sockets reach the real server; every other socket stays closed.
  await routeProjectChangeSocket(page, server, server.checkoutId);
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({
      status: 201,
      json: { id: server.checkoutId, root: server.root, name: 'Launchpad', stores: [server.store], apiPath },
    }),
  );
  await page.route(`**${apiPath}/**`, async (route) => {
    const incoming = new URL(route.request().url());
    const path = incoming.pathname.slice(apiPath.length);
    // Synthetic saved commands for session rules; the rule list itself goes to the real server.
    if (path === '/commands' && route.request().method() === 'GET')
      return route.fulfill({ json: COMMANDS, headers: { ETag: '"fixture"' } });
    if (route.request().method() === 'PUT' && path.endsWith('/automation-rules'))
      puts.push(route.request().postData() ?? '');
    if (route.request().method() === 'PUT' && path.endsWith('/automation-built-ins'))
      builtInPuts.push(route.request().postData() ?? '');
    try {
      const response = await proxyFetch(route, {
        url: `${server.url}${path}${incoming.search}`,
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

const escaped = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
/** A selectable rule row by its name (HS2-549969); the Group new tickets setting row is not one. */
function ruleRow(region: Locator, name: string): Locator {
  // The row's accessible name starts with the rule's name, then its hint and state.
  return region
    .locator('[data-settings-page="automation"]')
    .and(region.getByRole('button', { name: new RegExp(`^${escaped(name)} `) }));
}
/** Right-click a rule row and choose `item` from its selection menu. */
async function ruleMenu(page: Page, region: Locator, name: string, item: string) {
  await ruleRow(region, name).click({ button: 'right' });
  await page.getByRole('menuitem', { name: item, exact: true }).click();
}
/** A rule row's on/off state: its `data-automation-enabled` and its On or Off badge (HS2-549969). */
async function expectRuleState(row: Locator, enabled: boolean) {
  await expect(row).toHaveAttribute('data-automation-enabled', String(enabled));
  await expect(row.locator('[data-component="badge"]')).toHaveText(enabled ? 'On' : 'Off');
}
/** Every rule row's badge trails inside the framed list in one column, with no horizontal overflow. */
async function expectBadgesTrail(region: Locator) {
  const frame = await region.locator('[data-automation-rules]').boundingBox();
  const badges = await region.locator('[data-settings-page="automation"] [data-component="badge"]').all();
  expect(badges.length).toBeGreaterThan(0);
  const rights: number[] = [];
  for (const badge of badges) {
    const box = await badge.boundingBox();
    expect(box && frame && box.x >= frame.x && box.x + box.width <= frame.x + frame.width).toBe(true);
    rights.push(box!.x + box!.width);
  }
  expect(Math.max(...rights) - Math.min(...rights)).toBeLessThanOrEqual(1);
  expect(await region.evaluate((node) => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
}

async function pick(page: Page, scope: Locator, label: string, option: string) {
  const select = scope.getByRole('combobox', { name: label, exact: true });
  await select.click();
  await page.getByRole('option', { name: option, exact: true }).click();
  await expect(select).toContainText(option);
}

test('HS2-Q60S9A HS2-549969 Settings › Automation lists, creates, edits, orders, turns on and off and deletes rules', async ({
  page,
  browserName,
}) => {
  test.setTimeout(240_000);
  const server = await realTicketServer();
  const puts: string[] = [];
  const rules = async () =>
    (await server.request<{ rules: AutomationRule[] }>(`/checkouts/${server.checkoutId}/automation-rules`)).rules;
  const shot = (name: string) =>
    page.screenshot({ path: join(captures, `${name}-${browserName}.png`), animations: 'disabled' });
  try {
    await server.request<FullTicket>(`/checkouts/${server.checkoutId}/tickets`, 'POST', {
      title: 'Automation fixture',
      category: 'task',
      tags: [],
    });
    await page.setViewportSize({ width: 1440, height: 1000 });
    await openProject(page, server, puts);
    await page.getByLabel('Settings View').click();
    const nav = page.getByRole('navigation', { name: 'Project Settings' });
    // Automation comes right after Milestones.
    const labels = await nav.getByRole('button').allTextContents();
    expect(labels.indexOf('Automation')).toBe(labels.indexOf('Milestones') + 1);
    await nav.getByRole('button', { name: 'Automation', exact: true }).click();
    const region = page.getByRole('region', { name: 'Automation Settings' });
    const builtIn = region.getByRole('switch', { name: 'Group new tickets' });
    await expect(builtIn).toBeChecked();
    await expect(region.getByText('No other rules yet.', { exact: false })).toBeVisible();
    // Group new tickets is a setting with its own Switch, not a selectable rule (HS2-549969).
    await expect(region.locator('[data-automation-rule-row="group-new-tickets"]')).not.toHaveAttribute(
      'data-settings-selectable',
      'true',
    );
    await shot('built-in-only-1440');

    // New Rule… → an instructions rule. Typing never writes; Save Changes writes once.
    await page.getByRole('button', { name: 'New Rule…' }).click();
    const dialog = page.locator('[data-dialog-component="automation-rule-dialog"]');
    await expect(dialog.getByRole('heading', { name: 'New Automation Rule' })).toBeVisible();
    await expect(dialog.getByRole('button', { name: 'Delete Rule…' })).toHaveCount(0);
    await expect(dialog.getByText('AI May Change')).toHaveCount(0);
    // An empty name is refused in the dialog without a write.
    await dialog.getByRole('button', { name: 'Save Changes' }).click();
    await expect(dialog.getByRole('alert')).toHaveText('Name the rule.');
    await dialog.getByRole('textbox', { name: 'Name' }).fill('Triage incoming bugs');
    await dialog.getByRole('textbox', { name: 'When a New Ticket Matches' }).fill('type:bug');
    await dialog.getByRole('textbox', { name: 'Instructions' }).fill('Set priority from the impact described.');
    // HS2-V34WMB: an instructions rule starts a real AI session, in the background by default.
    await expect(dialog.getByRole('combobox', { name: 'Then' })).toContainText('Start an AI Session with Instructions');
    await expect(dialog.getByRole('combobox', { name: 'Session', exact: true })).toContainText('Background');
    await pick(page, dialog, 'AI Tool', 'Project Default');
    await shot('dialog-triage-1440');
    expect(puts).toHaveLength(0);
    await dialog.getByRole('button', { name: 'Save Changes' }).click();
    await expect(dialog).toHaveCount(0);
    expect(puts).toHaveLength(1);
    let saved = await rules();
    expect(saved).toHaveLength(1);
    expect(saved[0]).toMatchObject({
      name: 'Triage incoming bugs',
      enabled: true,
      when: 'type:bug',
      action: { kind: 'instructions', instructions: 'Set priority from the impact described.', mode: 'background' },
    });
    expect(saved[0]?.id).toMatch(/^triage-incoming-bugs-[a-z0-9]{4}$/);
    expect(saved[0]?.ai_tool).toBeUndefined();
    const triageRow = ruleRow(region, 'Triage incoming bugs');
    await expectRuleState(triageRow, true);
    // HS2-549969: no row holds a rule Switch or a "…" menu; only Group new tickets has a switch.
    await expect(region.getByRole('switch')).toHaveCount(1);
    await expect(region.getByRole('button', { name: /Rule Actions$/ })).toHaveCount(0);
    await expect(region).toContainText('When type:bug · Then start an AI session in the background');

    // New Rule… → a session rule; switching Then keeps the typed name.
    await page.getByRole('button', { name: 'New Rule…' }).click();
    await dialog.getByRole('textbox', { name: 'Name' }).fill('Split UX review captures');
    await dialog.getByRole('textbox', { name: 'When a New Ticket Matches' }).fill('tag:ux-review');
    await pick(page, dialog, 'Then', 'Start an AI Session with a Command');
    await expect(dialog.getByRole('textbox', { name: 'Name' })).toHaveValue('Split UX review captures');
    await expect(dialog.getByRole('textbox', { name: 'Instructions' })).toHaveCount(0);
    await expect(dialog.getByRole('combobox', { name: 'Session', exact: true })).toContainText('Background');
    await pick(page, dialog, 'Command', 'Process UX review intake');
    // HS2-NEHY0F: New Terminal is a choice like Background.
    await pick(page, dialog, 'Session', 'New Terminal');
    await shot('dialog-session-1440');
    await dialog.getByRole('button', { name: 'Save Changes' }).click();
    await expect(dialog).toHaveCount(0);
    saved = await rules();
    expect(saved.map((rule) => rule.name)).toEqual(['Triage incoming bugs', 'Split UX review captures']);
    expect(saved[1]?.action).toEqual({ kind: 'session', command_id: 'cmd-ux', mode: 'terminal' });
    await expect(region).toContainText('When tag:ux-review · Then start “Process UX review intake” in a new terminal');

    // HS2-549969: the selection menu offers only the switch verb that applies; each writes the list at
    // once and the row's badge follows. Off, on again, then off again.
    const triageEnabled = async () => defined((await rules())[0]).enabled;
    await triageRow.click({ button: 'right' });
    const triageMenu = page.getByRole('menu', { name: 'Actions for Triage incoming bugs' });
    await expect(triageMenu.getByRole('menuitem')).toHaveText(['Edit…', 'Turn Off', 'Delete…']);
    await shot('rule-menu-1440');
    await triageMenu.getByRole('menuitem', { name: 'Turn Off' }).click();
    await expect(triageMenu).toBeHidden();
    await expect.poll(triageEnabled).toBe(false);
    await expectRuleState(triageRow, false);
    await expect(triageRow).toHaveAttribute('aria-pressed', 'true');
    await triageRow.click({ button: 'right' });
    await expect(triageMenu.getByRole('menuitem')).toHaveText(['Edit…', 'Turn On', 'Delete…']);
    await triageMenu.getByRole('menuitem', { name: 'Turn On' }).click();
    await expect.poll(triageEnabled).toBe(true);
    await expectRuleState(triageRow, true);
    // The workspace toolbar's "…" opens the same menu for the selected rule.
    const more = page.getByRole('button', { name: 'More Actions for Selected Rules' });
    await more.click();
    await triageMenu.getByRole('menuitem', { name: 'Turn Off' }).click();
    await expect.poll(triageEnabled).toBe(false);
    await expectRuleState(triageRow, false);
    await shot('rule-off-1440');
    // Shift+F10 on the focused row opens it too.
    await ruleRow(region, 'Split UX review captures').focus();
    await page.keyboard.press('Shift+F10');
    const splitMenu = page.getByRole('menu', { name: 'Actions for Split UX review captures' });
    await expect(splitMenu.getByRole('menuitem')).toHaveText(['Edit…', 'Turn Off', 'Delete…']);
    await page.keyboard.press('Escape');
    await expect(splitMenu).toBeHidden();
    const menu = (rule: string, item: string) => ruleMenu(page, region, rule, item);
    // Group new tickets and the project's rules; the HS2-FK6PBA built-ins between them have their own test.
    const rows = region.locator('[data-automation-rule-row]:not([data-automation-rule-row^="built-in-"])'),
      row = (name: string) => rows.filter({ hasText: name }),
      order = async () => (await rules()).map((rule) => rule.name),
      shown = () => rows.evaluateAll((items) => items.map((item) => item.getAttribute('data-automation-rule-row')));
    await expect(rows).toHaveCount(3);
    // The built-in rule stays put; each project rule is draggable.
    await expect(rows.first()).not.toHaveAttribute('draggable', 'true');
    await expect(row('Triage incoming bugs')).toHaveAttribute('draggable', 'true');
    // A pointer drag drops the rule before the one it lands on, and clears every drag marker.
    await row('Split UX review captures').dragTo(row('Triage incoming bugs'), { targetPosition: { x: 40, y: 4 } });
    await expect.poll(order).toEqual(['Split UX review captures', 'Triage incoming bugs']);
    await expect(rows.nth(1)).toContainText('Split UX review captures');
    await expect(region.locator('[data-dragging], [data-drop-position]')).toHaveCount(0);
    // Alt+Shift+Arrow on the focused rule moves it, the first key arming the wiring; focus stays on it.
    // Plain click first, so the moved rule is the only one selected (HS2-549969).
    const split = row('Split UX review captures');
    await split.click();
    await split.focus();
    await page.keyboard.press('Alt+Shift+ArrowDown');
    await expect.poll(order).toEqual(['Triage incoming bugs', 'Split UX review captures']);
    await expect(row('Split UX review captures')).toBeFocused();
    await shot('rule-keyboard-reorder-1440');
    await page.keyboard.press('Alt+Shift+ArrowUp');
    await expect.poll(order).toEqual(['Split UX review captures', 'Triage incoming bugs']);
    // Above the first project rule there is nowhere to go: the built-in rule is not a target.
    const reorderWrites = puts.length;
    await page.keyboard.press('Alt+Shift+ArrowUp');
    await expect.poll(shown).toEqual([expect.any(String), defined(saved[1]).id, defined(saved[0]).id]);
    expect(puts).toHaveLength(reorderWrites);
    await expect(rows.nth(1)).toContainText('Split UX review captures');
    await shot('several-rules-1440');

    // Edit… keeps the id and enabled state; a server refusal shows in the dialog and keeps the fields.
    await menu('Triage incoming bugs', 'Edit…');
    await expect(dialog.getByRole('heading', { name: 'Edit Automation Rule' })).toBeVisible();
    await expect(dialog.getByRole('textbox', { name: 'Instructions' })).toHaveValue(
      'Set priority from the impact described.',
    );
    await dialog.getByRole('textbox', { name: 'Name' }).fill('Triage bugs');
    const refusal = 'rule `x` instructions exceed 4000 characters';
    await page.route('**/automation-rules', (route) =>
      route.request().method() === 'PUT' ? route.fulfill({ status: 400, json: { error: refusal } }) : route.fallback(),
    );
    await dialog.getByRole('button', { name: 'Save Changes' }).click();
    await expect(dialog.getByRole('alert')).toContainText(refusal);
    await expect(dialog.getByRole('textbox', { name: 'Name' })).toHaveValue('Triage bugs');
    await shot('dialog-server-error-1440');
    await page.unroute('**/automation-rules');
    await dialog.getByRole('button', { name: 'Save Changes' }).click();
    await expect(dialog).toHaveCount(0);
    saved = await rules();
    expect(saved[1]).toMatchObject({ name: 'Triage bugs', enabled: false });

    // Narrow: the dialog is a bottom sheet; Cancel closes it without a write.
    await page.setViewportSize({ width: 390, height: 844 });
    const writesBefore = puts.length;
    await menu('Split UX review captures', 'Edit…');
    await expect(dialog).toHaveAttribute('data-presentation', 'bottom-sheet');
    await shot('dialog-session-390');
    await dialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(dialog).toHaveCount(0);
    expect(puts.length).toBe(writesBefore);
    await page.setViewportSize({ width: 1440, height: 1000 });

    // Double-click edits a rule (HS2-549969); Cancel writes nothing.
    await ruleRow(region, 'Triage bugs').dblclick();
    await expect(dialog.getByRole('heading', { name: 'Edit Automation Rule' })).toBeVisible();
    await dialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(dialog).toHaveCount(0);

    // Delete… asks first; Delete Rule… in the dialog does the same.
    await menu('Triage bugs', 'Delete…');
    const confirm = page.locator('[data-confirmation-dialog="true"]');
    await expect(confirm).toContainText('Delete “Triage bugs”?');
    await confirm.getByRole('button', { name: 'Delete Rule' }).click();
    await expect.poll(async () => (await rules()).map((rule) => rule.name)).toEqual(['Split UX review captures']);
    await menu('Split UX review captures', 'Edit…');
    await dialog.getByRole('button', { name: 'Delete Rule…' }).click();
    await confirm.getByRole('button', { name: 'Delete Rule' }).click();
    await expect(dialog).toHaveCount(0);
    await expect.poll(rules).toEqual([]);
    await expect(region.getByText('No other rules yet.', { exact: false })).toBeVisible();

    // The built-in rule still writes its own setting.
    await builtIn.uncheck();
    await expect
      .poll(
        async () =>
          (
            await server.request<{ auto_group_new_tickets: boolean }>(
              `/checkouts/${server.checkoutId}/ticket-creation-settings`,
            )
          ).auto_group_new_tickets,
      )
      .toBe(false);
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

test('HS2-Q60S9A Automation keeps its list and dialog readable across widths and color schemes', async ({
  page,
  browserName,
}) => {
  test.setTimeout(240_000);
  const server = await realTicketServer();
  const puts: string[] = [];
  try {
    await server.request<FullTicket>(`/checkouts/${server.checkoutId}/tickets`, 'POST', {
      title: 'Automation fixture',
      category: 'task',
      tags: [],
    });
    await server.request(`/checkouts/${server.checkoutId}/automation-rules`, 'PUT', {
      rules: [
        {
          id: 'split-ux-review-a1b2',
          name: 'Split UX review captures into follow-up tickets with screenshots attached',
          enabled: true,
          when: 'tag:ux-review AND NOT has:group AND category:feature',
          action: { kind: 'session', command_id: 'cmd-ux', mode: 'terminal' },
        },
        {
          id: 'triage-bugs-c3d4',
          name: 'Triage incoming bugs',
          enabled: false,
          when: 'type:bug',
          action: { kind: 'instructions', instructions: 'Set priority from the impact described.', mode: 'background' },
        },
      ],
    });
    // HS2-FK6PBA: the six built-in rules sit between Group new tickets and the project's rules.
    await server.request(`/checkouts/${server.checkoutId}/automation-built-ins`, 'PUT', {
      enabled: ['built-in-investigate'],
    });
    await page.setViewportSize({ width: 1440, height: 1000 });
    await openProject(page, server, puts);
    await page.getByLabel('Settings View').click();
    await page
      .getByRole('navigation', { name: 'Project Settings' })
      .getByRole('button', { name: 'Automation', exact: true })
      .click();
    const region = page.getByRole('region', { name: 'Automation Settings' });
    const dialog = page.locator('[data-dialog-component="automation-rule-dialog"]');
    await expect(region.locator('[data-automation-rule-row]')).toHaveCount(9);
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of [1440, 900, 390, 1440].entries()) {
        // Measure the layout for this width, not the frames before the phone layout applies (HS2-A2Y55Q).
        await resizeToLayout(page, { width, height: width === 390 ? 844 : 1000 });
        await expect(region).toBeVisible();
        const rows = region.locator('[data-automation-rule-row]');
        await expect(rows).toHaveCount(9);
        // HS2-ZTCBEY: each rule is its own padded row, and a divider separates it from the rule above.
        const separation = await rows.evaluateAll((nodes) =>
          nodes.map((node, index) => ({
            index,
            padding: parseFloat(getComputedStyle(node).paddingTop),
            divider: getComputedStyle(node, '::before').borderTopWidth,
          })),
        );
        for (const row of separation) {
          expect(row.padding).toBeGreaterThanOrEqual(8);
          if (row.index > 0) expect(row.divider).toBe('1px');
        }
        // HS2-MPWBX4: Group new tickets' switch trails its row. HS2-549969: each rule's On or Off badge
        // trails inside the framed list in one column, even beside a long name, with no overflow.
        await expectTrailingSwitch(region.getByRole('switch', { name: 'Group new tickets' }));
        await expectBadgesTrail(region);
        await expectRuleState(ruleRow(region, 'Split UX review captures into follow-up tickets'), true);
        await expectRuleState(ruleRow(region, 'Triage incoming bugs'), false);
        await expectRuleState(ruleRow(region, 'Investigate right away'), true);
        await expectRuleState(ruleRow(region, 'Find duplicates and related tickets'), false);
        await page.screenshot({
          path: join(captures, `list-${scheme}-${String(step)}-${String(width)}-${browserName}.png`),
          animations: 'disabled',
        });
        if (step < 3) {
          // The selection menu stays inside the window at every width.
          await ruleRow(region, 'Triage incoming bugs').click({ button: 'right' });
          const menu = page.getByRole('menu', { name: 'Actions for Triage incoming bugs' });
          const box = await menu.boundingBox(),
            viewport = page.viewportSize();
          expect(box && viewport && box.x >= 0 && box.x + box.width <= viewport.width).toBe(true);
          await page.screenshot({
            path: join(captures, `menu-${scheme}-${String(width)}-${browserName}.png`),
            animations: 'disabled',
          });
          await menu.getByRole('menuitem', { name: 'Edit…' }).click();
          // The app's mobile breakpoint (`isMobileViewport`) picks the bottom sheet, as for milestones.
          await expect(dialog).toHaveAttribute('data-presentation', isMobileViewport(width) ? 'bottom-sheet' : 'modal');
          await page.screenshot({
            path: join(captures, `dialog-triage-${scheme}-${String(width)}-${browserName}.png`),
            animations: 'disabled',
          });
          await dialog.getByRole('button', { name: 'Cancel' }).click();
          await expect(dialog).toHaveCount(0);
        }
      }
    }
    expect(puts).toHaveLength(0);
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

test('HS2-PV2F9H Automation follows rule and Group new tickets changes made by another client and the CLI', async ({
  browser,
}) => {
  test.setTimeout(180_000);
  const server = await realTicketServer();
  const first = await browser.newContext({ viewport: { width: 1440, height: 1000 } });
  const second = await browser.newContext({ viewport: { width: 1440, height: 1000 } });
  const [one, two] = [await first.newPage(), await second.newPage()];
  try {
    await server.request<FullTicket>(`/checkouts/${server.checkoutId}/tickets`, 'POST', {
      title: 'Automation fixture',
      category: 'task',
      tags: [],
    });
    await server.request(`/checkouts/${server.checkoutId}/automation-rules`, 'PUT', {
      rules: [
        {
          id: 'triage-bugs-a1b2',
          name: 'Triage incoming bugs',
          enabled: true,
          when: 'type:bug',
          action: { kind: 'instructions', instructions: 'Set priority from the impact described.', mode: 'background' },
        },
      ],
    });
    const showAutomation = async (page: Page) => {
      await openProject(page, server, []);
      await page.getByLabel('Settings View').click();
      await page
        .getByRole('navigation', { name: 'Project Settings' })
        .getByRole('button', { name: 'Automation', exact: true })
        .click();
      return page.getByRole('region', { name: 'Automation Settings' });
    };
    const [regionOne, regionTwo] = [await showAutomation(one), await showAutomation(two)];
    const triage = (region: Locator) => ruleRow(region, 'Triage incoming bugs');
    await expectRuleState(triage(regionTwo), true);

    // The first client turns the rule off; the second follows without reopening the category.
    await ruleMenu(one, regionOne, 'Triage incoming bugs', 'Turn Off');
    await expectRuleState(triage(regionOne), false);
    await expectRuleState(triage(regionTwo), false);

    // The first client turns Group new tickets off; the second's switch follows.
    await regionOne.getByRole('switch', { name: 'Group new tickets' }).click();
    await expect(regionTwo.getByRole('switch', { name: 'Group new tickets' })).not.toBeChecked();

    // HS2-QRQ3JJ: the first client has the rule open in Edit when the CLI deletes it.
    await ruleMenu(one, regionOne, 'Triage incoming bugs', 'Edit…');
    const editing = one.locator('[data-dialog-component="automation-rule-dialog"]');
    await expect(editing.getByRole('heading', { name: 'Edit Automation Rule' })).toBeVisible();
    await editing.getByRole('textbox', { name: 'Name' }).fill('Triage bugs');

    // The CLI replaces the rules; both clients show the new list.
    execFileSync(
      server.cli,
      [
        'settings',
        'set',
        'automation_rules',
        JSON.stringify([
          {
            id: 'cli-rule-c3d4',
            name: 'Added from the CLI',
            when: '',
            action: { kind: 'instructions', instructions: 'Tag it.', mode: 'background' },
          },
        ]),
      ],
      { env: server.env, cwd: server.root },
    );
    for (const region of [regionOne, regionTwo]) {
      await expectRuleState(ruleRow(region, 'Added from the CLI'), true);
      await expect(triage(region)).toHaveCount(0);
    }
    // Saving the edit of the deleted rule refuses in the dialog and keeps the fields; nothing is
    // written, so the rule does not come back under a new id (HS2-QRQ3JJ).
    await editing.getByRole('button', { name: 'Save Changes' }).click();
    await expect(editing.getByRole('alert')).toContainText('This rule was deleted elsewhere');
    await expect(editing.getByRole('textbox', { name: 'Name' })).toHaveValue('Triage bugs');
    const listed = await server.request<{ rules: { name: string }[] }>(
      `/checkouts/${server.checkoutId}/automation-rules`,
    );
    expect(listed.rules.map((rule) => rule.name)).toEqual(['Added from the CLI']);
    await editing.getByRole('button', { name: 'Cancel' }).click();
    await expect(editing).toHaveCount(0);
    await expect(ruleRow(regionOne, 'Triage bugs')).toHaveCount(0);
    // The deleted rule left the first client's selection, so the toolbar "…" has nothing to act on.
    await expect(one.getByRole('button', { name: 'More Actions for Selected Rules' })).toBeDisabled();
  } finally {
    await server.stop(one);
    await Promise.all([first.close(), second.close()]);
  }
});

test('HS2-FK6PBA HS2-549969 Automation lists the built-in rules off by default, turns them on and off, follows the CLI and customizes one', async ({
  page,
  browserName,
}) => {
  test.setTimeout(240_000);
  const server = await realTicketServer();
  const puts: string[] = [];
  const builtInPuts: string[] = [];
  const fk6pbaCaptures = join('target', 'visual-captures', 'hs2-fk6pba');
  mkdirSync(fk6pbaCaptures, { recursive: true });
  const enabled = async () =>
    (
      await server.request<{ rules: { id: string; enabled: boolean }[] }>(
        `/checkouts/${server.checkoutId}/automation-built-ins`,
      )
    ).rules
      .filter((rule) => rule.enabled)
      .map((rule) => rule.id);
  const names = [
    'UX review intake',
    'Choose a milestone',
    'Choose a priority',
    'Check the category',
    'Find duplicates and related tickets',
    'Investigate right away',
  ];
  try {
    await server.request<FullTicket>(`/checkouts/${server.checkoutId}/tickets`, 'POST', {
      title: 'Automation fixture',
      category: 'task',
      tags: [],
    });
    await page.setViewportSize({ width: 1440, height: 1000 });
    await openProject(page, server, puts, builtInPuts);
    await page.getByLabel('Settings View').click();
    await page
      .getByRole('navigation', { name: 'Project Settings' })
      .getByRole('button', { name: 'Automation', exact: true })
      .click();
    const region = page.getByRole('region', { name: 'Automation Settings' });
    const rows = region.locator('[data-automation-rule-row]');
    // Group new tickets, then the six built-ins in the order they run, each off by default.
    await expect(rows).toHaveCount(7);
    expect(
      await rows.evaluateAll((items) => items.map((item) => item.getAttribute('data-automation-rule-row'))),
    ).toEqual([
      'group-new-tickets',
      'built-in-ux-review-intake',
      'built-in-choose-milestone',
      'built-in-choose-priority',
      'built-in-check-category',
      'built-in-find-related',
      'built-in-investigate',
    ]);
    for (const name of names) await expectRuleState(ruleRow(region, name), false);
    await expect(
      region.getByText('When NOT has:milestone · Then choose an open milestone whose goals fit'),
    ).toBeVisible();
    await expect(region.getByText('When tag:ux-review AND created-by:ux-review', { exact: false })).toBeVisible();
    await expect(region.getByText('This does the actual work, so it costs more than the other rules.')).toBeVisible();
    // Built-ins are not reordered.
    for (const id of ['built-in-choose-milestone', 'built-in-investigate'])
      await expect(region.locator(`[data-automation-rule-row="${id}"]`)).not.toHaveAttribute('draggable', 'true');
    expect(await enabled()).toEqual([]);

    // Turn On writes at once, then Turn Off, then Turn On again; every write lists exactly the enabled
    // built-ins, and the row's badge follows (HS2-549969).
    const milestone = ruleRow(region, 'Choose a milestone');
    await ruleMenu(page, region, 'Choose a milestone', 'Turn On');
    await expectRuleState(milestone, true);
    await expect.poll(enabled).toEqual(['built-in-choose-milestone']);
    await ruleMenu(page, region, 'Find duplicates and related tickets', 'Turn On');
    await expect.poll(enabled).toEqual(['built-in-choose-milestone', 'built-in-find-related']);
    await milestone.click({ button: 'right' });
    await expect(page.getByRole('menu', { name: 'Actions for Choose a milestone' }).getByRole('menuitem')).toHaveText([
      'Customize…',
      'Turn Off',
    ]);
    await page.getByRole('menuitem', { name: 'Turn Off', exact: true }).click();
    await expectRuleState(milestone, false);
    await expect.poll(enabled).toEqual(['built-in-find-related']);
    await ruleMenu(page, region, 'Choose a milestone', 'Turn On');
    await expect.poll(enabled).toEqual(['built-in-choose-milestone', 'built-in-find-related']);
    // Several selected (click, then Cmd/Ctrl-click): the toolbar "…" turns the ones that are off on in one write.
    await ruleRow(region, 'Choose a priority').click();
    await ruleRow(region, 'Choose a milestone').click({ modifiers: [await settingsSelectionModifier(page)] });
    await ruleRow(region, 'Check the category').click({ modifiers: [await settingsSelectionModifier(page)] });
    await expect(region.locator('[data-settings-page="automation"][aria-pressed="true"]')).toHaveCount(3);
    await page.getByRole('button', { name: 'More Actions for Selected Rules' }).click();
    const several = page.getByRole('menu', { name: 'Actions for 3 Selected Rules' });
    await expect(several.getByRole('menuitem')).toHaveText(['Customize…', 'Turn On 2 Rules', 'Turn Off 1 Rule']);
    await expect(several.getByRole('menuitem', { name: 'Customize…' })).toBeDisabled();
    await page.screenshot({
      path: join(fk6pbaCaptures, `several-menu-1440-${browserName}.png`),
      animations: 'disabled',
    });
    await several.getByRole('menuitem', { name: 'Turn On 2 Rules' }).click();
    await expect
      .poll(enabled)
      .toEqual([
        'built-in-choose-milestone',
        'built-in-choose-priority',
        'built-in-check-category',
        'built-in-find-related',
      ]);
    for (const name of ['Choose a priority', 'Choose a milestone', 'Check the category'])
      await expectRuleState(ruleRow(region, name), true);
    // And off again for all three, leaving Find duplicates on.
    await ruleRow(region, 'Choose a milestone').click({ button: 'right' });
    await several.getByRole('menuitem', { name: 'Turn Off 3 Rules' }).click();
    await expect.poll(enabled).toEqual(['built-in-find-related']);
    for (const name of ['Choose a priority', 'Choose a milestone', 'Check the category'])
      await expectRuleState(ruleRow(region, name), false);
    // A plain click selects one rule again, so its menu acts on it alone.
    await ruleRow(region, 'Choose a milestone').click();
    await ruleMenu(page, region, 'Choose a milestone', 'Turn On');
    await expect.poll(enabled).toEqual(['built-in-choose-milestone', 'built-in-find-related']);
    expect(builtInPuts.map((body) => JSON.parse(body) as unknown)).toEqual([
      { enabled: ['built-in-choose-milestone'] },
      { enabled: ['built-in-choose-milestone', 'built-in-find-related'] },
      { enabled: ['built-in-find-related'] },
      { enabled: ['built-in-choose-milestone', 'built-in-find-related'] },
      {
        enabled: [
          'built-in-choose-milestone',
          'built-in-choose-priority',
          'built-in-check-category',
          'built-in-find-related',
        ],
      },
      { enabled: ['built-in-find-related'] },
      { enabled: ['built-in-choose-milestone', 'built-in-find-related'] },
    ]);
    expect(puts).toHaveLength(0);
    // Stored in the shared, committed settings file in run order.
    const shared = JSON.parse(
      execFileSync(server.cli, ['settings', 'get', 'automation_built_in_rules', '--scope', 'shared'], {
        env: server.env,
        cwd: server.root,
      }).toString(),
    ) as unknown;
    expect(shared).toEqual(['built-in-choose-milestone', 'built-in-find-related']);

    // The CLI turns the built-ins over; the open page follows without a reload.
    execFileSync(server.cli, ['settings', 'set', 'automation_built_in_rules', '["built-in-investigate"]'], {
      env: server.env,
      cwd: server.root,
    });
    const investigate = ruleRow(region, 'Investigate right away');
    await expectRuleState(investigate, true);
    await expectRuleState(milestone, false);

    // Customize… copies the built-in into New Automation Rule; nothing is written until Save Changes.
    await investigate.click({ button: 'right' });
    await expect(
      page.getByRole('menu', { name: 'Actions for Investigate right away' }).getByRole('menuitem'),
    ).toHaveText(['Customize…', 'Turn Off']);
    await page.screenshot({ path: join(fk6pbaCaptures, `menu-1440-${browserName}.png`), animations: 'disabled' });
    await page.getByRole('menuitem', { name: 'Customize…' }).click();
    const dialog = page.locator('[data-dialog-component="automation-rule-dialog"]');
    await expect(dialog.getByRole('heading', { name: 'New Automation Rule' })).toBeVisible();
    await expect(dialog.getByRole('textbox', { name: 'Name' })).toHaveValue('Investigate right away');
    await expect(dialog.getByRole('textbox', { name: 'When a New Ticket Matches' })).toHaveValue(
      'category:investigation',
    );
    await expect(dialog.getByRole('textbox', { name: 'Instructions' })).toHaveValue(
      /^This is an investigation ticket\./,
    );
    await page.screenshot({ path: join(fk6pbaCaptures, `customize-1440-${browserName}.png`), animations: 'disabled' });
    await dialog.getByRole('textbox', { name: 'Name' }).fill('Investigate bugs right away');
    await dialog.getByRole('textbox', { name: 'When a New Ticket Matches' }).fill('category:investigation AND tag:bug');
    expect(puts).toHaveLength(0);
    await dialog.getByRole('button', { name: 'Save Changes' }).click();
    await expect(dialog).toHaveCount(0);
    await expectRuleState(ruleRow(region, 'Investigate bugs right away'), true);
    expect(puts).toHaveLength(1);
    const saved = (
      await server.request<{ rules: AutomationRule[] }>(`/checkouts/${server.checkoutId}/automation-rules`)
    ).rules;
    expect(saved).toHaveLength(1);
    expect(saved[0]).toMatchObject({
      name: 'Investigate bugs right away',
      when: 'category:investigation AND tag:bug',
      action: { kind: 'instructions', mode: 'background' },
    });
    expect(defined(saved[0]).id.startsWith('built-in-')).toBe(false);
    // The built-in keeps its own state.
    await expectRuleState(investigate, true);

    // Wide, medium and narrow, and back to wide, in both color schemes.
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of [1440, 900, 390, 1440].entries()) {
        await resizeToLayout(page, { width, height: width === 390 ? 844 : 1000 });
        await expect(rows).toHaveCount(8);
        for (const toggle of await region.getByRole('switch').all()) await expectTrailingSwitch(toggle);
        await expectBadgesTrail(region);
        await region.locator('[data-automation-rule-row="built-in-ux-review-intake"]').scrollIntoViewIfNeeded();
        await page.screenshot({
          path: join(fk6pbaCaptures, `list-${scheme}-${String(step)}-${String(width)}-${browserName}.png`),
          animations: 'disabled',
        });
      }
    }
  } finally {
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

test('HS2-549969 the Automation demo selects rules, turns them off and on, and resets', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 1000 });
  await page.goto('/ux-demo?component=automation-settings');
  const region = page.locator('[data-component="automation-settings"]').first();
  const triage = ruleRow(region, 'Triage incoming bugs');
  await expectRuleState(triage, true);
  await expectRuleState(ruleRow(region, 'Backlog feature requests'), false);
  await ruleMenu(page, region, 'Triage incoming bugs', 'Turn Off');
  await expectRuleState(triage, false);
  await expect(triage).toHaveAttribute('aria-pressed', 'true');
  await expect(page.locator('[data-demo-event]')).toContainText('Turned off rule:triage-bugs-c3d4');
  // Cmd/Ctrl-click adds a built-in rule; the menu turns both on.
  await ruleRow(region, 'Choose a priority').click({ modifiers: [await settingsSelectionModifier(page)] });
  await triage.click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Turn On 2 Rules' }).click();
  await expectRuleState(triage, true);
  await expectRuleState(ruleRow(region, 'Choose a priority'), true);
  // Reset restores the fixture and clears the selection; the verbs work again afterwards.
  // The settings rail starts collapsed, so its Reset is clicked in place.
  await page.locator('[data-settings="automation-settings"] [data-action="reset-settings"]').dispatchEvent('click');
  await expectRuleState(ruleRow(region, 'Choose a priority'), false);
  await expect(region.locator('[data-settings-page="automation"][aria-pressed="true"]')).toHaveCount(0);
  await ruleMenu(page, region, 'Triage incoming bugs', 'Turn Off');
  await expectRuleState(triage, false);
  // Double-click opens the rule's editor.
  await ruleRow(region, 'Split UX review captures').dblclick();
  await expect(page.getByRole('heading', { name: 'Edit Automation Rule' })).toBeVisible();
});
