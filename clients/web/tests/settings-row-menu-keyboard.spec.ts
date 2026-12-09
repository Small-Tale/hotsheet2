import { mkdir } from 'node:fs/promises';

import { expect, type Locator, type Page, type Route, test } from '@playwright/test';

import { focusTabKey } from './engine-input';
import { openDemoProject } from './mobile-project-fixture';
import { waitForSettledMotion } from './settled-motion';

/**
 * HS2-GN5VBP: four row menus open from a visible trailing "…" button rather than a keyboard
 * context-menu route: command settings rows, App Settings → Projects, App Settings → Devices and the
 * repository status file rows. Kerf's PopupMenu contract (accessibility.md, PopupMenu and
 * ListActionRow) is the menu-button pattern: the button follows the row's primary control in Tab
 * order with a focus ring, Enter or Space opens on the first command, the arrow keys move, Enter
 * chooses, and Escape returns focus to the button. This pins that contract on the shipped parents
 * in Chromium and WebKit.
 *
 * HS2-JJQNTW: the same rows also open that menu from Shift+F10 and the context-menu key on a focused row
 * control, in WebKit too (which sends no keyboard `contextmenu`), once in Chromium (whose own keyboard
 * `contextmenu` must not open it again), below the control, and Escape returns focus to that control.
 */

async function settled(page: Page) {
  await waitForSettledMotion(page);
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
}

/**
 * The deepest focused element through open shadow roots draws a keyboard focus ring: it matches
 * `:focus-visible` and paints an outline or a box shadow.
 */
async function focusRingDrawn(page: Page) {
  return page.evaluate(() => {
    let active: Element | null = document.activeElement;
    while (active?.shadowRoot?.activeElement) active = active.shadowRoot.activeElement;
    if (!active?.matches(':focus-visible')) return false;
    const style = getComputedStyle(active);
    const outline = style.outlineStyle !== 'none' && Number.parseFloat(style.outlineWidth) > 0;
    return outline || (style.boxShadow !== 'none' && style.boxShadow !== '');
  });
}

/** The trigger is focused: the native button, or the button inside Kerf's trailing menu trigger. */
async function expectTriggerFocused(page: Page, trigger: Locator) {
  await expect
    .poll(() =>
      trigger.evaluate((element) => {
        const active = document.activeElement;
        return active === element || element.contains(active) || element.shadowRoot?.activeElement != null;
      }),
    )
    .toBe(true);
}

interface Surface {
  /** The row's primary control, focused before Tab. */
  primary: Locator;
  /** The visible menu button. */
  trigger: Locator;
  /** The open menu. */
  menu: Locator;
  /** The first command the opened menu focuses, and the one ArrowDown lands on. */
  first: string;
  next: string;
}

/** Steps 1, 2, 4 and 5 of the ticket: Tab, focus ring, Enter and Space each open, Escape returns. */
async function openAndDismiss(page: Page, surface: Surface, testName: string, browserName: string) {
  const { primary, trigger, menu, first } = surface;
  await primary.focus();
  // macOS WebKit's plain Tab stops only at text fields, as Safari does without Full Keyboard Access;
  // Option+Tab reaches buttons there.
  await page.keyboard.press(focusTabKey(browserName));
  await expectTriggerFocused(page, trigger);
  expect(await focusRingDrawn(page), `${testName}: the focused menu button draws a focus ring`).toBe(true);
  // A capture of the ring around the button, with room for the ring outside its box.
  const box = await trigger.boundingBox();
  if (box)
    await page.screenshot({
      path: test.info().outputPath(`hs2-gn5vbp-${testName}-focus-${browserName}.png`),
      clip: {
        x: Math.max(0, box.x - 160),
        y: Math.max(0, box.y - 24),
        width: box.width + 184,
        height: box.height + 48,
      },
    });
  for (const key of ['Enter', ' ']) {
    await page.keyboard.press(key);
    await expect(menu, `${testName}: ${key === ' ' ? 'Space' : key} opens the menu`).toBeVisible();
    await expect(menu.getByRole('menuitem', { name: first })).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(menu).toBeHidden();
    await expectTriggerFocused(page, trigger);
  }
}

/**
 * HS2-JJQNTW: Shift+F10 and the context-menu key on the focused row control open the row's menu once,
 * below the control at its leading edge, with focus on its first command; Escape returns focus to it.
 */
