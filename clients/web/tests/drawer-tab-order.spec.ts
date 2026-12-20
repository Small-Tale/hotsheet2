import { expect, test } from '@playwright/test';

import { MOBILE_BREAKPOINT } from '../src/mobile-layout';
import { defined } from '../src/test-defined';
import { appRequests } from './app-requests';
import { routeAllFeaturesOn } from './feature-areas-route';
import { openMockedProject } from './open-mocked-project';
import { mockProjectChannels } from './project-channels-fixture';
import { waitForSettledMotion } from './settled-motion';
import { ticketsJson } from './ticket-page-fixture';

const project = {
  id: 'drawer-order',
  root: '/work/drawer-order',
  name: 'Drawer order',
  stores: ['/work/drawer-order.hs2'],
  apiPath: '/__hotsheet/project-api/drawer-order',
};
const capabilities = {
  create: true,
  update: true,
  close: true,
  notes: true,
  note_edit: true,
  note_delete: true,
  attachments: true,
  assignment: true,
  review_requests: true,
  dependencies: true,
  up_next: true,
  close_reasons: true,
  claims: true,
  atomic_batch: true,
  not_working_report: true,
  offline_mutation: true,
  history: true,
  watch: true,
  provider_idempotency: true,
  query_fields: [],
};

async function installFixture(page: import('@playwright/test').Page) {
  await page.addInitScript(() => {
    class FakeSocket extends EventTarget {
      static CONNECTING = 0;
      static OPEN = 1;
      static CLOSING = 2;
      static CLOSED = 3;
      readyState = 0;
      binaryType = 'blob';
      constructor(public url: string) {
        super();
        setTimeout(() => {
          this.readyState = 1;
          this.dispatchEvent(new Event('open'));
          this.dispatchEvent(
            new MessageEvent('message', { data: new TextEncoder().encode('drawer order ready').buffer }),
          );
        });
      }
      send(value: unknown) {
        if (typeof value !== 'string') return;
        try {
          const resize = JSON.parse(value).resize;
          if (resize)
            this.dispatchEvent(
              new MessageEvent('message', {
                data: JSON.stringify({
                  pty_size: { cols: resize.cols, rows: resize.rows },
                  driven_by: resize.viewer_id,
                }),
              }),
            );
        } catch {
          /* terminal input */
        }
      }
      close() {
        this.readyState = 3;
        this.dispatchEvent(new CloseEvent('close'));
      }
    }
    Object.assign(window, { WebSocket: FakeSocket });
  });
  let terminals = [
    { id: 'shell-one', alive: true, busy: false, cwd: project.root },
    { id: 'shell-two', alive: true, busy: false, cwd: project.root },
  ];
  await page.route(appRequests, (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname;
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) return route.fulfill({ status: 201, json: project });
    if (path.endsWith('/providers'))
      return route.fulfill({
        json: [
          {
            connection_id: 'git-local',
            provider: 'git',
            display_name: 'Hot Sheet Git',
            locator: '/tickets',
            default: true,
            capabilities,
          },
        ],
      });
    if (path.endsWith('/ai-tools'))
      return route.fulfill({
        json: [
          {
            id: 'codex',
            display_name: 'Codex',
            models: [{ id: 'gpt-6-astra', label: 'GPT-6 Astra', effort_levels: ['medium'] }],
            default_model: 'gpt-6-astra',
            default_effort: 'medium',
            actions: ['change_model', 'change_effort'],
          },
        ],
      });
    if (path.endsWith('/ai-settings'))
      return route.fulfill({ json: { tool: 'codex', model: 'gpt-6-astra', effort: 'medium' } });
    if (path.endsWith('/drive/connections') && request.method() === 'POST') {
      const body = request.postDataJSON();
      return route.fulfill({
        status: 201,
        json: {
          id: body.connection_id,
          // A default launch starts the saved default (HS2-1D2JED).
          tool: body.tool === 'default' ? 'codex' : body.tool,
          project: project.stores[0],
          role: 'main',
          busy: false,
          actions: ['send_turn', 'interrupt'],
          model: body.model,
          effort: body.effort,
        },
      });
    }
    if (path.endsWith('/tickets')) return route.fulfill({ json: ticketsJson(request, []) });
    if (
      path.endsWith('/connections') ||
      path.endsWith('/permissions') ||
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    if (path.endsWith('/terminals') && request.method() === 'GET') return route.fulfill({ json: terminals });
    const terminal = path.match(/\/terminals\/([^/]+)$/);
    if (terminal && request.method() === 'DELETE') {
      terminals = terminals.filter((item) => item.id !== decodeURIComponent(defined(terminal[1])));
      return route.fulfill({ status: 204 });
    }
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    return route.continue();
  });
  // HS2-SEZK6F: the project's change events arrive on its mocked channels.
  await mockProjectChannels(page, { project: 'drawer-order', sockets: false });
  await routeAllFeaturesOn(page);
}

