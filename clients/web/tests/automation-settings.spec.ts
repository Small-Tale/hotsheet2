import { execFileSync } from 'node:child_process';
import { mkdirSync } from 'node:fs';
import { join } from 'node:path';

import { expect, type Locator, type Page, test } from '@playwright/test';

import type { AutomationRule, FullTicket } from '../src/api';
import { isMobileViewport } from '../src/mobile-layout';
import { defined } from '../src/test-defined';
import { focusTabKey } from './engine-input';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { expectTrailingSwitch } from './switch-geometry';
import { resizeToLayout } from './viewport-layout';

/**
 * HS2-Q60S9A: Project Settings › Automation on a real isolated server. The built-in Group new
 * tickets rule comes first; New Rule… creates instructions and session rules through Edit Automation
 * Rule, which writes only on Save Changes (HS2-RE1PS6); each rule's switch, "…" menu (Edit…,
 * Delete…) and drag or Alt+Shift+Arrow reorder (HS2-6ZC49J) write the whole list; a server refusal
 * shows in the dialog.
 */
type Server = Awaited<ReturnType<typeof realTicketServer>>;
const captures = join('target', 'visual-captures', 'hs2-q60s9a');
mkdirSync(captures, { recursive: true });
const COMMANDS = [
  { id: 'cmd-ux', title: 'Process UX review intake', kind: 'ai', prompt: 'Process the intake ticket.' },
  { id: 'cmd-queue', title: 'Work the Up Next queue', kind: 'ai', prompt: 'Work the queue.' },
];