async function openFromContextKeys(page: Page, control: Locator, menu: Locator, first: string, capture: string) {
  for (const key of ['Shift+F10', 'ContextMenu']) {
    await expect(async () => {
      await control.focus();
      await expect(control).toBeFocused({ timeout: 500 });
    }).toPass();
    await page.keyboard.press(key);
    await expect(menu, `${capture}: ${key} opens the row menu`).toBeVisible();
    await expect(menu.getByRole('menuitem', { name: first })).toBeFocused();
    await settled(page);
    // One menu, still open and focused after Chromium's own keyboard contextmenu had its chance to reopen it.
    await expect(page.getByRole('menu')).toHaveCount(1);
    await expect(menu.getByRole('menuitem', { name: first })).toBeFocused();
    const controlBox = (await control.boundingBox())!,
      menuBox = (await menu.boundingBox())!;
    expect(
      Math.abs(menuBox.x - controlBox.x),
      `${capture}: ${key} menu at the control's leading edge`,
    ).toBeLessThanOrEqual(4);
    expect(
      menuBox.y >= controlBox.y + controlBox.height - 4 || menuBox.y + menuBox.height <= controlBox.y + 4,
      `${capture}: ${key} menu below (or above) the control`,
    ).toBe(true);
    const captureDir = process.env.HS2_JJQNTW_CAPTURE_DIR;
    if (captureDir && key === 'Shift+F10') {
      await mkdir(captureDir, { recursive: true });
      await page.screenshot({
        path: `${captureDir}/hs2-jjqntw-${page.context().browser()?.browserType().name() ?? 'browser'}-${capture}.png`,
      });
    }
    await page.keyboard.press('Escape');
    await expect(menu).toBeHidden();
    await expect(control).toBeFocused();
  }
}

/** Step 3: open, ArrowDown to the next command, and choose it with Enter. */
async function chooseNext(page: Page, surface: Surface) {
  const { menu, first, next } = surface;
  await page.keyboard.press('Enter');
  await expect(menu.getByRole('menuitem', { name: first })).toBeFocused();
  await page.keyboard.press('ArrowDown');
  await expect(menu.getByRole('menuitem', { name: next })).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(menu).toBeHidden();
}

const NOW = Math.floor(Date.UTC(2026, 11, 1) / 1000);
const DEVICE = {
  id: '01SYNTHETICLAPTOP',
  label: 'Synthetic laptop',
  role: 'read_write',
  admin: false,
  local: false,
  origin: 'https://synthetic-laptop.example',
  created_at: NOW - 86_400,
  last_used_at: NOW - 60,
  expires_at: NOW + 80 * 86_400,
  renewed_at: NOW - 86_400,
  idle_expires_at: NOW + 29 * 86_400,
  renewal_requested_at: null,
  reminder_day: null,
  expired: false,
};