async function drawerOrder(drawer: import('@playwright/test').Locator) {
  return drawer
    .locator('[data-tab-kind="terminal"], [data-tab-kind="ai-chat"]')
    .evaluateAll((tabs) => tabs.map((tab) => (tab as HTMLElement).dataset.tabId));
}

async function dragBefore(page: import('@playwright/test').Page, sourceId: string, targetId: string) {
  await page.evaluate(
    ({ sourceId, targetId }) => {
      const source = document.querySelector<HTMLElement>(`[data-tab-id="${sourceId}"]`)!,
        target = document.querySelector<HTMLElement>(`[data-tab-id="${targetId}"]`)!,
        transfer = new DataTransfer(),
        bounds = target.getBoundingClientRect(),
        init = {
          bubbles: true,
          cancelable: true,
          dataTransfer: transfer,
          clientX: bounds.left + 1,
          clientY: bounds.top + bounds.height / 2,
        };
      source.dispatchEvent(new DragEvent('dragstart', init));
      target.dispatchEvent(new DragEvent('dragover', init));
      target.dispatchEvent(new DragEvent('drop', init));
      source.dispatchEvent(new DragEvent('dragend', init));
    },
    { sourceId, targetId },
  );
}

for (const theme of ['light', 'dark'] as const)
  test(`HS2-T8SPNP keeps the fixed Project Grid control truthful through ${theme} drawer resize transitions`, async ({
    page,
  }) => {
    await page.emulateMedia({ colorScheme: theme });
    await page.setViewportSize({ width: 1280, height: 900 });
    await installFixture(page);
    await page.goto('/');
    await openMockedProject(page);
    await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
    const drawer = page.locator('[data-component="terminal-drawer"]'),
      grid = drawer.getByRole('button', { name: 'Project Grid', exact: true }),
      shell = drawer.locator('[data-tab-id="shell-one"]').getByRole('tab');
    for (const [label, width] of [
      ['wide', 1280],
      ['medium', 900],
      ['narrow', 390],
      ['wide-again', 1280],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      for (const selected of [true, false]) {
        await (selected ? grid : shell).click();
        await expect(grid).toHaveAttribute('aria-pressed', String(selected));
        await expect(shell).toHaveAttribute('aria-selected', String(!selected));
        await page.mouse.move(0, 0);
        await waitForSettledMotion(page);
        await expect(grid).toBeInViewport();
        await expect(drawer.getByRole('button', { name: 'New Drawer Item' })).toBeInViewport();
        await page.screenshot({
          path: `target/visual-captures/hs2-t8spnp-${theme}-${label}-${selected ? 'grid' : 'terminal'}.png`,
        });
      }
    }
  });

test('orders terminal and AI-chat tabs as one persistent, keyboard-accessible drawer sequence', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await installFixture(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
  const drawer = page.locator('[data-component="terminal-drawer"]');
  await expect(drawer).toBeVisible();
  await expect.poll(() => drawerOrder(drawer)).toEqual(['shell-one', 'shell-two']);
  await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
  await drawer.getByRole('menuitem', { name: 'AI Chat' }).click();
  const chat = drawer.locator('[data-tab-kind="ai-chat"]');
  await expect(chat).toBeVisible();
  const chatId = await chat.getAttribute('data-tab-id');
  expect(chatId).toBeTruthy();
  await expect.poll(() => drawerOrder(drawer)).toEqual(['shell-one', 'shell-two', chatId!]);
  await dragBefore(page, chatId!, 'shell-one');
  await expect.poll(() => drawerOrder(drawer)).toEqual([chatId!, 'shell-one', 'shell-two']);
  const shellTwo = drawer.locator('[data-tab-id="shell-two"] .kui-tab-bar-item__select');
  await shellTwo.press('Alt+Shift+ArrowLeft');
  await expect.poll(() => drawerOrder(drawer)).toEqual([chatId!, 'shell-two', 'shell-one']);
  await expect(shellTwo).toBeFocused();
  await expect(shellTwo).toHaveAttribute(
    'aria-keyshortcuts',
    'Delete Backspace Alt+Shift+ArrowLeft Alt+Shift+ArrowRight',
  );
  await drawer.getByRole('button', { name: 'Hide Terminal Drawer' }).click();
  await expect(drawer).not.toBeVisible();
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  await expect(drawer).toBeVisible();
  await expect.poll(() => drawerOrder(drawer)).toEqual([chatId!, 'shell-two', 'shell-one']);
  expect(
    await page.evaluate(
      (projectId) => localStorage.getItem(`hotsheet.project.${projectId}.terminal-drawer-order`),
      project.id,
    ),
  ).toBe(JSON.stringify([chatId!, 'shell-two', 'shell-one']));
  await page.screenshot({ path: 'target/visual-captures/hs2-41q0ha-drawer-tab-bar-wide.png', fullPage: true });
  await page.setViewportSize({ width: 1100, height: 720 });
  await page.evaluate(() => {
    scrollTo(0, 0);
  });
  await expect.poll(() => drawerOrder(drawer)).toEqual([chatId!, 'shell-two', 'shell-one']);
  await page.screenshot({ path: 'target/visual-captures/hs2-41q0ha-drawer-tab-bar-narrow.png', fullPage: true });
  // Selecting a drawer tab on desktop defers input focus into the selected item's composer by two
  // frames. Wait for that documented consequence before returning focus to the tab; otherwise the
  // deferred focus can land between `focus()` and Delete and swallow the key (HS2-8TS2Z1).
  const chatTab = chat.getByRole('tab');
  await chatTab.click();
  await expect(drawer.getByRole('textbox', { name: /^Message / })).toBeFocused();
  await chatTab.focus();
  await expect(chatTab).toBeFocused();
  // Two more frames prove no stale deferred input focus is still pending to steal the key.
  await page.evaluate(
    () =>
      new Promise<void>((resolve) => {
        requestAnimationFrame(() => {
          requestAnimationFrame(() => {
            resolve();
          });
        });
      }),
  );
  await expect(chatTab).toBeFocused();
  await page.keyboard.press('Delete');
  await expect.poll(() => drawerOrder(drawer)).toEqual(['shell-two', 'shell-one']);
  await expect(shellTwo).toHaveAttribute('aria-selected', 'true');
  await expect(shellTwo).toBeFocused();
  await page.keyboard.press('Delete');
  await expect.poll(() => drawerOrder(drawer)).toEqual(['shell-one']);
  const shellOne = drawer.locator('[data-tab-id="shell-one"] .kui-tab-bar-item__select');
  await expect(shellOne).toHaveAttribute('aria-selected', 'true');
  await expect(shellOne).toBeFocused();
});

test('right-click closes mixed terminal and AI-chat ranges from either tab kind', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await installFixture(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
  const drawer = page.locator('[data-component="terminal-drawer"]');
  for (let index = 0; index < 2; index += 1) {
    await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
    await drawer.getByRole('menuitem', { name: 'AI Chat' }).click();
  }
  const chats = drawer.locator('[data-tab-kind="ai-chat"]'),
    chatOneId = (await chats.nth(0).getAttribute('data-tab-id'))!,
    chatTwoId = (await chats.nth(1).getAttribute('data-tab-id'))!;
  await dragBefore(page, chatOneId, 'shell-two');
  await expect.poll(() => drawerOrder(drawer)).toEqual(['shell-one', chatOneId, 'shell-two', chatTwoId]);
  await drawer.locator(`[data-tab-id="${chatOneId}"]`).getByRole('tab').click({ button: 'right' });
  const chatMenu = page.locator('[data-context-menu="app-tab"]');
  await expect(chatMenu.getByRole('menu', { name: /Tab Actions$/ })).toBeVisible();
  await expect(chatMenu.getByText('Rename…')).toHaveCount(0);
  await chatMenu.getByText('Close Tabs to the Right').click();
  await expect.poll(() => drawerOrder(drawer)).toEqual(['shell-one', chatOneId]);
  await drawer.locator('[data-tab-id="shell-one"]').getByRole('tab').click({ button: 'right' });
  const terminalMenu = page.locator('[data-context-menu="app-tab"]');
  await expect(terminalMenu.getByRole('menu', { name: /Tab Actions$/ })).toBeVisible();
  await terminalMenu.getByText('Close All Tabs').click();
  await expect.poll(() => drawerOrder(drawer)).toEqual([]);
  await expect(drawer.getByRole('button', { name: 'Project Grid' })).toHaveAttribute('aria-pressed', 'true');
  // The pressed grid control paints visible selected chrome in its fixed leading zone (HS2-T8SPNP).
  await expect(drawer.locator('.kui-tab-bar__leading [data-component="toolbar-control-group"]')).not.toHaveCSS(
    'background-color',
    'rgba(0, 0, 0, 0)',
  );
  await page.screenshot({ path: 'target/visual-captures/hs2-3kwk6m-mixed-drawer-close-wide.png', fullPage: true });
  await page.setViewportSize({ width: 900, height: 650 });
  await page.screenshot({ path: 'target/visual-captures/hs2-3kwk6m-mixed-drawer-close-narrow.png', fullPage: true });
});

/**
 * The selected tab's geometry against its scrolling strip: whether the tab or its name gave up width,
 * whether its start (leading icon, then name) is inside the strip, and how many name pixels the strip shows.
 */
function selectedTabReading(tab: import('@playwright/test').Locator) {
  return tab.evaluate((element) => {
    const strip = element.closest<HTMLElement>('.kui-tab-bar__tabs')!,
      name = element.querySelector<HTMLElement>('.kui-tab-bar-item__name')!,
      stripBox = strip.getBoundingClientRect(),
      left = stripBox.left + strip.clientLeft,
      right = left + strip.clientWidth,
      tabBox = element.getBoundingClientRect(),
      nameBox = name.getBoundingClientRect();
    return {
      shrunk: element.scrollWidth > element.clientWidth + 1,
      truncated: name.scrollWidth > name.clientWidth + 1,
      startVisible: tabBox.left >= left - 1 && tabBox.left < right,
      whole: tabBox.left >= left - 1 && tabBox.right <= right + 1,
      visibleName: Math.round(Math.max(0, Math.min(nameBox.right, right) - Math.max(nameBox.left, left))),
      strip: Math.round(strip.clientWidth),
      tab: Math.round(tabBox.width),
    };
  });
}

for (const theme of ['light', 'dark'] as const)
  test(`HS2-RDF0YF keeps a selected drawer chat tab readable at phone width and through ${theme} resizes`, async ({
    page,
    browserName,
  }) => {
    // At 390 px the chat's end zone (model control, Save, Hide) leaves the strip about 60 px. The drawer's
    // content allocation keeps the chat tab at its natural width and reveals its start (icon and the start
    // of its name), instead of fitting it to the strip until only the icon painted (Kerf KF-NC70QT).
    await page.emulateMedia({ colorScheme: theme });
    await page.setViewportSize({ width: 390, height: 844 });
    await installFixture(page);
    await page.goto('/');
    await openMockedProject(page);
    await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
    await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
    const drawer = page.locator('[data-component="terminal-drawer"]');
    await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
    await drawer.getByRole('menuitem', { name: 'AI Chat' }).click();
    const chat = drawer.locator('[data-tab-kind="ai-chat"]');
    await expect(chat).toHaveAttribute('data-selected', 'true');
    for (const [label, width, height] of [
      ['phone', 390, 844],
      ['wide', 1280, 900],
      ['medium', 900, 900],
      ['narrow', 390, 844],
      ['wide-again', 1280, 900],
    ] as const) {
      await page.setViewportSize({ width, height });
      await page.mouse.move(0, 0);
      await waitForSettledMotion(page);
      const fits = width >= 1280;
      await expect
        .poll(() => selectedTabReading(chat), `${label} selected chat tab`)
        .toMatchObject({ shrunk: false, truncated: false, startVisible: true, ...(fits ? { whole: true } : {}) });
      // Readable, not a sliver: at least the first characters of the name paint beside the icon.
      expect((await selectedTabReading(chat)).visibleName, `${label} visible name pixels`).toBeGreaterThanOrEqual(
        fits ? 60 : 24,
      );
      await expect(chat.getByRole('tab', { name: 'Codex chat' })).toBeVisible();
      // On mobile the drawer chat is read-only: its own controls leave the rail (HS2-RDF0YF).
      await expect(drawer.getByRole('button', { name: 'Save Conversation' })).toHaveCount(
        width < MOBILE_BREAKPOINT ? 0 : 1,
      );
      await page.screenshot({ path: `target/visual-captures/hs2-rdf0yf-${browserName}-${theme}-${label}.png` });
    }
  });

for (const theme of ['light', 'dark'] as const)
  test(`HS2-RDF0YF takes a mobile drawer chat's text only full screen, ${theme}`, async ({ page, browserName }) => {
    // As with a terminal on mobile: the drawer chat is read-only, its composer's focus opens it full screen
    // with its controls and Exit, and Exit returns to the drawer with focus on the chat tab.
    await page.emulateMedia({ colorScheme: theme });
    await page.setViewportSize({ width: 390, height: 844 });
    await installFixture(page);
    await page.goto('/');
    await openMockedProject(page);
    await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
    await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
    const drawer = page.locator('[data-component="terminal-drawer"]');
    await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
    await drawer.getByRole('menuitem', { name: 'AI Chat' }).click();
    const chat = drawer.locator('[data-tab-kind="ai-chat"]');
    await expect(chat).toHaveAttribute('data-selected', 'true');
    await expect(drawer).toHaveAttribute('data-focus-mode', 'false');
    await expect(drawer.getByRole('button', { name: 'Save Conversation' })).toHaveCount(0);

    const composer = drawer.getByRole('textbox', { name: 'Message Codex' });
    await composer.focus();
    await expect(drawer).toHaveAttribute('data-focus-mode', 'true');
    const bar = drawer;
    await expect(bar.getByRole('button', { name: 'Exit chat focus' })).toBeVisible();
    await expect(bar.getByRole('button', { name: 'Save Conversation' })).toBeVisible();
    await expect(drawer.getByRole('tab', { name: 'Codex chat' })).toHaveCount(0);
    // The focused composer keeps its focus and takes text full screen; the surface fills the viewport.
    await expect(composer).toBeFocused();
    await composer.pressSequentially('Synthetic draft');
    await expect(composer).toHaveValue('Synthetic draft');
    const box = (await drawer.boundingBox())!;
    expect(box.width).toBeGreaterThan(380);
    expect(box.height).toBeGreaterThan(700);
    await waitForSettledMotion(page);
    await page.screenshot({ path: `target/visual-captures/hs2-rdf0yf-${browserName}-${theme}-chat-focus.png` });

    await bar.getByRole('button', { name: 'Exit chat focus' }).click();
    await expect(drawer).toHaveAttribute('data-focus-mode', 'false');
    await expect(drawer.getByRole('tab', { name: 'Codex chat' })).toBeFocused();
    await expect(drawer.getByRole('button', { name: 'Save Conversation' })).toHaveCount(0);
    // The draft survives the round trip, and the composer re-enters full screen.
    await expect(composer).toHaveValue('Synthetic draft');
    await composer.focus();
    await expect(drawer).toHaveAttribute('data-focus-mode', 'true');
    await bar.getByRole('button', { name: 'Exit chat focus' }).click();

    // A desktop layout keeps the chat's controls in the rail and never enters focus mode.
    await page.setViewportSize({ width: 1280, height: 900 });
    await expect(drawer.getByRole('button', { name: 'Save Conversation' })).toHaveCount(1);
    await composer.focus();
    await expect(drawer).toHaveAttribute('data-focus-mode', 'false');
  });