async function openProject(page: Page, server: Server, puts: string[]) {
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

async function pick(page: Page, scope: Locator, label: string, option: string) {
  const select = scope.getByRole('combobox', { name: label, exact: true });
  await select.click();
  await page.getByRole('option', { name: option, exact: true }).click();
  await expect(select).toContainText(option);
}

test('HS2-Q60S9A Settings › Automation lists, creates, edits, orders, switches and deletes rules', async ({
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
    await expect(region.getByRole('button', { name: /Group new tickets Rule Actions/ })).toHaveCount(0);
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
    const triageSwitch = region.getByRole('switch', { name: 'Triage incoming bugs' });
    await expect(triageSwitch).toBeChecked();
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

    // The switch writes the list at once.
    await triageSwitch.uncheck();
    await expect.poll(async () => defined((await rules())[0]).enabled).toBe(false);
    await expect(triageSwitch).not.toBeChecked();

    // The "…" menu holds Edit… and Delete… only; rules reorder by drag or Alt+Shift+Arrow (HS2-6ZC49J).
    const menu = async (rule: string, item: string) => {
      await region.getByRole('button', { name: `${rule} Rule Actions` }).click();
      await page.getByRole('menuitem', { name: item }).click();
    };
    await region.getByRole('button', { name: 'Split UX review captures Rule Actions' }).click();
    await expect(page.getByRole('menuitem')).toHaveText(['Edit…', 'Delete…']);
    await shot('rule-menu-1440');
    await page.keyboard.press('Escape');
    const rows = region.locator('[data-automation-rule-row]'),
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
    // The row is its own Tab stop and its "…" menu keeps another (KF-JN5PSE): Tab reaches the menu and
    // Shift+Tab returns to the row. Alt+Shift+Arrow on the focused rule moves it, the first key arming the
    // wiring; focus stays on it.
    const split = row('Split UX review captures');
    await split.focus();
    await page.keyboard.press(focusTabKey(browserName));
    await expect(region.getByRole('button', { name: 'Split UX review captures Rule Actions' })).toBeFocused();
    await page.keyboard.press(focusTabKey(browserName, { back: true }));
    await expect(split).toBeFocused();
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
    await page.setViewportSize({ width: 1440, height: 1000 });
    await openProject(page, server, puts);
    await page.getByLabel('Settings View').click();
    await page
      .getByRole('navigation', { name: 'Project Settings' })
      .getByRole('button', { name: 'Automation', exact: true })
      .click();
    const region = page.getByRole('region', { name: 'Automation Settings' });
    const dialog = page.locator('[data-dialog-component="automation-rule-dialog"]');
    await expect(region.locator('[data-automation-rule-row]')).toHaveCount(3);
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of [1440, 900, 390, 1440].entries()) {
        // Measure the layout for this width, not the frames before the phone layout applies (HS2-A2Y55Q).
        await resizeToLayout(page, { width, height: width === 390 ? 844 : 1000 });
        await expect(region).toBeVisible();
        const rows = region.locator('[data-automation-rule-row]');
        await expect(rows).toHaveCount(3);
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
        // HS2-MPWBX4: every switch, the built-in rule's included, trails its row at the row's end, so all
        // tracks share one column; a rule's "…" sits before its track (HS2-5F2DF7).
        const tracks: { left: number; right: number }[] = [];
        for (const toggle of await region.getByRole('switch').all()) {
          const box = await expectTrailingSwitch(toggle);
          tracks.push({ left: box.trackLeft, right: box.trackRight });
        }
        const rights = tracks.map((track) => track.right);
        expect(Math.max(...rights) - Math.min(...rights)).toBeLessThanOrEqual(1);
        for (const name of ['Split UX review captures into follow-up tickets with screenshots attached']) {
          const menu = await region.getByRole('button', { name: `${name} Rule Actions` }).boundingBox();
          expect(menu!.x + menu!.width).toBeLessThanOrEqual(Math.min(...tracks.map((track) => track.left)));
        }
        // No horizontal overflow; each rule's "…" stays inside the framed list.
        expect(await region.evaluate((node) => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
        const frame = await region.locator('[data-automation-rules]').boundingBox();
        for (const name of [
          'Split UX review captures into follow-up tickets with screenshots attached',
          'Triage incoming bugs',
        ]) {
          const trigger = await region.getByRole('button', { name: `${name} Rule Actions` }).boundingBox();
          expect(trigger && frame && trigger.x + trigger.width <= frame.x + frame.width).toBe(true);
          // A long rule name never squeezes its "…" trigger (HS2-ZTCBEY).
          expect(trigger?.width, `${name} trigger at ${String(width)}`).toBeGreaterThanOrEqual(24);
        }
        await page.screenshot({
          path: join(captures, `list-${scheme}-${String(step)}-${String(width)}-${browserName}.png`),
          animations: 'disabled',
        });
        if (step < 3) {
          await region.getByRole('button', { name: 'Triage incoming bugs Rule Actions' }).click();
          await page.getByRole('menuitem', { name: 'Edit…' }).click();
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
    const triage = (region: Locator) => region.getByRole('switch', { name: 'Triage incoming bugs' });
    await expect(triage(regionTwo)).toBeChecked();

    // The first client switches the rule off; the second follows without reopening the category.
    await triage(regionOne).click();
    await expect(triage(regionOne)).not.toBeChecked();
    await expect(triage(regionTwo)).not.toBeChecked();

    // The first client turns Group new tickets off; the second's switch follows.
    await regionOne.getByRole('switch', { name: 'Group new tickets' }).click();
    await expect(regionTwo.getByRole('switch', { name: 'Group new tickets' })).not.toBeChecked();

    // HS2-QRQ3JJ: the first client has the rule open in Edit when the CLI deletes it.
    await regionOne.getByRole('button', { name: 'Triage incoming bugs Rule Actions' }).click();
    await one.getByRole('menuitem', { name: 'Edit…' }).click();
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
      await expect(region.getByRole('switch', { name: 'Added from the CLI' })).toBeVisible();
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
    await expect(regionOne.getByRole('switch', { name: 'Triage bugs' })).toHaveCount(0);
  } finally {
    await server.stop(one);
    await Promise.all([first.close(), second.close()]);
  }
});