test('HS2-GN5VBP command, project and device row menus open and close from the keyboard @ci-webkit', async ({
  page,
  browserName,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  const changes: string[] = [];
  await openDemoProject(page, false, 1, undefined, undefined, {
    commands: [
      { id: 'lint', title: 'Lint project', kind: 'shell', command: 'npm run lint', cwd: '/work/demo' },
      { id: 'test', title: 'Test project', kind: 'shell', command: 'npm test', cwd: '/work/demo' },
    ],
    remoteAuthOwner: async (route: Route) => {
      const request = route.request(),
        url = new URL(request.url());
      if (request.method() !== 'GET') {
        changes.push(`${request.method()} ${url.pathname}`);
        return route.fulfill({ json: { device: { ...DEVICE, role: 'read_only' } } });
      }
      // The long poll stays held: nothing changes on this host during the test.
      if (url.pathname.endsWith('/changes')) return;
      return route.fulfill({
        json: {
          server_id: 'synthetic-server',
          revision: 1,
          pair_ttl_seconds: 600,
          manager: { local: true },
          devices: [DEVICE],
          pending: [],
        },
      });
    },
  });
  await page.route('**/__hotsheet/registered-projects**', (route) => {
    const request = route.request();
    if (request.method() === 'GET')
      return route.fulfill({
        json: [
          { id: 'api-1a2b3c4d5e6f', alias: 'api', root: '/Users/synthetic/Projects/api', available: true },
          { id: 'web-4c1d2e3f4a5b', alias: 'web', root: '/Users/synthetic/Projects/web', available: true },
        ],
      });
    changes.push(`${request.method()} ${new URL(request.url()).pathname}`);
    return route.fulfill({ json: { removed: true } });
  });

  await page.getByLabel('Settings View').click();

  // Command settings: Edit, then Delete; choosing Edit opens the command's editor.
  await page.getByRole('button', { name: 'Commands', exact: true }).click();
  const editor = page.locator('[data-component="command-settings-editor"]');
  const commandRow = editor.locator('.command-settings-editor__row', { hasText: 'Lint project' });
  await expect(commandRow).toBeVisible();
  await settled(page);
  const commands: Surface = {
    primary: commandRow.locator('button').first(),
    trigger: commandRow.getByRole('button', { name: 'Actions for Lint project' }),
    menu: page.getByRole('menu', { name: 'Actions for Lint project' }),
    first: 'Edit',
    next: 'Delete',
  };
  await openFromContextKeys(page, commands.primary, commands.menu, commands.first, 'commands');
  await openAndDismiss(page, commands, 'commands', browserName);
  await page.keyboard.press('Enter');
  await expect(commands.menu.getByRole('menuitem', { name: 'Edit' })).toBeFocused();
  await page.keyboard.press('ArrowDown');
  await expect(commands.menu.getByRole('menuitem', { name: 'Delete' })).toBeFocused();
  await page.keyboard.press('ArrowUp');
  await expect(commands.menu.getByRole('menuitem', { name: 'Edit' })).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(commands.menu).toBeHidden();
  await expect(editor.locator('[data-editing="true"]')).toHaveAttribute('data-command-id', 'lint');
  await page.keyboard.press('Escape');

  // App Settings → Projects: one command, so ArrowDown stays on it; choosing it removes the project.
  await page.getByRole('button', { name: 'Projects', exact: true }).click();
  const projectsSettings = page.locator('[data-component="registered-projects-settings"]');
  const projectRow = projectsSettings.locator('[data-registered-project="api-1a2b3c4d5e6f"]');
  await expect(projectRow).toBeVisible();
  await settled(page);
  const projects: Surface = {
    primary: projectRow.locator('button').first(),
    trigger: projectRow.getByRole('button', { name: 'Actions for api' }),
    menu: page.getByRole('menu', { name: 'Actions for api' }),
    first: 'Remove from Hot Sheet',
    next: 'Remove from Hot Sheet',
  };
  await openFromContextKeys(page, projects.primary, projects.menu, projects.first, 'projects');
  await openAndDismiss(page, projects, 'projects', browserName);
  await chooseNext(page, projects);
  await expect.poll(() => changes).toContain('DELETE /__hotsheet/registered-projects/api-1a2b3c4d5e6f');
  await expectTriggerFocused(page, projects.trigger);

  // App Settings → Devices: Renew, then Make Read-Only past the divider.
  await page.locator('[data-item-id="devices"]').click();
  const devicesSettings = page.locator('[data-component="remote-devices-settings"]');
  const deviceRow = devicesSettings.locator(`[data-remote-device="${DEVICE.id}"]`);
  await expect(deviceRow).toBeVisible();
  await settled(page);
  const devices: Surface = {
    primary: deviceRow.locator('button').first(),
    trigger: deviceRow.getByRole('button', { name: `Actions for ${DEVICE.label}` }),
    menu: page.getByRole('menu', { name: `Actions for ${DEVICE.label}` }),
    first: 'Renew',
    next: 'Make Read-Only',
  };
  await openFromContextKeys(page, devices.primary, devices.menu, devices.first, 'devices');
  await openAndDismiss(page, devices, 'devices', browserName);
  await chooseNext(page, devices);
  await expect.poll(() => changes).toContain(`PATCH /__hotsheet/remote-auth/owner/devices/${DEVICE.id}`);
  await expectTriggerFocused(page, devices.trigger);
});

test('HS2-GN5VBP repository status file menus open and close from the keyboard @ci-webkit', async ({
  page,
  browserName,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  const files = [
    { path: 'src/changed.ts', unstaged: 'modified', untracked: false, conflicted: false },
    { path: 'src/other.ts', unstaged: 'modified', untracked: false, conflicted: false },
  ];
  const requests: string[] = [];
  await openDemoProject(page);
  await expect(page.getByRole('tab', { name: /demo/ })).toBeVisible();
  await page.route('**/repository/**', (route) => {
    const request = route.request(),
      url = new URL(request.url());
    if (request.method() === 'POST') requests.push(`${url.pathname.split('/repository/')[1]} ${request.postData()}`);
    if (url.pathname.endsWith('/repository/status'))
      return route.fulfill({
        json: {
          branch: 'main',
          ahead: 0,
          behind: 0,
          staged: 0,
          unstaged: files.length,
          untracked: 0,
          conflicted: 0,
          clean: false,
          root: '/work/demo',
          platform: 'macos',
          commit_count: 0,
          truncated: false,
          files: [],
          commits: [],
        },
      });
    if (url.pathname.endsWith('/repository/files'))
      return route.fulfill({
        json: { items: url.searchParams.get('view') === 'unstaged' ? files : [], next_cursor: null },
      });
    if (url.pathname.endsWith('/repository/commits')) return route.fulfill({ json: { items: [], next_cursor: null } });
    return route.fulfill({ status: 204 });
  });
  await page.locator('[data-component="repository-summary"]').getByRole('button').click();
  const popover = page.locator('[data-repository-surface="repository-status"]');
  // The demo project opened clean; a refresh reads this test's two unstaged files.
  await popover.getByRole('group', { name: 'Repository Refresh' }).getByRole('button').first().click();
  await popover.getByRole('button', { name: /Unstaged 2/ }).click();
  await expect(popover).toHaveAttribute('data-view', 'unstaged');
  const fileRow = popover.locator('[data-action="select-repository-file"][data-item-id="src/changed.ts"]');
  await expect(fileRow).toBeVisible();
  await settled(page);
  const repository: Surface = {
    primary: fileRow,
    trigger: popover.getByRole('button', { name: 'Actions for src/changed.ts' }),
    menu: page.getByRole('menu', { name: 'File Actions' }),
    first: 'Open',
    next: 'Show in Finder',
  };
  await openFromContextKeys(page, fileRow, repository.menu, repository.first, 'repository');
  await openAndDismiss(page, repository, 'repository', browserName);
  await chooseNext(page, repository);
  // Reveal runs once for the chosen file, and focus is back on its menu button.
  await expect.poll(() => requests.length).toBe(1);
  expect(requests[0]).toMatch(/^files\/action .*"reveal"/);
  expect(requests[0]).toContain('src/changed.ts');
  await expectTriggerFocused(page, repository.trigger);
});
