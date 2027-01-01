import { writeFile } from 'node:fs/promises';

import { expect, type Locator, type Page, test } from '@playwright/test';

import { defined } from '../src/test-defined';
import { grantClipboardAccess, readClipboardText } from './clipboard-text';
import { focusTabKey } from './engine-input';
import { waitForSettledMotion } from './settled-motion';
import { demoNavigationDiagnostics } from './start-screen';
import { editLongTitleThroughWrappingEditor } from './title-editor-geometry';

// A test can exhaust its whole budget inside page.goto; its final error arrives after this hook.
test.afterEach('capture demo navigation on timeout (HS2-Z5HJCP)', async ({ page, baseURL }, info) => {
  if (info.status !== 'timedOut') return;
  const path = info.outputPath('ux-demo-navigation.txt');
  await writeFile(path, await demoNavigationDiagnostics(page, baseURL));
  await info.attach('ux-demo-navigation', { path, contentType: 'text/plain' });
});

/** The ticket-row demo's primary example; its Linked Jobs example (HS2-4VK4BN) is a second row. */
const PRIMARY_DEMO_ROW = '[data-component="summary-row"][role="option"]:not([data-ticket-slug="HS2-JOBDEMO"])';

test('resizes the AI conversation bottom sheet and restores its opening size (HS2-3P2DE9)', async ({
  page,
}, testInfo) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await page.goto('/ux-demo?component=ai-conversation');
    const sheet = page.locator('dialog[data-dialog-component="ai-conversation"]');
    const handle = sheet.getByRole('separator', { name: 'Resize sheet' });
    const transcript = sheet.getByRole('region', { name: 'Conversation Transcript' });
    const composer = sheet.getByRole('textbox', { name: 'Message Codex' });
    await expect(sheet).toBeVisible();
    await expect(sheet).toHaveAttribute('data-presentation', 'bottom-sheet');
    await expect(handle).toBeVisible();
    await expect
      .poll(async () => {
        const box = await sheet.boundingBox();
        return Math.abs(box!.y + box!.height - 844);
      })
      .toBeLessThanOrEqual(2);
    const opening = await sheet.boundingBox();
    expect(opening).not.toBeNull();
    expect(Math.abs(opening!.y + opening!.height - 844)).toBeLessThanOrEqual(2);
    expect(opening!.width).toBeCloseTo(width === 390 ? 390 : 768, 0);
    await page.screenshot({ path: testInfo.outputPath(`hs2-3p2de9-open-${width}.png`) });
    await handle.focus();
    await expect(handle).toBeFocused();
    const maximum = Number(await handle.getAttribute('aria-valuemax'));
    const minimum = Number(await handle.getAttribute('aria-valuemin'));
    expect(minimum).toBe(320);
    expect(maximum).toBeGreaterThan(minimum);
    await page.keyboard.press('Home');
    await expect(handle).toHaveAttribute('aria-valuenow', String(minimum));
    const short = await sheet.boundingBox();
    expect(short!.height).toBeGreaterThanOrEqual(minimum);
    await expect(composer).toBeInViewport();
    await expect(transcript).toBeVisible();
    await transcript.evaluate((node) => {
      node.scrollTop = node.scrollHeight;
    });
    const lastMessage = transcript.locator('.ai-conversation__message').last();
    await expect(lastMessage).toBeInViewport();
    const lastMessageBox = await lastMessage.boundingBox();
    const composerBox = await composer.boundingBox();
    expect(lastMessageBox!.y + lastMessageBox!.height).toBeLessThanOrEqual(composerBox!.y);
    await page.screenshot({ path: testInfo.outputPath(`hs2-3p2de9-min-${width}.png`) });
    await sheet.locator('[data-conversation-model-menu] > .kui-popup-menu__trigger').click();
    await expect(page.getByRole('menuitem', { name: /Provider/ })).toBeInViewport();
    await expect(page.getByRole('menuitem', { name: /Model/ })).toBeInViewport();
    await expect(page.getByRole('menuitem', { name: /Effort/ })).toBeInViewport();
    await page.keyboard.press('Escape');
    await expect(sheet).toBeVisible();
    await handle.focus();
    await page.keyboard.press('ArrowUp');
    await expect(handle).toHaveAttribute('aria-valuenow', String(minimum + 16));
    await page.keyboard.press('PageUp');
    const resized = Number(await handle.getAttribute('aria-valuenow'));
    expect(resized).toBeGreaterThan(minimum + 16);
    await page
      .locator('[data-settings="ai-conversation"] [name="scenario"]')
      .evaluate((control: HTMLElement & { value: string }) => {
        control.value = 'completed';
        control.dispatchEvent(new Event('change', { bubbles: true }));
      });
    await expect(handle).toHaveCount(1);
    // The re-render keeps the resized sheet and its focused grabber. Once the kept height is back, the
    // grabber already reports it: read aria-valuenow once, without polling (KF-M9V59M, HS2-QDS6E1).
    await expect
      .poll(async () => Math.round((await sheet.boundingBox())!.height))
      .toBe(Math.round(short!.height) + resized - minimum);
    expect(await handle.getAttribute('aria-valuenow')).toBe(String(resized));
    await expect(handle).toBeFocused();
    await page.keyboard.press('ArrowUp');
    await expect(handle).toHaveAttribute('aria-valuenow', String(resized + 16));
    await page.keyboard.press('End');
    await expect(handle).toHaveAttribute('aria-valuenow', String(maximum));
    await expect(composer).toBeInViewport();
    await sheet.screenshot({ path: testInfo.outputPath(`hs2-3p2de9-sheet-${width}.png`) });
    await page.keyboard.press('Escape');
    await expect(sheet).not.toBeVisible();
    await page.getByRole('button', { name: 'Open Conversation' }).first().click();
    await expect(sheet).toBeVisible();
    const reopened = await sheet.boundingBox();
    expect(reopened!.height).toBeCloseTo(opening!.height, 0);
    await expect(composer).toBeInViewport();
  }
});

/** A Kerf PopupMenu root's top-level items: plain items and submenu triggers, not submenu entries. */
const TOP_MENU_ITEMS =
  ':scope > .kui-popup-menu__menu > .kui-popup-menu__item, :scope > .kui-popup-menu__menu > .kui-popup-menu__submenu-host > .kui-popup-menu__item';

/**
 * A Kerf LoadingSpinner's laid-out [width, height], rounded to 0.1px. Since beta.139 the whole svg turns
 * with `transform` (KF-M4WWRW), so a mid-turn bounding box is the rotated square's bounds: measure at the
 * start of a turn, then let it spin on (HS2-Y913AE).
 */
async function spinnerLayoutSize(spinner: Locator): Promise<number[]> {
  return spinner.evaluate((node) => {
    const turns = node.getAnimations();
    for (const turn of turns) {
      turn.pause();
      turn.currentTime = 0;
    }
    const box = node.getBoundingClientRect();
    for (const turn of turns) turn.play();
    return [box.width, box.height].map((n) => Math.round(n * 10) / 10);
  });
}

/**
 * Open or close Kerf's Catalog settings pane (KF-0AY6AE). Below the narrow breakpoint the pane is a
 * transient overlay that collapses on resize, Escape, or an outside press, so steps that need the form
 * reopen it first and steps that press the stage close it first (HS2-HMVBZW).
 */
async function setDemoSettingsOpen(page: Page, open: boolean): Promise<void> {
  const catalog = page.locator('[data-component="catalog"]');
  const rail = catalog.locator('#kui-catalog-right-rail');
  const collapsed = String(!open);
  // HS2-NX63VM: a resize or demo reset can replace the toggle while the rail moves.
  // Click the actionable visible control, then wait for the catalog and rail state.
  await expect(async () => {
    if ((await rail.getAttribute('data-collapsed')) !== collapsed) {
      const toggle = catalog
        .locator(
          `[data-action="toggle-settings"][aria-controls="kui-catalog-right-rail"][aria-expanded="${String(!open)}"]:visible`,
        )
        .first();
      if (await page.locator('dialog:modal, wa-dialog[open]').count()) {
        // HS2-CWWX7S/HS2-SZZGC6/HS2-NWWF1Z: an open demo dialog intercepts pointer
        // input to the catalog rail. Activate this test-only settings control directly.
        await toggle.evaluate((node) => {
          (node as HTMLElement).click();
        });
      } else {
        // Sub-budget action cap (HS2-4DCFMG): bounds one attempt of this toPass retry, which re-reads
        // the rail state; a click delivered late is caught by the next attempt.
        await toggle.click({ timeout: 5_000 });
      }
    }
    await expect(catalog).toHaveAttribute('data-settings-collapsed', collapsed);
    await expect(rail).toHaveAttribute('data-collapsed', collapsed);
  }).toPass({ timeout: 20_000 });
}

test('offers one UX Review capture link for the active entry on the dev server (HS2-41YZSB)', async ({
  page,
  request,
}) => {
  const project = (await (await request.get('/__ux-review/project.json')).json()) as { projectDirectory: string };
  expect(project.projectDirectory).toBeTruthy();
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await page.goto('/ux-demo?component=tag-chip');
    const link = page.getByRole('link', { name: /in UX Review$/ });
    await expect(link).toHaveCount(1);
    const href = new URL((await link.getAttribute('href')) ?? '');
    expect(href.protocol).toBe('uxreview:');
    expect(href.searchParams.get('project')).toBe(project.projectDirectory);
    expect(href.searchParams.get('title')).toContain('TagChip');
  }
});

test('clears the halted terminal example from its menu at wide and phone widths (HS2-6J79SA)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await page.goto('/ux-demo?component=terminal-dashboard');
    const tile = page.locator('[data-component="terminal-tile"][data-terminal-key="demo:halted"]');
    await expect(tile).toHaveAttribute('data-halted', 'true');
    // HS2-C4WMX1: the catalog loads its UX Review link after the first render, and at phone width that
    // link wraps the pane header onto another row, moving the stage 47px down. Under load it arrived
    // after the click, leaving the menu at the old point. Wait for the settled chrome, then put the tile
    // mid-pane: a trigger left at the pane's bottom edge has no room below, so the menu correctly opens
    // above it instead.
    await expect(page.getByRole('link', { name: /in UX Review$/ })).toHaveCount(1);
    const trigger = tile.getByRole('button', { name: 'More Actions' });
    await trigger.evaluate((node) => {
      node.scrollIntoView({ block: 'center' });
    });
    const resting = (await trigger.boundingBox())!;
    expect(844 - (resting.y + resting.height), 'room below the trigger for the menu').toBeGreaterThan(240);
    await trigger.click();
    const clear = page.getByRole('menuitem', { name: 'Clear stopped state' });
    // The example frame is the containing block of the menu's fixed anchor; the menu must still open at its
    // trigger's viewport point, not offset by the frame's position (HS2-CY6A6K). Kerf owns that placement
    // since KF-7PEMC6, so the demo passes the point unconverted (HS2-HVD74J).
    await expect(clear).toBeInViewport();
    // Measured once the menu is open, after any scroll that brought the phone tile into view: the menu
    // opens just below its trigger at both widths.
    const opener = (await trigger.boundingBox())!,
      menu = (await page.getByRole('menu', { name: 'Terminal Actions' }).boundingBox())!;
    expect(Math.abs(menu.y - (opener.y + opener.height))).toBeLessThanOrEqual(8);
    await clear.click();
    await expect(tile).not.toHaveAttribute('data-halted', 'true');
    await expect(tile.locator('.terminal-tile__halt')).toHaveCount(0);
  }
});

// HS2-4BY5TT: an orchestrator tile caption narrower than its run or role suffix plus a 1em head keeps
// the suffix whole and collapses the head (Kerf KF-0VGEKH `truncatePriority="suffix"`). Kerf's default
// head priority would ellipsize the run tail in the same box.
test('keeps orchestrator caption suffixes whole in narrow tiles (HS2-4BY5TT)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=terminal-dashboard');
    const example = page.locator('[data-demo-orchestrator-captions]');
    await example.scrollIntoViewIfNeeded();
    // HS2-EDPB87: the demo's 480 px dashboard leaves the run caption 0.63em of head room with the macOS
    // UI font but 1.2em with Windows' narrower Segoe UI, where the default policy would also have kept
    // the suffix. Size the tiles from this platform's own suffix width instead, so the run caption has
    // half an em for its head on every platform and the case stays the one that tells the policies apart.
    await example.evaluate((node) => {
      const grid = node.querySelector<HTMLElement>('[style*="--terminal-tile-width"]')!,
        run = node.querySelectorAll<HTMLElement>('.terminal-tile__identity .kui-text')[1]!,
        tail = run.querySelector<HTMLElement>('.kui-text__truncate-tail')!,
        em = parseFloat(getComputedStyle(run).fontSize),
        excess = run.getBoundingClientRect().width - tail.getBoundingClientRect().width - 0.5 * em,
        tile = parseFloat(grid.style.getPropertyValue('--terminal-tile-width'));
      grid.style.setProperty('--terminal-tile-width', `${tile - excess}px`);
    });
    const captions = await example.evaluate((node) =>
      [...node.querySelectorAll<HTMLElement>('.terminal-tile__identity .kui-text')].map((text) => {
        const tail = text.querySelector<HTMLElement>('.kui-text__truncate-tail')!,
          head = text.querySelector<HTMLElement>('.kui-text__truncate-head')!,
          box = text.getBoundingClientRect(),
          tailBox = tail.getBoundingClientRect(),
          em = parseFloat(getComputedStyle(text).fontSize);
        return {
          priority: text.dataset.truncatePriority,
          tail: tail.textContent,
          tailClipped: tail.scrollWidth > tail.clientWidth + 1,
          tailInside: tailBox.left >= box.left - 1 && tailBox.right <= box.right + 1,
          // The whole caption does not fit, so the head is what gives way.
          headCut: head.scrollWidth > head.clientWidth + 1,
          // Room left for the head, in em: under 1em, the default policy would have cut the suffix.
          headRoomEm: (box.width - tailBox.width) / em,
        };
      }),
    );
    expect(captions.map(({ tail }) => tail)).toEqual(['integrator', 'Q69G5FB0', 'dispatcher']);
    for (const caption of captions) {
      expect(caption).toMatchObject({ priority: 'suffix', tailClipped: false, tailInside: true, headCut: true });
    }
    expect(captions[1]?.headRoomEm).toBeLessThan(1);
  }
});

test('centers the TerminalDashboard empty, loading, and message copy without clipping a short drawer (HS2-1Q6GER)', async ({
  page,
}) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=terminal-dashboard');
    const feedback = page.locator('[data-terminal-dashboard-feedback]');
    await expect(feedback).toHaveCount(4);
    await expect(feedback.nth(0)).toContainText('Nothing open yet');
    await expect(feedback.nth(0)).not.toHaveAttribute('role', 'status');
    await expect(feedback.nth(1)).toHaveAttribute('role', 'status');
    await expect(feedback.nth(1)).toHaveText('Loading workspace items…');
    await expect(feedback.nth(2)).toHaveAttribute('role', 'status');
    await expect(feedback.nth(2)).toHaveText('Terminals are unavailable on this device.');
    for (const index of [0, 3]) {
      const geometry = await feedback.nth(index).evaluate((node) => {
        const box = node.getBoundingClientRect(),
          lines = [...node.querySelectorAll('.kui-text')].map((line) => line.getBoundingClientRect()),
          scroller = node.closest('.terminal-dashboard__content')!.getBoundingClientRect();
        return {
          // The title and copy stay together, centered in the grid's content box.
          gap: lines[1]!.top - lines[0]!.bottom,
          centered: Math.abs((lines[0]!.top + lines[1]!.bottom) / 2 - (box.top + box.bottom) / 2),
          contained: lines[0]!.top >= scroller.top - 0.5 && lines[1]!.bottom <= scroller.bottom + 0.5,
        };
      });
      expect(geometry.gap).toBeLessThanOrEqual(5);
      expect(geometry.centered).toBeLessThanOrEqual(2);
      expect(geometry.contained).toBe(true);
    }
  }
});

test('switches the search scope demo through its production wiring (HS2-4J6764)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await page.goto('/ux-demo?component=search-scope-toolbar');
    const toolbar = page.getByRole('toolbar', { name: 'Search Scope' }),
      view = toolbar.getByRole('button', { name: 'Queue' }),
      all = toolbar.getByRole('button', { name: 'All Tickets' });
    await expect(view).toHaveAttribute('aria-pressed', 'true');
    await all.click();
    await expect(all).toHaveAttribute('aria-pressed', 'true');
    await expect(view).toHaveAttribute('aria-pressed', 'false');
    await page.screenshot({ path: `target/visual-captures/hs2-4j6764-ux-demo-${width}.png` });
    await view.click();
    await expect(view).toHaveAttribute('aria-pressed', 'true');
  }
});

test('previews project loading and ticket update progress in the app indicator (HS2-TPF3EB)', async ({ page }) => {
  await page.goto('/ux-demo?component=app-loading-indicator');
  const indicator = page.locator('#app-loading-indicator');
  await expect(indicator).toContainText('Loading…');
  // Kerf CornerStatus opens it as a manual popover in the top layer, with no close control (HS2-5C4Y5Q).
  await expect.poll(() => indicator.evaluate((node) => node.matches(':popover-open'))).toBe(true);
  await expect(indicator.getByRole('button')).toHaveCount(0);
  await expect(indicator.getByRole('status')).toHaveCount(1);
  for (const [action, text] of [
    ['start', 'Updating tickets… 0 of 2'],
    ['progress', 'Updating tickets… 1 of 2'],
    ['complete', 'Updating tickets… 2 of 2'],
  ]) {
    await page.locator(`[data-app-loading-demo="${action}"]`).click();
    await expect(indicator).toContainText(defined(text));
    if (action === 'progress') {
      await page.screenshot({ path: test.info().outputPath('hs2-tpf3eb-progress-1280.png') });
      await page.setViewportSize({ width: 390, height: 844 });
      await page.screenshot({ path: test.info().outputPath('hs2-tpf3eb-progress-390.png') });
      await page.setViewportSize({ width: 1280, height: 844 });
    }
  }
  await page.locator('[data-app-loading-demo="project"]').click();
  await expect(indicator).toContainText('Loading…');
  await page.locator('[data-app-loading-demo="start"]').click();
  await expect(indicator).toContainText('Updating tickets… 0 of 2');
});

test('previews every ticket-source dialog state at wide and narrow widths (HS2-7FYYN9)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await page.goto('/ux-demo?component=ticket-source-setup-dialog');
    const dialog = page.locator('[data-ticket-source-setup-dialog]'),
      scenario = dialog.locator('[data-demo-ticket-source-scenario] kui-select');
    for (const [value, expected] of [
      ['root', 'Set up ticket support'],
      ['signed-out', 'Sign in with GitHub'],
      ['accounts', 'Use a GitHub account already signed in on this computer'],
      ['jira-account', 'This project still enters its own project key.'],
      ['waiting', 'ABCD-EFGH'],
      ['authorized', 'Signed in to GitHub.'],
      ['authorized-existing-default', 'Signed in to GitHub.'],
      ['editing', 'Save changes'],
      ['editing-shared', 'Also used by marketing-site.'],
      ['editing-git', 'entire outgoing history'],
      ['editing-designated', 'entire outgoing history'],
      ['removing', 'Remove Product issues from Demo project?'],
      ['busy', 'Saving…'],
      ['remote', 'Back up this ticket repository'],
    ] as const) {
      await scenario.evaluate((node: HTMLElement & { value: string }, selected) => {
        node.value = selected;
        node.dispatchEvent(new Event('change', { bubbles: true }));
      }, value);
      await expect(dialog).toHaveAttribute('data-preview-scenario', value);
      await expect(dialog).toContainText(expected);
      if (value === 'editing-git' || value === 'editing-designated') {
        await expect(dialog.getByRole('textbox', { name: 'Location' })).toHaveValue(
          value === 'editing-designated' ? '/work/demo/tickets' : '/work/demo.hs2',
        );
      }
      if (value === 'editing') {
        await expect(dialog.locator('input[name="attachment-repo"]')).toHaveJSProperty(
          'value',
          'small-tale/hotsheet-assets',
        );
        await expect(dialog.getByRole('button', { name: 'Disable' })).toBeVisible();
      }
      if (value === 'authorized')
        await expect(dialog.locator('input[name="attachment-repo"]')).toHaveJSProperty('value', '');
      if (value === 'authorized' || value === 'authorized-existing-default')
        await expect(dialog.locator('input[type="checkbox"][name="make-default"]')).toHaveJSProperty(
          'checked',
          value === 'authorized',
        );
      if (value === 'authorized-existing-default') {
        await scenario.evaluate((node: HTMLElement & { value: string }) => {
          node.value = 'authorized';
          node.dispatchEvent(new Event('change', { bubbles: true }));
        });
        await expect(dialog.locator('input[type="checkbox"][name="make-default"]')).toHaveJSProperty('checked', true);
        await scenario.evaluate((node: HTMLElement & { value: string }) => {
          node.value = 'authorized-existing-default';
          node.dispatchEvent(new Event('change', { bubbles: true }));
        });
        await expect(dialog.locator('input[type="checkbox"][name="make-default"]')).toHaveJSProperty('checked', false);
      }
      await waitForSettledMotion(page);
      await page.screenshot({ path: `target/visual-captures/hs2-7fyyn9-${value}-${width}.png`, fullPage: true });
    }
  }
});

test('preserves navigation geometry through Kerf List layouts (HS2-ZMN977)', async ({ page, browserName }) => {
  // HS2-PS318D: WebKit on macOS moves Tab focus between buttons only with Option held.
  const tab = browserName === 'webkit' ? 'Alt+Tab' : 'Tab';
  test.setTimeout(90_000);
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: width === 390 ? 1200 : 844 });
    for (const [component, label] of [
      ['settings-navigation', 'Project Settings'],
      ['notification-navigation', 'Notification views'],
    ] as const) {
      await page.goto(`/ux-demo?component=${component}`);
      // The navigator's Pane content is the navigation landmark; its group list sits in an app wrapper.
      // The notification demo also shows a paused variant (HS2-QYA9SC); measure the first navigator.
      const navigation = page.getByRole('navigation', { name: label, exact: true }).first(),
        list = navigation.locator('[data-component="list"]:has(> [data-component="list-item"])').first(),
        rows = list.getByRole('button');
      if (component === 'settings-navigation') {
        // HS2-H4BKQS: the regular project demo includes the independent Milestones category (HS2-VNQ4AS),
        // followed by Automation (HS2-Q60S9A). Ticket guidance follows Project guidance (HS2-6HNKGA).
        // Claim backends follows Development workflow (HS2-VXGJTD, HS2-ZNNV92); Remote changes ends it (HS2-9DHKTF).
        await expect(rows).toHaveText([
          'General',
          'Ticket sources',
          'Milestones',
          'Automation',
          'Ticket groups',
          'AI tools',
          'Project guidance',
          'Ticket guidance',
          'Commands',
          'Lifecycle',
          'Terminals',
          'Permissions',
          'Development workflow',
          'Claim backends',
          'Remote changes',
        ]);
      } else {
        await expect(rows).toHaveCount(3);
      }
      await expect(list).toHaveCSS('display', 'flex');
      await expect(list).toHaveCSS('flex-direction', 'column');
      await expect(list).toHaveCSS('gap', '2px');
      await expect(list).toHaveCSS('overflow-y', 'visible');
      const pane = navigation.locator('xpath=ancestor::aside');
      await expect(pane.locator('.kui-pane__content')).toHaveCSS('overflow-y', 'auto');
      await expect(pane.locator('.kui-toolbar')).not.toHaveAttribute('divider-sides');
      await rows.first().focus();
      await page.keyboard.press(tab);
      await expect(rows.nth(1)).toBeFocused();
      if (component === 'settings-navigation') {
        await page.keyboard.press(tab);
        await expect(list.getByRole('button', { name: 'Milestones', exact: true })).toBeFocused();
      }
      const geometry = await rows.evaluateAll((buttons) =>
        buttons.map((button) => {
          const row = button.getBoundingClientRect(),
            icon = button.querySelector('.kui-list-item__icon svg')!.getBoundingClientRect();
          return {
            left: row.left,
            right: row.right,
            iconWidth: icon.width,
            iconOffset: Math.abs(icon.y + icon.height / 2 - (row.y + row.height / 2)),
          };
        }),
      );
      for (const row of geometry) {
        expect(row.left).toBeGreaterThanOrEqual(0);
        expect(row.right).toBeLessThanOrEqual(width);
        expect(row.iconWidth).toBe(18);
        expect(row.iconOffset).toBeLessThanOrEqual(1);
      }
      await pane.screenshot({ path: `target/visual-captures/hs2-zmn977-${component}-${width}.png` });
    }
  }
});

test('demonstrates native List gap and bounded scroll ownership (HS2-ZMN977)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await page.goto('/ux-demo?component=list');
    const examples = page.getByRole('region', { name: 'List Examples', exact: true }),
      lists = examples.locator('[data-component="list"]'),
      scroller = lists.nth(2);
    await expect(lists).toHaveCount(3);
    await expect(lists.nth(0)).toHaveCSS('gap', '0px');
    await expect(lists.nth(1)).toHaveCSS('gap', '8px');
    await expect(scroller).toHaveCSS('gap', '16px');
    await expect(scroller).toHaveAttribute('divider-sides', 'trbl');
    await expect(scroller).toHaveCSS('overflow-y', 'auto');
    const geometry = await scroller.evaluate((node) => {
      node.scrollTop = node.scrollHeight;
      return { height: node.clientHeight, scrollHeight: node.scrollHeight, scrollTop: node.scrollTop };
    });
    // Kerf's short catalog viewport bounds the flexing list (HS2-V7SW9T).
    expect(geometry.height).toBeGreaterThan(0);
    expect(geometry.scrollHeight).toBeGreaterThan(geometry.height);
    expect(geometry.scrollTop).toBeGreaterThan(0);
    await examples.screenshot({ path: `target/visual-captures/hs2-zmn977-list-demo-${width}.png` });
  }
});

test('preserves a selected catalog component through a real reload (HS2-9TZ9AF)', async ({ page }) => {
  await page.goto('/ux-demo');
  const catalog = page.getByRole('navigation', { name: 'UX components components' });
  await expect(catalog).toBeVisible();
  await catalog.getByRole('button', { name: /TicketRow/ }).click();
  await expect(page).toHaveURL('/ux-demo?component=ticket-row');
  await expect(page.locator('[data-catalog-example-stack]')).toBeVisible();
  await page.reload();
  await expect(page).toHaveURL('/ux-demo?component=ticket-row');
  await expect(page.getByRole('heading', { name: 'TicketRow', exact: true })).toBeVisible();
  await expect(page.locator('[data-catalog-example-stack]')).toBeVisible();
});

test('keeps the catalog filter and placeholder across rerenders (HS2-458BS5, HS2-WATFM5)', async ({ page }) => {
  await page.goto('/ux-demo');
  const sidebar = page.locator('[data-catalog-sidebar]');
  const filter = page.locator('[data-catalog-filter]');
  const filterField = filter.locator('xpath=..');
  await expect(sidebar).toBeVisible();
  await expect(filter).toBeVisible();
  await expect(filterField).toHaveAttribute('data-placeholder-visible', 'true');
  await sidebar.locator('[data-item-id="value-table"]').scrollIntoViewIfNeeded();
  await expect(filter).toBeInViewport();

  await filter.fill('TiCkEtRoW');
  await expect(filterField).toHaveAttribute('data-placeholder-visible', 'false');
  await expect(sidebar.locator('[data-item-id="ticket-row"]')).toBeVisible();
  await expect(sidebar.locator('[data-item-id="app-shell"]')).toBeHidden();
  await sidebar.locator('[data-item-id="ticket-row"]').click();
  await expect(page).toHaveURL('/ux-demo?component=ticket-row');
  await expect(filter).toHaveText('TiCkEtRoW');
  await expect(filterField).toHaveAttribute('data-placeholder-visible', 'false');

  await page.getByRole('button', { name: 'Clear filter' }).click();
  await expect(filter).toHaveText('');
  await expect(filterField).toHaveAttribute('data-placeholder-visible', 'true');
  await expect(filter).toBeFocused();
  await expect(sidebar.locator('[data-item-id="app-shell"]')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Clear filter' })).toHaveCount(0);
  await page.screenshot({ path: 'target/visual-captures/hs2-458bs5-catalog-wide.png', fullPage: true });
  await page.setViewportSize({ width: 390, height: 844 });
  await page.getByRole('button', { name: 'Show UX components catalog' }).click();
  await expect(filter).toBeVisible();
  await expect
    .poll(async () => {
      const box = await filter.boundingBox();
      return Boolean(box && box.x >= 0 && box.x + box.width <= 390);
    })
    .toBe(true);
  await page.screenshot({ path: 'target/visual-captures/hs2-458bs5-catalog-narrow.png', fullPage: true });
});

test('presents catalog navigation, controls, and responsive stage (HS2-9TZ9AF, HS2-ARMAX3)', async ({ page }) => {
  await page.goto('/ux-demo');
  await expect(page.getByRole('heading', { name: 'UX components' })).toBeVisible();
  const catalogShell = page.locator('[data-component="catalog"]');
  await expect(catalogShell).toBeVisible();
  const catalog = page.getByRole('navigation', { name: 'UX components components' });
  await expect(catalog.locator('[data-item-id="app-shell"]')).not.toHaveCSS('color', 'rgb(174, 174, 178)');
  await expect(catalog.locator('[data-item-id="ticket-row"]')).not.toHaveCSS('color', 'rgb(174, 174, 178)');
  await expect(catalog.locator('[data-component="list-header"]')).not.toHaveCount(0);
  await expect(catalog.locator('[data-component="list-item"]')).not.toHaveCount(0);
  await page.screenshot({ path: 'target/visual-captures/hs2-ecdq5k-kerf-catalog-wide.png', fullPage: true });
  const firstCatalogList = catalog.locator('[data-component="list"] > [data-component="list"]').first();
  const firstCatalogItem = firstCatalogList.locator('[data-component="list-item"]').first();
  const [listBox, itemBox] = await Promise.all([firstCatalogList.boundingBox(), firstCatalogItem.boundingBox()]);
  expect(itemBox!.x - listBox!.x).toBeCloseTo(8, 0);
  await expect(catalog.getByText('Ticket workspace · List', { exact: true })).toBeVisible();
  await expect(page.getByRole('heading', { name: 'TagChip', exact: true })).toBeVisible();
  await catalog.getByRole('button', { name: /TicketRow/ }).click();
  await expect(page).toHaveURL('/ux-demo?component=ticket-row');
  await expect(page.getByRole('heading', { name: 'TicketRow', exact: true })).toBeVisible();
  await expect(page.locator('[data-catalog-example-stack]')).toBeVisible();
  const catalogTop = await page
    .getByRole('complementary', { name: 'UX components catalog' })
    .evaluate((node) => node.getBoundingClientRect().top);
  await page.evaluate(() => {
    window.scrollTo(0, 500);
  });
  await expect
    .poll(() =>
      page
        .getByRole('complementary', { name: 'UX components catalog' })
        .evaluate((node) => node.getBoundingClientRect().top),
    )
    .toBeCloseTo(catalogTop, 0);
  // Kerf 5.0.0-beta.51 renders catalog relationships as a Components dropdown (HS2-KMDJRH).
  const relationships = page.locator('[data-catalog-related]');
  await relationships.getByRole('button', { name: /Component/ }).click();
  await expect(relationships.getByText('Used by', { exact: true })).toBeVisible();
  await expect(relationships.getByText('Uses', { exact: true })).toBeVisible();
  await relationships.getByText('TagChip', { exact: true }).click();
  await expect(page).toHaveURL('/ux-demo?component=tag-chip');
  await expect(page.getByRole('heading', { name: 'TagChip', exact: true })).toBeVisible();
  const collapse = page.getByRole('button', { name: 'Hide UX components catalog' });
  await collapse.click();
  await expect(catalogShell).toHaveAttribute('data-sidebar-collapsed', 'true');
  await page.getByRole('button', { name: 'Show UX components catalog' }).click();
  await expect(catalogShell).toHaveAttribute('data-sidebar-collapsed', 'false');
  await catalog.getByRole('button', { name: /ProjectTabBar/ }).click();
  await expect(page).toHaveURL('/ux-demo?component=project-tabs');
  await expect(page.getByRole('heading', { name: 'ProjectTabBar', exact: true })).toBeVisible();
  await expect(catalogShell.locator('[data-catalog-stage]')).toHaveAttribute('data-background-style', 'checkerboard');
  await page.screenshot({ path: 'target/visual-captures/hs2-armax3-catalog-wide.png', fullPage: true });
  await catalog.locator('[data-item-id="list"]').click();
  await expect(page.getByRole('region', { name: 'List Examples', exact: true })).toBeVisible();
  await catalog.getByRole('button', { name: /ValueTable/ }).click();
  await expect(page.getByRole('heading', { name: 'ValueTable', exact: true })).toBeVisible();
  await catalog.getByRole('button', { name: /AppShell/ }).click();
  await catalog.getByRole('button', { name: /ProjectTabBar/ }).click();
  await expect(page.getByRole('heading', { name: 'ProjectTabBar', exact: true })).toBeVisible();
  const theme = page.getByRole('button', { name: 'Use Dark Theme' });
  await theme.click();
  await expect(page.locator('html')).toHaveClass(/wa-dark/);
  await expect(page.getByRole('button', { name: 'Use Light Theme' })).toBeVisible();
  await page.setViewportSize({ width: 760, height: 800 });
  await page.getByRole('button', { name: 'Hide UX components catalog' }).click();
  await expect(catalogShell).toHaveAttribute('data-sidebar-collapsed', 'true');
  await page.screenshot({ path: 'target/visual-captures/hs2-armax3-catalog-narrow.png', fullPage: true });
});

test('seeds the Stats This Mac catalog scenario from a deep link (HS2-XF6W6M)', async ({ page }, testInfo) => {
  const link = '/ux-demo?component=stats-this-mac&scenario=failed';
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(link);
  const specimen = page.getByRole('region', { name: 'This Mac', exact: true });
  const failure = specimen.getByText('The server did not answer.', { exact: true });
  await expect(failure).toBeVisible();

  for (const [phase, width] of [
    ['wide', 1280],
    ['medium', 760],
    ['phone', 390],
    ['restored', 1280],
  ] as const) {
    await page.setViewportSize({ width, height: 900 });
    await expect(failure).toBeVisible();
    await specimen.screenshot({ path: testInfo.outputPath(`stats-deep-link-${phase}.png`), animations: 'disabled' });
  }
  await page.getByRole('button', { name: 'Use Dark Theme' }).click();
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(failure).toBeVisible();
  await specimen.screenshot({ path: testInfo.outputPath('stats-deep-link-phone-dark.png'), animations: 'disabled' });

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.reload();
  await expect(failure).toBeVisible();
  await setDemoSettingsOpen(page, true);
  const settings = page.locator('[data-settings="stats-this-mac"]');
  const scenario = settings.locator('kui-select[name="scenario"]');
  await expect(scenario).toHaveJSProperty('value', 'failed');
  const historyLength = await page.evaluate(() => history.length);
  await settings.getByRole('button', { name: 'Reset' }).click();
  await expect(scenario).toHaveJSProperty('value', 'normal');
  await expect(specimen.locator('[data-component="stats-this-mac"]')).toHaveAttribute('data-state', 'ready');
  await expect(page).toHaveURL(link);
  expect(await page.evaluate(() => history.length)).toBe(historyLength);
  await page.reload();
  await expect(failure).toBeVisible();
});

test('logs mock actions and reports for the selected catalog entry (HS2-89692E)', async ({ page }, testInfo) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/ux-demo?component=tag-chip');
  const examples = page.getByRole('region', { name: 'TagChip Examples' });
  const log = examples.getByRole('region', { name: 'Action Log', exact: true });
  const entries = log.locator('[data-action-log-entry]');
  const remove = examples.getByRole('button', { name: 'Remove needs-design' });
  const report = examples.locator('[data-demo-event]');
  await expect(remove).toBeVisible();
  await expect(log).toHaveCount(0);

  await remove.click();
  await expect(report).toHaveText('Remove requested for demo-tag');
  // The log starts closed and renders no entry text, so the report's text stays unique on the page
  // (HS2-ADB6HX); opening it is not itself logged.
  const disclosure = log.locator('details');
  await expect(disclosure).toHaveJSProperty('open', false);
  await expect(log.locator('summary')).toContainText('2');
  await expect(entries).toHaveCount(0);
  await expect(page.getByText('Remove requested for demo-tag')).toHaveCount(1);
  await log.locator('summary').click();
  await expect(disclosure).toHaveJSProperty('open', true);
  await expect(entries).toHaveText([
    'Report: Remove requested for demo-tag',
    'Action: Remove needs-design (remove-tag-chip)',
  ]);
  // A repeated action keeps its own line although the report's text does not change; the keyboard
  // route logs it too, and the log's render leaves focus on the specimen.
  await remove.focus();
  await page.keyboard.press('Enter');
  await expect(entries).toHaveText([
    'Action: Remove needs-design (remove-tag-chip)',
    'Report: Remove requested for demo-tag',
    'Action: Remove needs-design (remove-tag-chip)',
  ]);
  await expect(entries.first()).toHaveAttribute('data-action-log-sequence', '3');
  await expect(remove).toBeFocused();
  await log.screenshot({ path: testInfo.outputPath('action-log-wide.png'), animations: 'disabled' });

  // Settings edits are not mock actions; Reset restores the entry and clears its log.
  await setDemoSettingsOpen(page, true);
  const settings = page.locator('[data-settings="tag-chip"]');
  await settings.getByRole('checkbox', { name: 'Pill shape' }).click();
  await expect(entries).toHaveCount(3);
  await settings.getByRole('button', { name: 'Reset' }).click();
  await expect(report).toHaveText('No actions yet');
  await expect(log).toHaveCount(0);
  await expect(settings.getByRole('checkbox', { name: 'Pill shape' })).not.toBeChecked();

  // After a reset the next action starts a fresh sequence.
  await remove.click();
  await expect(entries).toHaveText([
    'Report: Remove requested for demo-tag',
    'Action: Remove needs-design (remove-tag-chip)',
  ]);
  await expect(entries.last()).toHaveAttribute('data-action-log-sequence', '1');

  // Another entry starts without a log, and returning does not restore the old one.
  await page.locator('[data-item-id="choice-card"]').first().click();
  await expect(page).toHaveURL(/component=choice-card(&|$)/);
  await expect(page.getByRole('region', { name: 'Action Log', exact: true })).toHaveCount(0);
  await page.locator('[data-item-id="tag-chip"]').first().click();
  await expect(remove).toBeVisible();
  await expect(log).toHaveCount(0);
  // The demo kept its last report across selection, so an unchanged report adds no line.
  await remove.click();
  await expect(entries).toHaveText(['Action: Remove needs-design (remove-tag-chip)']);
  await page.reload();
  await expect(remove).toBeVisible();
  await expect(log).toHaveCount(0);
  // A reload starts the log closed again.
  await remove.click();
  await expect(log.locator('details')).toHaveJSProperty('open', false);
  await expect(entries).toHaveCount(0);
});

test('reveals deep-linked and newly selected catalog entries without moving focus', async ({ page }) => {
  await page.addInitScript(() => {
    (window as Window & { catalogReveals?: string[] }).catalogReveals = [];
    Element.prototype.scrollIntoView = function () {
      (window as Window & { catalogReveals?: string[] }).catalogReveals?.push(
        (this as HTMLElement).dataset.itemId ?? '',
      );
    };
  });
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/ux-demo?component=hs1-migration-banner');
  await expect
    .poll(() => page.evaluate(() => (window as Window & { catalogReveals?: string[] }).catalogReveals ?? []))
    .toContain('hs1-migration-banner');
  const focus = page.getByRole('searchbox', { name: 'Filter catalog' });
  await focus.focus();
  await page
    .locator('[data-item-id="tag-chip"]')
    .first()
    .evaluate((node) => {
      (node as HTMLElement).click();
    });
  await expect
    .poll(() => page.evaluate(() => (window as Window & { catalogReveals?: string[] }).catalogReveals ?? []))
    .toContain('tag-chip');
  await expect(focus).toBeFocused();
});

test('renders the canonical ListItem and ListHeader demo routes (HS2-YGWNY7)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/ux-demo?component=list-item');
  const listItemDemo = page.getByRole('region', { name: 'ListItem Examples' });
  await expect(page.getByRole('heading', { name: 'ListItem', exact: true })).toBeVisible();
  await expect(listItemDemo).toBeVisible();
  await expect(listItemDemo.getByRole('region', { name: 'Standard' })).toBeVisible();
  await expect(listItemDemo.locator('[data-component="list-item"]')).toHaveCount(7);
  await expect(listItemDemo.locator('[data-component="list-item"][data-has-description="true"]')).toHaveCount(1);
  await page.screenshot({ path: 'target/visual-captures/hs2-ygwny7-list-item-wide.png', fullPage: true });

  await page.goto('/ux-demo?component=list-header');
  const listHeaderDemo = page.getByRole('region', { name: 'ListHeader Examples' });
  await expect(page.getByRole('heading', { name: 'ListHeader', exact: true })).toBeVisible();
  await expect(listHeaderDemo).toBeVisible();
  // Kerf's CatalogExample labels are ListHeaders too; count only the two specimens (HS2-V7SW9T).
  await expect(
    listHeaderDemo.locator('[data-component="list-header"]').filter({ hasText: /^(Views|Project Commands)/ }),
  ).toHaveCount(2);
  await expect(listHeaderDemo.getByRole('button', { name: 'Add view' })).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-ygwny7-list-header-wide.png', fullPage: true });

  await page.setViewportSize({ width: 390, height: 844 });
  await expect(listHeaderDemo).toBeVisible();
  // Kerf 5.0.0-beta.56 collapses the catalog sidebar into a transient overlay on a small screen.
  await expect(page.locator('[data-component="catalog"]')).toHaveAttribute('data-sidebar-collapsed', 'true');
  await page.screenshot({ path: 'target/visual-captures/hs2-ygwny7-list-header-narrow.png', fullPage: true });
  await page.goto('/ux-demo?component=list-item');
  await expect(page.getByRole('region', { name: 'ListItem Examples' })).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-ygwny7-list-item-narrow.png', fullPage: true });
});

test('labels converted demo specimens through Kerf CatalogExample, not app-owned stages (HS2-Z3FMEZ)', async ({
  page,
}) => {
  // Every converted entry is visited at two widths, so the matrix outgrows the default timeout.
  test.setTimeout(300_000);
  const examples: [component: string, count: number, labels?: RegExp[]][] = [
    ['status-badge', 1],
    ['provider-icon', 2],
    ['ticket-row', 3],
    ['ticket-list', 4],
    ['ticket-board', 6], // HS2-FTX6RC added the milestone focus strip board example (HS2-ZTX968)
    ['ticket-board-column', 2],
    ['ticket-search-field', 6],
    ['ticket-code-review', 7], // HS2-MCGCPQ adds the follow-up link action examples
    ['ticket-attachments', 7],
    ['attachment-gallery', 1],
    // HS2-0MET3B added the sidebar description feedback specimen (HS2-BJS41W).
    ['ticket-info-panel', 3],
    ['list', 3],
    ['list-header', 2],
    ['list-item', 5],
    ['toolbar', 2],
    ['toolbar-text', 3],
    ['toolbar-control-group', 8],
    ['value-table', 1],
    ['hs1-migration-banner', 10],
    ['notifications-paused-banner', 2],
    ['floating-toolbar', 1],
    ['tab-bar-item', 1],
    ['codex-hooks-notice-banner', 1],
    ['shell-banner', 3],
    ['project-setup-warning-banner', 1],
    ['remote-project-placeholder', 9, [/^Waiting for Keychain$/, /^Keychain Access Declined$/]],
    ['remote-approval-reminder-banner', 2],
    ['remote-reconnecting-banner', 1],
    ['server-build-notice-banner', 1],
    ['ticket-page-more', 2],
    ['app-empty-state', 4],
    ['app-error', 1],
    ['ticket-close-dialog', 1],
    ['project-close-dialog', 1],
    ['conversation-export-dialog', 1],
    ['saved-view-dialog', 1],
    ['ticket-link-choice-dialog', 1],
    ['ai-feedback-dialog', 1],
    ['manual-model-dialog', 1],
    ['connection-details-dialog', 1],
    // HS2-DBQSWB adds the targeted card a Show Request link focuses.
    ['notification-card', 7],
    ['corrupt-ticket-inspector', 4], // HS2-39CT3J added the unsafe attachment filename example
    ['halted-session-popup', 1],
    ['content-transition', 2],
    ['repository-status-popover', 1],
    ['change-evidence-dialog', 1],
    ['keyboard-settings', 1],
    ['ticket-source-setup-dialog', 1],
    ['provider-setup-form', 1],
    ['ticket-sources-settings', 2], // HS2-PWVG2Q adds the Several Selected example
    ['accounts-settings', 2],
    ['settings-workspace', 1],
    ['trash-settings', 4],
    ['terminal-memory-settings', 7],
    // HS2-4K43DK adds Locked, with Orchestrator Answers. HS2-7PW7R2 adds loading and a failed initial read.
    ['permission-rules-settings', 8],
    ['project-sidebar', 1],
    ['command-settings-editor', 4], // HS2-BZKTDC adds the loading and failed-load examples; HS2-MA31ZN adds the scheduled AI command
    // HS2-RWA8V6 and HS2-83KTJF add the ordered-backup specimens; HS2-ZXPBRX adds backup selection.
    ['ai-tool-settings', 4],
    ['permission-request', 1],
    ['notification-center', 1],
    ['project-dialog', 1],
    ['terminal-visibility-dialog', 1],
    ['ai-conversation', 6], // HS2-RH6AJ3 adds the five context reading examples
    ['project-tab', 1],
    ['project-tabs', 9], // HS2-B0RJBY adds the folded-dashboards examples; HS2-90JEXX the phone pending notifications.
    ['resizable-region', 2],
    ['connection-state-banner', 5],
    ['app-shell', 1],
  ];
  // HS2-P83X5X: repeatedly loading the large Vite module graph under full-suite load
  // sometimes left a blank page. Load once per width, then use the real catalog selection handler.
  let documentRequests = 0;
  page.on('request', (request) => {
    if (request.resourceType() === 'document') documentRequests += 1;
  });
  // Keep the failure diagnosis if either of the two initial document loads is blank.
  const events: string[] = [];
  page.on('console', (message) => {
    if (message.type() === 'error' || message.type() === 'warning')
      events.push(`console.${message.type()}: ${message.text()}`);
  });
  page.on('pageerror', (error) => events.push(`pageerror: ${error.message}`));
  page.on('requestfailed', (request) => events.push(`requestfailed: ${request.url()} ${request.failure()?.errorText}`));
  page.on('response', (response) => {
    if (response.status() >= 400) events.push(`http ${response.status()}: ${response.url()}`);
  });
  page.on('framenavigated', (frame) => {
    if (frame === page.mainFrame()) events.push(`navigated: ${frame.url()}`);
  });
  // Each selection writes history once: WebKit throws after 100 replaceState calls in 10 seconds,
  // which a doubled write per selection reached partway through this walk (HS2-Y45SRZ).
  await page.addInitScript(() => {
    const replaceState = history.replaceState.bind(history);
    const counted = window as unknown as { hs2Y45srzReplaceStates: number };
    counted.hs2Y45srzReplaceStates = 0;
    history.replaceState = (...args: Parameters<History['replaceState']>) => {
      counted.hs2Y45srzReplaceStates += 1;
      replaceState(...args);
    };
  });
  const replaceStates = () =>
    page.evaluate(() => (window as unknown as { hs2Y45srzReplaceStates: number }).hs2Y45srzReplaceStates);
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto(`/ux-demo?component=${defined(examples[0])[0]}`);
    for (const [index, [component, count, expectedLabels]] of examples.entries()) {
      events.length = 0;
      const started = Date.now();
      if (index > 0) {
        const before = await replaceStates();
        await page
          .locator(`[data-item-id="${component}"]`)
          .first()
          .evaluate((node) => {
            (node as HTMLElement).click();
          });
        expect(await replaceStates(), `${component} history writes`).toBe(before + 1);
      }
      await expect(page).toHaveURL(new RegExp(`[?&]component=${component}(?:&|$)`));
      const loadedMs = Date.now() - started;
      try {
        const labels = page.locator('[data-catalog-example-label]');
        await expect(labels, component).toHaveCount(count);
        if (expectedLabels) await expect(labels, component).toContainText(expectedLabels);
      } catch (failure) {
        const state = await page
          .evaluate(() => ({
            url: location.href,
            readyState: document.readyState,
            catalog: document.querySelector('[data-component="catalog"]')?.outerHTML.slice(0, 600) ?? null,
            examples: document.querySelectorAll('[data-catalog-example]').length,
            labels: document.querySelectorAll('[data-catalog-example-label]').length,
            heading: document.querySelector('h1')?.textContent ?? null,
            body: document.body.innerText.slice(0, 800),
          }))
          .catch((reason: unknown) => ({ evaluateFailed: String(reason) }));
        // Attach as a file: an inline `body` attachment never reaches disk under the local
        // line reporter, which lost the 2026-10-16 reproduction's diagnosis.
        const diagnosis = test.info().outputPath(`hs2-p83x5x-${component}-${width}.json`);
        await writeFile(diagnosis, JSON.stringify({ component, width, loadedMs, state, events }, null, 2));
        await test.info().attach(`hs2-p83x5x-${component}-${width}.json`, {
          path: diagnosis,
          contentType: 'application/json',
        });
        await page.screenshot({ path: `target/visual-captures/hs2-p83x5x-${component}-${width}.png`, fullPage: true });
        throw failure;
      }
      await expect(page.locator('[data-catalog-example]').first(), component).toBeVisible();
      await expect(page.locator('.component-stage, .collection-demo, .inspector-panel-demo')).toHaveCount(0);
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
    }
  }
  expect(documentRequests).toBe(2);
});

test('styles demo captions through demo-owned classes, not the demoed components (HS2-TV78E1)', async ({ page }) => {
  const captions: [string, string, number][] = [];
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    for (const [component, selector, count] of captions) {
      await page.goto(`/ux-demo?component=${component}`);
      const caption = page.locator(selector);
      await expect(caption).toHaveCount(count);
      await expect(caption.first()).toBeVisible();
      await expect(caption.first()).toHaveCSS('margin-top', '0px');
    }
  }
});

test('represents the application states extracted from main.tsx in the UX catalog', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=project-dialog');
  await expect(page.locator('[data-project-dialog]')).toHaveJSProperty('open', false);
  await expect(page.locator('[data-remote-project-dialog]')).toContainText('/work/demo');
  await page.screenshot({ path: 'target/visual-captures/hs2-vbrc6a-project-dialogs.png', fullPage: true });

  await page.goto('/ux-demo?component=terminal-rename-dialog');
  const rename = page.locator('[data-terminal-rename-dialog]');
  // The Kerf DialogSurface is the native dialog itself (HS2-9HDSJB).
  const renameSurface = rename;
  await expect(rename).toHaveJSProperty('open', true);
  await expect(rename.getByRole('textbox', { name: 'Terminal Name' })).toHaveJSProperty('value', 'Development');
  await expect(renameSurface).toBeVisible();
  await waitForSettledMotion(page);
  await renameSurface.screenshot({ path: 'target/visual-captures/hs2-737h3x-terminal-rename-wide.png' });
  // HS2-2Q7KTX: the renamed variant names its default and offers Reset to default; the
  // default-named variant does not.
  const renameField = rename.locator('input[name="terminal-name"]'),
    resetRename = rename.getByRole('button', { name: 'Reset to Default' });
  await expect(renameField).toHaveAttribute('aria-description', 'Default name: Terminal 1');
  await resetRename.click();
  await expect(rename).toHaveJSProperty('open', false);
  await expect(page.locator('[data-rename-demo-output]')).toHaveText(
    'Reset to default → the tab shows Terminal 1 again',
  );
  await page.getByRole('button', { name: 'Rename a default-named Terminal' }).click();
  await expect(rename).toHaveJSProperty('open', true);
  await expect(renameField).toHaveJSProperty('value', 'Terminal 1');
  await expect(renameField).not.toHaveAttribute('aria-description', /.+/);
  await expect(resetRename).toHaveCount(0);
  await rename.getByRole('button', { name: 'Cancel' }).click();
  await expect(rename).toHaveJSProperty('open', false);
  await page.getByRole('button', { name: 'Rename a renamed Terminal' }).click();
  await expect(renameField).toHaveJSProperty('value', 'Development');
  await expect(resetRename).toBeVisible();
  await rename.getByRole('textbox', { name: 'Terminal Name' }).fill('Release');
  await rename.getByRole('button', { name: 'Rename' }).click();
  await expect(page.locator('[data-rename-demo-output]')).toHaveText('Rename → the tab shows Release');
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/ux-demo?component=terminal-rename-dialog');
  const narrowRename = page.locator('[data-terminal-rename-dialog]');
  await expect(narrowRename).toHaveJSProperty('open', true);
  const narrowRenameSurface = narrowRename;
  await expect(narrowRenameSurface).toBeVisible();
  await waitForSettledMotion(page);
  await narrowRenameSurface.screenshot({ path: 'target/visual-captures/hs2-737h3x-terminal-rename-narrow.png' });

  await page.goto('/ux-demo?component=app-empty-state');
  await expect(page.getByText('Open a Hot Sheet Project', { exact: true })).toBeVisible();
  await expect(page.locator('[data-project-restore-state="true"]')).toContainText(
    'Restoring projects, tickets, and terminals',
  );
  await expect(page.locator('[data-project-opening-state="true"]')).toContainText('Opening alpha…');
  await page.screenshot({ path: 'target/visual-captures/hs2-vbrc6a-app-empty-states.png', fullPage: true });
});

test('uses canonical spacing in local and remote project dialogs (HS2-4Y6SM9)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=project-dialog');
  const remote = page.locator('[data-remote-project-dialog]'),
    surface = remote.locator('.remote-project-dialog');
  await expect(surface).toBeVisible();
  await expect(surface).toHaveAttribute('data-component', 'list');
  await expect(remote.locator('[data-component="row"]')).toHaveCount(1);
  const spacing = await page.evaluate(() => {
    const style = (selector: string) => getComputedStyle(document.querySelector(selector)!);
    return {
      dialogGap: style('.remote-project-dialog').gap,
      pathGap: style('.project-dialog__path').gap,
      footerGap: style('.remote-project-dialog footer [data-component="row"]').gap,
      listGap: style('.remote-project-dialog__list').gap,
      itemPadding: style('.remote-project-dialog__list [data-component="list-item"]').padding,
    };
  });
  expect(spacing).toEqual({
    dialogGap: '16px',
    pathGap: '8px',
    footerGap: '8px',
    listGap: '4px',
    itemPadding: '8px',
  });
  await page.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-project-dialog-remote-wide.png' });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(surface).toBeVisible();
  const narrowBox = await surface.boundingBox();
  expect(narrowBox).not.toBeNull();
  expect(narrowBox!.x).toBeGreaterThanOrEqual(0);
  expect(narrowBox!.x + narrowBox!.width).toBeLessThanOrEqual(390);
  await page.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-project-dialog-remote-narrow.png' });
});

test('keeps the legacy-answer discard closed until requested in the catalog (HS2-AFSF4X)', async ({ page }) => {
  await page.goto('/ux-demo?component=permission-rules-settings');
  const example = page.getByRole('region', { name: 'Discard Legacy Permission Answers' });
  const dialog = page.getByRole('dialog', { name: 'Discard legacy permission answers' });
  await expect(example).toBeVisible();
  await expect(dialog).toHaveCount(0);
  await example.getByRole('button', { name: 'Discard Legacy Git answers' }).click();
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole('button', { name: 'Discard Answers' })).toBeEnabled();
  await page.screenshot({ path: 'target/visual-captures/hs2-afsf4x-demo-wide.png', fullPage: true });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(dialog).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-afsf4x-demo-phone.png', fullPage: true });
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog).toHaveCount(0);
});

test('lets the remembered-answer demo search and dismiss its scrollable dialog (HS2-16XPHH)', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/ux-demo?component=permission-rules-settings');
  const example = page.locator('[data-demo-permission-rules]'),
    preview = example.getByRole('list', { name: 'Recent Remembered Answers' });
  await expect(preview.locator('[data-permission-rule]')).toHaveCount(3);
  await example.getByRole('button', { name: 'Show all 6 answers' }).click();
  const dialog = example.locator('[data-dialog-component="permission-rules-dialog"]');
  await expect(dialog).toBeVisible();
  await expect(
    dialog.getByRole('list', { name: 'All Remembered Answers' }).locator('[data-permission-rule]'),
  ).toHaveCount(1);
  const firstDialogRow = dialog
    .getByRole('list', { name: 'All Remembered Answers' })
    .locator('[data-permission-rule-row="true"]')
    .first();
  await firstDialogRow.click();
  await expect(firstDialogRow).toHaveAttribute('aria-pressed', 'true');
  await firstDialogRow.click({ modifiers: [process.platform === 'darwin' ? 'Meta' : 'Control'] });
  await expect(firstDialogRow).toHaveAttribute('aria-pressed', 'false');
  await expect(dialog).not.toContainText('matching answers · newest first');
  await expect(dialog.getByRole('searchbox', { name: 'Search Remembered Answers' })).toHaveAttribute(
    'placeholder',
    'Filter',
  );
  await dialog.screenshot({ path: 'target/visual-captures/hs2-m97dkr-remembered-dialog-wide.png' });
  await dialog.screenshot({ path: 'target/visual-captures/hs2-4httmk-filter-wide.png' });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(dialog).toBeVisible();
  await dialog.screenshot({ path: 'target/visual-captures/hs2-m97dkr-remembered-dialog-narrow.png' });
  await dialog.screenshot({ path: 'target/visual-captures/hs2-4httmk-filter-narrow.png' });
  await page.setViewportSize({ width: 1440, height: 900 });
  await dialog.locator('[data-action="filter-permission-rule-lifetime"][data-segment-value="session"]').click();
  await dialog.getByRole('searchbox', { name: 'Search Remembered Answers' }).fill('WebFetch');
  await expect(
    dialog.getByRole('list', { name: 'All Remembered Answers' }).locator('[data-permission-rule]'),
  ).toHaveCount(1);
  await dialog.getByRole('button', { name: 'Close' }).click();
  await expect(dialog).toHaveCount(0);
});

test('opens the selection menu from a selected row in the remembered-answer demo preview (HS2-QFWSEF, HS2-KEMJYW)', async ({
  page,
}) => {
  await page.goto('/ux-demo?component=permission-rules-settings');
  const example = page.locator('[data-demo-permission-rules]');
  const preview = example.getByRole('list', { name: 'Recent Remembered Answers' });
  const rows = preview.locator('[data-permission-rule-row="true"]');
  await rows.first().click();
  await rows.nth(1).click({ modifiers: [process.platform === 'darwin' ? 'Meta' : 'Control'] });
  // The preview has no in-page "…": the app's workspace toolbar owns it, and a right-click on a selected
  // row keeps the group.
  await expect(example.getByRole('button', { name: 'Selected Answer Actions' })).toHaveCount(0);
  await rows.nth(1).click({ button: 'right' });
  await expect(page.getByRole('menu', { name: 'Actions for 2 Selected Answers' })).toBeVisible();
  await page.getByRole('menuitem', { name: 'Deny Selected' }).click();
  await expect(rows.first()).toHaveAttribute('aria-pressed', 'false');
  await expect(preview.locator('[data-permission-rule-decision="deny"]')).toHaveCount(2);
  await rows.first().click();
  await example.getByRole('button', { name: 'Show all 6 answers' }).click();
  const dialog = example.locator('[data-dialog-component="permission-rules-dialog"]');
  await expect(dialog.getByText('1 selected')).toBeVisible();
  await expect(dialog.getByRole('button', { name: 'More Actions for Selected Answers' })).toBeEnabled();
  await dialog.getByRole('button', { name: 'More Actions for Selected Answers' }).click();
  await expect(
    page
      .locator('[data-permission-rules-menu][data-permission-selection-surface="dialog"]')
      .getByRole('menuitem', { name: 'Copy Selected Actions' }),
  ).toBeVisible();
});

test('shows the remembered answers under a Kerf ListHeader (HS2-KHKM0W)', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/ux-demo?component=permission-rules-settings');
  const example = page.locator('[data-demo-permission-rules]');
  const header = example.locator('[data-component="list-header"]');
  await expect(header.getByRole('heading', { name: 'Remembered Answers', level: 3 })).toBeVisible();
  await expect(example.getByRole('list', { name: 'Recent Remembered Answers' })).toBeVisible();
  await example.screenshot({ path: 'target/visual-captures/hs2-khkm0w-remembered-answers-wide.png' });

  await page.setViewportSize({ width: 390, height: 844 });
  await expect(header).toBeVisible();
  await example.screenshot({ path: 'target/visual-captures/hs2-khkm0w-remembered-answers-narrow.png' });
});

test('wires remembered command title expansion in preview and dialog (HS2-Y8FYVY)', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 1000 });
  await page.goto('/ux-demo?component=permission-rules-settings');
  const example = page.locator('[data-demo-permission-rules]');
  const row = example.locator('[data-permission-rule-scope="always"]').first();
  await expect(row.locator('[data-exact-action]')).toHaveAttribute('data-max-lines', '2');
  await row.getByRole('button', { name: 'Expand action', exact: true }).click();
  await expect(row.locator('[data-exact-action]')).not.toHaveAttribute('data-max-lines', '2');
  await example.getByRole('button', { name: 'Show all 6 answers' }).click();
  const dialog = example.locator('[data-dialog-component="permission-rules-dialog"]');
  await expect(dialog.locator('[data-exact-action]')).not.toHaveAttribute('data-max-lines', '2');
  await dialog.getByRole('button', { name: 'Collapse action', exact: true }).click();
  await expect(dialog.locator('[data-exact-action]')).toHaveAttribute('data-max-lines', '2');
  await dialog.getByRole('button', { name: 'Expand action', exact: true }).click();
  await expect(dialog.locator('[data-exact-action]')).not.toHaveAttribute('data-max-lines', '2');
});

test('lets the remembered-answer demo edit and confirm deletion of shown answers (HS2-C057G5)', async ({ page }) => {
  await page.goto('/ux-demo?component=permission-rules-settings');
  const example = page.locator('[data-demo-permission-rules]');
  await example.getByRole('button', { name: 'Show all 6 answers' }).click();
  const dialog = example.locator('[data-dialog-component="permission-rules-dialog"]');
  const firstRule = dialog
    .getByRole('list', { name: 'All Remembered Answers' })
    .locator('[data-permission-rule-row="true"]')
    .first();
  await firstRule.click();
  await firstRule.click({ modifiers: [process.platform === 'darwin' ? 'Meta' : 'Control'] });
  await expect(dialog.getByRole('button', { name: 'More Actions for Selected Answers' })).toBeDisabled();
  await firstRule.click();
  await dialog.getByRole('button', { name: 'More Actions for Selected Answers' }).click();
  await page.getByRole('menuitem', { name: 'Deny Selected' }).click();
  await expect(dialog.getByRole('button', { name: 'More Actions for Selected Answers' })).toBeDisabled();
  await dialog.locator('[data-action="filter-permission-rule-decision"][data-segment-value="deny"]').click();
  await expect(
    dialog.getByRole('list', { name: 'All Remembered Answers' }).locator('[data-permission-rule-decision="deny"]'),
  ).toHaveCount(2);
  await dialog.getByLabel('Scrollable Remembered Answers').focus();
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+a' : 'Control+a');
  await firstRule.click({ modifiers: [process.platform === 'darwin' ? 'Meta' : 'Control'] });
  await dialog.getByRole('button', { name: 'More Actions for Selected Answers' }).click();
  await page.getByRole('menuitem', { name: 'Delete Selected' }).click();
  await expect(dialog.getByRole('button', { name: 'Confirm Delete' })).toBeVisible();
  await dialog.getByRole('button', { name: 'Confirm Delete' }).click();
  await expect(
    dialog.getByRole('list', { name: 'All Remembered Answers' }).locator('[data-permission-rule]'),
  ).toHaveCount(1);
});

test('wires the dedicated reviewed-match editor in both demo parents (HS2-400WZZ)', async ({ page }) => {
  await page.goto('/ux-demo?component=permission-rules-settings');
  const example = page.locator('[data-demo-permission-rules]');
  const opener = example
    .locator('[data-permission-rule-scope="always"]')
    .first()
    .locator('[data-permission-rule-row="true"]');
  await opener.dblclick();
  const editor = page.getByRole('dialog', { name: 'Edit Remembered Answer', exact: true });
  const exact = await editor.getByRole('textbox', { name: 'Exact Action', exact: true }).inputValue();
  await editor.getByRole('button', { name: 'Placeholders', exact: true }).click();
  await editor.getByLabel('Pattern for Bash').fill('');
  await editor.getByRole('button', { name: 'Save Reviewed Match', exact: true }).click();
  await expect(editor).toContainText('Enter a reviewed pattern before saving.');
  await editor.getByRole('button', { name: 'Cancel', exact: true }).click();
  await expect(editor).toHaveCount(0);
  await expect(opener).toBeFocused();
  await example.getByRole('button', { name: 'Show all 6 answers' }).click();
  const list = page.getByRole('dialog', { name: 'Remembered answers', exact: true });
  await list.locator('[data-permission-rule-row="true"]').first().dblclick();
  await editor.getByRole('button', { name: 'Placeholders', exact: true }).click();
  const expression = exact.replace('npm run lint', 'npm run {{token}}');
  await editor.getByLabel('Pattern for Bash').fill(expression);
  await editor.getByRole('button', { name: 'Save Reviewed Match', exact: true }).click();
  await expect(editor).toHaveCount(0);
  await expect(list).toContainText(expression);
  await list.locator('[data-permission-rule-row="true"]').first().dblclick();
  await expect(editor.getByRole('button', { name: 'Placeholders', exact: true })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await editor.getByRole('button', { name: 'Exact Action', exact: true }).click();
  await editor.getByRole('button', { name: 'Save Reviewed Match', exact: true }).click();
  await expect(editor).toHaveCount(0);
  await expect(list.locator('[data-permission-pattern]')).toHaveCount(0);
});

test('offers remembered-answer row and selected actions in preview and dialog (HS2-PMZG5Y)', async ({ page }) => {
  // WebKit has no clipboard-write permission; its menu click is the write gesture (HS2-8Z6TYM).
  await grantClipboardAccess(page);
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/ux-demo?component=permission-rules-settings');
  const example = page.locator('[data-demo-permission-rules]');
  const preview = example.getByRole('list', { name: 'Recent Remembered Answers' });
  // HS2-KEMJYW: each row is the shared selectable row, and every gesture opens the one selection menu.
  const rows = preview.locator('[data-permission-rule-row="true"]');
  const firstAction = await rows.nth(0).locator('[data-exact-action]').innerText();
  const secondAction = await rows.nth(1).locator('[data-exact-action]').innerText();
  await rows.nth(0).click({ button: 'right' });
  await expect(rows.nth(0)).toHaveAttribute('aria-pressed', 'true');
  await page.screenshot({ path: 'target/visual-captures/hs2-pmzg5y-preview-wide.png', animations: 'disabled' });
  await page.getByRole('menuitem', { name: 'Copy Selected Actions' }).click();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(firstAction);
  await rows.nth(0).click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Edit Match' }).click();
  const editor = page.getByRole('dialog', { name: 'Edit Remembered Answer', exact: true });
  await expect(editor).toBeVisible();
  await editor.getByRole('button', { name: 'Cancel' }).click();
  await rows.nth(0).click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Delete Selected' }).click();
  const previewConfirmation = example.getByRole('group', { name: 'Confirm preview deletion' });
  await expect(previewConfirmation.getByRole('button', { name: 'Confirm Delete' })).toBeVisible();
  await previewConfirmation.getByRole('button', { name: 'Cancel' }).click();
  await rows.nth(1).click({ modifiers: [process.platform === 'darwin' ? 'Meta' : 'Control'] });
  await rows.nth(1).click({ button: 'right' });
  await expect(page.getByRole('menuitem', { name: 'Edit Match' })).toBeDisabled();
  await page.getByRole('menuitem', { name: 'Copy Selected Actions' }).click();
  expect(await readClipboardText(page)).toBe(`${firstAction}\n${secondAction}`);
  await page.setViewportSize({ width: 390, height: 844 });
  await rows.nth(0).evaluate((element) => {
    element.scrollIntoView({ block: 'start' });
  });
  await rows.nth(0).click({ button: 'right' });
  await page.screenshot({ path: 'target/visual-captures/hs2-pmzg5y-preview-narrow.png', animations: 'disabled' });
  await page.keyboard.press('Escape');
  await page.setViewportSize({ width: 1280, height: 800 });
  await example.getByRole('button', { name: 'Show all 6 answers' }).click();
  const dialog = page.getByRole('dialog', { name: 'Remembered answers', exact: true });
  const dialogRow = dialog.locator('[data-permission-rule-row="true"]').first();
  await dialogRow.click({ button: 'right' });
  await page.screenshot({ path: 'target/visual-captures/hs2-pmzg5y-dialog-wide.png', animations: 'disabled' });
  await page.setViewportSize({ width: 390, height: 844 });
  await dialogRow.click({ button: 'right' });
  await page.screenshot({ path: 'target/visual-captures/hs2-pmzg5y-dialog-narrow.png', animations: 'disabled' });
  await page.getByRole('menuitem', { name: 'Edit Match' }).click();
  await expect(editor).toBeVisible();
  await editor.getByRole('button', { name: 'Cancel' }).click();
  await dialogRow.click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Delete Selected' }).click();
  const dialogConfirmation = dialog.getByRole('group', { name: 'Confirm bulk deletion' });
  await expect(dialogConfirmation.getByRole('button', { name: 'Confirm Delete' })).toBeVisible();
  await dialogConfirmation.getByRole('button', { name: 'Cancel' }).click();
});

test('uses Kerf layout primitives across migrated settings and dialog surfaces (HS2-S3BXC0)', async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 900 });

  await page.goto('/ux-demo?component=manual-model-dialog');
  const manual = page.locator('[data-dialog-component="manual-model-dialog"]');
  await expect(manual).toHaveJSProperty('open', true);
  await expect(manual.locator('[data-component="list"]')).toHaveCount(1);
  await expect(manual.locator('[data-component="row"]')).toHaveCount(1);
  await expect(manual.locator('[data-component="spacer"]')).toHaveAttribute('data-flex', 'true');
  // The DialogSurface is the native dialog panel itself (Kerf beta.106).
  const manualSurface = manual;
  await expect(manualSurface).toBeVisible();
  await manualSurface.screenshot({
    path: 'target/visual-captures/hs2-s3bxc0-manual-model-wide.png',
    animations: 'disabled',
  });

  await page.goto('/ux-demo?component=trash-settings');
  const trash = page
    .locator('[data-demo-trash="default"], [data-demo-trash="unapplied"]')
    .locator('[data-component="trash-settings"]');
  await expect(trash).toHaveCount(2);
  // The retention field sits in its own flex-basis List (HS2-J7BTAG).
  await expect(trash.first().locator('[data-component="list"]')).toHaveCount(4);
  await expect(trash.first().locator('[data-component="row"]')).toHaveCount(1);
  await expect(trash.first().getByRole('button', { name: 'Apply Now' })).toHaveJSProperty('disabled', true);
  await expect(trash.last().getByRole('button', { name: 'Apply Now' })).toHaveJSProperty('disabled', false);
  await expect(trash.last().locator('[data-role="trash-purge-hint"]')).toHaveText('3 tickets in Trash will be purged');

  await page.goto('/ux-demo?component=keyboard-settings');
  const keyboard = page.locator('[data-component="keyboard-settings"]');
  // The Kerf List is the screen root's direct child; no app layout wrapper remains (HS2-8YS9SD).
  await expect(keyboard.locator(':scope > [data-component="list"]')).toHaveCount(1);
  // Each shortcut is a static Kerf ListItem row of a grouped List (HS2-5F2DF7).
  await expect(keyboard.locator('[data-component="list-item"][data-shortcut-id]').first()).toBeVisible();

  await page.goto('/ux-demo?component=provider-setup-form');
  const provider = page.locator('[data-component="provider-setup-form"]');
  const grid = provider.locator('[data-component="grid"]');
  await expect(grid).toHaveAttribute('data-min-column-width', 'true');
  const wideColumns = await grid.evaluate((element) => getComputedStyle(element).gridTemplateColumns.split(' ').length);
  expect(wideColumns).toBe(2);
  await provider.screenshot({ path: 'target/visual-captures/hs2-s3bxc0-provider-wide.png', animations: 'disabled' });

  await page.setViewportSize({ width: 390, height: 844 });
  await expect
    .poll(() => grid.evaluate((element) => getComputedStyle(element).gridTemplateColumns.split(' ').length))
    .toBe(1);
  const narrowBox = await provider.boundingBox();
  expect(narrowBox).not.toBeNull();
  expect(narrowBox!.x).toBeGreaterThanOrEqual(0);
  expect(narrowBox!.x + narrowBox!.width).toBeLessThanOrEqual(390);
  await provider.screenshot({ path: 'target/visual-captures/hs2-s3bxc0-provider-narrow.png', animations: 'disabled' });
});

test('demos the corrupt-ticket recovery panel in host and remote-device states (HS2-6M6VM2)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=corrupt-ticket-inspector');
  const panels = page.locator('[data-component="corrupt-ticket-inspector"]');
  // HS2-39CT3J added the unsafe attachment filename example before the remote device.
  await expect(panels).toHaveCount(4);
  const [invalid, upgrade, names, remote] = [panels.nth(0), panels.nth(1), panels.nth(2), panels.nth(3)];
  const reveal = (panel: typeof invalid) => panel.locator('[data-action="reveal-corrupt-ticket"]');
  const repair = (panel: typeof invalid) => panel.locator('[data-action="repair-corrupt-ticket"]');
  await expect(reveal(invalid)).toHaveJSProperty('disabled', false);
  await expect(repair(invalid)).toHaveCount(1);
  // An update-required file offers no AI repair.
  await expect(repair(upgrade)).toHaveCount(0);
  await expect(page.getByText('Hot Sheet 2 Update Required').first()).toBeVisible();
  // The remote device keeps repair but disables the host-only reveal with its reason.
  await expect(reveal(remote)).toHaveJSProperty('disabled', true);
  await expect(reveal(remote)).toHaveAttribute('title', /.+/);
  await expect(repair(remote)).toHaveJSProperty('disabled', false);

  await reveal(invalid).click();
  await expect(invalid).toContainText('Revealed the ticket file on the host.');
  await repair(remote).click();
  await expect(remote).toContainText('AI repair queued as a new ticket.');
  await expect(upgrade).not.toContainText('AI repair queued');
  // Only the unsafe attachment filename offers the in-place repair (HS2-39CT3J).
  const nameRepair = (panel: typeof invalid) => panel.locator('[data-action="repair-corrupt-attachment-names"]');
  for (const panel of [invalid, upgrade, remote]) await expect(nameRepair(panel)).toHaveCount(0);
  await nameRepair(names).click();
  await expect(names).toContainText('Renamed shots\\screen.png to screen.png.');
  await page.screenshot({ path: 'target/visual-captures/hs2-6m6vm2-corrupt-inspector-wide.png', fullPage: true });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(panels.first()).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(0);
  await page.screenshot({ path: 'target/visual-captures/hs2-6m6vm2-corrupt-inspector-narrow.png', fullPage: true });
});

test('demos every NotificationCard elevation, footer layout, and details appearance (HS2-V2G3W1)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 1000 });
  await page.goto('/ux-demo?component=notification-card');
  const cards = page.locator('article.notification-card');
  // Four elevations, the stacked footer, the prose and bounded details pair, and HS2-DBQSWB's targeted card.
  await expect(cards).toHaveCount(8);
  // HS2-DBQSWB: only the targeted card takes focus, from its visible trigger, never as a Tab stop, and
  // shows the focus ring while it has it.
  const targeted = page.locator('article.notification-card[data-targeted="true"]');
  await expect(targeted).toHaveCount(1);
  await expect(targeted).toHaveAttribute('tabindex', '-1');
  await expect(page.locator('article.notification-card[tabindex]')).toHaveCount(1);
  await page.getByRole('button', { name: 'Show Request' }).click();
  await expect(targeted).toBeFocused();
  expect(await targeted.evaluate((node) => getComputedStyle(node).outlineStyle)).not.toBe('none');
  for (const elevation of ['popup', 'popup-contained', 'list', 'flat'])
    await expect(page.locator(`article.notification-card[data-elevation="${elevation}"]`).first()).toBeVisible();
  await expect(page.locator('article.notification-card[data-footer-layout="stack"]')).toHaveCount(1);
  await expect(page.locator('.notification-card__details[data-appearance="prose"]')).toHaveCount(1);
  const bounded = page.locator('.notification-card__details[data-bounded="true"]');
  await expect(bounded).toHaveCount(1);
  expect(await bounded.evaluate((node) => node.scrollHeight > node.clientHeight)).toBe(true);
  // Stacked footer groups each take a full-width row; wrapped groups share one row on a wide card.
  const groupTops = (card: ReturnType<typeof page.locator>) =>
    card.evaluate((node) =>
      [...node.querySelectorAll('.notification-card__footer > div')].map((group) =>
        Math.round(group.getBoundingClientRect().top),
      ),
    );
  const [stackQuiet, stackEnd] = await groupTops(page.locator('article[data-footer-layout="stack"]'));
  expect(stackEnd).toBeGreaterThan(defined(stackQuiet));
  const [wrapQuiet, wrapEnd] = await groupTops(page.locator('article[data-elevation="popup"]'));
  expect(wrapEnd).toBe(wrapQuiet);
  await page.getByRole('button', { name: 'Allow', exact: true }).first().click();
  await expect(page.getByText('Allow was chosen; the composing notification owns its decision.')).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-v2g3w1-notification-card-wide.png', fullPage: true });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(cards.first()).toBeVisible();
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
  expect(overflow).toBeLessThanOrEqual(0);
  await page.screenshot({ path: 'target/visual-captures/hs2-v2g3w1-notification-card-narrow.png', fullPage: true });
});

test('demos the unapplied Trash retention leave warning through the production wire helper (HS2-WFFDAA)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=trash-settings');
  const example = page.locator('[data-demo-trash="leaving"]'),
    dialog = page.locator('[data-dialog-component="trash-retention-leave-dialog"]'),
    leave = example.getByRole('button', { name: 'Leave Lifecycle', exact: true });
  await expect(dialog).toHaveCount(0);
  await leave.click();
  await expect(dialog).toHaveJSProperty('open', true);
  await expect(dialog).toContainText('You changed Trash retention to 7 days but did not apply it.');
  await expect(dialog).toContainText('3 tickets in Trash will be purged');
  await page.screenshot({ path: 'target/visual-captures/hs2-wffdaa-trash-leave-wide.png', animations: 'disabled' });
  await page.setViewportSize({ width: 390, height: 844 });
  await page.screenshot({ path: 'target/visual-captures/hs2-wffdaa-trash-leave-narrow.png', animations: 'disabled' });
  await page.setViewportSize({ width: 1280, height: 900 });

  // Escape keeps the draft and closes the warning.
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  await expect(example.locator('input[name="trash-cleanup-days"]')).toHaveJSProperty('value', '7');

  // Revert restores the applied window; leaving again with a clean value raises nothing.
  await leave.click();
  await dialog.getByRole('button', { name: 'Revert to 14 days' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(example.locator('input[name="trash-cleanup-days"]')).toHaveJSProperty('value', '14');
  await leave.click();
  await expect(dialog).toHaveCount(0);

  // A new edit previews its purge; Apply in the warning applies it.
  const field = example.locator('input[name="trash-cleanup-days"]');
  await field.fill('3');
  await expect(example.locator('[data-role="trash-purge-hint"]')).toHaveText('5 tickets in Trash will be purged');
  await leave.click();
  await dialog.getByRole('button', { name: 'Apply', exact: true }).click();
  await expect(dialog).toHaveCount(0);
  await expect(field).toHaveJSProperty('value', '3');
  await expect(example.getByRole('button', { name: 'Apply Now' })).toHaveJSProperty('disabled', true);
  await leave.click();
  await expect(dialog).toHaveCount(0);

  // "Apply Now" in another example applies through the same helper's submit binding.
  const unapplied = page.locator('[data-demo-trash="unapplied"]');
  await unapplied.getByRole('button', { name: 'Apply Now' }).click();
  await expect(unapplied.locator('input[name="trash-cleanup-days"]')).toHaveJSProperty('value', '7');
  await expect(unapplied.getByRole('button', { name: 'Apply Now' })).toHaveJSProperty('disabled', true);
  await expect(unapplied.locator('[data-role="trash-purge-hint"]')).toHaveCount(0);
});

test('renders keyboard shortcut rows edge-to-edge without a transparent left gutter (HS2-186WJT)', async ({ page }) => {
  await page.setViewportSize({ width: 1000, height: 800 });
  await page.goto('/ux-demo?component=keyboard-settings');
  // A Kerf grouped List owns the card and its rows (HS2-4GX2YS, HS2-5F2DF7).
  const list = page.locator('.keyboard-settings [data-presentation="grouped"]').first();
  const chord = page.locator('.keyboard-settings__chord').first();
  await expect(chord).toBeVisible();
  // Browser/Web Awesome list defaults add inline-start margin to list items. The app-owned row reset
  // must keep the white row surface flush with the list's inner border instead of exposing the page.
  const readGeometry = () =>
    list.evaluate((node) => {
      const listBox = node.getBoundingClientRect(),
        row = node.querySelector('.keyboard-settings__row');
      if (!row) throw new Error('missing keyboard shortcut row');
      const rowBox = row.getBoundingClientRect(),
        listStyle = getComputedStyle(node),
        rowStyle = getComputedStyle(row);
      return {
        inset: rowBox.left - listBox.left,
        marginLeft: rowStyle.marginLeft,
        widthGap: listBox.right - rowBox.right,
        listBackground: listStyle.backgroundColor,
        rowBackground: rowStyle.backgroundColor,
      };
    });
  const geometry = await readGeometry();
  expect(geometry.marginLeft).toBe('0px');
  expect(geometry.inset).toBe(1);
  expect(geometry.widthGap).toBe(1);
  // Rows are transparent over the frame's base surface, so no other color shows between them.
  expect(['rgba(0, 0, 0, 0)', geometry.listBackground]).toContain(geometry.rowBackground);
  // The chord itself also remains free of the native keycap shadow and uneven bottom border.
  const edges = await chord.evaluate((node) => {
    const style = getComputedStyle(node);
    return {
      shadow: style.boxShadow,
      widths: [style.borderTopWidth, style.borderRightWidth, style.borderBottomWidth, style.borderLeftWidth],
    };
  });
  expect(edges.shadow).toBe('none');
  expect(new Set(edges.widths).size).toBe(1);
  await list.screenshot({ path: 'target/visual-captures/hs2-186wjt-keyboard-list.png' });
  await page.setViewportSize({ width: 390, height: 844 });
  const narrowGeometry = await readGeometry();
  expect(narrowGeometry).toEqual(geometry);
  await list.screenshot({ path: 'target/visual-captures/hs2-186wjt-keyboard-list-narrow.png' });
});

test('uses StateBanner for the responsive HS1 migration and cleanup notices (HS2-750WSY)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/ux-demo?component=hs1-migration-banner');
  const migration = page.locator('[data-component="hs1-migration-banner"] [data-component="state-banner"]').first(),
    cleanup = page.locator('[data-component="hs1-cleanup-banner"] [data-component="state-banner"]').first();
  for (const [banner, tone] of [
    [migration, 'info'],
    [cleanup, 'success'],
  ] as const) {
    await expect(banner).toBeVisible();
    await expect(banner).toHaveAttribute('data-component', 'state-banner');
    await expect(banner).toHaveAttribute('data-tone', tone);
    await expect(banner).toHaveAttribute('role', 'status');
    await expect(banner).toHaveAttribute('aria-live', 'polite');
    expect(
      await banner.evaluate((node) => {
        const style = getComputedStyle(node),
          copy = getComputedStyle(node.querySelector('.kui-state-banner__copy')!),
          button = getComputedStyle(node.querySelector('button')!);
        return {
          padding: style.padding,
          gap: style.gap,
          copyGap: copy.gap,
          buttonPadding: [button.paddingLeft, button.paddingRight],
        };
      }),
      // The action buttons keep Kerf's own StateBanner padding; the app no longer restyles them (HS2-9ME409).
      // The banner itself keeps Kerf's inset StateBanner spacing like every application banner (HS2-YCB15Z).
    ).toEqual({ padding: '8px', gap: '8px', copyGap: '4px 8px', buttonPadding: ['11.2px', '11.2px'] });
  }
  // Both controls sit directly in Kerf's action zone, without a Row wrapper (HS2-W77711).
  await expect(cleanup.locator('.kui-state-banner__action > button')).toHaveCount(2);
  await expect(cleanup.locator('.kui-state-banner__action .kui-row')).toHaveCount(0);
  await page
    .getByRole('region', { name: 'Hs1MigrationBanner Examples' })
    .screenshot({ path: 'target/visual-captures/hs2-750wsy-hs1-state-banners-wide.png' });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  await page
    .getByRole('region', { name: 'Hs1MigrationBanner Examples' })
    .screenshot({ path: 'target/visual-captures/hs2-750wsy-hs1-state-banners-narrow.png' });
});

test('uses canonical spacing in the HS1 migration dialog (HS2-4Y6SM9, HS2-0KZJ2S)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/ux-demo?component=hs1-migration-dialog');
  const dialog = page.locator('[data-dialog-component="hs1-migration-dialog"]'),
    form = dialog.locator('form[data-action="import-hs1-project"]');
  await expect(dialog).toHaveJSProperty('open', true);
  // The dialog body composes Kerf List/Row spacing rather than app layout CSS (HS2-0KZJ2S).
  expect(
    await form.evaluate((node) => {
      const list = node.querySelector(':scope > [data-component="list"]')!,
        rows = [...list.children].filter((child) => child.matches('[data-component="row"]'));
      return {
        dialogGap: getComputedStyle(list).rowGap,
        introGap: getComputedStyle(rows[0]!).columnGap,
        destinationGap: getComputedStyle(rows[1]!).columnGap,
        footerGap: getComputedStyle(rows.at(-1)!).columnGap,
        appLayoutClasses: node.querySelectorAll('[class*="hs1-migration-dialog"]').length,
      };
    }),
  ).toEqual({ dialogGap: '24px', introGap: '16px', destinationGap: '8px', footerGap: '8px', appLayoutClasses: 0 });
  await page.screenshot({ path: 'target/visual-captures/hs2-1yabz8-hs1-dialog-wide.png' });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(dialog.locator('.kui-value-table__row')).toHaveCount(4);
  await page.screenshot({ path: 'target/visual-captures/hs2-1yabz8-hs1-dialog-narrow.png' });
});

test('represents the shared repository-status composition in the UX catalog', async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto('/ux-demo?component=repository-status-popover');
  const dialog = page.locator('[data-repository-surface="repository-status"]');
  await expect(dialog).toBeVisible();
  const compare = dialog.getByRole('button', { name: 'Compare Two Commits' }),
    refresh = dialog.getByRole('button', { name: 'Refresh repository status' }),
    headingActions = dialog.locator(
      '[data-component="toolbar"]:has(.kui-toolbar-text__description) .kui-toolbar__trailing',
    );
  expect(await refresh.evaluate((node) => getComputedStyle(node).color)).toBe(
    await compare.evaluate((node) => getComputedStyle(node).color),
  );
  // HS2-QFCZFM added the Remote freshness row.
  await expect(dialog.locator('.kui-value-table__row')).toHaveCount(5);
  await expect(headingActions.locator(':scope > [data-component="toolbar-control-group"]')).toHaveCount(2);
  await expect(
    headingActions.locator(
      ':scope > [data-component="toolbar-control-group"] > [data-component="toolbar-control-group"]',
    ),
  ).toHaveCount(0);
  expect(
    await headingActions.evaluate((node) => {
      const groups = [...node.children].map((child) => child.getBoundingClientRect());
      return groups[1]!.left - groups[0]!.right;
    }),
  ).toBe(8);
  await expect(dialog).toHaveAttribute('data-presentation', 'embedded');
  // A list-detail SplitView (HS2-3B8345): each Pane's content owns its scrolling, and the detail
  // column carries the heading.
  await expect(dialog.locator('[data-component="split-view"]')).toHaveCount(1);
  await expect(dialog.locator('.repository-status-popover__split .kui-pane__content').first()).toHaveCSS(
    'overflow-y',
    'auto',
  );
  expect(
    await dialog.evaluate((node) => {
      const heading = node
          .querySelector('[data-component="toolbar"]:has(.kui-toolbar-text__description)')!
          .getBoundingClientRect(),
        navigation = node.querySelector('nav[aria-label="Repository Views"]')!.getBoundingClientRect();
      return heading.left >= navigation.right;
    }),
  ).toBe(true);
  await expect(dialog.locator('[data-component="list-header"]')).toContainText('Views');
  await expect(dialog.locator('[data-component="list-item"]')).not.toHaveCount(0);
  // Kerf owns the pane insets and row geometry: no app wrapper pads the Pane content (HS2-HBFXQY).
  const paneSpacing = await dialog.evaluate((node) => {
    const nav = node.querySelector<HTMLElement>('nav[aria-label="Repository Views"]')!,
      header = nav.querySelector<HTMLElement>('[data-component="list-header"]')!.getBoundingClientRect(),
      items = [...nav.querySelectorAll<HTMLElement>(':scope > [data-component="list-item"]')].map((item) =>
        item.getBoundingClientRect(),
      );
    return {
      wrappers: node.querySelectorAll('.repository-status-popover__navigation, .repository-status-popover__values')
        .length,
      headerAboveItems: items[0]!.top >= header.bottom,
      rowGaps: items.slice(1).map((item, index) => Math.round(item.top - items[index]!.bottom)),
    };
  });
  expect(paneSpacing).toEqual({ wrappers: 0, headerAboveItems: true, rowGaps: [0, 0, 0, 0] });
  await expect(dialog.locator('nav[aria-label="Repository Views"] .kui-list-item__status')).toHaveCount(5);
  await page.locator('[data-action="toggle-settings"]').first().click();
  const inspector = page.getByRole('complementary', { name: 'RepositoryStatusPopover Settings' }),
    scenario = inspector.locator('kui-select[name="scenario"]');
  for (const [value, state, copy, icon] of [
    ['clean', 'clean', 'Working tree is clean', 'circle-check'],
    ['dirty', 'dirty', 'Local changes have not been committed', 'git-branch'],
    ['ahead', 'ahead', 'Local commits have not been pushed', 'git-branch'],
    ['behind', 'behind', 'Remote commits have not been integrated', 'git-branch'],
    ['diverged', 'diverged', 'Local and remote histories have diverged', 'git-branch'],
    ['conflicted', 'conflicted', 'Repository has unresolved conflicts', 'triangle-alert'],
    ['error', 'error', 'Repository status is unavailable', 'triangle-alert'],
  ] as const) {
    await scenario.evaluate((node: HTMLElement & { value: string }, next) => {
      node.value = next;
      node.dispatchEvent(new Event('change', { bubbles: true }));
    }, value);
    await expect(dialog).toHaveAttribute('data-state', state);
    await expect(dialog.locator('.kui-toolbar-text__description')).toHaveText(copy);
    const iconTile = dialog
      .locator(
        '[data-component="toolbar"]:has(.kui-toolbar-text__description) [data-component="toolbar-control-group"]',
      )
      .first();
    await expect(iconTile.locator(`[data-lucide="${icon}"]`)).toHaveCount(1);
    await expect(iconTile).toHaveAttribute(
      'data-tile-tone',
      state === 'clean' ? 'success' : state === 'conflicted' || state === 'error' ? 'danger' : 'brand',
    );
  }
  await setDemoSettingsOpen(page, true);
  await inspector.getByRole('button', { name: 'Reset' }).click();
  await expect(scenario).toHaveJSProperty('value', 'conflicted');
  await expect(dialog).toHaveAttribute('data-state', 'conflicted');
  await expect(
    dialog.locator(
      '[data-component="toolbar"]:has(.kui-toolbar-text__description) [data-tile-tone="danger"] [data-lucide="triangle-alert"]',
    ),
  ).toHaveCount(1);
  await page.screenshot({ path: 'target/visual-captures/hs2-s6f817-repository-scenario-settings.png', fullPage: true });
  await page.locator('[data-action="toggle-settings"]').first().click();
  await dialog.getByRole('button', { name: /Unstaged 2/ }).click();
  await dialog.screenshot({ path: 'target/visual-captures/hs2-72z7cb-repository-status-wide.png' });
  await dialog.getByRole('button', { name: /Staged 2/ }).click();
  await expect(dialog).toHaveAttribute('data-view', 'staged');
  const file = dialog.locator('[data-action="select-repository-file"]').first(),
    fileMenu = dialog.locator('[data-action="open-repository-file-menu-trigger"]').first();
  await fileMenu.click();
  await expect(dialog.getByRole('menuitem', { name: 'Show Diff' })).toBeVisible();
  await dialog.getByRole('menuitem', { name: 'Show Diff' }).click();
  await expect(page.locator('[data-demo-event]')).toContainText('Would review');
  await file.dblclick();
  await expect(page.locator('[data-demo-event]')).toContainText('Would open');
  await dialog.screenshot({ path: 'target/visual-captures/hs2-s6f817-repository-scenarios-wide.png' });
  await dialog.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-repository-status-wide.png' });
  await dialog.getByRole('button', { name: /Commits 24/ }).click();
  await dialog.getByRole('button', { name: 'Compare Two Commits' }).click();
  const rows = dialog.locator('.ticket-code-review__commit-summary');
  await rows.nth(1).click();
  await rows.nth(0).click();
  await expect(dialog.getByRole('button', { name: 'Open comparison in Glassbox' })).toBeEnabled();
  await dialog.screenshot({ path: 'target/visual-captures/hs2-qe4j38-repository-comparison.png' });
  await page.setViewportSize({ width: 760, height: 640 });
  // Kerf 5.0.0-beta.56 keeps the catalog sidebar inline at 760px; hide it so the composition gets the
  // constrained stage width this check is about rather than the width left beside the sidebar.
  await page.getByRole('button', { name: 'Hide UX components catalog' }).click();
  await expect(dialog.locator('[aria-label="Repository identity"] dd').first()).toHaveCSS('white-space', 'normal');
  expect(
    await dialog
      .locator('[aria-label="Repository identity"] dd')
      .first()
      .evaluate((node) => {
        const range = document.createRange();
        range.selectNodeContents(node);
        return range.getClientRects().length;
      }),
  ).toBe(1);
  await dialog.screenshot({ path: 'target/visual-captures/hs2-z0tsx4-repository-status-demo-narrow.png' });
  await dialog.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-repository-status-narrow.png' });
  await dialog.getByRole('button', { name: /Unstaged 2/ }).click();
  await dialog.screenshot({ path: 'target/visual-captures/hs2-72z7cb-repository-status-narrow.png' });
});

test('contains the embedded repository status dialog and header actions (HS2-MCHTAW)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=repository-status-popover');
  const dialog = page.locator('[data-repository-surface="repository-status"]');
  const compare = dialog.getByRole('button', { name: 'Compare Two Commits' });
  const refresh = dialog.getByRole('button', { name: 'Refresh repository status' });
  await expect(dialog).toBeVisible();
  await expect(compare).toBeVisible();
  await expect(refresh).toBeVisible();
  const measureContainment = () =>
    dialog.evaluate((node) => {
      const bounds = (element: Element) => {
        const rect = element.getBoundingClientRect();
        return { left: rect.left, right: rect.right };
      };
      return {
        viewport: innerWidth,
        dialog: bounds(node),
        compare: bounds(node.querySelector('[data-action="toggle-repository-comparison"]')!),
        refresh: bounds(node.querySelector('[data-action="refresh-repository-status"]')!),
      };
    });
  const assertContained = (containment: Awaited<ReturnType<typeof measureContainment>>) => {
    expect(containment.dialog.left).toBeGreaterThanOrEqual(0);
    expect(containment.dialog.right).toBeLessThanOrEqual(containment.viewport);
    for (const action of [containment.compare, containment.refresh]) {
      expect(action.left).toBeGreaterThanOrEqual(containment.dialog.left);
      expect(action.right).toBeLessThanOrEqual(containment.dialog.right);
    }
  };
  assertContained(await measureContainment());
  await dialog.screenshot({ path: 'target/visual-captures/hs2-mchtaw-repository-status-wide.png' });
  await page.addStyleTag({
    content:
      'body{min-width:0}.demo-shell{display:block}.kui-workbench__rail--left,.kui-workbench__main > .kui-pane > .kui-pane__header,.kui-workbench__main > .kui-pane > .kui-pane__footer,.settings-toggle{display:none}.kui-workbench__main{min-height:0;padding:12px}',
  });
  await page.setViewportSize({ width: 760, height: 640 });
  assertContained(await measureContainment());
  await dialog.screenshot({ path: 'target/visual-captures/hs2-mchtaw-repository-status-constrained.png' });
});

test('represents the ticket change-evidence master-detail dialog in the UX catalog', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=change-evidence-dialog');
  const dialog = page.locator('[data-repository-surface="change-evidence"]');
  await expect(dialog).toBeVisible();
  await expect(dialog).toHaveAttribute('data-presentation', 'embedded');
  await expect(dialog).toHaveAttribute('data-view', 'tests');
  await expect(dialog.getByRole('button', { name: /Tests 1/ })).toHaveAttribute('aria-current', 'page');
  const file = dialog.locator('[data-action="open-repository-file-menu-trigger"]');
  await expect(file).toHaveAttribute('data-item-id', 'clients/web/src/change-evidence.test.ts');
  await expect(file).toHaveAttribute('data-file-menu-source', 'ticket');
  await file.click();
  await expect(dialog.getByRole('menuitem', { name: 'Show Diff' })).toBeVisible();
  await dialog.getByRole('menuitem', { name: 'Show Diff' }).click();
  await expect(page.locator('[data-demo-event]')).toContainText('Would review');
  await dialog.getByRole('button', { name: /Source 1/ }).click();
  await expect(dialog).toHaveAttribute('data-view', 'source');
  await dialog.screenshot({ path: 'target/visual-captures/hs2-s7x4sb-change-evidence-demo-wide.png' });
  await page.setViewportSize({ width: 760, height: 640 });
  await dialog.screenshot({ path: 'target/visual-captures/hs2-s7x4sb-change-evidence-demo-narrow.png' });
});

test('shift-click selects a contiguous range of repository files (HS2-2Y02T1)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=repository-status-popover');
  const repository = page.locator('[data-repository-surface="repository-status"]');
  await repository.getByRole('button', { name: /Staged 2/ }).click();
  const rows = repository.locator('[data-action="select-repository-file"]');
  await expect(rows).toHaveCount(2);
  await rows.nth(0).click();
  await rows.nth(1).click({ modifiers: ['Shift'] });
  await expect(rows.nth(0)).toHaveAttribute('aria-pressed', 'true');
  await expect(rows.nth(1)).toHaveAttribute('aria-pressed', 'true');
  await rows.nth(1).click();
  await expect(rows.nth(0)).toHaveAttribute('aria-pressed', 'false');
  await rows.nth(0).click({ modifiers: ['Shift'] });
  await expect(rows.nth(0)).toHaveAttribute('aria-pressed', 'true');
  await expect(rows.nth(1)).toHaveAttribute('aria-pressed', 'true');
  await page.mouse.move(0, 0);
  await repository.screenshot({ path: 'target/visual-captures/hs2-2y02t1-repository-range-selected.png' });
});

test('keeps repository file action menus visible at wide and narrow sizes', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=repository-status-popover');
  const repository = page.locator('[data-repository-surface="repository-status"]');
  await repository.getByRole('button', { name: /Staged 2/ }).click();
  await repository.locator('[data-action="open-repository-file-menu-trigger"]').first().click();
  // A context-mode Kerf PopupMenu owns the menu surface, item geometry, and placement (HS2-HBFXQY).
  const repositoryMenu = repository.locator('[data-context-menu="repository-file"]'),
    repositoryMenuPanel = repositoryMenu.getByRole('menu', { name: 'File Actions' });
  await expect(repositoryMenu.getByRole('menuitem').allTextContents()).resolves.toEqual([
    'Show Diff',
    'Open',
    'Show in Finder',
    'Copy Relative Path',
    'Copy Absolute Path',
  ]);
  await expect(repositoryMenu).toHaveCount(1);
  await expect(repositoryMenuPanel).toBeVisible();
  await repository.screenshot({ path: 'target/visual-captures/hs2-3yzn0s-repository-file-menu-wide.png' });
  // Dismiss the open menu first, as a user would, before opening another row's menu.
  await page.keyboard.press('Escape');
  await expect(repositoryMenuPanel).toBeHidden();
  await page.setViewportSize({ width: 760, height: 640 });
  await repository.locator('[data-action="open-repository-file-menu-trigger"]').last().click();
  await expect(repositoryMenuPanel).toBeVisible();
  const narrowBounds = (await repositoryMenuPanel.boundingBox())!;
  expect(narrowBounds.x + narrowBounds.width).toBeLessThanOrEqual(752);
  expect(narrowBounds.y + narrowBounds.height).toBeLessThanOrEqual(632);
  await repository.screenshot({ path: 'target/visual-captures/hs2-3yzn0s-repository-file-menu-narrow.png' });

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=change-evidence-dialog');
  const evidence = page.locator('[data-repository-surface="change-evidence"]');
  await evidence.locator('[data-action="open-repository-file-menu-trigger"]').click();
  await expect(evidence.getByRole('menuitem', { name: 'Show Diff' })).toBeEnabled();
  await evidence.screenshot({ path: 'target/visual-captures/hs2-3yzn0s-change-evidence-file-menu-wide.png' });
});

test('represents every server-build details state with shared dialog geometry', async ({ page }) => {
  await page.setViewportSize({ width: 1728, height: 971 });
  await page.goto('/ux-demo?component=connection-details-dialog');
  const dialog = page.locator('[data-connection-details-dialog]'),
    header = dialog.locator('[data-component="toolbar"]:has(.kui-toolbar-text__description)');
  await expect(dialog).toBeVisible();
  await expect(dialog).toHaveAttribute('data-embedded', 'true');
  await expect(header).toBeVisible();
  await expect(header.locator('[data-component="toolbar-control-group"]')).toHaveAttribute('data-tile-tone', 'brand');
  await expect(header).toHaveCSS('border-bottom-width', '0px');
  await expect(dialog.locator('[data-component="value-table"]')).toBeVisible();
  const rows = dialog.locator('.kui-value-table__row');
  await expect(rows).toHaveCount(8);
  expect(
    await rows.nth(1).evaluate((node) => {
      const before = getComputedStyle(node, '::before');
      return { border: before.borderTopWidth, left: before.left, right: before.right };
    }),
  ).toEqual({ border: '1px', left: '8px', right: '8px' });
  await expect(dialog.getByRole('button', { name: 'Close' })).toHaveCount(0);
  await page.locator('[data-action="toggle-settings"]').first().click();
  const scenario = page
    .getByRole('complementary', { name: 'ConnectionDetailsDialog Settings' })
    .locator('kui-select[name="scenario"]');
  for (const [value, kind, copy] of [
    ['source-stale', 'compatible', 'cargo build -p hotsheet-server'],
    ['revision-mismatch', 'compatible', 'detached build is intentional'],
    ['server-too-old-safe', 'server_too_old', 'quiescence-safe restart'],
    ['server-too-old-manual', 'server_too_old', 'Automatic restart is unavailable'],
    ['client-too-old', 'client_too_old', 'Update this Hot Sheet client'],
    ['unknown', 'unknown', 'inspect the server log'],
  ] as const) {
    await scenario.evaluate((node: HTMLElement & { value: string }, next) => {
      node.value = next;
      node.dispatchEvent(new Event('change', { bubbles: true }));
    }, value);
    await expect(dialog).toHaveAttribute('data-kind', kind);
    await expect(dialog).toContainText(copy);
  }
  await page
    .getByRole('complementary', { name: 'ConnectionDetailsDialog Settings' })
    .getByRole('button', { name: 'Reset' })
    .click();
  await expect(scenario).toHaveJSProperty('value', 'source-stale');
  const settingsTrigger = page.locator('[data-action="toggle-settings"]').first();
  await settingsTrigger.click();
  await settingsTrigger.evaluate((node) => {
    (node as HTMLElement).hidden = true;
  });
  await dialog.screenshot({ path: 'target/visual-captures/hs2-1yabz8-connection-details-wide.png' });
  await header.screenshot({ path: 'target/visual-captures/hs2-rxxxph-connection-heading-wide.png' });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(header).toHaveCSS('border-bottom-width', '0px');
  await dialog.screenshot({ path: 'target/visual-captures/hs2-1yabz8-connection-details-narrow.png' });
  await header.screenshot({ path: 'target/visual-captures/hs2-rxxxph-connection-heading-phone.png' });
});

test('represents the production terminal dashboard and its shared context menu in the UX catalog', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=terminal-dashboard');
  // The first example is the interactive grid; the empty, loading, and message examples follow (HS2-1Q6GER).
  const dashboard = page.getByRole('region', { name: 'Workspace Grid' }).first();
  await expect(dashboard).toBeVisible();
  await expect(dashboard).toHaveAttribute('data-basis', 'high');
  await expect(dashboard).toHaveAttribute('data-fit', '3');
  await expect(dashboard.locator('[data-fixed-aspect-terminal-card="preview"]')).toHaveCount(4);
  // HS2-YHQM67, HS2-1WFGX1: the demo's only connected tile is the project's primary: plug plus heart.
  await expect(dashboard.locator('[data-ai-connection="connected"] [data-lucide="plug"]')).toBeVisible();
  await expect(dashboard.locator('[data-ai-connection="connected"] [data-lucide="heart"]')).toBeVisible();
  await expect(dashboard.locator('[data-ai-connection="connected"]')).toHaveAttribute(
    'title',
    /hotsheet-mcp tools are connected\. Last trusted hook report: SessionStart at 2026-10-05T08:00:00Z/,
  );
  await expect(dashboard.locator('[data-ai-connection="missing"] [data-lucide="unplug"]')).toBeVisible();
  // HS2-670ADP, HS2-YHQM67: a tile whose hooks route but whose hotsheet-mcp is absent keeps the plug
  // in the warning tone; unplug is reserved for hooks that never reported.
  await expect(
    dashboard.locator('[data-terminal-key="demo:mcp-missing"] [data-ai-connection="mcp_missing"] [data-lucide="plug"]'),
  ).toBeVisible();
  await expect(dashboard.locator('[data-terminal-key="demo:mcp-missing"] [data-ai-connection]')).toHaveAttribute(
    'title',
    /MCP not connected/,
  );
  await expect(dashboard.locator('[data-terminal-key="demo:halted"] .terminal-tile__halt')).toBeVisible();
  await expect(dashboard.locator('[data-terminal-key="demo:halted"] [data-ai-connection]')).toHaveCount(0);
  const chat = dashboard.locator('[data-component="workspace-chat-tile"]');
  await expect(chat).toHaveCount(1);
  await expect(chat).toContainText('Codex AI Chat');
  await expect(chat).toContainText('Reviewing the latest workspace changes');
  const menu = dashboard.locator('[data-context-menu="terminal"]');
  await expect(menu).toHaveCount(0);
  const first = dashboard.locator('[data-component="terminal-tile"]').first();
  await first.getByRole('button', { name: /More Actions/ }).click();
  // Receive Feedback Notifications (HS2-H3S7YQ), Open, and Hide.
  await expect(menu.getByRole('menuitem')).toHaveCount(3);
  await expect(menu.getByText('Open')).toBeVisible();
  await expect(menu.getByText('Hide Terminal')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(menu).toHaveCount(0);
  // HS2-H3S7YQ: choosing the Review session moves the primary heart to it, and clearing returns it.
  const primaryOf = (id: string) => dashboard.locator(`[data-terminal-key="demo:${id}"] [data-ai-primary="true"]`);
  const review = dashboard.locator('[data-terminal-key="demo:mcp-missing"]');
  await expect(primaryOf('shell')).toHaveCount(1);
  await review.getByRole('button', { name: /More Actions/ }).click();
  await menu.getByRole('menuitem', { name: 'Receive Feedback Notifications' }).click();
  await expect(primaryOf('mcp-missing')).toHaveCount(1);
  await expect(primaryOf('shell')).toHaveCount(0);
  await review.getByRole('button', { name: /More Actions/ }).click();
  await menu.getByRole('menuitem', { name: 'Stop Receiving Feedback Notifications' }).click();
  await expect(primaryOf('shell')).toHaveCount(1);
  await expect(primaryOf('mcp-missing')).toHaveCount(0);
  await first.click({ button: 'right' });
  await expect(menu.getByRole('menu').first()).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-hpy5r0-workspace-grid-ai-chat-wide.png', fullPage: true });
  await page.keyboard.press('Escape');
  await page.setViewportSize({ width: 700, height: 700 });
  await expect(chat).toBeVisible();
  await expect.poll(() => dashboard.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
  await page.screenshot({
    path: 'target/visual-captures/hs2-hpy5r0-workspace-grid-ai-chat-narrow.png',
    fullPage: true,
  });
});

test('represents aggregate and per-project terminal operations in the UX catalog', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=terminal-operations-sidebar');
  const rail = page.getByRole('complementary', { name: 'Terminal operations sidebar' });
  await expect(rail).toBeVisible();
  // The completion charts are the default page of the paged sidebar (HS2-EZSQDF).
  const sidebar = rail.locator('[data-grid-sidebar-page="completion"]');
  await expect(sidebar.locator('[data-component="list-header"]')).toHaveCount(4);
  const summaries = sidebar.locator('[data-component="project-summary"]');
  await expect(summaries).toHaveCount(4);
  await expect(sidebar.getByText('All projects', { exact: true })).toBeVisible();
  await expect(sidebar.getByText('HotSheet2', { exact: true })).toBeVisible();
  await expect(sidebar.getByText('Best-in-Manila', { exact: true })).toBeVisible();
  await expect(sidebar.getByText('Kerf', { exact: true })).toBeVisible();
  const aggregate = sidebar.locator('[data-project-id="all"] [data-component="project-summary"]'),
    hotsheet = sidebar.locator('[data-project-id="hotsheet2"] [data-component="project-summary"]'),
    kerf = sidebar.locator('[data-project-id="kerf"] [data-component="project-summary"]');
  await expect(aggregate).toContainText('2 completed today');
  await expect(aggregate).toHaveAttribute('data-chart-tone', 'success');
  await expect(aggregate).toHaveAttribute('data-chart-background', 'false');
  await expect(hotsheet).toHaveAttribute('data-chart-tone', 'brand');
  await expect(hotsheet).toHaveAttribute('data-chart-background', 'true');
  await expect(kerf).toHaveAttribute('data-chart-background', 'true');
  for (const summary of [aggregate, hotsheet, kerf]) await expect(summary).toHaveAttribute('data-chart-maximum', '9');
  await expect(aggregate.locator('[data-bar="5"]')).toHaveAttribute('style', '--bar-height:100%');
  await expect(hotsheet.locator('[data-background-bar="5"]')).toHaveAttribute('style', '--bar-height:100%');
  await expect(hotsheet.locator('[data-bar="4"]')).toHaveAttribute('style', '--bar-height:56%');
  await expect(kerf.locator('[data-bar="5"]')).toHaveAttribute('style', '--bar-height:56%');
  for (const group of await sidebar.locator('.grid-sidebar-group').all()) {
    const heading = await group.getByRole('heading').evaluate((node) => {
      const range = document.createRange();
      range.selectNodeContents(node);
      return { x: range.getBoundingClientRect().x };
    });
    const chart = await group.locator('.project-summary__chart').boundingBox();
    expect(Math.abs(heading.x - chart!.x)).toBeLessThanOrEqual(1);
  }
  await rail.screenshot({ path: 'target/visual-captures/hs2-737h3x-terminal-operations-wide.png' });
  await page.setViewportSize({ width: 390, height: 1200 });
  await expect(sidebar).toBeVisible();
  await rail.screenshot({ path: 'target/visual-captures/hs2-737h3x-terminal-operations-narrow.png' });
  // HS2-RNW1YT: a minimized project leaves the open order for a collapsed Minimized Projects header.
  await page.setViewportSize({ width: 1280, height: 900 });
  await page
    .locator('[data-settings="grid-sidebar"] [name="minimized"]')
    .evaluate((node: HTMLElement & { value: string }) => {
      node.value = 'one';
      node.dispatchEvent(new Event('change', { bubbles: true }));
    });
  const minimizedToggle = sidebar.locator('[data-grid-sidebar-minimized]').getByRole('button');
  await expect(minimizedToggle).toHaveAttribute('aria-expanded', 'false');
  await expect(sidebar.locator('[data-project-id="best-in-manila"]')).toHaveCount(0);
  await minimizedToggle.click();
  await expect(minimizedToggle).toHaveAttribute('aria-expanded', 'true');
  await expect(
    sidebar.locator('[data-grid-sidebar-minimized-groups] [data-grid-sidebar-group][data-project-id="best-in-manila"]'),
  ).toBeVisible();
  await rail.screenshot({ path: 'target/visual-captures/hs2-rnw1yt-terminal-operations-minimized.png' });
});

test('HS2-0WVTWP offers the grid sidebar Host Stats page in the UX catalog only once the host reports', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=terminal-operations-sidebar');
  const rail = page.getByRole('complementary', { name: 'Terminal operations sidebar' });
  const pager = rail.locator('#grid-sidebar-pages');
  const setting = (name: string, value: string) =>
    page
      .locator(`[data-settings="grid-sidebar"] [name="${name}"]`)
      .evaluate((node: HTMLElement & { value: string }, next) => {
        node.value = next;
        node.dispatchEvent(new Event('change', { bubbles: true }));
      }, value);
  const dots = pager.getByRole('tablist', { name: 'Sidebar pages' }).getByRole('tab');
  await expect(dots).toHaveCount(4);
  // The production dot changes the page, and the Page setting follows it.
  await pager.getByRole('tab', { name: 'Page 4 of 4: Host Stats' }).click();
  await expect(pager).toHaveAttribute('data-page', 'host-stats');
  const stats = pager.locator('[role="tabpanel"]:not([inert]) [data-host-stats-page]');
  await expect(stats).toBeVisible();
  await expect(stats.locator('[data-host-header="local"]')).toBeVisible();
  await expect(page.locator('[data-settings="grid-sidebar"] [name="page"]')).toHaveJSProperty('value', 'host-stats');
  // Live state not yet received: the remote host's page.
  await setting('live', 'none');
  await expect(stats.locator('[data-host-header="remote"]')).toBeVisible();
  // No host report: the page leaves the pager, which shows Completion; it returns with the report.
  await setting('hostReport', 'none');
  await expect(dots).toHaveCount(3);
  await expect(pager).toHaveAttribute('data-page', 'completion');
  await setting('hostReport', 'received');
  await expect(dots).toHaveCount(4);
  await expect(pager).toHaveAttribute('data-page', 'host-stats');
});

test('represents the compact terminal ticket rail in the UX catalog', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=terminal-ticket-rail');
  // The rail is a navigation panel (HS2-FY06N4): its root NavStack view's toolbar holds the project
  // selector before the standard toggle, above the pinned controls and the scrolling ticket list.
  const panel = page.getByRole('region', { name: 'Interactive', exact: true }),
    rail = page.locator('[data-component="terminal-ticket-rail"]'),
    project = panel.locator('[data-terminal-rail-project]'),
    view = rail.locator('kui-select[name="terminal-rail-view"]'),
    launcher = rail.locator('[data-component="quick-ticket-composer-launcher"]');
  await expect(rail).toBeVisible();
  // The project switcher is a PopupMenu naming the selected project (HS2-2609BW).
  await expect(project).toHaveAttribute('data-terminal-rail-project', 'demo');
  await expect(view).toHaveAttribute('value', 'all');
  await expect(launcher).toHaveClass(/quick-ticket-composer__launcher/);
  await expect(launcher).toContainText('Ticket…');
  await expect(launcher).not.toContainText('New ticket');
  await rail.screenshot({ path: 'target/visual-captures/hs2-h2aswt-ticket-rail-1280.png' });
  await expect(panel.getByRole('button', { name: 'Hide ticket rail' })).toBeVisible();
  await expect(panel.getByRole('button', { name: 'Hide ticket rail' })).toHaveAttribute(
    'data-action',
    'toggle-ticket-inspector',
  );
  await expect(rail.locator('[data-component="summary-row"]')).toHaveCount(7);
  await expect(rail.locator('[data-component="nav-stack"]')).toHaveCount(1);
  const geometry = await rail.evaluate((node) => {
    const modeElement = node.querySelector<HTMLElement>('.view-mode-switcher')!,
      mode = modeElement.getBoundingClientRect(),
      sort = node.querySelector('.workspace-header__sort-group')!.getBoundingClientRect(),
      search = node.querySelector('.ticket-search-field')!.getBoundingClientRect(),
      utility = node.querySelector('.workspace-header__utility-group')!.getBoundingClientRect(),
      project = document.querySelector('[data-terminal-rail-project]')!.getBoundingClientRect(),
      projectChrome = getComputedStyle(
        document.querySelector<HTMLElement>('[data-catalog-example-viewport] [data-nav-stack-chrome] .kui-toolbar')!,
      ),
      controls = getComputedStyle(node.querySelector<HTMLElement>('.terminal-ticket-rail__controls')!),
      heading = getComputedStyle(node.querySelector<HTMLElement>('.terminal-ticket-rail__heading')!),
      headingWrap = getComputedStyle(node.querySelector<HTMLElement>('.terminal-ticket-rail__heading')!),
      content = getComputedStyle(node.querySelector<HTMLElement>('.kui-nav-stack__view[data-nav-active="true"]')!),
      // Kerf Button owns the action fill and radius inside the app-owned drop shell.
      launcherStyle = getComputedStyle(node.querySelector<HTMLElement>('.quick-ticket-composer__launcher button')!);
    return {
      mode: {
        top: mode.top,
        bottom: mode.bottom,
        width: mode.width,
        radius: getComputedStyle(modeElement).borderRadius,
      },
      sortTop: sort.top,
      searchTop: search.top,
      searchLeft: search.left,
      utilityTop: utility.top,
      utilityRight: utility.right,
      projectWidth: project.width,
      railWidth: node.getBoundingClientRect().width,
      projectPadding: projectChrome.padding,
      controlsPadding: controls.padding,
      headingPadding: heading.padding,
      // The sunken Pane header draws the one line under the heading; the heading Toolbar stacks no
      // second inset-shadow divider on it (HS2-2703EK).
      headingDivider: headingWrap.boxShadow
        .split(/,(?![^(]*\))/)
        .some((shadow) => shadow.includes('0px -1px 0px 0px inset') && !shadow.includes('rgba(0, 0, 0, 0)')),
      contentPadding: content.padding,
      launcherBackground: launcherStyle.backgroundColor,
      launcherRadius: launcherStyle.borderRadius,
      launcherHeight: node
        .querySelector<HTMLElement>('.quick-ticket-composer__launcher button')!
        .getBoundingClientRect().height,
    };
  });
  expect(geometry.mode.bottom).toBeLessThanOrEqual(geometry.sortTop);
  expect(geometry.searchTop).toBeCloseTo(geometry.sortTop, 0);
  expect(geometry.utilityTop).toBeCloseTo(geometry.sortTop, 0);
  expect(geometry.searchLeft).toBeGreaterThanOrEqual(geometry.utilityRight);
  expect(geometry.mode.radius).not.toBe('9999px');
  expect(geometry.mode.width).toBeGreaterThan(geometry.railWidth * 0.8);
  expect(geometry.projectWidth).toBeLessThan(geometry.railWidth * 0.8);
  expect({
    project: geometry.projectPadding,
    controls: geometry.controlsPadding,
    heading: geometry.headingPadding,
    content: geometry.contentPadding,
  }).toEqual({ project: '8px', controls: '8px', heading: '8px', content: geometry.contentPadding });
  // HS2-ZJX00P: the list sits on the sidebar's normal surface, not a sunken one.
  await expect(rail.locator('.kui-nav-stack__view[data-nav-active="true"] .kui-pane')).not.toHaveAttribute(
    'data-appearance',
    'sunken',
  );
  expect(geometry.headingDivider).toBe(false);
  expect(geometry.launcherBackground).not.toBe('rgba(0, 0, 0, 0)');
  expect(Number.parseFloat(geometry.launcherRadius)).toBeGreaterThanOrEqual(geometry.launcherHeight / 2);
  const scroller = rail.locator('.kui-nav-stack__view[data-nav-active="true"] .kui-pane__content'),
    rows = rail.locator('[data-component="summary-row"]'),
    lastRow = rows.last();
  await expect.poll(() => scroller.evaluate((node) => node.scrollHeight > node.clientHeight)).toBe(true);
  await scroller.hover();
  await page.mouse.wheel(0, 1_000);
  await expect.poll(() => scroller.evaluate((node) => node.scrollTop)).toBeGreaterThan(0);
  await expect(lastRow).toBeInViewport();
  await page.screenshot({ path: 'target/visual-captures/hs2-8j0378-terminal-ticket-rail-scrolled.png' });
  await scroller.evaluate((node) => {
    node.scrollTop = 0;
  });
  await rail.screenshot({ path: 'target/visual-captures/hs2-r292m4-terminal-ticket-rail-wide.png' });
  await project.getByRole('button', { name: 'Demo project' }).click();
  const longProject = project.getByRole('menuitemcheckbox', { name: 'Documentation and release planning' });
  await expect(longProject).toBeVisible();
  const menuGeometry = await project.evaluate((node) => {
    const listbox = node.querySelector<HTMLElement>('[role="menu"]')!,
      listboxBox = listbox.getBoundingClientRect(),
      option = node.querySelector<HTMLElement>('[role="menuitemcheckbox"][data-project-id="docs"]')!,
      label = option.querySelector<HTMLElement>('.kui-popup-menu__item-label')!;
    return {
      triggerWidth: node.getBoundingClientRect().width,
      listboxWidth: listboxBox.width,
      listboxLeft: listboxBox.left,
      listboxRight: listboxBox.right,
      viewportWidth: innerWidth,
      labelClientWidth: label.clientWidth,
      labelScrollWidth: label.scrollWidth,
      labelClientHeight: label.clientHeight,
      labelScrollHeight: label.scrollHeight,
    };
  });
  expect(menuGeometry.listboxWidth).toBeGreaterThan(menuGeometry.triggerWidth);
  expect(menuGeometry.listboxLeft).toBeGreaterThanOrEqual(0);
  expect(menuGeometry.listboxRight).toBeLessThanOrEqual(menuGeometry.viewportWidth);
  expect(menuGeometry.labelScrollWidth - menuGeometry.labelClientWidth).toBeLessThanOrEqual(1);
  expect(menuGeometry.labelScrollHeight - menuGeometry.labelClientHeight).toBeLessThanOrEqual(1);
  await page.screenshot({
    path: 'target/visual-captures/hs2-fpftyy-terminal-ticket-rail-project-menu-wide.png',
    fullPage: true,
  });
  // HS2-2609BW: the demo's minimized projects sit only in the final Minimized Projects submenu.
  await expect(project.locator(':scope > [role="menu"] > [data-project-id="site"]')).toHaveCount(0);
  await project.locator('[data-rail-minimized-projects="true"]').hover();
  await expect(project.locator('[data-project-id="site"]')).toBeVisible();
  await expect(project.locator('[data-project-id="remote:mini"] [data-lucide="cloud"]')).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-2609bw-terminal-ticket-rail-minimized-submenu.png' });
  await page.keyboard.press('Escape');
  // HS2-7N6F67: the compact view selector must not clip its longer option labels either.
  await page.keyboard.press('Escape');
  await view.click();
  const longView = view.locator('.kui-select__option[data-value="backlog"]');
  await expect(longView).toBeVisible();
  const viewMenuGeometry = await view.evaluate((node) => {
    const listbox = node.querySelector<HTMLElement>('.kui-select__popup')!,
      listboxBox = listbox.getBoundingClientRect(),
      option = node.querySelector<HTMLElement>('.kui-select__option[data-value="backlog"]')!,
      label = option.querySelector<HTMLElement>('.kui-select__option-label')!;
    return {
      triggerWidth: node.getBoundingClientRect().width,
      listboxWidth: listboxBox.width,
      listboxLeft: listboxBox.left,
      listboxRight: listboxBox.right,
      viewportWidth: innerWidth,
      labelClientWidth: label.clientWidth,
      labelScrollWidth: label.scrollWidth,
    };
  });
  expect(viewMenuGeometry.listboxWidth).toBeGreaterThanOrEqual(viewMenuGeometry.triggerWidth);
  expect(viewMenuGeometry.listboxLeft).toBeGreaterThanOrEqual(0);
  expect(viewMenuGeometry.listboxRight).toBeLessThanOrEqual(viewMenuGeometry.viewportWidth);
  expect(viewMenuGeometry.labelScrollWidth - viewMenuGeometry.labelClientWidth).toBeLessThanOrEqual(1);
  await page.screenshot({
    path: 'target/visual-captures/hs2-7n6f67-terminal-ticket-rail-view-menu-wide.png',
    fullPage: true,
  });
  await page.keyboard.press('Escape');
  // HS2-HEYASQ: the rail content clips overflow on several ancestors, so the view select's focus ring
  // must be inset (negative outline-offset) to stay fully visible rather than cropped at a container
  // edge. The project select sits in the panel toolbar's padded control band instead (HS2-QQW6CT).
  const focusRingOffsets = await rail.evaluate((node) =>
    ['terminal-rail-view'].map((name) => {
      const combobox = node
        .querySelector<HTMLElement>(`kui-select[name="${name}"]`)!
        .querySelector<HTMLElement>('.kui-select__trigger')!;
      return getComputedStyle(combobox).outlineOffset;
    }),
  );
  for (const offset of focusRingOffsets) {
    expect(Number.parseFloat(offset)).toBeLessThan(0);
  }
  await page.setViewportSize({ width: 760, height: 640 });
  await expect.poll(() => rail.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
  await expect(launcher).toBeVisible();
  const narrowLauncher = await rail.evaluate((node) => {
    const rail = node.getBoundingClientRect(),
      button = node.querySelector<HTMLElement>('.quick-ticket-composer__launcher')!.getBoundingClientRect();
    return { railRight: rail.right, buttonRight: button.right };
  });
  expect(narrowLauncher.buttonRight).toBeLessThanOrEqual(narrowLauncher.railRight);
  await rail.screenshot({ path: 'target/visual-captures/hs2-r292m4-terminal-ticket-rail-narrow.png' });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(launcher).toBeVisible();
  await expect.poll(() => rail.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
  await rail.screenshot({ path: 'target/visual-captures/hs2-h2aswt-ticket-rail-390.png' });
});

for (const component of ['workspace-header', 'terminal-ticket-rail']) {
  test(`projects selected Up Next state through the ${component} demo (HS2-WP15AF)`, async ({ page }) => {
    await page.setViewportSize({ width: 1728, height: 971 });
    await page.goto(`/ux-demo?component=${component}`);
    const demo =
      component === 'workspace-header'
        ? page.locator('[data-catalog-example-stack]')
        : page.locator('[data-component="terminal-ticket-rail"]');
    const star = demo.getByRole('button', { name: 'Toggle Up Next for Selected Tickets' });
    // A plain click in the rail also pushes the ticket's detail (HS2-FY06N4); return to the list.
    const plainClick = async (slug: string) => {
      await demo.locator(`[data-component="summary-row"][data-ticket-slug="${slug}"]`).click();
      if (component === 'terminal-ticket-rail') {
        await demo.getByRole('button', { name: 'Back to ticket list' }).click();
        await expect(demo.locator('.kui-nav-stack__view[data-nav-key="root"]')).toHaveAttribute(
          'data-nav-active',
          'true',
        );
      }
    };
    await expect(star).toBeDisabled();
    await plainClick('HS2-R76MMW');
    await expect(star).toHaveAttribute('aria-pressed', 'true');
    await demo.locator('[data-component="summary-row"][data-ticket-slug="HS2-JN3X4W"]').click({ modifiers: ['Meta'] });
    await expect(star).toHaveAttribute('aria-pressed', 'mixed');
    await star.click();
    await expect(star).toHaveAttribute('aria-pressed', 'true');
    if (component === 'workspace-header')
      await demo.screenshot({
        path: 'target/visual-captures/hs2-06gdw3-workspace-selected.png',
        animations: 'disabled',
      });
    await star.click();
    await expect(star).toHaveAttribute('aria-pressed', 'false');
    await demo.getByRole('button', { name: 'More Actions for Selected Tickets' }).click();
    await expect(page.locator('[data-context-menu="ticket"]').getByRole('menu').first()).toBeVisible();
    await page.keyboard.press('Escape');
    await plainClick('HS2-K00QPZ');
    await expect(star).toBeDisabled();
    await plainClick('HS2-R76MMW');
    await star.click();
    await expect(star).toHaveAttribute('aria-pressed', 'true');
    await demo.locator('[data-component="summary-row"][data-ticket-slug="HS2-R76MMW"]').click({ modifiers: ['Meta'] });
    await expect(star).toBeDisabled();
    await expect(star).toHaveAttribute('aria-pressed', 'false');
  });
}

test('keeps the ticket rail search bordered across focus, blur, collapse, and refill (HS2-TNSD4K)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=terminal-ticket-rail');
  const rail = page.locator('[data-component="terminal-ticket-rail"]');
  const group = rail.locator('.ticket-search-field');
  const search = rail.getByRole('searchbox', { name: 'Search tickets' });
  const rows = rail.locator('[data-component="summary-row"]');
  const blurTarget = rail.getByRole('button', { name: 'Hide ticket rail' });
  await expect(rows).toHaveCount(7);
  // Exercise the rail's Columns projection before the search and notification transitions
  // so the control is verified as a working mode, not merely present (HS2-YJJ1MJ).
  const columns = rail.getByRole('button', { name: 'Columns View', exact: true });
  await columns.click();
  await expect(columns).toHaveAttribute('aria-pressed', 'true');
  await expect(rail.locator('[data-component="ticket-board"]')).toBeVisible();
  await rail.getByRole('button', { name: 'List View', exact: true }).click();
  await expect(rows).toHaveCount(7);
  await rail.getByRole('button', { name: 'Notifications View', exact: true }).click();
  await expect(rail.getByRole('button', { name: 'Notifications View', exact: true })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await expect(rail.getByRole('region', { name: 'Notifications', exact: true })).toBeVisible();
  await expect(rail.getByRole('button', { name: 'Search tickets' })).toBeDisabled();
  await expect(rows).toHaveCount(0);
  await rail.getByRole('button', { name: 'List View', exact: true }).click();
  await expect(rail.getByRole('button', { name: 'List View', exact: true })).toHaveAttribute('aria-pressed', 'true');
  await expect(rail.getByRole('region', { name: 'Notifications', exact: true })).toHaveCount(0);
  await expect(rows).toHaveCount(7);
  await expect(group).toHaveCSS('border-width', '1px');
  await rail.getByRole('button', { name: 'Search tickets' }).click();
  await expect(search).toBeFocused();
  await expect(group).toHaveCSS('border-width', '1px');
  await expect(group).not.toHaveCSS('box-shadow', 'none');
  await expect(group.locator('.kui-search-field')).toHaveCSS('border-width', '0px');
  await search.fill('long-tag-example');
  await expect(rows).toHaveCount(1);
  await blurTarget.focus();
  await expect(search).toBeVisible();
  await expect(group).toHaveCSS('border-width', '1px');
  await expect(group).toHaveCSS('box-shadow', 'none');
  await search.focus();
  await expect(group).not.toHaveCSS('box-shadow', 'none');
  await rail.getByRole('button', { name: 'Clear search' }).click();
  await expect(search).toHaveText('');
  await expect(rows).toHaveCount(7);
  await blurTarget.focus();
  await expect(search).toHaveCount(0);
  await expect(group).toHaveCSS('border-width', '1px');
  await rail.getByRole('button', { name: 'Search tickets' }).click();
  await expect(search).toBeFocused();
  await expect(group).toHaveCSS('border-width', '1px');
  await expect(group).not.toHaveCSS('box-shadow', 'none');
  await rail.screenshot({
    path: 'target/visual-captures/hs2-tnsd4k-rail-search-demo-wide.png',
    animations: 'disabled',
  });
  await page.setViewportSize({ width: 390, height: 844 });
  await search.fill('A long query that wraps onto a second line inside the narrow ticket rail');
  await expect.poll(() => rail.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
  await expect(group).toHaveCSS('border-width', '1px');
  await expect(group).not.toHaveCSS('box-shadow', 'none');
  await rail.screenshot({
    path: 'target/visual-captures/hs2-tnsd4k-rail-search-demo-narrow.png',
    animations: 'disabled',
  });
});

test('keeps rail view tabs above search and parks the closed trigger at the right (HS2-JJ6ZE1)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=terminal-ticket-rail');
  const stage = page.getByRole('region', { name: 'Interactive', exact: true });
  const toolbar = stage.locator('.terminal-ticket-rail__controls');
  const closedGroupMargins = () =>
    toolbar.evaluate((node) => {
      const toolbarBox = node.getBoundingClientRect();
      const viewBox = node.querySelector('.view-mode-switcher')!.getBoundingClientRect();
      const sortBox = node.querySelector('.workspace-header__sort-group')!.getBoundingClientRect();
      return [viewBox.left - toolbarBox.left, sortBox.left - toolbarBox.left, toolbarBox.right - viewBox.right];
    });
  const closedSearchRightInset = () =>
    toolbar.evaluate(
      (node) =>
        node.getBoundingClientRect().right -
        node.querySelector<HTMLButtonElement>('[aria-label="Search tickets"]')!.getBoundingClientRect().right,
    );
  const searchBelowView = () =>
    toolbar.evaluate(
      (node) =>
        node.querySelector('.view-mode-switcher')!.getBoundingClientRect().bottom <
        node.querySelector('.workspace-header__search-actions')!.getBoundingClientRect().top,
    );
  await stage.screenshot({ path: 'target/visual-captures/hs2-jj6ze1-after-closed-narrow.png', animations: 'disabled' });
  await expect.poll(async () => Math.max(...(await closedGroupMargins()))).toBeLessThan(40);
  await expect.poll(closedSearchRightInset).toBeLessThan(40);
  const wideRailStyle = await page.addStyleTag({
    content: '[data-catalog-example-viewport] { width: 700px !important; max-width: none !important; }',
  });
  await expect.poll(() => toolbar.evaluate((node) => node.getBoundingClientRect().width)).toBeGreaterThan(650);
  await expect.poll(async () => Math.max(...(await closedGroupMargins()))).toBeLessThan(40);
  await expect.poll(closedSearchRightInset).toBeLessThan(40);
  await stage.screenshot({ path: 'target/visual-captures/hs2-jj6ze1-after-closed-wide.png', animations: 'disabled' });
  await toolbar.getByRole('button', { name: 'Search tickets' }).click();
  await expect(toolbar.locator('.view-mode-switcher')).toBeVisible();
  await expect(toolbar.locator('.workspace-header__sort-group')).toBeVisible();
  await expect(toolbar.locator('.workspace-header__utility-group')).toBeVisible();
  await expect(toolbar.getByRole('button', { name: 'More Workspace Controls' })).toBeHidden();
  await expect
    .poll(() => toolbar.locator('.ticket-search-field').evaluate((node) => node.getBoundingClientRect().width))
    .toBeGreaterThan(240);
  await expect.poll(searchBelowView).toBe(true);
  await expect.poll(() => toolbar.evaluate((node) => node.getBoundingClientRect().height)).toBeGreaterThan(80);
  await stage.screenshot({ path: 'target/visual-captures/hs2-jj6ze1-after-open-wide.png', animations: 'disabled' });
  await wideRailStyle.evaluate((node) => {
    (node as HTMLElement).remove();
  });
  // The phone-width rail (the compact catalog frame is wider) parks the utility group in overflow.
  await page.addStyleTag({ content: '[data-catalog-example-viewport] { width: 384px !important; }' });
  await expect(toolbar.locator('.view-mode-switcher')).toBeVisible();
  await expect(toolbar.locator('.workspace-header__utility-group')).toBeHidden();
  await expect(toolbar.getByRole('button', { name: 'More Workspace Controls' })).toBeVisible();
  await expect.poll(searchBelowView).toBe(true);
  await expect.poll(() => toolbar.evaluate((node) => node.getBoundingClientRect().height)).toBeGreaterThan(80);
  await stage.screenshot({ path: 'target/visual-captures/hs2-jj6ze1-after-open-narrow.png', animations: 'disabled' });
  await expect
    .poll(() =>
      toolbar.evaluate((node) => {
        const more = node.querySelector<HTMLElement>('.workspace-header__overflow-group')!;
        const box = more.getBoundingClientRect();
        const hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
        return hit === more || Boolean(hit?.closest('.workspace-header__overflow-group'));
      }),
    )
    .toBe(true);
  await toolbar.getByRole('button', { name: 'More Workspace Controls' }).click();
  await expect(stage.locator('[data-workspace-overflow-action="toggle-selected-up-next"]')).toBeVisible();
  await expect(stage.locator('[data-workspace-overflow-action="set-workspace-sort"]')).toHaveCount(4);
  await expect(stage.locator('[data-workspace-overflow-action="set-view-mode"]')).toHaveCount(4);
});

test('insets the rail controls by the toolbar 8px on both sides (HS2-5BE8NE)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=terminal-ticket-rail');
  const stage = page.getByRole('region', { name: 'Interactive', exact: true });
  const toolbar = stage.locator('.terminal-ticket-rail__controls');
  // The closed view group fills the leading zone, which now spans the whole toolbar (KF-RNB8BB).
  const viewInsets = () =>
    toolbar.evaluate((node) => {
      const toolbarBox = node.getBoundingClientRect();
      const viewBox = node.querySelector('.view-mode-switcher')!.getBoundingClientRect();
      return [Math.round(viewBox.left - toolbarBox.left), Math.round(toolbarBox.right - viewBox.right)];
    });
  await expect.poll(viewInsets).toEqual([8, 8]);
  await stage.screenshot({ path: 'target/visual-captures/hs2-5be8ne-after-wide.png', animations: 'disabled' });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect.poll(viewInsets).toEqual([8, 8]);
  await stage.screenshot({ path: 'target/visual-captures/hs2-5be8ne-after-narrow.png', animations: 'disabled' });
});

test('catalogs every FixedAspectTerminalCard variant and its dashboard relationship', async ({ page }) => {
  await page.setViewportSize({ width: 1728, height: 971 });
  await page.goto('/ux-demo?component=fixed-aspect-terminal-card');
  const stage = page.locator('[data-catalog-example-stack]'),
    preview = stage.locator('[data-fixed-aspect-terminal-card="preview"]'),
    magnified = stage.locator('[data-fixed-aspect-terminal-card="magnified"]:not([data-mobile-chrome])').first(),
    phone = stage.locator('[data-mobile-chrome="true"]'),
    previewViewport = preview.locator('[data-display-mode="scaled-preview"]'),
    magnifiedViewport = magnified.locator('[data-display-mode="interactive"]');
  await expect(preview).toBeVisible();
  await expect(magnified).toBeVisible();
  for (const viewport of [previewViewport, magnifiedViewport]) {
    await expect(viewport).toHaveAttribute('data-connection', 'connected');
    await expect(viewport).toHaveAttribute('data-renderer', 'dom');
  }
  await expect(previewViewport).toHaveAttribute('data-grid-size', '80x24');
  await expect(magnifiedViewport).toHaveAttribute('data-grid-size', '80x24');
  const rows = previewViewport.locator('.xterm-rows > div');
  await expect(rows).toHaveCount(24);
  await expect(rows.first()).toContainText('GNU nano 8.4');
  await expect(rows.nth(1)).toContainText('File: src/main.tsx');
  await expect(rows.nth(20)).toContainText('export { app };');
  await expect(rows.last()).toContainText('^X Exit');
  for (const bar of [rows.first(), rows.nth(1), rows.nth(21), rows.nth(22), rows.last()])
    expect(await bar.evaluate((node) => node.textContent.length)).toBe(80);
  await expect(magnifiedViewport.locator('.xterm-rows')).toContainText('GNU nano 8.4');
  await expect(preview).toHaveCSS('border-width', '0px');
  await expect(magnified).toHaveCSS('border-width', '0px');
  // The stage styles only its own grid shell; every card sizes itself through `fit="aspect"` with no
  // TerminalDashboard ancestor supplying its tokens (HS2-0X36TX).
  await expect(stage).not.toHaveClass(/terminal-dashboard/);
  await expect(stage.locator('[data-fixed-aspect-terminal-card]')).toHaveCount(5);
  for (const card of await stage.locator('[data-fixed-aspect-terminal-card]').all())
    await expect(card).toHaveAttribute('data-fit', 'aspect');
  const frameAspect = await preview.evaluate((card) => {
    const frame = card.querySelector('[data-display-mode="scaled-preview"]')!.parentElement!.getBoundingClientRect();
    return frame.width / frame.height;
  });
  expect(frameAspect).toBeCloseTo(5 / 3, 2);
  const sizing = await stage.evaluate((element) => {
    const preview = element
        .querySelector<HTMLElement>('[data-fixed-aspect-terminal-card="preview"]')!
        .getBoundingClientRect(),
      magnified = element
        .querySelector<HTMLElement>('[data-fixed-aspect-terminal-card="magnified"]:not([data-mobile-chrome])')!
        .getBoundingClientRect(),
      row = element.querySelector<HTMLElement>('[data-fixed-aspect-terminal-card="preview"] .xterm-rows > div')!;
    return { previewWidth: preview.width, magnifiedWidth: magnified.width, font: getComputedStyle(row).fontFamily };
  });
  expect(sizing.previewWidth).toBeLessThanOrEqual(352);
  expect(sizing.magnifiedWidth).toBeGreaterThan(sizing.previewWidth);
  expect(sizing.font).toContain('ui-monospace');
  // HS2-WMN626 phone variant: toolbar with Close on top; hidden while the keyboard is up.
  await expect(phone).toHaveCount(2);
  const phoneToolbar = phone.first().locator('.terminal-tile__footer');
  await expect(phoneToolbar.getByRole('button', { name: 'Close Development' })).toBeVisible();
  await expect(phoneToolbar.getByRole('button', { name: /Text Size/ })).toHaveCount(0);
  await expect(phoneToolbar.locator('svg[data-lucide="x"]')).toBeVisible();
  expect(
    await phone
      .first()
      .evaluate(
        (card) =>
          card.querySelector('.terminal-tile__footer')!.getBoundingClientRect().bottom <=
          card.querySelector('.terminal-tile__preview')!.getBoundingClientRect().top + 1,
      ),
  ).toBe(true);
  await expect(phone.first()).toHaveCSS('border-top-left-radius', '0px');
  await expect(phone.nth(1)).toHaveAttribute('data-keyboard-visible', 'true');
  await expect(phone.nth(1).locator('.terminal-tile__footer')).toBeHidden();
  await stage.screenshot({ path: test.info().outputPath('hs2-wmn626-demo-variants.png') });
  // Kerf 5.0.0-beta.51 renders catalog relationships as a Components dropdown (HS2-KMDJRH).
  const relationships = page.locator('[data-catalog-related]');
  await relationships.getByRole('button', { name: /Component/ }).click();
  await expect(relationships.getByText('Used by', { exact: true })).toBeVisible();
  await expect(relationships.getByText('TerminalDashboard', { exact: true })).toBeVisible();
  await expect(relationships.locator(':scope > .kui-popup-menu__trigger')).toHaveAttribute('aria-expanded', 'true');
  await page.waitForTimeout(1_200);
  await expect(relationships.locator(':scope > .kui-popup-menu__trigger')).toHaveAttribute('aria-expanded', 'true');
  await page.screenshot({ path: 'target/visual-captures/hs2-s59crp-related-popup-open.png', fullPage: true });
  await page.keyboard.press('Escape');
  await page.screenshot({ path: 'target/visual-captures/hs2-g4g95r-nano-fills-terminal.png', fullPage: true });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(preview).toBeVisible();
  await expect(magnified).toBeVisible();
  await expect.poll(() => stage.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
  await page.screenshot({ path: 'target/visual-captures/hs2-g4g95r-nano-fills-terminal-narrow.png', fullPage: true });
});

test('represents interactive terminal visibility groups in the UX catalog', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=terminal-visibility-dialog');
  const show = page.getByRole('button', { name: 'Manage Workspace Visibility' }),
    dialog = page.locator('[data-terminal-visibility-dialog]');
  await expect(show).toBeVisible();
  await expect(dialog).toHaveJSProperty('open', false);
  await show.click();
  await expect(dialog).toHaveJSProperty('open', true);
  // One Kerf ListItem per fixture item (Codex chat, AI, Development server); the dialog no longer
  // composes a ValueTable whose header row made the old count 4.
  await expect(dialog.locator('.terminal-visibility-dialog__rows .kui-list-item')).toHaveCount(3);
  await expect(dialog.locator('#terminal-visibility-footer')).not.toHaveAttribute('data-scroll-divider', /t/);
  await expect(dialog.locator('.terminal-visibility-dialog__toolbar')).toHaveCSS(
    'background-color',
    'rgba(0, 0, 0, 0)',
  );
  await expect(dialog.getByRole('tab', { name: 'Focus' })).toHaveAttribute('aria-selected', 'true');
  // The Add icon is sized by its LucideIcon `size` prop, not by CSS reaching into the AppTabs (HS2-YNW0B3).
  const addIcon = dialog.getByRole('button', { name: 'Add Visibility Group' }).locator('svg');
  await expect(addIcon).toHaveCSS('width', '16px');
  await expect(addIcon).toHaveCSS('height', '16px');
  const typeButton = (type: string) => dialog.locator(`[data-visibility-type="${type}"]`);
  for (const type of ['shell', 'ai', 'chat']) await expect(typeButton(type)).toHaveAttribute('aria-pressed', 'true');
  await typeButton('shell').click();
  await typeButton('ai').click();
  await expect(dialog.locator('[data-action="toggle-terminal-visibility"]')).toHaveCount(1);
  await page.screenshot({ path: 'target/visual-captures/hs2-1hafae-demo-types-wide.png', fullPage: true });
  await expect(dialog).toHaveJSProperty('open', true);
  await dialog.getByRole('button', { name: 'Add Visibility Group' }).click();
  const nameDialog = page.locator('[data-terminal-visibility-name-dialog]'),
    name = nameDialog.getByRole('textbox', { name: 'Group Name' });
  await expect(nameDialog).toHaveJSProperty('open', true);
  await expect(name).toBeFocused();
  await name.fill('Review');
  await nameDialog.getByRole('button', { name: 'Add', exact: true }).click();
  await expect(nameDialog).toHaveJSProperty('open', false);
  const review = dialog.getByRole('tab', { name: 'Review' });
  await expect(review).toHaveAttribute('aria-selected', 'true');
  for (const type of ['shell', 'ai', 'chat']) await expect(typeButton(type)).toHaveAttribute('aria-pressed', 'true');
  await dialog.getByRole('button', { name: /Hide Development/ }).click();
  await expect(dialog.getByRole('button', { name: /Show Development/ })).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-z0m2vv-visibility-demo-open-wide.png', fullPage: true });
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveJSProperty('open', false);
  await expect(show).toBeVisible();
  await show.click();
  await expect(dialog).toHaveJSProperty('open', true);
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(dialog.locator('.terminal-visibility-dialog__toolbar')).toHaveCSS(
    'background-color',
    'rgba(0, 0, 0, 0)',
  );
  await expect(dialog.getByRole('group', { name: 'Item Types' }).getByRole('button')).toHaveCount(3);
  await page.screenshot({ path: 'target/visual-captures/hs2-1hafae-demo-types-phone.png', fullPage: true });
  await page.screenshot({ path: 'target/visual-captures/hs2-z0m2vv-visibility-demo-open-narrow.png', fullPage: true });
  await page.setViewportSize({ width: 1280, height: 900 });
  await review.click({ button: 'right' });
  const menu = dialog.locator('[data-context-menu="terminal-visibility-group"]');
  await expect(menu.getByText('Rename…')).toBeVisible();
  await expect(menu.getByText('Delete')).toBeVisible();
});

test('round-trips ConfidenceCalibration states through reset and a post-reset edit (HS2-Q1WCCY)', async ({ page }) => {
  await page.goto('/ux-demo?component=confidence-calibration');
  const panel = page.locator('[data-catalog-example] [data-component="confidence-calibration"]');
  await expect(panel).toHaveAttribute('data-state', 'ready');
  await expect(panel).toContainText('7 completions, 5 scored');
  await expect(panel.locator('tbody tr')).toHaveCount(5);
  await expect(panel.locator('tbody tr[data-band="assumed"] td').nth(4)).toHaveText('50%');
  await expect(panel.locator('tbody tr[data-band="partial"] wa-progress-bar')).toHaveCount(0);
  await expect(panel.locator('.confidence-calibration__recent li')).toHaveCount(7);
  await page.locator('[data-action="toggle-settings"]').first().click();
  const inspector = page.getByRole('complementary', { name: 'ConfidenceCalibration Settings' });
  const state = inspector.locator('kui-select[name="state"]');
  const set = (value: string) =>
    state.evaluate((node: HTMLElement & { value: string }, next) => {
      node.value = next;
      node.dispatchEvent(new Event('change', { bubbles: true }));
    }, value);
  await set('empty');
  await expect(panel).toHaveAttribute('data-state', 'empty');
  await expect(panel).toContainText('No Completions Yet');
  await set('loading');
  await expect(panel).toHaveAttribute('data-state', 'loading');
  await set('error');
  await expect(panel).toHaveAttribute('data-state', 'error');
  await expect(panel).toContainText('Confidence calibration is unavailable.');
  await setDemoSettingsOpen(page, true);
  await inspector.getByRole('button', { name: 'Reset' }).click();
  await expect(state).toHaveJSProperty('value', 'ready');
  await expect(panel).toHaveAttribute('data-state', 'ready');
  await set('empty');
  await expect(panel).toHaveAttribute('data-state', 'empty');
});

test('round-trips PhaseReport states through reset and a post-reset edit (HS2-QYXMM7)', async ({ page }) => {
  await page.goto('/ux-demo?component=phase-report');
  const panel = page.locator('[data-catalog-example] [data-component="phase-report"]');
  await expect(panel).toHaveAttribute('data-state', 'ready');
  await expect(panel).toContainText('24 completed tickets, 21 with phase history.');
  await expect(panel.locator('tbody tr')).toHaveCount(6);
  await expect(panel.locator('tbody tr[data-phase="working"] td').nth(1)).toHaveText('48.0m');
  await expect(panel.locator('tbody tr[data-phase="final_testing"] td').nth(3)).toHaveText('6.8h');
  await expect(panel.getByLabel('From')).toHaveValue('2026-12-01');
  await page.locator('[data-action="toggle-settings"]').first().click();
  const inspector = page.getByRole('complementary', { name: 'PhaseReport Settings' });
  const state = inspector.locator('kui-select[name="state"]');
  const set = (value: string) =>
    state.evaluate((node: HTMLElement & { value: string }, next) => {
      node.value = next;
      node.dispatchEvent(new Event('change', { bubbles: true }));
    }, value);
  await set('empty');
  await expect(panel).toContainText('No Phase History');
  await expect(panel.getByLabel('From')).toHaveValue('');
  await set('loading');
  await expect(panel).toHaveAttribute('data-state', 'loading');
  await set('error');
  await expect(panel).toHaveAttribute('data-state', 'error');
  await expect(panel).toContainText('Phase durations are unavailable.');
  await setDemoSettingsOpen(page, true);
  await inspector.getByRole('button', { name: 'Reset' }).click();
  await expect(state).toHaveJSProperty('value', 'ready');
  await expect(panel).toHaveAttribute('data-state', 'ready');
  await set('empty');
  await expect(panel).toContainText('No Phase History');
});

test('round-trips RepositorySize states through reset and a post-reset edit at wide and narrow sizes (HS2-QF44T7)', async ({
  page,
}) => {
  test.setTimeout(90_000);
  await page.setViewportSize({ width: 1280, height: 1500 });
  await page.goto('/ux-demo?component=repository-size');
  const panel = page.locator('[data-catalog-example] [data-component="repository-size"]');
  await expect(panel).toHaveAttribute('data-state', 'ready');
  await expect(panel).toHaveAttribute('data-level', 'ok');
  await expect(panel.locator('.repository-size__entry')).toHaveCount(2);
  await expect(panel).toContainText('Within limits');
  await expect(panel).toContainText('1.1 GB in 3,412 files');
  await expect(panel.locator('[data-component="state-banner"]')).toHaveCount(0);
  await page.locator('[data-action="toggle-settings"]').first().click();
  const inspector = page.getByRole('complementary', { name: 'RepositorySize Settings' });
  const state = inspector.locator('kui-select[name="state"]');
  const set = (value: string) =>
    state.evaluate((node: HTMLElement & { value: string }, next) => {
      node.value = next;
      node.dispatchEvent(new Event('change', { bubbles: true }));
    }, value);
  const capture = async (name: string) => {
    await setDemoSettingsOpen(page, false);
    await panel.scrollIntoViewIfNeeded();
    // The whole section, including entries below the demo stage's fold.
    await panel.screenshot({ path: `target/visual-captures/claude/hs2-qf44t7-${name}.png` });
  };
  await set('warning');
  await expect(panel).toHaveAttribute('data-level', 'warning');
  const banner = panel.locator('[data-component="state-banner"]');
  await expect(banner).toHaveAttribute('data-tone', 'warning');
  await expect(banner).toContainText("Ticket store: hotsheet2.hs2 is over GitHub's 5 GB soft limit.");
  await expect(panel.locator('[data-size-level="warning"]')).toHaveText('Over soft limit');
  await capture('warning-wide');
  await setDemoSettingsOpen(page, true);
  await set('critical');
  await expect(banner).toHaveAttribute('data-tone', 'danger');
  await expect(banner).toHaveAttribute('role', 'alert');
  await expect(banner).toContainText("over GitHub's 10 GB hard limit.");
  await capture('critical-wide');
  await setDemoSettingsOpen(page, true);
  await set('unsupported');
  await expect(panel.locator('.repository-size__entry')).toHaveCount(4);
  await expect(panel.locator('[data-status="unsupported"]')).toContainText('Not measured');
  await expect(panel.locator('[data-status="not_repository"]')).toContainText('Not a Git repository');
  await expect(panel).toContainText('Shared with the code repository');
  await capture('unsupported-wide');
  await setDemoSettingsOpen(page, true);
  await set('loading');
  await expect(panel).toHaveAttribute('data-state', 'loading');
  await set('error');
  await expect(panel).toHaveAttribute('data-state', 'error');
  await expect(panel).toContainText('Repository size is unavailable.');
  await setDemoSettingsOpen(page, true);
  await inspector.getByRole('button', { name: 'Reset' }).click();
  await expect(state).toHaveJSProperty('value', 'ok');
  await expect(panel).toHaveAttribute('data-level', 'ok');
  await set('critical');
  await expect(panel).toHaveAttribute('data-level', 'critical');
  // Narrow (tall so the capture holds every entry): tables stack and long locations truncate in place.
  await page.setViewportSize({ width: 390, height: 1900 });
  await waitForSettledMotion(page);
  await capture('critical-narrow');
  const overflow = await panel.evaluate((node) => node.scrollWidth - node.clientWidth);
  expect(overflow).toBeLessThanOrEqual(0);
  await setDemoSettingsOpen(page, true);
  await set('unsupported');
  await capture('unsupported-narrow');
});

test('RepositorySize demo exposes compaction preview, loading, and unavailable states (HS2-T2Q7KM)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 1200 });
  await page.goto('/ux-demo?component=repository-size');
  const panel = page.locator('[data-catalog-example] [data-component="repository-size"]');
  await panel.getByRole('button', { name: 'Preview Attachment Compaction' }).click();
  await expect(panel).toContainText('HS2-DONE: old-capture.png');
  await page.screenshot({ path: 'target/visual-captures/hs2-t2q7km-demo-preview-wide.png' });
  await page.locator('[data-action="toggle-settings"]').first().click();
  const select = page
    .getByRole('complementary', { name: 'RepositorySize Settings' })
    .locator('kui-select[name="compaction"]');
  const set = (value: string) =>
    select.evaluate((node: HTMLElement & { value: string }, next) => {
      node.value = next;
      node.dispatchEvent(new Event('change', { bubbles: true }));
    }, value);
  await set('loading');
  await expect(panel).toContainText('Checking');
  await set('error');
  await expect(panel).toContainText('Compaction preview unavailable.');
  await set('ready');
  await setDemoSettingsOpen(page, false);
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(panel).toContainText('HS2-OLDER: duplicate-capture.png');
  expect(
    await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth),
  ).toBeLessThanOrEqual(0);
  await panel.locator('.repository-size__compaction').scrollIntoViewIfNeeded();
  await page.screenshot({ path: 'target/visual-captures/hs2-t2q7km-demo-preview-narrow.png', fullPage: true });
});

test('round-trips ConfidenceBadge appearance and band controls through reset and a post-reset edit (HS2-A0Q6G6)', async ({
  page,
}) => {
  await page.goto('/ux-demo?component=confidence-badge');
  const badge = page.locator('[data-catalog-example] [data-confidence-badge]');
  await expect(badge).toHaveText('82%');
  await expect(badge).toHaveAttribute('data-band', 'assumed');
  await expect(badge).toHaveAttribute('data-confidence-badge', 'compact');
  await page.locator('[data-action="toggle-settings"]').first().click();
  const inspector = page.getByRole('complementary', { name: 'ConfidenceBadge Settings' });
  const value = inspector.locator('kui-select[name="value"]');
  const appearance = inspector.locator('kui-select[name="appearance"]');
  const set = (control: typeof value, next: string) =>
    control.evaluate((node: HTMLElement & { value: string }, to) => {
      node.value = to;
      node.dispatchEvent(new Event('change', { bubbles: true }));
    }, next);
  for (const [score, band] of [
    ['96', 'verified'],
    ['55', 'partial'],
    ['20', 'unverified'],
  ] as const) {
    await set(value, score);
    await expect(badge).toHaveText(`${score}%`);
    await expect(badge).toHaveAttribute('data-band', band);
    await expect(badge).toHaveAccessibleName(`Confidence ${score} percent`);
  }
  await set(appearance, 'labeled');
  await expect(badge).toHaveText('Confidence 20%');
  await expect(badge).toHaveAttribute('data-confidence-badge', 'labeled');
  await expect(badge.locator('[data-lucide="gauge"]')).toHaveCount(1);
  await setDemoSettingsOpen(page, true);
  await inspector.getByRole('button', { name: 'Reset' }).click();
  await expect(value).toHaveJSProperty('value', '82');
  await expect(appearance).toHaveJSProperty('value', 'compact');
  await expect(badge).toHaveText('82%');
  await expect(badge).toHaveAttribute('data-band', 'assumed');
  await expect(badge).toHaveAttribute('data-confidence-badge', 'compact');
  await set(value, '55');
  await expect(badge).toHaveText('55%');
  await expect(badge).toHaveAttribute('data-band', 'partial');
});

test('resets the TicketInspector, AIConversation, QuickTicketComposer, and ContentTransition settings (HS2-X1SM48)', async ({
  page,
}) => {
  // Eight demo navigations and reset cycles share one test deadline under the full worker load.
  test.setTimeout(120_000);
  const setValue = async (control: Locator, value: string) => {
    await setDemoSettingsOpen(page, true);
    await control.evaluate((node: HTMLElement & { value: string }, next) => {
      node.value = next;
      node.dispatchEvent(new Event('change', { bubbles: true }));
    }, value);
  };
  const openSettings = async (component: string, name: string) => {
    await page.goto(`/ux-demo?component=${component}`);
    const inspector = page.getByRole('complementary', { name: `${name} Settings` });
    if (component === 'ai-conversation') {
      // The demo opens the conversation as a modal dialog; close it so the catalog chrome is reachable.
      await expect(page.locator('dialog[data-dialog-component="ai-conversation"]')).toBeVisible();
      await page.keyboard.press('Escape');
    }
    await setDemoSettingsOpen(page, true);
    await expect(inspector).toBeVisible();
    return inspector;
  };
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });

    // TicketInspector: live claim → reset to none → edit again.
    let settings = await openSettings('ticket-inspector', 'TicketInspector');
    const notice = page.locator('[data-component="ticket-inspector"] [data-component="live-claim-notice"]');
    const liveClaim = settings.locator('kui-select[name="inspector-live-claim"]');
    await setValue(liveClaim, 'overrun');
    await expect(notice).toHaveCount(1);
    await setDemoSettingsOpen(page, true);
    await settings.getByRole('button', { name: 'Reset' }).click();
    await expect(liveClaim).toHaveJSProperty('value', 'none');
    await expect(notice).toHaveCount(0);
    await setValue(liveClaim, 'no-eta');
    await expect(notice).toContainText('Claude is working on this.');
    await page.screenshot({ path: `target/visual-captures/hs2-x1sm48-ticket-inspector-settings-${width}.png` });
    // Duplicates (HS2-21JANK): backlinks with an unchecked project → reset to none → target → open it.
    const duplicates = settings.locator('kui-select[name="inspector-duplicates"]');
    const backlinks = page.locator('[data-component="ticket-inspector"] [data-component="ticket-duplicate-backlinks"]');
    const target = page.locator('[data-component="ticket-inspector"] [data-component="ticket-duplicate-target"]');
    await setValue(duplicates, 'backlinks-partial');
    await expect(backlinks.getByRole('status')).toContainText('Could not check Website');
    await expect(backlinks.locator('[data-action="open-duplicate-target"]')).toHaveCount(1);
    await setDemoSettingsOpen(page, true);
    await settings.getByRole('button', { name: 'Reset' }).click();
    await expect(duplicates).toHaveJSProperty('value', 'none');
    await expect(backlinks).toHaveCount(0);
    await setValue(duplicates, 'target');
    await expect(target).toContainText('Hot Sheet 2 · HS2-DEMO01');
    await expect(target.locator('[data-action="open-duplicate-target"]')).toHaveCSS('cursor', 'pointer');
    await setDemoSettingsOpen(page, true);
    await settings.getByRole('button', { name: 'Reset' }).click();
    // Field conflict (HS2-3TSEAX): details sits beneath Details in the Info body; title stays in the
    // header beneath the title; reset removes it; choosing again shows it again.
    const fieldConflict = settings.locator('kui-select[name="inspector-field-conflict"]'),
      conflictCard = page.locator('[data-component="ticket-inspector"] [data-component="ticket-field-conflict"]'),
      bodyCard = page.locator(
        '[data-component="ticket-inspector"] .ticket-info-panel [data-component="ticket-field-conflict"]',
      );
    await setValue(fieldConflict, 'details');
    await expect(conflictCard).toHaveAttribute('data-conflict-field', 'details');
    await expect(bodyCard).toHaveCount(1);
    await setValue(fieldConflict, 'title');
    await expect(conflictCard).toHaveAttribute('data-conflict-field', 'title');
    await expect(bodyCard).toHaveCount(0);
    await setDemoSettingsOpen(page, true);
    await settings.getByRole('button', { name: 'Reset' }).click();
    await expect(fieldConflict).toHaveJSProperty('value', 'none');
    await expect(conflictCard).toHaveCount(0);
    await setValue(fieldConflict, 'details');
    await expect(bodyCard).toHaveCount(1);
    await setDemoSettingsOpen(page, true);
    await settings.getByRole('button', { name: 'Reset' }).click();

    // AIConversation: embedded + failed → reset to the dialog streaming state → edit again.
    settings = await openSettings('ai-conversation', 'AIConversation');
    const host = page.locator('[data-component="ai-conversation"], [data-dialog-component="ai-conversation"]');
    const presentation = settings.locator('kui-select[name="presentation"]'),
      scenario = settings.locator('kui-select[name="scenario"]');
    await setValue(scenario, 'failed');
    await expect(host.first()).toContainText('Conversation Unavailable');
    await setValue(presentation, 'embedded');
    await expect(page.locator('[data-component="ai-conversation"][data-presentation="embedded"]')).toHaveCount(1);
    await setDemoSettingsOpen(page, true);
    await settings.getByRole('button', { name: 'Reset' }).click();
    await expect(presentation).toHaveJSProperty('value', 'dialog');
    await expect(scenario).toHaveJSProperty('value', 'streaming');
    await expect(page.locator('dialog[data-dialog-component="ai-conversation"]')).toBeVisible();
    // The running turn's timed progress replaces the static progress text (HS2-XV1VCR).
    await expect(host.first()).toContainText('Working · 3m 12s · last activity just now');
    await setValue(scenario, 'empty');
    await expect(host.first()).toContainText('Start a Conversation');
    await page.keyboard.press('Escape');

    // QuickTicketComposer: one source → reset to several (source Select) → edit again.
    settings = await openSettings('quick-ticket-composer', 'QuickTicketComposer');
    const sourceCount = settings.locator('kui-select[name="composer-source-count"]'),
      source = page.locator('[data-dialog-component="quick-ticket-composer"] kui-select[name="new-ticket-source"]');
    const expectSourceSelect = async (count: number) => {
      await setDemoSettingsOpen(page, false);
      await page.getByRole('button', { name: /New ticket/ }).click();
      await expect(source).toHaveCount(count);
      await page.getByRole('button', { name: /Cancel/ }).click();
    };
    await setValue(sourceCount, 'one');
    await expectSourceSelect(0);
    await setDemoSettingsOpen(page, true);
    await settings.getByRole('button', { name: 'Reset' }).click();
    await expect(sourceCount).toHaveJSProperty('value', 'several');
    await expectSourceSelect(1);
    await setValue(sourceCount, 'one');
    await expect(sourceCount).toHaveJSProperty('value', 'one');
    await expectSourceSelect(0);

    // ContentTransition: crossfade on side B → reset to push on side A → edit again.
    settings = await openSettings('content-transition', 'ContentTransition');
    const transition = page.locator('[data-component="content-transition"][data-transition-region="content"]');
    const style = settings.locator('kui-select[name="transition-style"]'),
      side = settings.locator('kui-select[name="transition-side"]');
    await setValue(style, 'crossfade');
    await setValue(side, 'b');
    await expect(transition).toHaveAttribute('data-transition-style', 'crossfade');
    await expect(transition).toHaveAttribute('data-active-side', 'b');
    await setDemoSettingsOpen(page, true);
    await settings.getByRole('button', { name: 'Reset' }).click();
    await expect(style).toHaveJSProperty('value', 'push');
    await expect(side).toHaveJSProperty('value', 'a');
    await expect(transition).toHaveAttribute('data-transition-style', 'push');
    await expect(transition).toHaveAttribute('data-active-side', 'a');
    await expect(transition).toHaveAttribute('data-transition-direction', 'forward');
    await setValue(style, 'none');
    await expect(transition).toHaveAttribute('data-transition-style', 'none');
    await page.screenshot({ path: `target/visual-captures/hs2-x1sm48-content-transition-settings-${width}.png` });
  }
});

test('paints the AppShell work surface once through its sunken Pane (HS2-7G8PZ3)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=app-shell');
    const shell = page.locator('[data-component="app-shell"]'),
      pane = shell.locator('.app-shell__main').locator('xpath=ancestor::*[@data-component="pane"][1]'),
      content = pane.locator('.kui-pane__content').first();
    await expect(pane).toHaveAttribute('data-appearance', 'sunken');
    await expect(pane).toHaveAttribute('data-chrome-dividers', 'none');
    await expect(shell.locator('.app-shell__work-area')).toHaveCSS('border-top-width', '1px');
    await expect(content).not.toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
    await expect(shell.locator('.app-shell__work-area')).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
    await expect(shell.locator('.app-shell__workspace')).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
    await page.screenshot({ path: `target/visual-captures/hs2-7g8pz3-app-shell-${width}.png`, animations: 'disabled' });
  }
});

test('round-trips AppShell presentation and work-area focus-ring settings (HS2-8ZJMCE)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=app-shell');
    const shell = page.locator('[data-component="app-shell"]');
    const workArea = shell.locator('.app-shell__work-area');
    await expect(shell).toHaveAttribute('data-presentation', 'framed');
    await expect(workArea).toHaveAttribute('data-focus-ring', 'true');
    const framedRadius = await shell.evaluate((node) => getComputedStyle(node).borderTopLeftRadius);
    expect(framedRadius).not.toBe('0px');
    await page.locator('[data-action="toggle-settings"]').first().click();
    const inspector = page.getByRole('complementary', { name: 'AppShell Settings' });
    const presentation = inspector.locator('kui-select[name="presentation"]');
    const overlay = inspector.locator('input[type="checkbox"][name="overlay-open"]');
    await expect(presentation).toHaveJSProperty('value', 'framed');
    await expect(overlay).toHaveJSProperty('checked', false);
    // Control → render: viewport drops the frame; an open overlay turns the work-area ring off.
    await presentation.evaluate((node: HTMLElement & { value: string }) => {
      node.value = 'viewport';
      node.dispatchEvent(new Event('change', { bubbles: true }));
    });
    await expect(shell).toHaveAttribute('data-presentation', 'viewport');
    await expect(shell).toHaveCSS('border-top-left-radius', '0px');
    await overlay.click();
    await expect(overlay).toHaveJSProperty('checked', true);
    await expect(workArea).toHaveAttribute('data-focus-ring', 'false');
    await workArea.focus();
    await expect(workArea).toHaveCSS('outline-color', 'rgba(0, 0, 0, 0)');
    await page.screenshot({ path: `target/visual-captures/hs2-8zjmce-app-shell-viewport-overlay-${width}.png` });
    // Reset → every live control and the render return to the defaults.
    await setDemoSettingsOpen(page, true);
    await inspector.getByRole('button', { name: 'Reset' }).click();
    await expect(presentation).toHaveJSProperty('value', 'framed');
    await expect(overlay).toHaveJSProperty('checked', false);
    await expect(shell).toHaveAttribute('data-presentation', 'framed');
    await expect(workArea).toHaveAttribute('data-focus-ring', 'true');
    await workArea.focus();
    // The ring follows keyboard focus only (HS2-MR4P4X): Reset was a mouse click.
    await page.keyboard.press('ArrowDown');
    await expect(workArea).not.toHaveCSS('outline-color', 'rgba(0, 0, 0, 0)');
    // Edit again after the reset.
    await overlay.click();
    await expect(workArea).toHaveAttribute('data-focus-ring', 'false');
    await expect(shell).toHaveAttribute('data-presentation', 'framed');
    await page.screenshot({ path: `target/visual-captures/hs2-8zjmce-app-shell-framed-overlay-${width}.png` });
  }
});

test('round-trips the AppShell phone view header and its Empty Trash action (HS2-T35VN7)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=app-shell');
  const shell = page.locator('[data-component="app-shell"]'),
    demo = page.getByRole('region', { name: 'AppShell Examples' }),
    header = shell.locator('.app-shell__mobile-view-header'),
    viewSelect = header.locator('kui-select[name="mobile-view"]'),
    emptyTrash = header.getByRole('button', { name: 'Empty Trash' });
  await expect(header).toHaveCount(0);
  await page.locator('[data-action="toggle-settings"]').first().click();
  const inspector = page.getByRole('complementary', { name: 'AppShell Settings' }),
    toggle = inspector.locator('input[type="checkbox"][name="mobile-view-header"]');
  await expect(toggle).toHaveJSProperty('checked', false);
  // Control → render: the header replaces the page header with the view Select and launcher.
  await toggle.click();
  await expect(toggle).toHaveJSProperty('checked', true);
  await expect(viewSelect).toHaveJSProperty('value', 'all');
  await expect(header.locator('[data-component="quick-ticket-composer-launcher"]')).toHaveCount(1);
  // Choosing Trash swaps the trailing action, and the action is wired.
  await viewSelect.evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'trash';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect(viewSelect).toHaveJSProperty('value', 'trash');
  await expect(emptyTrash).toBeVisible();
  await expect(header.locator('[data-component="quick-ticket-composer-launcher"]')).toHaveCount(0);
  await emptyTrash.click();
  await expect(demo.locator('[data-demo-event]')).toHaveText('Empty Trash confirmation requested.');
  await header.screenshot({ path: 'target/visual-captures/hs2-t35vn7-app-shell-phone-header-trash.png' });
  // Reset → the toggle, the selected view, and the render return to the defaults.
  await setDemoSettingsOpen(page, true);
  await inspector.getByRole('button', { name: 'Reset' }).click();
  await expect(toggle).toHaveJSProperty('checked', false);
  await expect(header).toHaveCount(0);
  // Edit again after the reset: the view selection was reset to Queue too.
  await toggle.click();
  await expect(viewSelect).toHaveJSProperty('value', 'all');
  await expect(emptyTrash).toHaveCount(0);
});

test('round-trips the AppShell phone navigation stack and pops it with Back (HS2-AZTESX)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=app-shell');
  const demo = page.getByRole('region', { name: 'AppShell Examples' }),
    workbench = demo.locator('[data-component="workbench"]').first(),
    pushed = demo.locator('[data-nav-key="reader:demo-reader"]');
  await expect(pushed).toHaveCount(0);
  await page.locator('[data-action="toggle-settings"]').first().click();
  const inspector = page.getByRole('complementary', { name: 'AppShell Settings' }),
    toggle = inspector.locator('input[type="checkbox"][name="phone-stack"]');
  await expect(toggle).toHaveJSProperty('checked', false);
  // Control → render: the work area becomes the compact stack with the reader pushed, no right rail.
  await toggle.click();
  await expect(workbench).toHaveAttribute('data-compact-navigation-active', 'true');
  await expect(pushed).toBeVisible();
  await expect(pushed).toContainText('Website');
  await expect(demo.locator('#app-right-rail')).toHaveCount(0);
  await expect(pushed.getByRole('button', { name: 'Minimize Ticket Reader' })).toHaveCount(0);
  await workbench.screenshot({ path: 'target/visual-captures/hs2-aztesx-app-shell-phone-stack.png' });
  // Back → state: the demo's Back pops the view and unchecks the control.
  await setDemoSettingsOpen(page, false);
  await demo.locator('[data-nav-back]:visible').first().click();
  await expect(demo.locator('[data-demo-event]')).toHaveText('Back popped the pushed ticket reader.');
  await expect(pushed).toHaveCount(0);
  await setDemoSettingsOpen(page, true);
  await expect(toggle).toHaveJSProperty('checked', false);
  // Edit again, then Reset clears it.
  await toggle.click();
  await expect(pushed).toBeVisible();
  await setDemoSettingsOpen(page, true);
  await inspector.getByRole('button', { name: 'Reset' }).click();
  await expect(toggle).toHaveJSProperty('checked', false);
  await expect(pushed).toHaveCount(0);
});

test('round-trips StatusBadge controls through reset and a post-reset edit', async ({ page }) => {
  await page.goto('/ux-demo?component=status-badge');
  const badge = page.locator('[data-component="status-badge"]');
  await expect(badge).toContainText('Started');
  await expect(badge.locator('[data-lucide="clock"]')).toHaveAttribute('aria-hidden', 'true');
  await page.locator('[data-action="toggle-settings"]').first().click();
  const inspector = page.getByRole('complementary', { name: 'StatusBadge Settings' });
  const status = inspector.locator('kui-select[name="status"]');
  const appearance = inspector.locator('kui-select[name="appearance"]');
  const icon = inspector.locator('input[type="checkbox"][name="show-icon"]');
  const compact = inspector.locator('input[type="checkbox"][name="compact"]');
  // Kerf's Badge owns the filled pill and its status tone (HS2-3FMK0T).
  await expect(badge.locator('[data-component="badge"]')).toHaveAttribute('data-tone', 'warning');
  await status.evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'verified';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect(badge).toContainText('Verified');
  await expect(badge.locator('[data-lucide="badge-check"]')).toHaveCount(1);
  await appearance.evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'plain';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect(badge).toHaveAttribute('data-appearance', 'plain');
  await expect(badge).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
  await compact.click();
  await expect(badge).toHaveAttribute('data-compact', 'true');
  await icon.click();
  await expect(badge.locator('[data-lucide]')).toHaveCount(0);
  await setDemoSettingsOpen(page, true);
  await inspector.getByRole('button', { name: 'Reset' }).click();
  await expect(status).toHaveJSProperty('value', 'started');
  await expect(appearance).toHaveJSProperty('value', 'filled');
  await expect(icon).toHaveJSProperty('checked', true);
  await expect(compact).toHaveJSProperty('checked', false);
  await expect(badge).toContainText('Started');
  await expect(badge).toHaveAttribute('data-appearance', 'filled');
  await expect(badge).not.toHaveAttribute('data-compact', 'true');
  await expect(badge.locator('[data-lucide="clock"]')).toHaveCount(1);
  await expect(badge.locator('[data-lucide]')).toHaveCount(1);
  await status.evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'completed';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect(badge).toContainText('Completed');
  await expect(badge.locator('[data-lucide="circle-check"]')).toHaveCount(1);
});

test('shows remote final testing as a Started phase at wide and phone widths', async ({ page }, testInfo) => {
  await page.goto('/ux-demo?component=status-badge');
  await page.locator('[data-action="toggle-settings"]').first().click();
  const phase = page.locator('kui-select[name="started-phase"]');
  await phase.evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'final_testing';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  const badge = page.locator('[data-component="status-badge"]');
  await expect(badge).toContainText('Final testing');
  await expect(badge).toHaveAttribute('data-status', 'started');
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.screenshot({ path: testInfo.outputPath('final-testing-wide.png') });
  await page.setViewportSize({ width: 390, height: 844 });
  await setDemoSettingsOpen(page, false);
  await expect(badge).toBeVisible();
  await page.screenshot({ path: testInfo.outputPath('final-testing-phone.png') });
});

test('shows a released final-testing ticket in the list row at wide and phone widths', async ({ page }, testInfo) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/ux-demo?component=ticket-row');
  await page.locator('[data-action="toggle-settings"]').first().click();
  const settings = page.locator('[data-settings="ticket-list-row"]');
  await settings.locator('kui-select[name="started-phase"]').evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'final_testing';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  const busy = settings.locator('input[type="checkbox"][name="busy"]');
  await busy.click();
  const row = page.locator(PRIMARY_DEMO_ROW);
  await expect(row.locator('[data-component="status-badge"]')).toContainText('Final testing');
  await expect(row.locator('[data-component="status-badge"]')).toHaveAttribute('data-status', 'started');
  await page.screenshot({ path: testInfo.outputPath('final-testing-row-wide.png') });
  await page.setViewportSize({ width: 390, height: 844 });
  await setDemoSettingsOpen(page, false);
  await expect(row).toBeVisible();
  await page.screenshot({ path: testInfo.outputPath('final-testing-row-phone.png') });
});

test('shows a GitHub issue number without its repository prefix in the ticket row (HS2-04C25A)', async ({
  page,
}, testInfo) => {
  await page.setViewportSize({ width: 560, height: 760 });
  await page.goto('/ux-demo?component=ticket-row');
  await page.locator('[data-action="toggle-settings"]').first().click();
  await page.getByRole('textbox', { name: 'Title' }).fill('i deleted a github issue-based ticket that was verified');
  await setDemoSettingsOpen(page, false);
  const row = page.locator(PRIMARY_DEMO_ROW);
  await expect(row).toHaveAttribute('data-ticket-slug', 'Small-Tale/hotsheet2#5');
  await expect(row.locator('.ticket-list-row__slug')).toHaveText('#5');
  await expect(row.locator('[data-component="ticket-source-icon"]')).toHaveAttribute('data-provider', 'github');
  await row.screenshot({ path: testInfo.outputPath('github-issue-number-560.png'), animations: 'disabled' });

  await page.setViewportSize({ width: 390, height: 844 });
  await expect(row.locator('.ticket-list-row__slug')).toHaveText('#5');
  await row.screenshot({ path: testInfo.outputPath('github-issue-number-390.png'), animations: 'disabled' });
});

test('demonstrates the production Not Working dialog and pending evidence picker', async ({ page }) => {
  await page.goto('/ux-demo?component=not-working-dialog');
  await page.getByRole('button', { name: 'Open Not Working Dialog' }).click();
  const dialog = page.getByRole('dialog', { name: 'Not Working — HS2-DEMO' });
  // The Kerf DialogSurface is the native modal <dialog> itself (HS2-9HDSJB).
  await expect(dialog).toHaveAttribute('open', '');
  await expect(dialog).toBeVisible();
  await expect(dialog.getByText('diagnostic screenshot with a deliberately long filename.png')).toBeVisible();
  await dialog.getByRole('textbox', { name: 'What’s wrong?' }).fill('The verification failed.');
  await dialog
    .getByLabel('Browse evidence attachments')
    .setInputFiles({ name: 'new-proof.txt', mimeType: 'text/plain', buffer: Buffer.from('proof') });
  await expect(dialog.getByText('new-proof.txt')).toBeVisible();
  await dialog.getByRole('button', { name: 'Remove new-proof.txt' }).click();
  await expect(dialog.getByText('new-proof.txt')).toHaveCount(0);
  await dialog.getByRole('button', { name: 'Report Not Working' }).click();
  await expect(page.getByText('Ticket returned to Not Started and added to Up Next.', { exact: true })).toBeVisible();
});

test('previews and dismisses the application danger banner at wide and phone widths (HS2-KEHG7H)', async ({ page }) => {
  await page.goto('/ux-demo?component=app-error');
  const error = page.locator('[data-component="app-error"]');
  for (const width of [1100, 390]) {
    await page.setViewportSize({ width, height: 760 });
    await expect(error).toHaveAttribute('data-component', 'app-error');
    await expect(error.getByRole('alert')).toContainText('The project could not be opened.');
    const box = await error.boundingBox();
    expect(box!.x).toBeGreaterThanOrEqual(0);
    expect(box!.x + box!.width).toBeLessThanOrEqual(width);
    const copyBox = await error.locator('.kui-state-banner__copy').boundingBox();
    const actionBox = await error.locator('.kui-state-banner__action').boundingBox();
    expect(actionBox!.y).toBeGreaterThanOrEqual(copyBox!.y + copyBox!.height);
    await page.screenshot({ path: test.info().outputPath(`app-error-${width}.png`) });
    await error.getByRole('button', { name: 'Dismiss Error' }).click();
    await expect(error).toHaveCount(0);
    await page.getByRole('button', { name: 'Show Error' }).click();
  }
});

test('switches the TicketInspector live-claim header through every claim state (HS2-QKNQXC)', async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 900 });
  await page.goto('/ux-demo?component=ticket-inspector');
  const inspector = page.locator('[data-component="ticket-inspector"]');
  await expect(inspector).toBeVisible();
  const notice = inspector.locator('[data-component="live-claim-notice"]'),
    eta = notice.locator('[data-claim-eta]');
  await expect(notice).toHaveCount(0);
  await page.locator('[data-action="toggle-settings"]').first().click();
  const control = page
    .getByRole('complementary', { name: 'TicketInspector Settings' })
    .locator('kui-select[name="inspector-live-claim"]');
  await expect(control).toHaveJSProperty('value', 'none');
  const setLiveClaim = async (value: string) => {
    await control.evaluate((node: HTMLElement & { value: string }, next) => {
      node.value = next;
      node.dispatchEvent(new Event('change', { bubbles: true }));
    }, value);
    await expect(control).toHaveJSProperty('value', value);
  };
  await setLiveClaim('estimate');
  await expect(notice).toContainText('Claude is working on this.');
  await expect(notice.locator('[data-component="loading-spinner"]')).toHaveCount(0);
  await expect(eta).toHaveAttribute('data-claim-eta', 'estimate');
  const claimRing = notice.locator('[data-component="progress-ring"]');
  await expect(claimRing).toHaveAttribute('aria-valuenow', '25');
  const ringBox = await claimRing.boundingBox();
  expect(ringBox!.width).toBeCloseTo(16, 1);
  expect(ringBox!.height).toBeCloseTo(16, 1);
  await expect(eta).toHaveText('~45m left');
  await expect(eta.locator('[data-component="progress-ring"]')).toHaveCount(0);
  // The notice leads the header notices and sits inside the inspector's width.
  const [noticeBox, inspectorBox] = await Promise.all([notice.boundingBox(), inspector.boundingBox()]);
  expect(noticeBox!.x).toBeGreaterThanOrEqual(inspectorBox!.x);
  expect(noticeBox!.x + noticeBox!.width).toBeLessThanOrEqual(inspectorBox!.x + inspectorBox!.width + 0.5);
  await notice.screenshot({ path: test.info().outputPath('live-claim-notice-estimate.png') });
  await setLiveClaim('overrun');
  await expect(eta).toHaveAttribute('data-claim-eta', 'overrun');
  await expect(eta).toHaveText('Soon');
  await expect(eta.locator('[data-component="progress-ring"]')).toHaveCount(0);
  await setLiveClaim('no-eta');
  await expect(notice).toContainText('Claude is working on this.');
  await expect(eta).toHaveCount(0);
  // Without an ETA the live-work symbol is Kerf's LoadingSpinner in the banner's foreground; its whole svg
  // box turns, which browsers composite (KF-M4WWRW, HS2-Y913AE).
  await expect(notice.locator('[data-component="progress-ring"]')).toHaveCount(0);
  const spinner = notice.locator('[data-component="loading-spinner"]');
  await expect(spinner).toBeVisible();
  await expect(spinner).toHaveAttribute('aria-label', 'Claude is actively working on this ticket');
  await expect(spinner).toHaveAttribute('style', /color:var\(--kui-state-banner-info-foreground\)/);
  await expect(spinner).toHaveCSS('animation-name', 'kui-loading-spinner-rotate');
  await expect(spinner.locator('path')).toHaveCSS('animation-name', 'none');
  expect(await spinnerLayoutSize(spinner)).toEqual([16.8, 16.8]);
  await setLiveClaim('none');
  await expect(notice).toHaveCount(0);
  await setLiveClaim('estimate');
  await expect(eta).toHaveText('~45m left');
  await page.locator('[data-action="toggle-settings"]').first().click();
  await page.screenshot({ path: test.info().outputPath('live-claim-wide.png') });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(notice).toBeVisible();
  const narrowRing = await notice.locator('[data-component="progress-ring"]').boundingBox();
  expect(narrowRing!.width).toBeCloseTo(16, 1);
  expect(narrowRing!.height).toBeCloseTo(16, 1);
  await page.screenshot({ path: test.info().outputPath('live-claim-narrow.png') });
  await page.locator('[data-action="toggle-settings"]').first().click();
  await setLiveClaim('generated-id');
  await page.locator('[data-action="toggle-settings"]').first().click();
  await expect(notice).toContainText('Codex is working on this.');
  await expect(notice).toHaveAttribute('title', 'codex-01M44ZE2BPEZKWTW49DCTATTPW is actively working on this ticket');
  await expect(eta).toHaveText('~45m left');
  for (const width of [390, 1100]) {
    await page.setViewportSize({ width, height: 844 });
    expect(await notice.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
    await notice.screenshot({ path: test.info().outputPath(`live-claim-generated-id-${width}.png`) });
  }
});

test('projects phone project attention through selection and reset (HS2-34VG07)', async ({ page }) => {
  await page.goto('/ux-demo?component=project-tabs');
  const frame = page.getByRole('region', { name: 'Phone Project Picker' }),
    picker = frame.locator('kui-select[name="mobile-project"]'),
    selected = picker.locator('.project-tab-bar__selected-project'),
    attention = selected.locator('[data-lucide="circle-alert"]');
  await expect(picker).toHaveJSProperty('value', 'hotsheet');
  await expect(attention).toHaveCount(0);
  await picker.click();
  const halted = picker.getByRole('option', { name: 'Internal API — Claude halted' });
  await expect(halted.locator('[data-lucide="circle-alert"]')).toBeVisible();
  await halted.click();
  await expect(picker).toHaveJSProperty('value', 'api');
  await expect(selected).toContainText('Internal API');
  await expect(attention).toBeVisible();
  await expect(attention).toHaveAttribute('aria-label', 'Claude halted');
  // HS2-7G57F8: the selected project's Project Actions menu offers the route back to its prompt.
  await frame.getByRole('button', { name: 'Internal API Project Actions' }).click();
  const showWaiting = frame.getByRole('menuitem', { name: /Show Waiting Session/ });
  await expect(showWaiting).toBeVisible();
  await expect(showWaiting).toContainText('Claude halted');
  await page.keyboard.press('Escape');
  await expect(showWaiting).not.toBeVisible();
  for (const width of [1100, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await frame.screenshot({ path: test.info().outputPath(`phone-project-attention-${width}.png`) });
  }
  // Programmatic selection through another composition updates the picker and every facet.
  await page.setViewportSize({ width: 1100, height: 844 });
  await page.locator('[data-tab-kind="project"][data-project-id="hotsheet"]').first().click();
  await expect(picker).toHaveJSProperty('value', 'hotsheet');
  await expect(selected).toHaveText('Hot Sheet 2');
  await expect(attention).toHaveCount(0);
  await frame.getByRole('button', { name: 'Hot Sheet 2 Project Actions' }).click();
  await expect(frame.getByRole('menuitem', { name: 'Minimize Tab' })).toBeVisible();
  await expect(frame.getByRole('menuitem', { name: /Show Waiting Session/ })).toHaveCount(0);
  await page.keyboard.press('Escape');
  await picker.click();
  await halted.click();
  await expect(picker).toHaveJSProperty('value', 'api');
  await expect(attention).toBeVisible();
});

test('uses the row claim slot for one compact ring or spinner at wide and phone widths (HS2-SNC0S3/1FYDF0)', async ({
  page,
}) => {
  await page.goto('/ux-demo?component=ticket-row');
  const row = page.locator(PRIMARY_DEMO_ROW);
  await page.locator('[data-action="toggle-settings"]').first().click();
  const claimEta = page
    .getByRole('complementary', { name: 'TicketRow Settings' })
    .locator('kui-select[name="claim-eta"]');
  const setClaimEta = async (value: string) => {
    await setDemoSettingsOpen(page, true);
    await claimEta.evaluate((node: HTMLElement & { value: string }, next) => {
      node.value = next;
      node.dispatchEvent(new Event('change', { bubbles: true }));
    }, value);
  };
  for (const width of [1100, 390]) {
    await page.setViewportSize({ width, height: 844 });
    const ring = row.locator('.ticket-list-row__claim [data-component="progress-ring"]');
    await expect(ring).toBeVisible();
    await expect(row.locator('[data-component="loading-spinner"]')).toHaveCount(0);
    const ringBox = await ring.boundingBox();
    expect(ringBox!.width).toBeCloseTo(16, 1);
    expect(ringBox!.height).toBeCloseTo(16, 1);
    await expect(row.locator('[data-claim-eta]')).toHaveText('~45m left');
    await setClaimEta('none');
    // Without an ETA the slot holds the yellow LoadingSpinner, whose whole svg box turns (KF-M4WWRW,
    // HS2-Y913AE).
    const spinner = row.locator('.ticket-list-row__claim [data-component="loading-spinner"]');
    await expect(spinner).toBeVisible();
    await expect(row.locator('.ticket-list-row__claim [data-component="progress-ring"]')).toHaveCount(0);
    await expect(spinner).toHaveAttribute('style', /color:var\(--hs-ticket-state-up-next\)/);
    await expect(spinner).toHaveCSS('animation-iteration-count', 'infinite');
    await expect(spinner.locator('path')).toHaveCSS('animation-name', 'none');
    expect(await spinnerLayoutSize(spinner)).toEqual([16.8, 16.8]);
    await setClaimEta('estimate');
    await setDemoSettingsOpen(page, false);
    await page.screenshot({ path: test.info().outputPath(`live-claim-row-${width}.png`) });
    await page.locator('[data-action="toggle-settings"]').first().click();
  }
});

test('clips a long worker ID inside the TicketRow while retaining its full accessible name (HS2-3H4Y31)', async ({
  page,
}) => {
  await page.goto('/ux-demo?component=ticket-row');
  await page.locator('[data-action="toggle-settings"]').first().click();
  const worker = 'codex-01M44ZE2BPEZKWTW49DCTATTPW';
  const agent = page
    .getByRole('complementary', { name: 'TicketRow Settings' })
    .getByRole('textbox', { name: 'Active Agent' });
  const row = page.locator(PRIMARY_DEMO_ROW);
  const owner = row.locator('.ticket-list-row__owner');
  await agent.fill(worker);
  await page.locator('[data-action="toggle-settings"]').first().click();
  for (const width of [1100, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await expect(owner).toHaveAttribute('title', worker);
    await expect(owner).toHaveAttribute('aria-label', worker);
    await expect(owner).toHaveCSS('text-overflow', 'ellipsis');
    const dimensions = await owner.evaluate((node) => ({ width: node.clientWidth, content: node.scrollWidth }));
    expect(dimensions.content).toBeGreaterThan(dimensions.width);
    const [ownerBox, rowBox] = await Promise.all([owner.boundingBox(), row.boundingBox()]);
    expect(ownerBox!.x + ownerBox!.width).toBeLessThanOrEqual(rowBox!.x + rowBox!.width);
    await row.screenshot({ path: test.info().outputPath(`long-worker-${width}.png`) });
  }
  await page.locator('[data-action="toggle-settings"]').first().click();
  await agent.fill('Codex');
  await page.locator('[data-action="toggle-settings"]').first().click();
  await expect(owner).toHaveText('Codex');
  const shortDimensions = await owner.evaluate((node) => ({ width: node.clientWidth, content: node.scrollWidth }));
  expect(shortDimensions.content).toBeLessThanOrEqual(shortDimensions.width);
});

test('keeps a long GitHub issue title scannable in a 228px TicketRow (HS2-KWPCFP)', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/ux-demo?component=ticket-row');
  await page.locator('[data-action="toggle-settings"]').first().click();
  const title = 'Improve search results when several filters change together';
  await page
    .getByRole('complementary', { name: 'TicketRow Settings' })
    .getByRole('textbox', { name: 'Title' })
    .fill(title);
  await setDemoSettingsOpen(page, false);
  // Stand in for a narrow board column: the Kerf example viewport is the row's container.
  await page
    .locator('[data-catalog-example-viewport]')
    .first()
    .evaluate((node: HTMLElement) => {
      node.style.width = '228px';
    });

  const row = page.locator(PRIMARY_DEMO_ROW);
  const identity = row.locator('.ticket-list-row__identity');
  const metrics = await identity.evaluate((node) => {
    const strong = node.querySelector('strong')!;
    const text = strong.firstChild!;
    const clip = node.getBoundingClientRect();
    const range = document.createRange();
    let visibleTitleCharacters = 0;
    for (let index = 0; index < text.textContent!.length; index += 1) {
      range.setStart(text, index);
      range.setEnd(text, index + 1);
      if ([...range.getClientRects()].some((rect) => rect.top >= clip.top && rect.bottom <= clip.bottom + 1)) {
        visibleTitleCharacters += 1;
      }
    }
    const titleStyle = getComputedStyle(node.closest('.kui-summary-row__title')!);
    return {
      rowWidth: node.closest('.ticket-list-row')!.getBoundingClientRect().width,
      visibleTitleCharacters,
      // Kerf beta.124 pads the clamp box by a focus ring's reach on each side (KF-ETTYMK, HS2-GAJSX9).
      lines:
        (Number.parseFloat(titleStyle.maxHeight) -
          Number.parseFloat(titleStyle.paddingTop) -
          Number.parseFloat(titleStyle.paddingBottom)) /
        Number.parseFloat(titleStyle.lineHeight),
    };
  });
  expect(metrics.rowWidth).toBeGreaterThanOrEqual(220);
  expect(metrics.rowWidth).toBeLessThanOrEqual(235);
  // A list row 260px wide or narrower allows a third title line (HS2-KWPCFP), restored through
  // Kerf's responsive titleLines once KF-WC3YC4 shipped (HS2-W5GA81, HS2-YRPRZ9).
  expect(metrics.lines).toBeCloseTo(3, 1);
  expect(metrics.visibleTitleCharacters).toBeGreaterThanOrEqual(12);
  await expect(row).toHaveAttribute('aria-label', `Small-Tale/hotsheet2#5: ${title}`);
  await row.screenshot({ path: test.info().outputPath('github-issue-title-390.png') });
});

test('round-trips every TicketRow setting and selection action', async ({ page }) => {
  await page.goto('/ux-demo?component=ticket-row');
  const row = page.locator(PRIMARY_DEMO_ROW);
  await expect(row).toContainText('Build the first client ticket list');
  await page.locator('[data-action="toggle-settings"]').first().click();
  const inspector = page.getByRole('complementary', { name: 'TicketRow Settings' });
  const title = inspector.getByRole('textbox', { name: 'Title' });
  const category = inspector.getByRole('textbox', { name: 'Category' });
  const tags = inspector.getByRole('textbox', { name: 'Tags (Comma Separated)' });
  const agent = inspector.getByRole('textbox', { name: 'Active Agent' });
  const status = inspector.locator('kui-select[name="status"]');
  const priority = inspector.locator('kui-select[name="priority"]');
  const categoryIcon = inspector.locator('kui-select[name="category-icon"]');
  const categoryColor = inspector.locator('kui-select[name="category-color"]');
  const upNext = inspector.locator('input[type="checkbox"][name="up-next"]');
  const blocked = inspector.locator('input[type="checkbox"][name="blocked"]');
  const needsReview = inspector.locator('input[type="checkbox"][name="needs-review"]');
  const selected = inspector.locator('input[type="checkbox"][name="selected"]');
  const busy = inspector.locator('input[type="checkbox"][name="busy"]');
  const claimEta = inspector.locator('kui-select[name="claim-eta"]');
  const eta = row.locator('[data-claim-eta]');
  const setClaimEta = async (value: string) => {
    await setDemoSettingsOpen(page, true);
    await claimEta.evaluate((node: HTMLElement & { value: string }, next) => {
      node.value = next;
      node.dispatchEvent(new Event('change', { bubbles: true }));
    }, value);
  };
  // A live claim with an estimate shows a progress ring and the time left (HS2-XQMDQB).
  await expect(eta).toHaveAttribute('data-claim-eta', 'estimate');
  await expect(eta).toHaveText('~45m left');
  await expect(row.locator('.ticket-list-row__claim [data-component="progress-ring"]')).toHaveAttribute(
    'aria-valuenow',
    '25',
  );
  await expect(eta.locator('[data-component="progress-ring"]')).toHaveCount(0);
  await title.fill('Fix selection synchronization');
  await category.fill('bug');
  await tags.fill('client, regression');
  await agent.fill('Codex');
  await status.evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'verified';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await priority.evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'urgent';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await categoryIcon.evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'bug';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await categoryColor.evaluate((node: HTMLElement & { value: string }) => {
    node.value = '#ef4444';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await upNext.click();
  await blocked.click();
  await needsReview.click();
  await selected.click();
  await expect(row).toContainText('Codex');
  await busy.click();
  // Without live work no estimate shows, whatever the ETA setting.
  await expect(eta).toHaveCount(0);
  await expect(row.locator('.ticket-list-row__owner')).toHaveCount(0);
  await setClaimEta('overrun');
  await expect(eta).toHaveCount(0);
  // HS2-A0Q6G6: a verified row shows the compact confidence pill; changing the score
  // updates its percentage and band, and unscored removes it.
  const confidence = inspector.locator('kui-select[name="confidence"]');
  const confidencePill = row.locator('[data-confidence-badge]');
  const setConfidence = (value: string) =>
    confidence.evaluate((node: HTMLElement & { value: string }, next) => {
      node.value = next;
      node.dispatchEvent(new Event('change', { bubbles: true }));
    }, value);
  await expect(confidencePill).toHaveCount(0);
  await setConfidence('82');
  await expect(confidencePill).toHaveText('82%');
  await expect(confidencePill).toHaveAttribute('data-band', 'assumed');
  await expect(confidencePill).toHaveAccessibleName('Confidence 82 percent');
  await expect(confidencePill.locator('[data-lucide="gauge"]')).toHaveCount(1);
  await setConfidence('25');
  await expect(confidencePill).toHaveText('25%');
  await expect(confidencePill).toHaveAttribute('data-band', 'unverified');
  // HS2-9FPHWY: an AI creator quiets the title and leads the tags with a bot glyph; a person does not.
  const creator = inspector.locator('kui-select[name="creator"]');
  const creatorGlyph = row.getByRole('img', { name: 'Created by AI (Claude)' });
  const setCreator = (value: string) =>
    creator.evaluate((node: HTMLElement & { value: string }, next) => {
      node.value = next;
      node.dispatchEvent(new Event('change', { bubbles: true }));
    }, value);
  await expect(creator).toHaveJSProperty('value', 'unknown');
  await expect(row.locator('strong.ticket-list-row__title')).toHaveCount(1);
  await expect(creatorGlyph).toHaveCount(0);
  await setCreator('ai');
  await expect(row.locator('strong.ticket-list-row__title')).toHaveCount(0);
  await expect(row.locator('span.ticket-list-row__title')).toHaveText('Fix selection synchronization');
  await expect(creatorGlyph.locator('[data-lucide="bot"]')).toHaveCount(1);
  await expect(row.locator('[data-row-tags]').getByRole('img', { name: 'Created by AI (Claude)' })).toHaveCount(1);
  await setCreator('human');
  await expect(row.locator('strong.ticket-list-row__title')).toHaveCount(1);
  await expect(creatorGlyph).toHaveCount(0);
  // HS2-BZQ5V6: an AI creating a ticket a person asked for renders like the person's ticket.
  await setCreator('ai-for-human');
  await expect(creator).toHaveJSProperty('value', 'ai-for-human');
  await expect(row.locator('strong.ticket-list-row__title')).toHaveCount(1);
  await expect(row.getByRole('img', { name: /Created by AI/u })).toHaveCount(0);
  await expect(row.locator('xpath=ancestor::*[@data-row-quiet-ai-surface][1]')).toHaveAttribute(
    'data-row-quiet-ai-surface',
    'false',
  );
  await setCreator('ai');
  await expect(creatorGlyph).toHaveCount(1);
  const feedbackNeeded = inspector.locator('input[type="checkbox"][name="feedback-needed"]');
  await expect(row.locator('.ticket-list-row__feedback')).toContainText('Needs review');
  await feedbackNeeded.click();
  await expect(row.locator('.ticket-list-row__feedback')).toContainText('Needs review');
  await expect(row.locator('.ticket-list-row__feedback [data-lucide="circle-alert"]')).toHaveCount(1);
  await needsReview.click();
  await expect(row.locator('.ticket-list-row__feedback')).toContainText('Needs review');
  await feedbackNeeded.click();
  await expect(row.locator('.ticket-list-row__feedback')).toHaveCount(0);
  await feedbackNeeded.click();
  await expect(row).toContainText('Fix selection synchronization');
  await expect(row).toContainText('Verified');
  await expect(row.locator('[data-blocked-badge]')).toHaveText('Blocked');
  // Rows use the colored (filled) status variant like the inspector (HS2-Y3H2Z5).
  await expect(row.locator('[data-component="status-badge"]')).toHaveAttribute('data-appearance', 'filled');
  await expect(row.locator('[data-component="status-badge"] [data-component="badge"]')).toHaveAttribute(
    'data-tone',
    'info',
  );
  await expect(row.locator('[data-lucide="bug"]')).toHaveCount(1);
  await expect(row.locator('.ticket-list-row__category')).toHaveCSS('color', 'rgb(239, 68, 68)');
  await categoryColor.evaluate((node: HTMLElement & { value: string }) => {
    node.value = '#e5e7eb';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect(row.locator('.ticket-list-row__category')).toHaveCSS('color', 'rgb(156, 163, 175)');
  await categoryIcon.evaluate((node: HTMLElement & { value: string }) => {
    node.value = '';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect(row.locator('.ticket-list-row__category--label')).toHaveText('BUG');
  await expect(row.locator('.ticket-list-row__category--label')).toHaveCSS('color', 'rgb(156, 163, 175)');
  // The text fallback sits inline in the shared identifier, not in a leading gutter (HS2-J5ZESX).
  await expect(row.locator('.ticket-list-row__identifier .ticket-list-row__category--label')).toHaveCount(1);
  await expect(row).toContainText('regression');
  await expect(row.locator('[data-lucide="star"]')).toHaveCount(0);
  await expect(row.locator('[data-action="toggle-row-up-next"]')).toHaveCount(0);
  await expect(row).toHaveAttribute('data-selected', 'true');
  await expect(row.locator('[data-lucide="chevrons-up"]')).toHaveCount(1);
  await expect(row.locator('.ticket-list-row__priority')).toHaveCSS('color', 'rgb(235, 0, 5)');
  await expect(row).toHaveAttribute('data-rail', 'pop');
  await row.click();
  await expect(selected).toHaveJSProperty('checked', false);
  await expect(row).not.toHaveAttribute('data-selected', 'true');
  await expect(page.getByText('Ticket deselected', { exact: true })).toBeVisible();
  await setDemoSettingsOpen(page, true);
  await inspector.getByRole('button', { name: 'Reset' }).click();
  await expect(title).toHaveJSProperty('value', 'Build the first client ticket list');
  await expect(status).toHaveJSProperty('value', 'started');
  await expect(priority).toHaveJSProperty('value', 'high');
  await expect(category).toHaveJSProperty('value', 'feature');
  await expect(tags).toHaveJSProperty('value', 'client, ux');
  await expect(agent).toHaveJSProperty('value', 'Claude');
  await expect(upNext).toHaveJSProperty('checked', true);
  await expect(blocked).toHaveJSProperty('checked', false);
  await expect(needsReview).toHaveJSProperty('checked', false);
  await expect(categoryIcon).toHaveJSProperty('value', 'sparkles');
  await expect(categoryColor).toHaveJSProperty('value', '#3b82f6');
  await expect(selected).toHaveJSProperty('checked', false);
  await expect(busy).toHaveJSProperty('checked', true);
  await expect(claimEta).toHaveJSProperty('value', 'estimate');
  await expect(eta).toHaveAttribute('data-claim-eta', 'estimate');
  await expect(confidence).toHaveJSProperty('value', 'none');
  await expect(confidencePill).toHaveCount(0);
  await expect(creator).toHaveJSProperty('value', 'unknown');
  await expect(creatorGlyph).toHaveCount(0);
  await expect(row.locator('strong.ticket-list-row__title')).toHaveCount(1);
  await expect(row).toContainText('Build the first client ticket list');
  await expect(row).toContainText('Started');
  await expect(row.locator('[data-action="toggle-row-up-next"]')).toHaveClass(/active/);
  // List rows use the column card's compact inline category icon (HS2-J5ZESX).
  expect((await row.locator('.ticket-list-row__category').boundingBox())!.width).toBeCloseTo(17.6, 0);
  await expect(row.locator('.kui-summary-row__leading')).toHaveCount(0);
  await expect(row).toHaveAttribute('data-rail', 'warning');
  const upNextRailColor = await row
    .locator('.kui-summary-row__rail')
    .evaluate((element) => getComputedStyle(element).backgroundColor);
  await expect(row.locator('[data-action="toggle-row-up-next"]')).toHaveCSS('color', upNextRailColor);
  // The active star is filled, not only outlined (HS2-KGHRHS).
  await expect(row.locator('[data-action="toggle-row-up-next"] svg')).toHaveCSS('fill', upNextRailColor);
  await expect(row).toContainText('Claude');
  await expect(row).toContainText('1h ago');
  await expect(page.getByText('No actions yet', { exact: true })).toBeVisible();
  await title.fill('Post-reset edit works');
  await expect(row).toContainText('Post-reset edit works');
  await setClaimEta('overrun');
  await expect(eta).toHaveAttribute('data-claim-eta', 'overrun');
  await expect(eta).toHaveText('Soon');
  await expect(eta.locator('[data-component="progress-ring"]')).toHaveCount(0);
  await setClaimEta('none');
  await expect(eta).toHaveCount(0);
  await setClaimEta('estimate');
  await expect(eta).toHaveText('~45m left');
  // A started row never shows a score, even when one is set.
  await setConfidence('94');
  await expect(confidencePill).toHaveCount(0);
  await setCreator('ai');
  await expect(creatorGlyph).toHaveCount(1);
  await expect(row.locator('span.ticket-list-row__title')).toHaveText('Post-reset edit works');
  await row.focus();
  await page.keyboard.press('Enter');
  await expect(row).toHaveAttribute('data-selected', 'true');
  await expect(selected).toHaveJSProperty('checked', true);

  const star = row.locator('[data-action="toggle-row-up-next"]');
  const starBox = await star.boundingBox();
  expect(starBox).not.toBeNull();
  await star.click();
  await expect(upNext).toHaveJSProperty('checked', false);
  await expect(row).toHaveAttribute('data-selected', 'true');
  await expect(star).not.toHaveClass(/active/);
  await star.focus();
  await page.keyboard.press('Enter');
  await expect(upNext).toHaveJSProperty('checked', true);
  await expect(star).toHaveClass(/active/);

  await row.click({ button: 'right' });
  const menu = page.locator('[data-context-menu="ticket"]');
  await expect(menu.getByRole('menu', { name: 'Ticket Actions' })).toBeVisible();
  const menuItems = menu.locator('.kui-popup-menu__item');
  await expect(menu.locator(TOP_MENU_ITEMS)).toHaveCount(12);
  await expect(menuItems).toHaveCount(28);
  await expect(menu.getByRole('menuitem', { name: 'Copy ticket ID' })).toBeVisible();
  expect(
    await menuItems.evaluateAll((items) => items.every((item) => item.querySelector('[data-lucide]') !== null)),
  ).toBe(true);
  await expect(row).toHaveAttribute('data-selected', 'true');
  await menu.getByText('Toggle Up Next', { exact: true }).click();
  await expect(star).not.toHaveClass(/active/);
  await expect(upNext).toHaveJSProperty('checked', false);
  await expect(page.getByText('Toggle Up Next selected', { exact: true })).toBeVisible();

  await title.fill(
    'A deliberately long ticket title that must wrap across no more than two lines while the AI working indicator remains entirely visible',
  );
  await priority.evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'default';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect(row.locator('[data-lucide="minus"]')).toHaveCount(1);
  await tags.fill('client, regression, server, ux');
  await row.evaluate((node: HTMLElement) => {
    node.style.width = '320px';
  });
  const [rowBox, timeBox, slugBox, identityBox, titleRingRoom, titleLineBoxes] = await Promise.all([
    row.boundingBox(),
    row.locator('.kui-summary-row__trailing').boundingBox(),
    row.locator('.ticket-list-row__slug').boundingBox(),
    row.locator('.kui-summary-row__title').boundingBox(),
    // Kerf beta.124 pads the clamp box by a focus ring's reach on each side (KF-ETTYMK, HS2-GAJSX9).
    row.locator('.kui-summary-row__title').evaluate((node) => {
      const style = getComputedStyle(node);
      return Number.parseFloat(style.paddingTop) + Number.parseFloat(style.paddingBottom);
    }),
    row
      .locator('.ticket-list-row__identity .ticket-list-row__title')
      .evaluate((node) =>
        [...node.getClientRects()].map((rect) => ({ x: rect.x, y: rect.y, width: rect.width, height: rect.height })),
      ),
  ]);
  expect(rowBox).not.toBeNull();
  expect(timeBox).not.toBeNull();
  expect(slugBox).not.toBeNull();
  expect(identityBox).not.toBeNull();
  expect(timeBox!.x + timeBox!.width).toBeLessThanOrEqual(rowBox!.x + rowBox!.width);
  expect(Math.abs(timeBox!.y + timeBox!.height - (slugBox!.y + slugBox!.height))).toBeLessThanOrEqual(8);
  expect(identityBox!.height - titleRingRoom).toBeLessThanOrEqual(43);
  await expect(row.locator('.ticket-list-row__identity')).toHaveCSS('display', 'inline');
  await expect(row.locator('.kui-summary-row__trailing')).toHaveCSS('float', 'inline-end');
  // List rows share the column card's inline identifier: category, source, then number (HS2-J5ZESX).
  await expect(row.locator('.ticket-list-row__identifier')).toHaveCSS('display', 'inline-flex');
  await expect(row.locator('.ticket-list-row__priority')).toHaveCSS('display', 'inline');
  expect(
    await row
      .locator('.ticket-list-row__identity > *')
      .evaluateAll((elements) => elements.map((element) => element.className || element.tagName.toLowerCase())),
  ).toEqual(['ticket-list-row__identifier', 'ticket-list-row__priority', 'ticket-list-row__title']);
  expect(
    (
      await row.locator('.ticket-list-row__identifier > *').evaluateAll((elements) => elements.map((e) => e.className))
    ).at(-1),
  ).toBe('ticket-list-row__slug');
  expect(titleLineBoxes.length).toBeGreaterThan(1);
  for (const line of titleLineBoxes) {
    expect(line.x + line.width).toBeLessThanOrEqual(rowBox!.x + rowBox!.width);
    if (line.y < timeBox!.y + timeBox!.height && line.y + line.height > timeBox!.y) {
      expect(line.x + line.width).toBeLessThanOrEqual(timeBox!.x);
    }
  }
  await expect(row.locator('.tag-chip')).toHaveCount(4);
  for (const chip of await row.locator('.tag-chip').all()) await expect(chip).toBeVisible();
});

test('presents note kinds and round-trips reader and Markdown editor compositions', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/ux-demo?component=note-card');
  const notes = page.locator('[data-component="note-card"]');
  // Eight comfortable cards, the compact-density pair, two unsent-response states,
  // two long-code overflow fixtures (HS2-VBFSZJ), one stored repair action (HS2-5E8Y9R), and
  // the sidebar CHOICE-groups card (HS2-08EAH1; count fixed by HS2-45S8PB), and the AI Feedback
  // example with its one nested feedback card (HS2-1KEW3C).
  await expect(notes).toHaveCount(18);
  for (const id of ['compact-regular', 'compact-activity']) {
    const compact = page.locator(`[data-component="note-card"][data-note-id="${id}"]`);
    await expect(compact).toHaveAttribute('data-density', 'compact');
    // The Kerf ContentItem frame owns the one 8px inset and 12px radius for every density (HS2-GZDKM7).
    const frame = compact.locator('xpath=..');
    await expect(frame).toHaveAttribute('data-component', 'content-item');
    await expect(frame).toHaveCSS('padding', '8px');
    await expect(frame).toHaveCSS('border-radius', '12px');
  }
  const noteById = (id: string) => page.locator(`[data-component="note-card"][data-note-id="${id}"]`);
  for (const id of ['changed-response', 'removed-response'])
    await expect(noteById(id).getByRole('textbox', { name: 'Feedback response' })).toHaveValue('An unsent reply');
  await expect(noteById('changed-response').getByRole('button', { name: 'No Response Needed' })).toBeVisible();
  await expect(noteById('removed-response').getByRole('button', { name: 'No Response Needed' })).toHaveCount(0);
  for (const [id, kind, icon] of [
    ['regular', 'regular', 'message-square-text'],
    ['status', 'status', 'refresh-cw'],
    ['feedback', 'feedback_needed', 'circle-alert'],
    ['draft', 'feedback_draft', 'file-pen-line'],
    ['activity', 'activity', 'activity'],
  ] as const) {
    const note = noteById(id);
    await expect(note).toHaveAttribute('data-kind', kind);
    await expect(note.locator(`[data-lucide="${icon}"]`)).toBeVisible();
  }
  await expect(noteById('status')).toHaveAttribute('data-ai-authored', 'true');
  await expect(noteById('status')).not.toHaveAttribute('aria-label', /AI-generated/);
  await expect(noteById('status').locator('[data-component="ai-content-label"]')).toHaveCount(0);
  await expect(noteById('activity')).toHaveAccessibleName('AI-generated activity by Codex; may contain errors');
  await expect(noteById('mixed-activity')).toHaveAccessibleName('AI-generated activity by Codex; may contain errors');
  // The demo exposes every confidence band (HS2-DWTJ43); unscored kinds carry no badge.
  for (const [id, value, band] of [
    ['regular', 82, 'assumed'],
    ['activity', 96, 'verified'],
    ['scored-partial', 55, 'partial'],
    ['scored-low', 32, 'unverified'],
  ] as const) {
    const badge = noteById(id).locator('.note-card__header-end [data-confidence-badge]');
    await expect(badge).toHaveAttribute('data-band', band);
    await expect(badge).toHaveAccessibleName(`Confidence ${value} percent`);
    await expect(badge.locator('[data-lucide="gauge"]')).toBeVisible();
  }
  for (const id of ['status', 'feedback', 'draft'])
    await expect(noteById(id).locator('[data-confidence-badge]')).toHaveCount(0);
  const standaloneNote = noteById('regular');
  const feedbackNote = noteById('feedback'),
    activityNote = noteById('activity');
  expect(
    await standaloneNote.evaluate((node) => {
      const card = getComputedStyle(node),
        header = getComputedStyle(node.querySelector('.note-card__header')!),
        headerEnd = getComputedStyle(node.querySelector('.note-card__header-end')!);
      return {
        padding: getComputedStyle(node.parentElement!).padding,
        gap: card.rowGap,
        headerGap: header.gap,
        headerEndGap: headerEnd.gap,
      };
    }),
  ).toEqual({ padding: '8px', gap: '8px', headerGap: '16px', headerEndGap: '4px' });
  await expect(standaloneNote.locator('.note-card__header')).toHaveAttribute('data-component', 'row');
  await expect(standaloneNote.locator('.note-card__header-end')).toHaveAttribute('data-component', 'row');
  await expect(standaloneNote.locator('.note-card__kind [data-component="text"]')).toHaveCount(1);
  await expect(standaloneNote.getByRole('button', { name: 'Delete Note' })).toHaveAttribute('data-component', 'button');
  expect(
    await activityNote.evaluate((node) => {
      const style = getComputedStyle(node);
      return { padding: getComputedStyle(node.parentElement!).padding, gap: style.rowGap };
    }),
  ).toEqual({ padding: '8px', gap: '4px' });
  await feedbackNote.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-note-card-feedback-wide.png' });
  await activityNote.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-note-card-activity-wide.png' });
  await page.setViewportSize({ width: 390, height: 760 });
  expect(await notes.evaluateAll((items) => items.every((item) => item.scrollWidth <= item.clientWidth + 1))).toBe(
    true,
  );
  await feedbackNote.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-note-card-feedback-narrow.png' });
  await activityNote.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-note-card-activity-narrow.png' });
  await page.setViewportSize({ width: 1280, height: 800 });
  await standaloneNote.dblclick();
  const standaloneEditor = standaloneNote.getByRole('textbox', { name: 'Note body' });
  await standaloneEditor.fill('Persisted standalone note');
  await standaloneEditor.blur();
  await expect(standaloneNote).toContainText('Persisted standalone note');
  await standaloneNote.dblclick();
  await standaloneNote.getByRole('textbox', { name: 'Note body' }).fill('Autosaved replacement');
  await standaloneNote.getByRole('textbox', { name: 'Note body' }).blur();
  await expect(standaloneNote).toContainText('Autosaved replacement');

  await page.goto('/ux-demo?component=ticket-reader');
  const reader = page.locator('[data-component="ticket-reader"]');
  await expect(reader.getByRole('heading', { name: 'Build TicketReader component and UX demo' })).toBeVisible();
  await expect(reader.locator('.ticket-info-panel__details-surface [data-component="markdown-preview"]')).toContainText(
    'Implementation notes',
  );
  const readerGuide = reader.getByRole('link', { name: 'Open the component guide' });
  await expect(readerGuide).toHaveAttribute('target', '_blank');
  await expect(readerGuide).toHaveAttribute('rel', 'noopener noreferrer');
  const popupPromise = page.waitForEvent('popup');
  await readerGuide.click();
  const popup = await popupPromise;
  await expect(popup).toHaveURL(/component=tag-chip/);
  await popup.close();
  // The standalone reader demonstrates the newest-note window and keeps the original CHOICE notes.
  const readerCards = reader.locator('[data-component="note-card"]'),
    historyNoteIds = () =>
      reader
        .locator('[data-component="note-card"][data-note-id^="reader-history-"]')
        .evaluateAll((cards) => cards.map((card) => card.getAttribute('data-note-id')).sort());
  await expect(readerCards).toHaveCount(10);
  await expect.poll(historyNoteIds).toEqual(['reader-history-4', 'reader-history-5', 'reader-history-6']);
  await readerCards.first().scrollIntoViewIfNeeded();
  await reader.screenshot({ path: 'target/visual-captures/hs2-cdpb73-reader-wide.png' });
  await page.setViewportSize({ width: 390, height: 844 });
  await reader.locator('[data-component="note-card"]').first().scrollIntoViewIfNeeded();
  await reader.screenshot({ path: 'target/visual-captures/hs2-cdpb73-reader-390.png' });
  await page.setViewportSize({ width: 1280, height: 800 });
  const noteHistory = reader.getByRole('link', { name: 'note history' });
  await expect(noteHistory).toHaveAttribute('target', '_blank');
  await expect(noteHistory).toHaveAttribute('rel', 'noopener noreferrer');
  await reader.screenshot({ path: 'target/visual-captures/hs2-hnh0m6-markdown-links-wide.png' });
  await page.setViewportSize({ width: 940, height: 844 });
  await noteHistory.scrollIntoViewIfNeeded();
  await reader.screenshot({ path: 'target/visual-captures/hs2-hnh0m6-markdown-links-narrow.png' });
  await page.setViewportSize({ width: 1280, height: 720 });
  await expect(reader.getByRole('heading', { name: 'Notes, 13 notes' })).toBeVisible();
  const earlierNotes = reader.getByRole('button', { name: 'Show 3 earlier notes' });
  await earlierNotes.click();
  await expect(readerCards).toHaveCount(13);
  await expect
    .poll(historyNoteIds)
    .toEqual([
      'reader-history-1',
      'reader-history-2',
      'reader-history-3',
      'reader-history-4',
      'reader-history-5',
      'reader-history-6',
    ]);
  await expect(earlierNotes).toHaveCount(0);
  await expect(reader.locator('.ticket-inspector-panel')).toHaveCSS('overflow-y', 'auto');
  const readerWidth = await reader.boundingBox();
  const readerContentWidth = await reader.locator('.ticket-inspector-panel').boundingBox();
  expect(readerContentWidth!.width).toBeGreaterThan(readerWidth!.width * 0.9);
  const editableNote = reader.locator('[data-component="note-card"][data-note-id="reader-note"]');
  await expect(editableNote.locator('.note-card__body')).toHaveAttribute('aria-label', 'Edit note');
  await reader.getByRole('button', { name: 'Edit Ticket details' }).getByRole('heading').first().click();
  const readerDetails = reader.getByRole('textbox', { name: 'Ticket details' });
  await expect(readerDetails).toBeFocused();
  await expect(readerDetails).toHaveCSS('resize', 'vertical');
  await editableNote.locator('.note-card__body').click({ position: { x: 4, y: 4 } });
  await expect(editableNote.getByRole('textbox', { name: 'Note body' })).toBeFocused();
  await expect(editableNote.getByRole('textbox', { name: 'Note body' })).toHaveCSS('resize', 'vertical');
  await editableNote.getByRole('textbox', { name: 'Note body' }).fill('Edited note body');
  await editableNote.getByRole('textbox', { name: 'Note body' }).blur();
  await expect(editableNote).toContainText('Edited note body');
  await editableNote.dblclick();
  await editableNote.getByRole('textbox', { name: 'Note body' }).fill('Autosaved note body');
  await editableNote.getByRole('textbox', { name: 'Note body' }).blur();
  await expect(editableNote.getByRole('textbox', { name: 'Note body' })).toHaveCount(0);
  await expect(editableNote).toContainText('Autosaved note body');
  await reader.getByRole('tab', { name: /Attachments/ }).click();
  await expect(reader.locator('[data-component="ticket-attachments"]')).toContainText('reader-wireframe.png');
  await reader
    .getByLabel('Browse and add attachments')
    .setInputFiles({ name: 'browser-added.txt', mimeType: 'text/plain', buffer: Buffer.from('added') });
  await expect(reader.locator('[data-component="ticket-attachments"]')).toContainText('browser-added.txt');
  await reader.locator('[data-component="ticket-inspector"]').evaluate((node) => {
    const transfer = new DataTransfer();
    transfer.items.add(new File(['drop'], 'dropped.txt', { type: 'text/plain' }));
    node.dispatchEvent(new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: transfer }));
  });
  await expect(reader.locator('[data-component="ticket-attachments"]')).toContainText('dropped.txt');
  await reader.getByRole('tab', { name: 'Info' }).click();
  await expect(reader.locator('.ticket-info-panel__details-section')).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
  await expect(reader.locator('.ticket-info-panel__details-surface')).toHaveCSS(
    'background-color',
    'rgb(255, 255, 255)',
  );
  await expect(reader.locator('.ticket-info-panel__details-surface [data-component="editor-frame"]')).toHaveCSS(
    'background-color',
    'rgba(0, 0, 0, 0)',
  );
  // All three feedback-needed fixtures (single and multi CHOICE group, HS2-83YCDP, and the
  // HS2-EWF0FT multi-line and lettered group) offer a response box.
  await expect(reader.getByRole('textbox', { name: 'Feedback response' })).toHaveCount(3);
  await expect(reader.getByRole('textbox', { name: 'Feedback response' }).first()).toBeVisible();
  await expect(reader.getByRole('textbox', { name: 'Note body' })).toHaveValue(/keep the response/i);
  await reader.getByRole('button', { name: 'Edit Ticket details' }).getByRole('heading').first().click();
  const readerSource = reader.getByRole('textbox', { name: 'Ticket details' });
  await readerSource.fill('## Reader draft\nPreserved across the shared inspector surface.');
  await readerSource.blur();
  await expect(reader.locator('.ticket-info-panel__details-surface [data-component="markdown-preview"]')).toContainText(
    'Reader draft',
  );

  await page.goto('/ux-demo?component=markdown-editor');

  const editor = page.locator('[data-component="markdown-editor"]');
  await expect(editor.locator('[data-component="markdown-preview"]')).toContainText('Implementation notes');
  await expect(editor.getByRole('link', { name: 'Open the component guide' })).toHaveAttribute('target', '_blank');
  // A link inside the rendered Markdown follows the link and never starts editing (HS2-H1K9YY).
  const guide = page.waitForEvent('popup');
  await editor.getByRole('link', { name: 'Open the component guide' }).click();
  await (await guide).close();
  await expect(editor).toHaveAttribute('data-mode', 'preview');
  // A single click on the rendered content enters the editor.
  await expect(editor.getByRole('button', { name: 'Edit Markdown content' })).toHaveAttribute('title', 'Click to edit');
  await editor.getByRole('heading', { name: 'Implementation notes' }).click();
  const source = editor.getByRole('textbox', { name: 'Markdown content' });
  await expect(source).toHaveValue(/Implementation notes/);
  await source.fill('## Revised goal\nA preserved draft.');
  await expect(editor.locator('footer')).toHaveCount(0);
  await editor.getByRole('button', { name: 'Expand editor' }).click();
  await expect(editor).toHaveAttribute('data-expanded', 'true');
  await expect(editor.locator('[data-component="editor-frame"]')).toHaveCSS('position', 'fixed');
  await editor.getByRole('textbox', { name: 'Markdown content' }).focus();
  await editor.getByRole('textbox', { name: 'Markdown content' }).blur();
  await expect(editor).toHaveAttribute('data-mode', 'preview');
  await expect(editor.locator('[data-component="markdown-preview"]')).toContainText('Revised goal');
  await editor.getByRole('button', { name: 'Edit Markdown content' }).dblclick();
  await editor.getByRole('textbox', { name: 'Markdown content' }).fill('Autosaved edit');
  await editor.getByRole('textbox', { name: 'Markdown content' }).blur();
  await expect(editor).toHaveAttribute('data-mode', 'preview');
  await expect(editor.locator('[data-component="markdown-preview"]')).toContainText('Autosaved edit');
  await editor.getByRole('button', { name: 'Use inline editor' }).click();
  await expect(editor).toHaveAttribute('data-expanded', 'false');
});

test('keeps long regular and feedback code inside note cards with horizontal scrolling', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=note-card');
    for (const id of ['long-regular', 'long-feedback']) {
      const note = page.locator(`[data-component="note-card"][data-note-id="${id}"]`);
      const code = note.locator('.markdown-preview pre').first();
      const sizes = await code.evaluate((element) => {
        const card = element.closest('[data-component="note-card"]')!;
        const block = element.getBoundingClientRect();
        const boundary = card.getBoundingClientRect();
        return {
          blockRight: block.right,
          cardRight: boundary.right,
          scrollWidth: element.scrollWidth,
          clientWidth: element.clientWidth,
        };
      });
      expect(sizes.blockRight).toBeLessThanOrEqual(sizes.cardRight + 1);
      expect(sizes.scrollWidth).toBeGreaterThan(sizes.clientWidth);
      await code.evaluate((element) => {
        element.scrollLeft = element.scrollWidth;
      });
      expect(await code.evaluate((element) => element.scrollLeft)).toBeGreaterThan(0);
    }
  }
});

test('switches the MarkdownEditor demo appearance and inset, then resets them (HS2-QBR5HC)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=markdown-editor');
    const editor = page.locator('[data-component="markdown-editor"]'),
      settings = page.locator('[data-settings="markdown-editor"]'),
      appearance = settings.locator('[name="markdown-appearance"]'),
      inset = settings.locator('[name="markdown-inset"]'),
      frame = editor.locator('[data-component="editor-frame"]'),
      preview = editor.locator('.markdown-editor__preview'),
      insetOnSurface = () => preview.evaluate((node) => getComputedStyle(node.parentElement!).paddingInlineStart),
      choose = (control: typeof appearance, value: string) =>
        control.evaluate((node: HTMLElement & { value: string }, next) => {
          node.value = next;
          node.dispatchEvent(new Event('change', { bubbles: true }));
        }, value);
    await expect(editor).toHaveAttribute('data-appearance', 'standalone');
    await expect(editor).toHaveAttribute('data-inset', 'padded');
    await expect(
      frame.locator('[data-component="toolbar"]').getByRole('button', { name: 'Expand editor' }),
    ).toBeVisible();

    // The Settings button is reachable, and the live controls start at the defaults.
    await page.locator('[data-action="toggle-settings"]').first().click();
    await expect(appearance).toHaveJSProperty('value', 'standalone');
    await expect(inset).toHaveJSProperty('value', 'padded');

    // Control -> render: embedded drops the frame and the toolbar label; flush drops the preview inset.
    await choose(appearance, 'embedded');
    await expect(editor).toHaveAttribute('data-appearance', 'embedded');
    await expect(editor).toHaveClass(/markdown-editor--embedded/);
    await expect(frame).toHaveCSS('border-top-width', '0px');
    await expect.poll(insetOnSurface).toBe('12px');
    await choose(inset, 'flush');
    await expect(editor).toHaveAttribute('data-inset', 'flush');
    await expect(editor).toHaveClass(/markdown-editor--flush/);
    await expect(preview).toHaveCSS('padding-top', '0px');
    await expect(preview).toHaveCSS('padding-left', '0px');
    await page.screenshot({ path: `target/visual-captures/claude/hs2-qbr5hc-embedded-flush-${width}.png` });
    // Closing and reopening the settings keeps the live controls on the chosen variants.
    await setDemoSettingsOpen(page, false);
    await editor.screenshot({ path: `target/visual-captures/claude/hs2-qbr5hc-embedded-flush-editor-${width}.png` });
    await page.locator('[data-action="toggle-settings"]').first().click();
    await expect(appearance).toHaveJSProperty('value', 'embedded');
    await expect(inset).toHaveJSProperty('value', 'flush');

    // Reset -> state, render, and the live controls all return to the defaults.
    await setDemoSettingsOpen(page, true);
    await settings.locator('[data-action="reset-settings"]').click();
    await expect(editor).toHaveAttribute('data-appearance', 'standalone');
    await expect(editor).toHaveAttribute('data-inset', 'padded');
    await expect(editor).not.toHaveClass(/markdown-editor--(embedded|flush)/);
    await expect.poll(insetOnSurface).toBe('16px');
    await expect(frame).not.toHaveCSS('border-top-width', '0px');
    await expect(appearance).toHaveJSProperty('value', 'standalone');
    await expect(inset).toHaveJSProperty('value', 'padded');
    await page.screenshot({ path: `target/visual-captures/claude/hs2-qbr5hc-standalone-padded-${width}.png` });

    // Another edit after reset still drives the render, with the reset padded inset kept.
    await choose(appearance, 'embedded');
    await expect(editor).toHaveAttribute('data-appearance', 'embedded');
    await expect(editor).toHaveAttribute('data-inset', 'padded');
    await expect.poll(insetOnSurface).toBe('12px');
  }
});

test('catalogs ProviderIcon kinds at the m and l size variants (HS2-PK8THJ)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=provider-icon');
    const demo = page.locator('[data-catalog-example-stack]');
    for (const size of ['m', 'l'] as const) {
      const variant = demo.locator(`[data-size-variant="${size}"]`);
      await expect(variant.locator('[data-catalog-example-label]')).toContainText(`size="${size}"`);
      for (const [kind, label] of [
        ['github', 'GitHub'],
        ['gitlab', 'GitLab'],
        ['jira', 'Jira'],
      ] as const) {
        const icon = variant.getByRole('img', { name: label });
        await expect(icon).toHaveAttribute('data-provider-icon', kind);
        const { box, fontSize } = await icon.evaluate((node) => ({
          box: node.getBoundingClientRect().toJSON() as DOMRect,
          fontSize: parseFloat(getComputedStyle(node.parentElement!).fontSize),
        }));
        // m follows the surrounding font size (1em); l is the fixed 24px identity mark.
        const expected = size === 'm' ? fontSize : 24;
        expect(box.width).toBeCloseTo(expected, 1);
        expect(box.height).toBeCloseTo(expected, 1);
        expect(box.x).toBeGreaterThanOrEqual(0);
        expect(box.x + box.width).toBeLessThanOrEqual(width);
        if (size === 'm') await expect(icon).not.toHaveAttribute('data-size');
        else await expect(icon).toHaveAttribute('data-size', 'l');
      }
    }
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
    await demo.screenshot({ path: `target/visual-captures/claude/hs2-pk8thj-provider-icon-${width}.png` });
  }
});

test('previews every BulkTicketDialog presentation through demo settings, then resets (HS2-PS9BQV)', async ({
  page,
}) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=bulk-ticket-dialog');
    const tagDialog = page.locator('[data-dialog-component="bulk-tag-dialog"]'),
      deleteDialog = page.locator('[data-dialog-component="bulk-delete-dialog"]'),
      trashDialog = page.locator('[data-dialog-component="empty-trash-dialog"]'),
      event = page.locator('[data-demo-event]'),
      scenario = page.locator('[data-settings="bulk-ticket-dialog"] [name="bulk-scenario"]'),
      choose = (value: string) =>
        scenario.evaluate((node: HTMLElement & { value: string }, next) => {
          node.value = next;
          node.dispatchEvent(new Event('change', { bubbles: true }));
        }, value),
      shot = (name: string) =>
        page.screenshot({ path: `target/visual-captures/claude/hs2-ps9bqv-bulk-${name}-${width}.png` });

    // Default add-tag mode, then Cancel closes it so the demo settings are reachable.
    await expect(tagDialog).toHaveJSProperty('open', true);
    await expect(tagDialog.locator('form')).toHaveAttribute('data-tag-mode', 'add');
    await expect(tagDialog.locator('[data-action="choose-bulk-tag"]')).toHaveCount(0);
    await tagDialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(tagDialog).toHaveCount(0);
    await expect(event).toHaveText('Cancelled; the selection is unchanged.');
    await page.locator('[data-action="toggle-settings"]').first().click();
    await expect(scenario).toHaveJSProperty('value', 'add-tag');

    // Remove mode offers the selection's tags as choices; a choice fills the field and submit reports it.
    await choose('remove-tag');
    await expect(tagDialog).toHaveJSProperty('open', true);
    await expect(tagDialog).toHaveAttribute('aria-label', 'Remove tag — 5 selected');
    await expect(tagDialog.locator('form')).toHaveAttribute('data-tag-mode', 'remove');
    await expect(tagDialog.locator('[data-action="choose-bulk-tag"]')).toHaveText(['bug', 'ui', 'backend', 'docs']);
    await shot('remove-tag');
    await tagDialog.getByRole('button', { name: 'backend' }).click();
    await expect(tagDialog.locator('input[name="bulk-ticket-tag"]')).toHaveJSProperty('value', 'backend');
    await tagDialog.getByRole('button', { name: 'Remove tag' }).click();
    await expect(tagDialog).toHaveCount(0);
    await expect(event).toHaveText('Remove tag “backend” from 5 tickets requested.');

    await choose('delete');
    await expect(deleteDialog).toHaveJSProperty('open', true);
    await expect(deleteDialog).toHaveAttribute('aria-label', 'Delete 5 tickets?');
    await shot('delete');
    await deleteDialog.getByRole('button', { name: 'Delete 5 tickets' }).click();
    await expect(deleteDialog).toHaveCount(0);
    await expect(event).toHaveText('Delete 5 tickets requested.');

    await choose('empty-trash');
    await expect(trashDialog).toHaveJSProperty('open', true);
    await expect(trashDialog.getByRole('alert')).toHaveCount(0);
    await shot('empty-trash');
    await trashDialog.getByRole('button', { name: 'Empty Trash' }).click();
    await expect(trashDialog).toHaveCount(0);
    await expect(event).toHaveText('Empty Trash requested for 5 tickets.');

    await choose('empty-trash-busy');
    await expect(trashDialog.getByRole('button', { name: 'Emptying…' })).toHaveJSProperty('disabled', true);
    await expect(trashDialog.getByRole('button', { name: 'Cancel' })).toHaveJSProperty('disabled', true);
    await shot('empty-trash-busy');

    await choose('empty-trash-error');
    await expect(trashDialog.getByRole('alert')).toContainText('Could not empty Trash');
    await expect(trashDialog.getByRole('button', { name: 'Empty Trash' })).toHaveJSProperty('disabled', false);
    await shot('empty-trash-error');
    await page.keyboard.press('Escape');
    await expect(trashDialog).toHaveCount(0);
    await expect(event).toHaveText('Dismissed; the selection is unchanged.');
    await expect(scenario).toHaveJSProperty('value', 'empty-trash-error');

    // Reset restores add-tag in the dialog and the live control, then another edit still applies.
    await setDemoSettingsOpen(page, true);
    await page.locator('[data-settings="bulk-ticket-dialog"] [data-action="reset-settings"]').click();
    await expect(tagDialog).toHaveJSProperty('open', true);
    await expect(tagDialog.locator('form')).toHaveAttribute('data-tag-mode', 'add');
    await expect(scenario).toHaveJSProperty('value', 'add-tag');
    await choose('delete');
    await expect(deleteDialog).toHaveJSProperty('open', true);
    await expect(tagDialog).toHaveCount(0);
  }
});

test('switches the SettingsWorkspace demo across every category, then resets (HS2-PS9BQV)', async ({ page }) => {
  const categories = [
    ['project-general', 'General'],
    ['sources', 'Ticket sources'],
    ['ai', 'AI tools'],
    ['development-strategy', 'Development workflow'],
    ['guidance', 'Project guidance'],
    ['commands', 'Commands'],
    ['lifecycle', 'Lifecycle'],
    ['terminals', 'Terminals'],
    ['permissions', 'Permissions'],
    // HS2-ZNNV92: Claim backends (HS2-VXGJTD).
    ['claim-backends', 'Claim backends'],
    ['general', 'General'],
    ['accounts', 'Accounts'],
    ['terminal-memory', 'Terminal memory'],
    ['keyboard', 'Keyboard Shortcuts'],
    // HS2-ECXFFG: the remaining navigator categories, each over its own catalog entry's fixture.
    ['orchestration', 'Orchestration'],
    ['milestones', 'Milestones'],
    ['automation', 'Automation'],
    ['groups', 'Ticket groups'],
    ['notifications', 'Notifications'],
    ['devices', 'Devices'],
    ['projects', 'Projects'],
    ['features', 'Features'],
  ] as const;
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=settings-workspace');
    const workspace = page.locator('[data-component="settings-workspace"]'),
      settings = page.locator('[data-settings="settings-workspace"]'),
      category = settings.locator('[name="workspace-category"]'),
      action = settings.locator('[name="workspace-permission-action"]'),
      delay = workspace.locator('[name="permission-automation-delay"]'),
      choose = (control: typeof category, value: string) =>
        control.evaluate((node: HTMLElement & { value: string }, next) => {
          node.value = next;
          node.dispatchEvent(new Event('change', { bubbles: true }));
        }, value),
      shot = async (name: string, ...visible: Locator[]) => {
        // The phone-width settings inspector takes the whole viewport, so check and capture the workspace
        // with the inspector closed, then reopen it.
        await setDemoSettingsOpen(page, false);
        await waitForSettledMotion(page);
        for (const locator of visible) {
          await expect(locator).toBeVisible();
          await locator.scrollIntoViewIfNeeded();
        }
        await workspace.screenshot({ path: `target/visual-captures/claude/hs2-ps9bqv-workspace-${name}-${width}.png` });
        await page.locator('[data-action="toggle-settings"]').first().click();
      };
    await expect(workspace).toHaveAttribute('data-settings-category', 'sources');
    await page.locator('[data-action="toggle-settings"]').first().click();
    await expect(category).toHaveJSProperty('value', 'sources');
    await expect(action).toHaveJSProperty('value', 'off');

    for (const [id, title] of categories) {
      await choose(category, id);
      await expect(workspace).toHaveAttribute('data-settings-category', id);
      await expect(workspace).toHaveAttribute('aria-label', `${title} Settings`);
    }
    // HS2-ECXFFG: the newly covered categories show fixture content, not an empty or loading state.
    for (const [id, text] of [
      ['milestones', 'Public Beta'],
      ['automation', 'Triage incoming bugs'],
      ['groups', 'Launch readiness'],
      ['projects', 'archive'],
    ] as const) {
      await choose(category, id);
      await expect(workspace.getByText(text).first()).toBeVisible();
    }
    for (const id of ['orchestration', 'notifications', 'devices', 'features'] as const) {
      await choose(category, id);
      await shot(id);
    }

    await choose(category, 'guidance');
    const guidanceSource = settings.locator('[name="workspace-guidance-source"]');
    await expect(workspace.getByText('Register a source to browse its rules and skills.')).toBeVisible();
    await shot('guidance-empty', workspace.locator('[name="guidance-owner"]'));
    await choose(guidanceSource, 'registered');
    await expect(workspace.locator('[data-guidance-rule="hotsheet-visual-qa"]')).toBeVisible();
    await shot('guidance-registered', workspace.locator('[data-guidance-rule="hotsheet-visual-qa"]'));

    await choose(category, 'terminals');
    await shot('terminals', workspace.getByRole('switch', { name: /global shell history/ }));
    await expect(category).toHaveJSProperty('value', 'terminals');

    await choose(category, 'permissions');
    await expect(workspace.locator('[data-permission-note="true"]')).toContainText("this project's permission popup");
    await expect(workspace.locator('[name="permission-automation-action"]')).toHaveJSProperty('value', 'off');
    await expect(delay.locator('.kui-select__trigger')).toBeDisabled();
    await shot('permissions-off', workspace.locator('[data-component="grid"]'));
    await choose(action, 'allow');
    await expect(workspace.locator('[name="permission-automation-action"]')).toHaveJSProperty('value', 'allow');
    await expect(delay.locator('.kui-select__trigger')).toBeEnabled();
    await shot('permissions-allow');

    await choose(category, 'project-general');
    await shot('project-general', workspace.getByRole('switch', { name: /Hide Verified column/ }));
    await choose(category, 'general');
    const loading = workspace.getByRole('switch', { name: 'Show loading activity' });
    const dark = workspace.getByRole('radio', { name: 'Dark', exact: true });
    await expect(workspace.locator('[data-setting-scope="browser"]')).toHaveText(['This browser', 'This browser']);
    await setDemoSettingsOpen(page, false);
    await loading.uncheck();
    await dark.check();
    await expect(dark).toBeChecked();
    await expect(loading).not.toBeChecked();
    await shot('general', loading);

    // Reset restores the sources category and Off automation in the render and both live controls.
    await setDemoSettingsOpen(page, true);
    await settings.locator('[data-action="reset-settings"]').click();
    await expect(workspace).toHaveAttribute('data-settings-category', 'sources');
    await expect(category).toHaveJSProperty('value', 'sources');
    await expect(action).toHaveJSProperty('value', 'off');
    await choose(category, 'general');
    await expect(workspace.getByRole('radio', { name: 'Auto', exact: true })).toBeChecked();
    await expect(loading).toBeChecked();
    await choose(category, 'permissions');
    await expect(workspace.locator('[name="permission-automation-action"]')).toHaveJSProperty('value', 'off');
    await expect(delay.locator('.kui-select__trigger')).toBeDisabled();
  }
});

test('shows the blocked bundled guidance demo variant at wide and phone widths', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await page.goto('/ux-demo?component=guidance-settings');
    const blocked = page
      .locator('[data-component="guidance-settings"]')
      .filter({ hasText: 'Bundled Guidance Needs Review' });
    await expect(blocked.getByText('Bundled Guidance Needs Review')).toBeVisible();
    await blocked.getByText('Bundled Guidance Needs Review').scrollIntoViewIfNeeded();
    await page.screenshot({ path: `target/visual-captures/bundled-guidance-demo-${width}.png` });
  }
});

test('keeps guidance recommendation demo variants in closed dialogs', async ({ page }) => {
  for (const width of [1280, 768, 390]) {
    await page.setViewportSize({ width, height: 1600 });
    await page.goto('/ux-demo?component=guidance-settings');
    const variants = [
      ['changed', 'Withdrawn: playbook'],
      ['accepted', 'pinned 111111111111 · accepted'],
      ['no-source', 'Register a pinned source'],
      ['unknown', 'Recommendation Status Unknown'],
    ] as const;
    for (const [state, text] of variants) {
      const review = page.locator('[data-guidance-recommendations]').filter({
        hasText: text,
        ...(state === 'changed' ? { hasNotText: 'Recommendation Status Unknown' } : {}),
      });
      await expect(review).toHaveCount(1);
      const dialog = page.locator('[data-guidance-recommendations-dialog]').filter({ has: review });
      await expect(dialog, state).toHaveAttribute('data-controlled-open', 'false');
      await expect(review, state).not.toBeVisible();
    }
  }
});

test('shows optional guidance interview consent and advice variants', async ({ page }) => {
  for (const width of [1280, 768, 390]) {
    await page.setViewportSize({ width, height: 1600 });
    await page.goto('/ux-demo?component=guidance-settings');
    const states = [
      ['preview', 'I Choose to Share This Context'],
      ['awaiting', 'AI Advisory JSON'],
      ['answered', 'Ask which framework runs in production.'],
    ] as const;
    for (const [state, text] of states) {
      const interview = page.locator('[data-guidance-interview]').filter({
        hasText: text,
        ...(state === 'answered' ? { hasNot: page.locator('textarea[name="guidance-interview-answer"]') } : {}),
      });
      await expect(interview).toHaveCount(1);
      await interview.scrollIntoViewIfNeeded();
      expect(await interview.evaluate((element) => element.scrollWidth - element.clientWidth)).toBeLessThanOrEqual(1);
      await interview.screenshot({ path: `target/visual-captures/hs2-ygv9rn-demo-${state}-${width}.png` });
    }
    await expect(page.getByText('Local interview status is unavailable.')).toBeVisible();
  }
});

test('keeps source-update dialog specimens closed until the toolbar action opens one', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await page.goto('/ux-demo?component=guidance-settings');
    const variants = [
      [
        'reviewed',
        page.locator('[data-component="guidance-settings"]').filter({ has: page.locator('[data-guidance-review]') }),
      ],
      [
        'current',
        page.locator('[data-component="guidance-settings"]').filter({ hasText: 'playbook: source is current' }),
      ],
      ['stale', page.locator('[data-component="guidance-settings"]').filter({ hasText: 'Source Check Failed' })],
    ] as const;
    for (const [state, variant] of variants) {
      const dialog = variant.locator('[data-guidance-updates-dialog]');
      await expect(dialog, state).toHaveAttribute('data-controlled-open', 'false');
      await expect(dialog, state).not.toBeVisible();
    }
  }
});

test('shows standalone Rulesync current, outdated, unlocked, and unknown states', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await page.goto('/ux-demo?component=guidance-settings');
    const titles = {
      current: 'Rulesync Lock Is Current',
      outdated: 'Rulesync Lock Has Updates',
      unlocked: 'Rulesync Sources Need A Lock',
      unknown: 'Rulesync Lock Status Is Unknown',
    };
    for (const [state, title] of Object.entries(titles)) {
      const variant = page.locator('[data-component="guidance-settings"]').filter({ hasText: title });
      await expect(variant.locator('[data-rulesync-update-status]')).toBeVisible();
      await expect(variant).toContainText('Rulesync 38.0.0');
      await variant
        .locator('[data-rulesync-update-status]')
        .screenshot({ path: `target/visual-captures/rulesync-${state}-demo-${width}.png` });
    }
  }
});

test('opens the TicketReader dialog when its entry is chosen from the catalog sidebar (HS2-G2XKEH)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=choice-card');
  await page.locator('[data-item-id="ticket-reader"]').first().click();
  await expect(page).toHaveURL('/ux-demo?component=ticket-reader');
  const reader = page.getByRole('dialog', { name: 'Read and edit HS2-H892P1' });
  await expect(reader).toBeVisible();
  await expect(reader).toHaveJSProperty('open', true);
});

test('shows a linked reader overlap as the conflict card beneath its field in the TicketReader demo (HS2-JT2AFG)', async ({
  page,
}) => {
  const reader = page.locator('[data-component="ticket-reader"]'),
    card = reader.locator('.ticket-info-panel [data-component="ticket-field-conflict"]'),
    details = reader.locator('.ticket-info-panel__details-surface').first();
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    // The plain demo link has no conflict.
    await page.goto('/ux-demo?component=ticket-reader');
    await expect(reader).toBeVisible();
    await expect(card).toHaveCount(0);
    // Details: the linked reader (2 of 2) shows the card beneath Details; Use Theirs settles it.
    await page.goto('/ux-demo?component=ticket-reader&field-conflict=details');
    await expect(card).toHaveAttribute('data-conflict-field', 'details');
    await expect(reader).toContainText('Reader 2 of 2');
    const detailsBox = await details.boundingBox(),
      cardBox = await card.boundingBox();
    expect(cardBox!.y).toBeGreaterThan(detailsBox!.y);
    await card.getByRole('button', { name: 'Use Theirs' }).click();
    await expect(card).toHaveCount(0);
    // Note: the card sits beneath that note; Apply Merged Value settles it.
    await page.goto('/ux-demo?component=ticket-reader&field-conflict=note');
    await expect(card).toHaveAttribute('data-conflict-field', 'note:reader-note');
    await card.getByRole('button', { name: 'Apply Merged Value' }).click();
    await expect(card).toHaveCount(0);
  }
});

test('closes the TicketReader modal when leaving its demo', async ({ page }) => {
  await page.goto('/ux-demo?component=ticket-reader');
  const reader = page.getByRole('dialog', { name: 'Read and edit HS2-H892P1' });
  await expect(reader).toBeVisible();
  await expect(reader).toHaveJSProperty('open', true);
  await reader.getByRole('button', { name: 'Close Ticket Reader' }).click();
  await expect(page).toHaveURL('/ux-demo?component=ticket-info-panel');
  await expect(reader).toHaveCount(0);
});

test('exposes every MarkdownPreview and AIContentLabel presentation variant', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=markdown-preview');
    const variant = (label: string) =>
      page.getByRole('region', { name: label }).locator('[data-component="markdown-preview"]');
    // HS2-HYGBAQ added the format="plain" (blocked reason) variant.
    await expect(page.locator('[data-catalog-example] [data-component="markdown-preview"]')).toHaveCount(11);
    // Plain format keeps the text literal and linkifies ticket references only.
    await expect(variant('format="plain" (blocked reason)').locator('a').first()).toBeVisible();
    const style = (label: string, selector: string, property: string) =>
      variant(label)
        .locator(selector)
        .first()
        .evaluate((node, name) => getComputedStyle(node).getPropertyValue(name), property);
    const surfaceColor = (label: string) =>
      variant(label).evaluate((node) => getComputedStyle(node.parentElement!).color);
    // Tone: inherit takes the container color but keeps links; inverse carries the container color into links.
    expect(await style('tone="inherit"', ':scope', 'color')).toBe(await surfaceColor('tone="inherit"'));
    expect(await style('tone="inherit"', 'a', 'color')).not.toBe(await surfaceColor('tone="inherit"'));
    expect(await style('tone="inverse"', 'a', 'color')).toBe(await surfaceColor('tone="inverse"'));
    expect(await style('tone="inverse"', 'a', 'text-decoration-color')).toBe(await surfaceColor('tone="inverse"'));
    // Size: small is the 12px secondary scale; inherit takes the container font.
    expect(await style('size="small"', ':scope', 'font-size')).toBe('12px');
    expect(await style('size="inherit"', ':scope', 'font-size')).toBe(
      await variant('size="inherit"').evaluate((node) => getComputedStyle(node.parentElement!).fontSize),
    );
    // Density: block rhythm is 16px by default, 4px compact, 0 flush.
    expect(await style('Default', 'ul', 'margin-top')).toBe('16px');
    expect(await style('density="compact"', 'ul', 'margin-top')).toBe('4px');
    expect(await style('density="flush"', 'ul', 'margin-top')).toBe('0px');
    // Media: the thumbnail crops attachment images into a bounded box.
    const thumbnail = await variant('media="thumbnail"').locator('.markdown-preview__attachment-image').boundingBox(),
      full = await variant('media="full"').locator('.markdown-preview__attachment-image').boundingBox();
    expect(thumbnail!.width).toBeLessThanOrEqual(192);
    expect(thumbnail!.height).toBeLessThanOrEqual(112);
    expect(full!.width).toBeGreaterThan(thumbnail!.width);
    await expect(
      page.locator('[data-catalog-example] [data-component="markdown-preview"].markdown-preview--empty'),
    ).toHaveText('Nothing to preview.');
  }
  await page.goto('/ux-demo?component=ai-content-label');
  const labels = page.locator('[data-component="ai-content-label"]');
  await expect(labels).toHaveCount(4);
  const inherit = page.locator('[data-component="ai-content-label"][data-tone="inherit"]');
  const attributionColor = (node: Element) =>
    getComputedStyle(node.querySelector('.ai-content-label__attribution')!).color;
  expect(await inherit.evaluate(attributionColor)).toBe(
    await inherit.evaluate((node) => getComputedStyle(node.parentElement!).color),
  );
  expect(await labels.first().evaluate(attributionColor)).not.toBe(await inherit.evaluate(attributionColor));
  await expect(labels.nth(1)).toHaveAccessibleName('AI-generated; may contain errors');
  await expect(labels.nth(2).getByRole('button', { name: /^Helpful\b/ })).toBeVisible();
});

/** WCAG contrast of a code chip's text against its fill composited over the opaque container behind it. */
async function codeChipContrast(code: Locator) {
  return code.evaluate((node) => {
    const parse = (value: string) => {
      const numbers = (value.match(/[\d.]+/g) ?? []).map(Number);
      // `color(srgb r g b / a)` uses 0-1 channels; `rgb()`/`rgba()` use 0-255.
      const scale = value.startsWith('color(') ? 1 : 255;
      return {
        rgb: numbers.slice(0, 3).map((channel) => channel / scale),
        alpha: numbers.length > 3 ? numbers[3] : 1,
      };
    };
    let container = node.parentElement!;
    while (parse(getComputedStyle(container).backgroundColor).alpha! < 1) container = container.parentElement!;
    const base = parse(getComputedStyle(container).backgroundColor).rgb,
      chip = parse(getComputedStyle(node).backgroundColor),
      text = parse(getComputedStyle(node).color).rgb,
      fill = base.map((channel, index) => chip.rgb[index]! * chip.alpha! + channel * (1 - chip.alpha!)),
      luminance = (rgb: number[]) => {
        const [r, g, b] = rgb.map((channel) =>
          channel <= 0.03928 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4,
        );
        return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
      },
      [light, dark] = [luminance(text), luminance(fill)].sort((a, b) => b - a);
    return (light! + 0.05) / (dark! + 0.05);
  });
}

test('keeps inverse inline code legible on the brand fill in the demo and the AI user bubble (HS2-WS438X)', async ({
  page,
}) => {
  for (const colorScheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme });
    for (const width of [1280, 390]) {
      await page.setViewportSize({ width, height: 900 });
      await page.goto('/ux-demo?component=markdown-preview');
      const variant = (label: string) =>
        page.getByRole('region', { name: label }).locator('[data-component="markdown-preview"]');
      const inverseCode = variant('tone="inverse"').locator('code').first();
      await expect(inverseCode).toHaveText('code');
      // The chip takes the container's text color and reads at AA contrast on its own fill.
      expect(await inverseCode.evaluate((node) => getComputedStyle(node).color)).toBe(
        await variant('tone="inverse"').evaluate((node) => getComputedStyle(node.parentElement!).color),
      );
      expect(await codeChipContrast(inverseCode)).toBeGreaterThanOrEqual(4.5);
      // The default tone keeps its neutral chip.
      expect(await codeChipContrast(variant('Default').locator('code').first())).toBeGreaterThanOrEqual(4.5);

      await page.goto('/ux-demo?component=ai-conversation');
      const userCode = page.locator('[data-component="markdown-preview"][data-tone="inverse"] code').first();
      await expect(userCode).toHaveText('api.ts');
      expect(await codeChipContrast(userCode)).toBeGreaterThanOrEqual(4.5);
    }
  }
});

test('keeps feedback Markdown list spacing compact', async ({ page }) => {
  await page.goto('/ux-demo?component=note-card');
  const feedbackNote = page.locator('[data-component="note-card"][data-note-id="feedback"]');
  const feedbackItems = feedbackNote.locator('li');
  await expect(feedbackItems).toHaveCount(3);
  const itemGaps = await feedbackItems.evaluateAll((items) =>
    items
      .slice(1)
      .map((item, index) => item.getBoundingClientRect().top - items[index]!.getBoundingClientRect().bottom),
  );
  expect(Math.max(...itemGaps)).toBeLessThanOrEqual(8);
  await feedbackNote.screenshot({ path: 'target/visual-captures/hs2-8dd2dg-feedback-list-spacing.png' });
});

test('spaces paragraphs and de-emphasizes email-style quoted Markdown at wide and narrow sizes', async ({ page }) => {
  await page.goto('/ux-demo?component=markdown-editor');
  const preview = page.locator('[data-component="markdown-preview"]'),
    quote = preview.locator('blockquote'),
    body = preview.locator(':scope > p').first();
  await expect(quote).toBeVisible();
  const typography = await Promise.all(
    [quote, body].map((locator) =>
      locator.evaluate((node) => ({
        fontSize: parseFloat(getComputedStyle(node).fontSize),
        lineHeight: parseFloat(getComputedStyle(node).lineHeight),
        marginLeft: getComputedStyle(node).marginLeft,
      })),
    ),
  );
  expect(typography[0]?.fontSize).toBeLessThan(defined(typography[1]).fontSize);
  expect(typography[0]?.lineHeight).toBeLessThan(defined(typography[1]).lineHeight);
  expect(typography[0]?.marginLeft).toBe('0px');
  await expect(body).toHaveCSS('margin-top', '16px');
  await expect(body).toHaveCSS('margin-bottom', '16px');
  await expect(quote).toHaveCSS('padding', '4px 0px 4px 8px');
  await preview.screenshot({ path: 'target/visual-captures/hs2-9acety-quoted-content-wide.png' });
  await page.setViewportSize({ width: 390, height: 844 });
  await quote.scrollIntoViewIfNeeded();
  await preview.screenshot({ path: 'target/visual-captures/hs2-9acety-quoted-content-narrow.png' });
});

test('renders Kerf ticket summaries at desktop and phone widths', async ({ page }, testInfo) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=ticket-list');
    const list = page.getByRole('listbox', { name: 'Example ticket list' });
    const row = list.locator('[data-component="summary-row"]').first();
    await expect(row).toHaveAttribute('role', 'option');
    await expect(row).toHaveAttribute('draggable', 'true');
    await expect(row).toHaveAttribute('data-rail', 'pop');
    await row.click();
    await expect(row).toHaveAttribute('aria-selected', 'true');
    await row.screenshot({ path: testInfo.outputPath(`summary-row-list-${width}.png`) });

    await page.goto('/ux-demo?component=ticket-board');
    const board = page.getByRole('group', { name: 'Example status board' });
    const card = board.locator('[data-component="summary-row"]').first();
    await expect(card).toHaveAttribute('data-presentation', 'card');
    await expect(card).toHaveAttribute('draggable', 'true');
    await card.scrollIntoViewIfNeeded();
    await card.screenshot({ path: testInfo.outputPath(`summary-row-card-${width}.png`) });
  }
});

test('uses the identical responsive TicketRow in list and board compositions', async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto('/ux-demo?component=ticket-list');
  const list = page.getByRole('listbox', { name: 'Example ticket list' });
  const listRows = list.locator('[data-component="summary-row"]');
  await expect(listRows).toHaveCount(20);
  const emptyExamples = page.locator('[data-catalog-example-stack], .kui-workbench__main').first();
  await expect(emptyExamples.getByText('No tickets yet')).toBeVisible();
  await expect(emptyExamples.getByText('No tickets in Backlog')).toBeVisible();
  await expect(emptyExamples.getByText('No tickets match “parser”')).toBeVisible();
  // The rows round the section's edges themselves; the list surface matches their radius so no square
  // corner shows behind them (HS2-3239MS) but never clips its rows (HS2-5G16WK).
  await expect(list.locator('..')).toHaveCSS('border-radius', '10.4px');
  await expect(list.locator('..')).toHaveCSS('overflow', 'visible');
  const listRow = listRows.first();
  await expect(listRow).toHaveAttribute('data-presentation', 'row');
  const listIdentity = listRow.locator('.kui-summary-row__title');
  const listTitleMetrics = await listIdentity.evaluate((node) => {
    const style = getComputedStyle(node);
    // The clamp box's ring-room padding is outside the line budget (KF-ETTYMK, HS2-GAJSX9).
    const padding = Number.parseFloat(style.paddingTop) + Number.parseFloat(style.paddingBottom);
    return { lineHeight: Number.parseFloat(style.lineHeight), maxHeight: Number.parseFloat(style.maxHeight) - padding };
  });
  expect(listTitleMetrics.maxHeight / listTitleMetrics.lineHeight).toBeCloseTo(2, 1);
  const listWidth = await listRow.evaluate((node) => node.getBoundingClientRect().width);
  expect(listWidth).toBeGreaterThan(600);
  const [listBox, listHostBox] = await Promise.all([list.boundingBox(), list.locator('xpath=..').boundingBox()]);
  expect(listBox).not.toBeNull();
  expect(listHostBox).not.toBeNull();
  expect(listBox!.width).toBeCloseTo(listHostBox!.width, 0);
  await expect(listRows.first()).toHaveCSS('border-radius', '10.4px 10.4px 0px 0px');
  await expect(listRows.nth(1)).toHaveCSS('border-radius', '0px');
  await expect(listRows.last()).toHaveCSS('border-radius', '0px 0px 10.4px 10.4px');
  await list.evaluate((node) => {
    (node.parentElement as HTMLElement).style.width = '320px';
  });
  await expect(listRows.first()).toHaveCSS('border-radius', '10.4px 10.4px 0px 0px');
  await expect(listRows.nth(1)).toHaveCSS('border-radius', '0px');
  await expect(listRows.last()).toHaveCSS('border-radius', '0px 0px 10.4px 10.4px');
  await list.screenshot({ path: 'target/visual-captures/hs2-y4de25-narrow-list-edge-rounding.png' });
  await list.evaluate((node) => {
    (node.parentElement as HTMLElement).style.width = '';
  });
  await expect(listRow).toHaveCSS('box-shadow', 'none');
  await listRow.click();
  await expect(listRow).toHaveAttribute('data-selected', 'true');
  await expect(page.getByText('1 ticket selected', { exact: true })).toBeVisible();
  await listRows.nth(1).click({ modifiers: ['Meta'] });
  await expect(listRows.nth(0)).toHaveAttribute('data-selected', 'true');
  await expect(listRows.nth(1)).toHaveAttribute('data-selected', 'true');
  await expect(page.getByText('2 tickets selected', { exact: true })).toBeVisible();
  await listRows.nth(3).click({ modifiers: ['Shift'] });
  await expect(listRows.nth(1)).toHaveAttribute('data-selected', 'true');
  await expect(listRows.nth(2)).toHaveAttribute('data-selected', 'true');
  await expect(listRows.nth(3)).toHaveAttribute('data-selected', 'true');
  await expect(listRows.nth(0)).not.toHaveAttribute('data-selected', 'true');
  const listStar = listRow.locator('[data-action="toggle-row-up-next"]');
  await listStar.click();
  await expect(listStar).not.toHaveClass(/active/);
  await expect(page.getByText('HS2-R76MMW removed from Up Next', { exact: true })).toBeVisible();

  await page.locator('.kui-workbench__rail--left [data-item-id="ticket-board"]').click();
  await expect(page).toHaveURL('/ux-demo?component=ticket-board');
  const board = page.getByRole('group', { name: 'Example status board' });
  await expect(board.locator('.ticket-board-column')).toHaveCount(3);
  const emptyBoard = page.getByRole('group', { name: 'Empty Search board' });
  await expect(emptyBoard.locator('[data-component="empty-state"]')).toHaveCount(1);
  await expect(emptyBoard.getByText('No tickets match “parser”')).toBeVisible();
  expect(
    await board
      .locator('.ticket-board-column__header')
      .evaluateAll((headers) => headers.map((header) => header.getBoundingClientRect().height)),
  ).toEqual([32, 32, 32]);
  await expect(board.locator('.ticket-board-column').first()).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
  await expect(board.locator('.ticket-board-column').first()).toHaveCSS('padding', '0px');
  await expect(board.locator('.ticket-board-column__tickets').first()).toHaveCSS('padding', '0px 8px 16px');
  await expect(board.locator('[data-component="column-track"]')).toHaveCSS('padding', '0px 8px');
  await expect(board.locator('.kui-column-track__columns')).toHaveCSS('display', 'grid');
  await expect(board).toHaveCSS('border-top-width', '0px');
  await expect(board).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
  await expect(board.getByLabel('6 tickets')).toHaveCount(1);
  await expect(board.getByLabel('7 tickets')).toHaveCount(2);
  const boardRows = board.locator('[data-component="summary-row"]');
  await expect(boardRows).toHaveCount(20);
  const scrollRegions = board.locator('.ticket-board-column__tickets');
  await expect(scrollRegions).toHaveCount(3);
  const initialScroll = await scrollRegions.evaluateAll((regions) =>
    regions.map((region) => ({
      clientHeight: region.clientHeight,
      scrollHeight: region.scrollHeight,
      scrollTop: region.scrollTop,
    })),
  );
  expect(initialScroll.every((region) => region.scrollHeight > region.clientHeight)).toBe(true);
  const firstHeaderTop = await board
    .locator('.ticket-board-column__header')
    .first()
    .evaluate((node) => node.getBoundingClientRect().top);
  await scrollRegions.first().evaluate((node) => {
    node.scrollTop = 180;
    node.dispatchEvent(new Event('scroll'));
  });
  await expect.poll(() => scrollRegions.first().evaluate((node) => node.scrollTop)).toBeGreaterThan(0);
  expect(await scrollRegions.nth(1).evaluate((node) => node.scrollTop)).toBe(0);
  expect(
    await board
      .locator('.ticket-board-column__header')
      .first()
      .evaluate((node) => node.getBoundingClientRect().top),
  ).toBeCloseTo(firstHeaderTop, 0);
  const narrowRow = boardRows.first();
  await expect(narrowRow).toHaveAttribute('data-presentation', 'card');
  const inlineCategory = narrowRow.locator('.ticket-list-row__category');
  const inlineCategorySize = await inlineCategory.evaluate((node) => ({
    width: node.getBoundingClientRect().width,
    height: node.getBoundingClientRect().height,
  }));
  expect(inlineCategorySize.width).toBeCloseTo(17.6, 1);
  expect(inlineCategorySize.height).toBeCloseTo(17.6, 1);
  const inlineOrder = await narrowRow
    .locator('.ticket-list-row__identity')
    .evaluate((node) => [...node.children].map((child) => child.className));
  expect(inlineOrder[0]).toContain('ticket-list-row__identifier');
  const identifierOrder = await narrowRow
    .locator('.ticket-list-row__identifier')
    .evaluate((node) => [...node.children].map((child) => child.className));
  expect(identifierOrder[0]).toContain('ticket-list-row__category');
  expect(identifierOrder.at(-1)).toContain('ticket-list-row__slug');
  const sourcePosition = identifierOrder.findIndex((name) => name.includes('ticket-list-row__source'));
  if (sourcePosition >= 0) expect(sourcePosition).toBe(1);
  const [categoryBox, slugBox] = await Promise.all([
    inlineCategory.boundingBox(),
    narrowRow.locator('.ticket-list-row__slug').boundingBox(),
  ]);
  expect(categoryBox).not.toBeNull();
  expect(slugBox).not.toBeNull();
  expect(Math.abs(categoryBox!.y + categoryBox!.height / 2 - (slugBox!.y + slugBox!.height / 2))).toBeLessThanOrEqual(
    1.5,
  );
  const columnIdentity = narrowRow.locator('.kui-summary-row__title');
  const columnTitleMetrics = await columnIdentity.evaluate((node) => {
    const style = getComputedStyle(node);
    // The clamp box's ring-room padding is outside the line budget (KF-ETTYMK, HS2-GAJSX9).
    const padding = Number.parseFloat(style.paddingTop) + Number.parseFloat(style.paddingBottom);
    return { lineHeight: Number.parseFloat(style.lineHeight), maxHeight: Number.parseFloat(style.maxHeight) - padding };
  });
  expect(columnTitleMetrics.maxHeight / columnTitleMetrics.lineHeight).toBeCloseTo(4, 1);
  const longColumnRow = board.locator('[data-ticket-slug="HS2-SG1BKJ"]');
  const longColumnTitle = longColumnRow.locator('.ticket-list-row__identity .ticket-list-row__title');
  await longColumnRow.scrollIntoViewIfNeeded();
  // The long title wraps inside the column's four-line clamp; the exact count follows the catalog stage width.
  const longColumnLines = await longColumnTitle.evaluate((node) => node.getClientRects().length);
  expect(longColumnLines).toBeGreaterThanOrEqual(2);
  expect(longColumnLines).toBeLessThanOrEqual(4);
  await longColumnRow.screenshot({ path: 'target/visual-captures/hs2-0tfhhs-four-line-column-title-wide.png' });
  const boardWidth = await narrowRow.evaluate((node) => node.getBoundingClientRect().width);
  expect(boardWidth).toBeLessThan(listWidth);
  await expect(narrowRow).toHaveCSS('border-radius', '10.4px');
  await expect(narrowRow).toHaveCSS('box-shadow', 'none');
  await expect(page.locator('[data-component="ticket-card"]')).toHaveCount(0);
  await board.getByRole('button', { name: 'Select all Backlog tickets' }).click();
  await expect(board.locator('[data-column-id="backlog"] [data-selected="true"]')).toHaveCount(6);
  await page.screenshot({ path: 'target/visual-captures/hs2-x91ssp-column-select-wide.png', fullPage: true });
  await page.screenshot({ path: 'target/visual-captures/hs2-xrnsv0-column-header-wide.png', fullPage: true });
  await page.screenshot({ path: 'target/visual-captures/hs2-4gk04w-column-row-wide.png', fullPage: true });
  await page.setViewportSize({ width: 760, height: 900 });
  expect(
    await board
      .locator('.ticket-board-column__header')
      .evaluateAll((headers) => headers.map((header) => header.getBoundingClientRect().height)),
  ).toEqual([32, 32, 32]);
  await page.screenshot({ path: 'target/visual-captures/hs2-xrnsv0-column-header-narrow.png', fullPage: true });
  await page.screenshot({ path: 'target/visual-captures/hs2-4gk04w-column-row-narrow.png', fullPage: true });
  await page.setViewportSize({ width: 1600, height: 900 });
  await narrowRow.focus();
  await page.keyboard.press('Meta+A');
  await expect(board.locator('[data-selected="true"]')).toHaveCount(20);
  await page.keyboard.press('Enter');
  await expect(board.locator('[data-selected="true"]')).toHaveCount(1);
  await expect(narrowRow).toHaveAttribute('data-selected', 'true');
  // Right-click an Up-Next-eligible (started) row: the context menu only offers
  // "Toggle Up Next" for not_started/started tickets, so a backlog row (boardRows.first())
  // correctly hides it — this must exercise an eligible row (HS2-AFB17W).
  const eligibleRow = board.locator('[data-ticket-slug="HS2-R76MMW"]');
  await expect(eligibleRow).toHaveAttribute('data-status', 'started');
  await eligibleRow.click({ button: 'right' });
  const menu = page.locator('[data-context-menu="ticket"]');
  await expect(menu.getByRole('menu').first()).toBeVisible();
  await menu.getByText('Toggle Up Next', { exact: true }).click();
  await expect(
    page.locator('[data-demo-event]').filter({ hasText: /Toggle Up Next selected for HS2-R76MMW/ }),
  ).toBeVisible();
  await page.goto('/ux-demo?component=ticket-board-column');
  const columnDemo = page.locator('[data-component="ticket-board-column"]');
  expect((await columnDemo.first().boundingBox())!.width).toBeGreaterThanOrEqual(250);
  await expect(columnDemo).toHaveCount(2); // HS2-MSQQVP added the Heading and Trailing Items specimen
  await expect(columnDemo.first().getByLabel('7 tickets')).toBeVisible();
  await expect(columnDemo.first().locator('.ticket-board-column__tickets')).toHaveCSS('overflow-y', 'auto');
});

test('omits status sorting from column view and restores it in list view', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/ux-demo?component=workspace-header');
  const header = page.locator('.workspace-header');
  const sortSelect = header.locator('[data-workspace-sort-menu]'),
    sortTrigger = sortSelect.locator('.kui-popup-menu__trigger');
  await expect(sortSelect.locator('[data-workspace-sort="status"]')).toHaveCount(1);
  await header.getByRole('button', { name: 'Columns View' }).click();
  await expect(sortSelect.locator('[data-workspace-sort="status"]')).toHaveCount(0);
  await sortTrigger.click();
  await expect(sortTrigger).toHaveAttribute('aria-expanded', 'true');
  await page.screenshot({ path: 'target/visual-captures/hs2-nydfqf-column-sort-options.png', fullPage: true });
});

test('keeps the opened inline search on the wide header row (HS2-NZK4KA)', async ({ page }) => {
  for (const width of [1440, 1100]) {
    await page.setViewportSize({ width, height: 800 });
    await page.goto('/ux-demo?component=workspace-header');
    const header = page.locator('.workspace-header'),
      search = header.locator('.ticket-search-field');
    await expect(search).toHaveAttribute('data-sizing', 'content');
    await header.getByRole('button', { name: 'Search tickets' }).click();
    await expect(search).toHaveAttribute('data-expanded', 'true');
    await expect(header.getByRole('searchbox', { name: 'Search tickets' })).toBeVisible();
    expect(Math.round(await header.evaluate((node) => node.getBoundingClientRect().height))).toBe(60);
  }
});

test('keeps expanded workspace search inline with More at narrow widths (HS2-NZK4KA)', async ({ page }) => {
  for (const width of [1280, 760, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await page.goto('/ux-demo?component=workspace-header');
    const header = page.locator('.workspace-header');
    await header.getByRole('button', { name: 'Search tickets' }).click();
    const search = header.getByRole('searchbox', { name: 'Search tickets' });
    await expect(search).toBeVisible();
    const geometry = await header.evaluate((node) => {
      const toolbar = node.getBoundingClientRect(),
        field = node.querySelector('.ticket-search-field')!.getBoundingClientRect();
      return {
        height: toolbar.height,
        fieldTop: field.top,
        toolbarTop: toolbar.top,
        fieldRight: field.right,
        toolbarRight: toolbar.right,
      };
    });
    expect(geometry.height, `viewport ${width}px`).toBeLessThan(80);
    expect(geometry.fieldTop - geometry.toolbarTop).toBeLessThan(20);
    expect(geometry.fieldRight).toBeLessThanOrEqual(geometry.toolbarRight + 1);
    await expect
      .poll(() =>
        header.evaluate((node) => {
          const group = node.querySelector('.ticket-search-field')!.getBoundingClientRect(),
            field = node.querySelector('.ticket-search-field .kui-search-field')!.getBoundingClientRect();
          return Math.abs(group.width - field.width);
        }),
      )
      .toBeLessThanOrEqual(4);
    await page.screenshot({ path: `target/visual-captures/hs2-nzk4ka-search-${width}.png`, fullPage: true });
    if (width === 390) {
      await expect(header.locator('.workspace-header__identity')).toBeHidden();
      await expect(header.locator('.view-mode-switcher')).toBeHidden();
      await expect(header.locator('.workspace-header__sort-group')).toBeHidden();
      await expect(header.locator('.workspace-header__utility-group')).toBeHidden();
      await header.getByRole('button', { name: 'More Workspace Controls' }).click();
      await expect(header.locator('[data-workspace-overflow] > .kui-popup-menu__trigger')).toHaveAttribute(
        'aria-expanded',
        'true',
      );
      await expect(page.locator('[data-workspace-overflow-action="toggle-selected-up-next"]')).toBeVisible();
      await page.screenshot({ path: 'target/visual-captures/hs2-nzk4ka-search-more-390.png', fullPage: true });
    }
  }
});

test('fits open search around the rendered project name and fills the remaining row (HS2-NZK4KA)', async ({ page }) => {
  await page.setViewportSize({ width: 1100, height: 800 });
  await page.goto('/ux-demo?component=workspace-header');
  const header = page.locator('.workspace-header');
  await header.getByRole('button', { name: 'Search tickets' }).click();
  await expect(header.locator('.view-mode-switcher')).toBeVisible();
  await expect(header.locator('.workspace-header__sort-group')).toBeVisible();
  await expect(header.locator('.workspace-header__utility-group')).toBeVisible();
  await expect(header.getByRole('button', { name: 'More Workspace Controls' })).toBeHidden();
  await expect
    .poll(() => header.locator('.ticket-search-field').evaluate((node) => node.getBoundingClientRect().width))
    .toBeGreaterThan(280);
  await expect
    .poll(() =>
      header.evaluate((node) => {
        const search = node.querySelector('.ticket-search-field')!.getBoundingClientRect();
        return node.getBoundingClientRect().right - search.right;
      }),
    )
    .toBeLessThan(20);
  await header.screenshot({ animations: 'disabled' });
  const emptySearchWidth = await header
    .locator('.ticket-search-field')
    .evaluate((node) => node.getBoundingClientRect().width);
  await header.getByRole('searchbox', { name: 'Search tickets' }).fill('sample query');
  await header.screenshot({ animations: 'disabled' });
  await expect
    .poll(() => header.locator('.ticket-search-field').evaluate((node) => node.getBoundingClientRect().width))
    .toBeGreaterThan(emptySearchWidth - 2);
  await header.getByRole('searchbox', { name: 'Search tickets' }).fill('');
  await header.screenshot({ animations: 'disabled' });
  await expect
    .poll(() => header.locator('.ticket-search-field').evaluate((node) => node.getBoundingClientRect().width))
    .toBeGreaterThan(emptySearchWidth - 2);
  await header.locator('.workspace-header__identity .kui-toolbar-text__text').evaluate((node) => {
    node.textContent = 'A substantially longer project name for this workspace';
  });
  await expect(header.locator('.workspace-header__identity')).toBeVisible();
  await expect(header.locator('.workspace-header__utility-group')).toBeHidden();
  await expect(header.getByRole('button', { name: 'More Workspace Controls' })).toBeVisible();
  await expect(header.getByRole('searchbox', { name: 'Search tickets' })).toBeVisible();
  await header.locator('.workspace-header__identity .kui-toolbar-text__text').evaluate((node) => {
    node.textContent = 'Hot Sheet 2';
  });
  await expect(header.locator('.workspace-header__utility-group')).toBeVisible();
  await expect(header.getByRole('button', { name: 'More Workspace Controls' })).toBeHidden();
});

test('draws the workspace sort focus ring as a true pill (HS2-M1DF1D)', async ({ page, browserName }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/ux-demo?component=workspace-header');
  const header = page.locator('.workspace-header');
  const sort = header.locator('[data-workspace-sort-menu] .kui-popup-menu__trigger');
  const group = header.locator('.workspace-header__sort-group');
  await header.getByRole('button', { name: 'Settings View' }).focus();
  // HS2-CQ8K0A: macOS WebKit tabs to buttons with Alt+Tab (HS2-PS318D).
  await page.keyboard.press(focusTabKey(browserName));
  await expect(sort).toBeFocused();
  const geometry = await group.evaluate((node) => {
    const style = getComputedStyle(node),
      box = node.getBoundingClientRect(),
      // HS2-BV9PCH: the PopupMenu trigger hands its ring to the group (KF-MV6ZJN).
      combobox = node.querySelector<HTMLElement>('[data-workspace-sort-menu] .kui-popup-menu__trigger')!,
      comboboxStyle = getComputedStyle(combobox);
    return {
      width: box.width,
      height: box.height,
      radius: style.borderRadius,
      outlineStyle: style.outlineStyle,
      outlineWidth: style.outlineWidth,
      outlineOffset: style.outlineOffset,
      comboboxOutlineStyle: comboboxStyle.outlineStyle,
    };
  });
  // The icon-only sort group (HS2-06GDW3) is as wide as it is tall, so a true pill is a circle:
  // the ring must follow the fully rounded group (Kerf's pill radius is half the 44px height,
  // HS2-4ZA33S) rather than a rectangle.
  expect(geometry.width).toBeGreaterThanOrEqual(geometry.height);
  expect(Number.parseFloat(geometry.radius)).toBeGreaterThanOrEqual(geometry.height / 2);
  expect(geometry).toMatchObject({
    outlineStyle: 'solid',
    outlineWidth: '3px',
    outlineOffset: '1px',
    comboboxOutlineStyle: 'none',
  });
  // Kerf's group-owned ring steps aside while the menu is open: the popup shows focus instead.
  await page.keyboard.press('Enter');
  await expect(sort).toHaveAttribute('aria-expanded', 'true');
  await expect(header.locator('[data-workspace-sort-menu] [role="menuitemradio"]').first()).toBeFocused();
  expect(await group.evaluate((node) => getComputedStyle(node).outlineStyle)).toBe('none');
  await page.keyboard.press('Escape');
  await expect(sort).toHaveAttribute('aria-expanded', 'false');
  // Escape returns focus to the trigger, and the single group pill comes back.
  await expect(sort).toBeFocused();
  expect(await group.evaluate((node) => getComputedStyle(node).outlineStyle)).toBe('solid');
  expect(await sort.evaluate((node) => getComputedStyle(node).outlineStyle)).toBe('none');
  const box = (await group.boundingBox())!,
    x = Math.max(0, box.x - 12),
    y = Math.max(0, box.y - 12);
  await page.screenshot({
    path: test.info().outputPath('hs2-m1df1d-pill-focus-ring-wide.png'),
    clip: { x, y, width: Math.min(360, 1280 - x), height: Math.min(360, 800 - y) },
  });
  await page.setViewportSize({ width: 390, height: 800 });
  await expect(sort).toBeHidden();
  await header.getByRole('button', { name: 'More Workspace Controls' }).click();
  await expect(page.locator('[data-workspace-overflow-action="set-workspace-sort"]')).toHaveCount(4);
  await expect
    .poll(() =>
      page
        .locator('[data-workspace-overflow-action="set-workspace-sort"]')
        .first()
        .evaluate(
          (node) =>
            node
              .closest('.kui-popup-menu__menu')!
              .getAnimations()
              .filter((animation) => animation.playState === 'running').length,
        ),
    )
    .toBe(0);
  await page.screenshot({ path: test.info().outputPath('hs2-w62c47-mobile-sort-menu-390.png') });
});

test('switches workspace header groups at Kerf toolbar width thresholds (HS2-BBG8ZC)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/ux-demo?component=workspace-header');
  const toolbar = page.locator('.workspace-header.kui-toolbar'),
    identity = toolbar.locator('.workspace-header__identity'),
    view = toolbar.locator('.view-mode-switcher'),
    sort = toolbar.locator('.workspace-header__sort-group'),
    utility = toolbar.locator('.workspace-header__utility-group'),
    overflow = toolbar.locator('.workspace-header__overflow-group');
  // The connected demo can rerender its toolbar while live data refreshes. Keep the test width
  // in the document stylesheet so a replacement toolbar receives the same measured width.
  const widthStyle = await page.addStyleTag({ content: '.workspace-header.kui-toolbar { width: 1280px !important; }' });
  const setWidth = async (width: number) => {
    await widthStyle.evaluate((node, next) => {
      node.textContent = `.workspace-header.kui-toolbar { width: ${next}px !important; }`;
    }, width);
    await expect(toolbar).toHaveCSS('width', `${width}px`);
  };

  await expect(utility).toBeVisible();
  await expect(overflow).toBeHidden();
  await setWidth(479);
  await expect(utility).toBeHidden();
  await expect(overflow).toBeVisible();
  await expect(sort).toBeVisible();
  await setWidth(415);
  await expect(sort).toBeHidden();
  await expect(identity).toBeVisible();
  await setWidth(223);
  await expect(identity).toBeHidden();
  await expect(view).toBeVisible();
  await setWidth(175);
  await expect(view).toBeHidden();
  await expect(overflow).toBeVisible();
  await widthStyle.evaluate((node) => node.parentNode?.removeChild(node));
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(sort).toBeHidden();
  await expect(utility).toBeHidden();
  await expect(overflow).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-bbg8zc-workspace-phone.png', animations: 'disabled' });
  await page.setViewportSize({ width: 1280, height: 800 });
  await expect(identity).toBeVisible();
  await expect(view).toBeVisible();
  await expect(sort).toBeVisible();
  await expect(utility).toBeVisible();
  await expect(overflow).toBeHidden();
  await page.screenshot({ path: 'target/visual-captures/hs2-bbg8zc-workspace-wide.png', animations: 'disabled' });
});

test('switches and searches the connected workspace through WorkspaceHeader', async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto('/ux-demo?component=workspace-header');
  const header = page.locator('.workspace-header');
  await expect(header).toContainText('Hot Sheet 2');
  await expect(header.locator('.workspace-header__utility-group')).toHaveAttribute('data-selected-chrome', 'outline');
  await expect(header.locator('.workspace-header__utility-group')).toHaveAttribute('data-selected-tone', 'pop');
  const sortIcon = header.locator('[data-workspace-sort-menu] .kui-popup-menu__trigger > svg'),
    idleViewIcon = header.getByRole('button', { name: 'Columns View' }),
    quietIconColor = await idleViewIcon.evaluate((node) => getComputedStyle(node).color);
  expect(await sortIcon.evaluate((node) => getComputedStyle(node).color)).toBe(quietIconColor);
  // Kerf's choice badge owns the count's geometry; the app supplies the up-next palette (HS2-ZV6P0D).
  const notificationBadge = header
    .getByRole('button', { name: /Notifications View/ })
    .locator('[data-component="badge"]');
  await expect(notificationBadge).toHaveText('2');
  await expect(notificationBadge).toHaveCSS('background-color', 'rgb(255, 204, 0)');
  await expect(notificationBadge).toHaveCSS('color', 'rgb(26, 26, 26)');
  const badgeBounds = await notificationBadge.boundingBox();
  const bellBounds = await header.locator('.view-mode-switcher [data-lucide="bell"]').boundingBox();
  // Kerf's corner placement, shared with the Workers count: over the bell's upper-right corner.
  expect(badgeBounds!.y + badgeBounds!.height).toBeLessThanOrEqual(bellBounds!.y + bellBounds!.height / 2);
  expect(badgeBounds!.x + badgeBounds!.width / 2).toBeGreaterThanOrEqual(bellBounds!.x + bellBounds!.width / 2);
  await expect(header.getByRole('group', { name: 'View mode', exact: true })).toHaveAttribute(
    'data-component',
    'segmented-control',
  );
  await header.screenshot({ path: 'target/visual-captures/hs2-f29qat-demo-badge-wide.png', animations: 'disabled' });
  await notificationBadge.screenshot({ path: 'target/visual-captures/hs2-x9embf-notification-badge.png' });
  await page.screenshot({ path: 'target/visual-captures/hs2-rza0h3-semantic-tokens-wide.png', fullPage: true });
  await expect(header.getByRole('button', { name: 'List View' })).toHaveAttribute('aria-pressed', 'true');
  await expect(
    page.getByRole('listbox', { name: 'Workspace tickets' }).locator('[data-component="summary-row"]'),
  ).toHaveCount(20);
  await header.getByRole('button', { name: 'Columns View' }).click();
  await expect(header.getByRole('button', { name: 'Columns View' })).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByRole('group', { name: 'Workspace board' })).toBeVisible();
  const closedHeaderHeight = await header.evaluate((node) => node.getBoundingClientRect().height);
  const searchGroup = header.locator('.ticket-search-field');
  const collapsedWidth = await searchGroup.evaluate((node) => node.getBoundingClientRect().width);
  const collapsedHeight = await searchGroup.evaluate((node) => node.getBoundingClientRect().height);
  expect(collapsedWidth).toBeCloseTo(collapsedHeight, 0);
  const findButton = header.getByRole('button', { name: 'Search tickets' });
  await findButton.click();
  await expect(findButton).toHaveCount(0);
  const searchControl = header.locator('.kui-search-field');
  const search = header.getByRole('searchbox', { name: 'Search tickets' });
  await expect(search).toBeFocused();
  await expect(searchControl.locator('[data-lucide="search"]')).toBeVisible();
  await expect(searchGroup).toHaveCSS('border-width', '1px');
  await expect(searchGroup).toHaveCSS('border-style', 'solid');
  await expect(searchControl).toHaveCSS('border-width', '0px');
  await expect(searchGroup).not.toHaveCSS('box-shadow', 'none');
  await expect
    .poll(() => searchGroup.evaluate((node) => node.getBoundingClientRect().width))
    .toBeGreaterThan(collapsedWidth * 3);
  const openHeaderHeight = await header.evaluate((node) => node.getBoundingClientRect().height);
  expect(Math.abs(openHeaderHeight - closedHeaderHeight)).toBeLessThanOrEqual(3);
  await search.fill('long-tag-example');
  await expect(
    page.getByRole('group', { name: 'Workspace board' }).locator('[data-component="summary-row"]'),
  ).toHaveCount(1);
  // The X clear button empties the search and restores every row (HS2-Z7KP1Q).
  const clearSearch = header.locator('[data-action="clear-ticket-search"]');
  await expect(clearSearch).toBeVisible();
  await clearSearch.click();
  await expect(search).toHaveText('');
  await expect(
    page.getByRole('group', { name: 'Workspace board' }).locator('[data-component="summary-row"]'),
  ).toHaveCount(20);
  // An empty query hides Clear; Kerf 5.0.0-beta.158 keeps it in the markup.
  await expect(clearSearch).toBeHidden();
  await search.fill('long-tag-example');
  await header.getByRole('button', { name: 'Columns View' }).focus();
  await expect(search).toBeVisible();
  await expect(searchGroup).toHaveCSS('border-width', '1px');
  await expect(searchGroup).toHaveCSS('box-shadow', 'none');
  await search.fill('');
  await header.getByRole('button', { name: 'Columns View' }).focus();
  await expect(header.getByRole('searchbox', { name: 'Search tickets' })).toHaveCount(0);
  await expect(header.getByRole('button', { name: 'Search tickets' })).toBeVisible();
  await expect(searchGroup).toHaveCSS('border-width', '1px');
  await expect(
    page.getByRole('group', { name: 'Workspace board' }).locator('[data-component="summary-row"]'),
  ).toHaveCount(20);
  await header.getByRole('button', { name: 'List View' }).click();
  // HS2-BV9PCH: the sort is a public PopupMenu of radio rows; its icon-only trigger names the sort.
  const sortMenu = header.locator('[data-workspace-sort-menu]'),
    sortSelect = sortMenu.locator('.kui-popup-menu__trigger');
  await expect(sortSelect).toHaveAccessibleName('Sort Tickets: Recently Updated, descending');
  await expect(sortSelect.locator('[data-lucide="clock-arrow-down"]')).toBeVisible();
  await expect(sortSelect.locator('> svg')).toHaveCSS('color', quietIconColor);
  const triggerGeometry = await sortSelect.evaluate((node) => {
    const combobox = node,
      expand = combobox.querySelector<HTMLElement>('.kui-popup-menu__caret'),
      selected = node.querySelector<SVGElement>(':scope > svg')!,
      outer = combobox.getBoundingClientRect(),
      icon = selected.getBoundingClientRect();
    return {
      width: outer.width,
      height: outer.height,
      // Kerf renders no caret at all for a caret-free trigger.
      caretHidden: !expand || getComputedStyle(expand).display === 'none',
      iconCentered: Math.abs(icon.left + icon.width / 2 - (outer.left + outer.width / 2)),
      arrowOverflow: expand ? expand.getBoundingClientRect().right - outer.right : 0,
    };
  });
  // Kerf's caret-free icon-only trigger (beta.62 `caret={false}`, HS2-4ZA33S) is a round action:
  // as wide as it is tall, with the icon centered and no caret box.
  expect(triggerGeometry.caretHidden).toBe(true);
  expect(Math.abs(triggerGeometry.width - triggerGeometry.height)).toBeLessThanOrEqual(2);
  // Kerf's caret-free trigger still sits its icon about 4px off center (KF-5TX9Z5); tighten to 1.5px when it ships.
  expect(triggerGeometry.iconCentered).toBeLessThanOrEqual(4.5);
  expect(triggerGeometry.arrowOverflow).toBeLessThanOrEqual(0);
  await sortSelect.click();
  await expect(sortMenu.locator('[data-workspace-sort="updated"] [data-lucide="clock-arrow-down"]')).toBeVisible();
  await expect(sortMenu.locator('[data-workspace-sort="updated"]')).toHaveAttribute('aria-checked', 'true');
  await expect(sortMenu.locator('[data-workspace-sort="priority"] [data-lucide="arrow-up-narrow-wide"]')).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-0dcczk-sort-select-wide.png', fullPage: true });
  const prioritySort = sortMenu.locator('[data-workspace-sort="priority"]');
  await prioritySort.click();
  await expect(page.getByText('Sorted by priority, ascending', { exact: true })).toBeVisible();
  await expect(sortMenu.locator('[data-workspace-sort="priority"]')).toHaveAttribute('aria-checked', 'true');
  await expect(sortSelect.locator('[data-lucide="arrow-up-narrow-wide"]')).toBeVisible();
  const ascendingPriorities = await page
    .getByRole('listbox', { name: 'Workspace tickets' })
    .locator('.ticket-list-row__priority')
    .evaluateAll((nodes) => nodes.map((node) => node.getAttribute('aria-label')?.split(' ')[0]));
  expect(ascendingPriorities.map((value) => ['low', 'default', 'high', 'urgent'].indexOf(value ?? ''))).toEqual(
    [...ascendingPriorities]
      .map((value) => ['low', 'default', 'high', 'urgent'].indexOf(value ?? ''))
      .sort((a, b) => a - b),
  );
  await page.screenshot({ path: 'target/visual-captures/hs2-5avfng-priority-ascending.png', fullPage: true });
  await sortSelect.click();
  await prioritySort.click();
  await expect(page.getByText('Sorted by priority, descending', { exact: true })).toBeVisible();
  await expect(sortSelect.locator('[data-lucide="arrow-down-wide-narrow"]')).toBeVisible();
  const descendingPriorities = await page
    .getByRole('listbox', { name: 'Workspace tickets' })
    .locator('.ticket-list-row__priority')
    .evaluateAll((nodes) => nodes.map((node) => node.getAttribute('aria-label')?.split(' ')[0]));
  expect(descendingPriorities.map((value) => ['low', 'default', 'high', 'urgent'].indexOf(value ?? ''))).toEqual(
    [...descendingPriorities]
      .map((value) => ['low', 'default', 'high', 'urgent'].indexOf(value ?? ''))
      .sort((a, b) => b - a),
  );
  const statusOption = sortMenu.locator('[data-workspace-sort="status"]');
  await expect(prioritySort).not.toBeVisible();
  await sortSelect.click();
  await expect(statusOption).toBeVisible();
  await statusOption.click();
  const ascendingStatuses = await page
    .getByRole('listbox', { name: 'Workspace tickets' })
    .locator('[data-component="summary-row"]')
    .evaluateAll((nodes) => nodes.map((node) => (node as HTMLElement).dataset.status));
  expect(
    ascendingStatuses.map((value) =>
      ['backlog', 'not_started', 'started', 'completed', 'verified', 'archive'].indexOf(value ?? ''),
    ),
  ).toEqual(
    [...ascendingStatuses]
      .map((value) => ['backlog', 'not_started', 'started', 'completed', 'verified', 'archive'].indexOf(value ?? ''))
      .sort((a, b) => a - b),
  );
  await page.screenshot({ path: 'target/visual-captures/hs2-4penqq-status-ascending.png', fullPage: true });
  for (const [value, firstIcon, secondIcon] of [
    ['title', 'arrow-down-a-z', 'arrow-up-a-z'],
    ['updated', 'clock-arrow-down', 'clock-arrow-up'],
  ] as const) {
    const option = sortMenu.locator(`[data-workspace-sort="${value}"]`);
    await sortSelect.click();
    await expect(option).toBeVisible();
    await option.click();
    await expect(option).not.toBeVisible();
    await expect(sortSelect.locator(`[data-lucide="${firstIcon}"]`)).toBeVisible();
    await sortSelect.click();
    await expect(option).toBeVisible();
    await option.click();
    await expect(option).not.toBeVisible();
    await expect(sortSelect.locator(`[data-lucide="${secondIcon}"]`)).toBeVisible();
  }
  await page.setViewportSize({ width: 1024, height: 600 });
  await sortSelect.click();
  await page.screenshot({ path: 'target/visual-captures/hs2-0dcczk-sort-select-floor.png', fullPage: true });
  await page.keyboard.press('Escape');
  await header.getByRole('button', { name: 'Settings View' }).click();
  await expect(header.getByRole('button', { name: 'Settings View' })).toHaveAttribute('aria-pressed', 'true');
  await expect(sortSelect).toBeDisabled();
  for (const name of ['Toggle Up Next for Selected Tickets', 'More Actions for Selected Tickets', 'Search tickets'])
    await expect(header.getByRole('button', { name })).toHaveAttribute('disabled', '');
  // Kerf's ToolbarControlGroup owns the disabled utility buttons' presentation with no app restyle
  // (KF-FTADQT, HS2-0MH5V1): a not-allowed cursor, half opacity, and no hover chrome.
  for (const name of ['Toggle Up Next for Selected Tickets', 'More Actions for Selected Tickets']) {
    const utility = header.getByRole('button', { name });
    await expect(utility).toHaveCSS('cursor', 'not-allowed');
    await expect(utility).toHaveCSS('opacity', '0.5');
    await utility.hover({ force: true });
    await expect(utility).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
  }
  await expect(page.getByRole('region', { name: 'Project Settings' })).toBeVisible();
  await expect(page.getByRole('region', { name: 'Workspace board' })).toHaveCount(0);
  await header.getByRole('button', { name: 'List View' }).click();
  await expect(page.getByRole('listbox', { name: 'Workspace tickets' })).toBeVisible();
  await page.setViewportSize({ width: 760, height: 900 });
  await expect(notificationBadge).toHaveText('2');
  await expect(notificationBadge).toHaveCSS('background-color', 'rgb(255, 204, 0)');
  await page.screenshot({ path: 'target/visual-captures/hs2-rza0h3-semantic-tokens-narrow.png', fullPage: true });
});

test('connects WorkspaceHeader notifications, actions, reset and badge count across modes (HS2-Y70MJY)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 1200 });
  await page.goto('/ux-demo?component=workspace-header');
  const demo = page.locator('[data-catalog-example-stack]'),
    notifications = demo.getByRole('button', { name: /^Notifications View/ }),
    center = demo.locator('[data-component="notification-center"]'),
    pending = center.locator('[data-component="permission-request-card"][data-state="pending"]'),
    read = center.locator('[data-request-key="workspace-demo:1"][data-component="permission-request-card"]'),
    command = center.locator('[data-request-key="workspace-demo:2"][data-component="permission-request-card"]');
  for (const mode of ['Notifications', 'Columns', 'Settings', 'List', 'Notifications']) {
    await demo.getByRole('button', { name: new RegExp(`^${mode} View`) }).click();
    await expect(notifications).toHaveAccessibleName('Notifications View, 2 pending');
    await expect(notifications.locator('[data-component="badge"]')).toHaveText('2');
    await expect(center).toHaveCount(mode === 'Notifications' ? 1 : 0);
    await expect(demo.locator('[data-component="ticket-board"]')).toHaveCount(mode === 'Columns' ? 1 : 0);
  }
  await expect(notifications).toHaveAttribute('aria-pressed', 'true');
  await expect(demo.getByRole('heading', { name: 'Notifications', exact: true })).toBeVisible();
  await expect(pending).toHaveCount(2);
  await expect(read.getByRole('button', { name: 'Always Allow' })).toHaveCount(0);
  await expect(command.getByRole('button', { name: 'Always Allow' })).toBeEnabled();
  await demo.screenshot({ path: 'target/visual-captures/hs2-y70mjy-notifications-wide.png', animations: 'disabled' });
  await read.getByRole('button', { name: 'Ignore', exact: true }).click();
  await expect(
    demo.getByText('Demo prompt ignored; the request remains pending in Notifications until answered.', {
      exact: true,
    }),
  ).toBeVisible();
  await expect(pending).toHaveCount(2);
  await read.getByRole('button', { name: 'Allow', exact: true }).click();
  await expect(read).toHaveAttribute('data-state', 'allow');
  await expect(read.locator('[data-lucide="check"]')).toBeVisible();
  await expect(read.getByRole('button')).toHaveCount(0);
  await expect(notifications).toHaveAccessibleName('Notifications View, 1 pending');
  await command.getByRole('button', { name: 'Deny', exact: true }).click();
  await expect(command).toHaveAttribute('data-state', 'deny');
  await expect(command.locator('[data-lucide="x"]')).toBeVisible();
  await expect(pending).toHaveCount(0);
  await expect(notifications).toHaveAccessibleName('Notifications View');
  await expect(notifications.locator('[data-component="badge"]')).toHaveCount(0);
  await demo.getByRole('button', { name: 'List View', exact: true }).click();
  await expect(demo.getByRole('listbox', { name: 'Workspace tickets' })).toBeVisible();
  await notifications.click();
  await expect(pending).toHaveCount(0);
  await demo.getByRole('button', { name: 'Reset Notifications', exact: true }).click();
  await expect(pending).toHaveCount(2);
  await expect(center.locator('[data-resolved="true"]')).toHaveCount(1);
  await expect(notifications).toHaveAccessibleName('Notifications View, 2 pending');
  await page.setViewportSize({ width: 560, height: 844 });
  await demo.screenshot({ path: 'target/visual-captures/hs2-y70mjy-notifications-narrow.png', animations: 'disabled' });
  await command.getByRole('button', { name: 'Always Allow', exact: true }).click();
  await expect(command).toHaveAttribute('data-state', 'allow');
  await expect(command.getByText(/allowed this kind of request$/)).toBeVisible();
  await expect(notifications).toHaveAccessibleName('Notifications View, 1 pending');
  await read.getByRole('button', { name: 'Deny', exact: true }).click();
  await expect(pending).toHaveCount(0);
  await expect(center.locator('[data-resolved="true"]')).toHaveCount(3);
  await expect(notifications.locator('[data-component="badge"]')).toHaveCount(0);
  await demo.screenshot({ path: 'target/visual-captures/hs2-y70mjy-history-narrow.png', animations: 'disabled' });
  await demo.getByRole('button', { name: 'Reset Notifications', exact: true }).click();
  await expect(pending).toHaveCount(2);
  await command.getByRole('button', { name: 'Allow Once', exact: true }).focus();
  await page.keyboard.press('Enter');
  await expect(command).toHaveAttribute('data-state', 'allow');
  await expect(command.getByText(/allowed permission$/)).toBeVisible();
  await expect(command.getByText(/allowed this kind of request$/)).toHaveCount(0);
  await expect(notifications).toHaveAccessibleName('Notifications View, 1 pending');
});

test('organizes search syntax help in the WorkspaceHeader demo', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/ux-demo?component=workspace-header');
  const header = page.locator('.workspace-header');
  await header.getByRole('button', { name: 'Search tickets' }).click();
  await header.getByRole('searchbox', { name: 'Search tickets' }).fill('client');
  await header.getByRole('button', { name: 'Search Syntax Help' }).click();
  const help = page.getByRole('dialog', { name: 'Search syntax' });
  const helpBody = help.locator('.ticket-search-field__help');
  await expect(help.locator('[data-syntax-group]')).toHaveText([
    'Tags',
    'Groups',
    'Types',
    'Priorities', // HS2-QZQQAD
    'Milestones',
    'Git Branches',
    'Creators', // HS2-F3WJ5Z, HS2-8RCS5A
    'Content',
    'Workflow',
    'Dates',
  ]);
  await expect(help.getByRole('button', { name: 'Add is:needs-review to the search' })).toBeVisible();
  await expect(help).toContainText('Combine filters');
  await page.screenshot({ path: 'target/visual-captures/hs2-7efj3e-search-help-demo-wide.png', fullPage: true });
  await page.setViewportSize({ width: 760, height: 640 });
  await help.scrollIntoViewIfNeeded();
  await page.screenshot({ path: 'target/visual-captures/hs2-7efj3e-search-help-demo-narrow.png', fullPage: true });
  await expect
    .poll(() =>
      help.evaluate((node) => {
        const box = node.getBoundingClientRect();
        return box.left >= 0 && box.top >= 0 && box.right <= innerWidth && box.bottom <= innerHeight;
      }),
    )
    .toBe(true);
  await page.setViewportSize({ width: 390, height: 844 });
  await help.scrollIntoViewIfNeeded();
  await expect
    .poll(() =>
      help.evaluate((node) => {
        const box = node.getBoundingClientRect();
        return box.left >= 0 && box.right <= innerWidth;
      }),
    )
    .toBe(true);
  expect(await helpBody.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)).toBe(true);
  await page.screenshot({ path: 'target/visual-captures/hs2-pv2ag1-search-phone.png', fullPage: true });
  // Kerf's anchored surface itself scrolls, fitted to the room beside the field inside an 8px
  // viewport gutter (KF-K4GE6K, HS2-GZBJQP); it is top layer, so it may cover the catalog footer.
  await help.evaluate((node) => {
    node.scrollTop = node.scrollHeight;
  });
  // The compact example chips (HS2-FR1Y70) may fit without scrolling; only an overflowing panel scrolls.
  if (await help.evaluate((node) => node.scrollHeight > node.clientHeight + 1))
    await expect.poll(() => help.evaluate((node) => node.scrollTop)).toBeGreaterThan(0);
  // Kerf repositions the anchored surface on the frame after a resize or scroll, so poll for the settled box.
  await expect
    .poll(() =>
      help.evaluate((node) => {
        const panel = node.getBoundingClientRect(),
          // The notes are the last group inside the help body List (HS2-65XJ6C).
          finalNote = node
            .querySelector('.ticket-search-field__help')!
            .lastElementChild!.lastElementChild!.getBoundingClientRect();
        return panel.top >= 7.5 && innerHeight - panel.bottom >= 7.5 && finalNote.bottom <= panel.bottom - 4;
      }),
    )
    .toBe(true);
  await page.screenshot({ path: 'target/visual-captures/hs2-pv2ag1-search-phone-bottom.png', fullPage: true });
  await header.getByRole('button', { name: 'Search Syntax Help' }).click();
  await expect(help).toHaveCount(0);
  await header.getByRole('searchbox', { name: 'Search tickets' }).fill('updated-after:');
  const date = page.getByRole('group', { name: 'Date and time helper' });
  await expect(date).toBeVisible();
  expect(await date.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)).toBe(true);
  await page.screenshot({ path: 'target/visual-captures/hs2-pv2ag1-date-phone.png', fullPage: true });
});

test('centers search controls on the first line while the query wraps', async ({ page }) => {
  await page.setViewportSize({ width: 1000, height: 600 });
  await page.goto('/ux-demo?component=workspace-header');
  const header = page.locator('.workspace-header');
  await header.getByRole('button', { name: 'Search tickets' }).click();
  const search = header.getByRole('searchbox', { name: 'Search tickets' }),
    group = header.locator('.ticket-search-field');
  const geometry = async () =>
    group.evaluate((node) => {
      const box = (selector: string) => {
        const element = node.querySelector<HTMLElement>(selector)!,
          rect = element.getBoundingClientRect(),
          style = getComputedStyle(element);
        return {
          top: rect.top,
          bottom: rect.bottom,
          height: rect.height,
          center: (rect.top + rect.bottom) / 2,
          paddingTop: Number.parseFloat(style.paddingTop),
          lineHeight: Number.parseFloat(style.lineHeight),
        };
      };
      const group = node.getBoundingClientRect();
      return {
        group: { top: group.top, bottom: group.bottom, height: group.height, center: (group.top + group.bottom) / 2 },
        search: box('.kui-search-field__editor'),
        icon: box('.kui-search-field__leading'),
        // Kerf 5.0.0-beta.158 keeps an empty query's Clear in the markup, hidden.
        clear: node.querySelector('.kui-search-field__clear:not([hidden])')
          ? box('.kui-search-field__clear:not([hidden])')
          : undefined,
        help: box('[data-action="toggle-ticket-search-help"]'),
      };
    });
  const centered = async (expectedGroupCenter: boolean) => {
    const measured = await geometry(),
      firstLineCenter = measured.search.top + measured.search.paddingTop + measured.search.lineHeight / 2;
    expect(measured.icon.center).toBeCloseTo(firstLineCenter, 1);
    expect(measured.help.center).toBeCloseTo(firstLineCenter, 1);
    if (measured.clear) expect(measured.clear.center).toBeCloseTo(firstLineCenter, 1);
    if (expectedGroupCenter) expect(firstLineCenter).toBeCloseTo(measured.group.center, 1);
    return measured;
  };
  await search.fill('client');
  await header.getByRole('button', { name: 'Clear search' }).click();
  await expect(search).toHaveText('');
  await expect(header.getByRole('button', { name: 'Clear search' })).toHaveCount(0);
  const blank = await centered(true),
    blankBox = await group.boundingBox();
  await page.screenshot({
    path: 'target/visual-captures/hs2-dyzbf4-search-single-line-after.png',
    clip: {
      x: Math.max(0, blankBox!.x - 8),
      y: Math.max(0, blankBox!.y - 8),
      width: Math.min(1000, blankBox!.width + 16),
      height: blankBox!.height + 16,
    },
  });
  await search.fill('client');
  await expect(header.getByRole('button', { name: 'Clear search' })).toBeVisible();
  await centered(true);
  await search.fill(
    'This intentionally long ordinary search query wraps across multiple lines while its peer controls stay aligned with the first line of editable text, even inside the narrower catalog detail pane used by the shared UX demo shell',
  );
  // HS2-H3TBE9: the field grows to its wrapped height a few frames after the text lands (the
  // toolbar group's width settles and the search field re-renders from its model first); a
  // probe read 44 px for up to three frames after the insert. Wait on the wrapped height
  // itself, then measure the settled layout.
  await expect
    .poll(async () => (await geometry()).group.height)
    .toBeGreaterThan(blank.group.height + blank.search.lineHeight);
  const wrapped = await centered(false),
    wrappedBox = await group.boundingBox();
  expect(wrapped.group.height).toBeGreaterThan(blank.group.height + wrapped.search.lineHeight);
  await page.screenshot({
    path: 'target/visual-captures/hs2-dyzbf4-search-wrapped-after.png',
    clip: {
      x: Math.max(0, wrappedBox!.x - 8),
      y: Math.max(0, wrappedBox!.y - 8),
      width: Math.min(1000, wrappedBox!.width + 16),
      height: wrappedBox!.height + 16,
    },
  });
});

test('shows the ToolbarControlGroup variants with shared geometry', async ({ page }) => {
  await page.goto('/ux-demo?component=toolbar-control-group');
  const demo = page.getByRole('region', { name: 'ToolbarControlGroup Examples' });
  const groups = demo.locator('.kui-toolbar-control-group');
  await expect(groups).toHaveCount(8);
  expect(await groups.evaluateAll((nodes) => nodes.every((node) => node.closest('[data-component="toolbar"]')))).toBe(
    true,
  );
  const clippedGroups = await groups.evaluateAll((nodes) =>
    nodes.flatMap((node, index) => {
      const group = node.getBoundingClientRect();
      const toolbar = node.closest('[data-component="toolbar"]')!.getBoundingClientRect();
      return group.left >= toolbar.left - 1 && group.right <= toolbar.right + 1
        ? []
        : [
            {
              index,
              groupWidth: group.width,
              toolbarWidth: toolbar.width,
              groupRight: group.right,
              toolbarRight: toolbar.right,
            },
          ];
    }),
  );
  expect(clippedGroups).toEqual([]);
  const segments = demo.getByRole('group', { name: 'View mode', exact: true });
  await expect(segments).toHaveAttribute('data-component', 'segmented-control');
  const list = segments.getByRole('button', { name: 'List View' });
  await expect(list).toHaveAttribute('aria-pressed', 'true');
  await list.focus();
  await page.keyboard.press('Tab');
  const columns = segments.getByRole('button', { name: 'Columns View' });
  await expect(columns).toBeFocused();
  await page.keyboard.press('Space');
  await expect(columns).toHaveAttribute('aria-pressed', 'true');
  await expect(list).toHaveAttribute('aria-pressed', 'false');
  await segments.getByRole('button', { name: 'Settings View' }).click();
  await expect(segments).toHaveAttribute('data-value', 'settings');
  await list.click();
  await expect(list).toHaveAttribute('aria-pressed', 'true');
  await columns.click();
  await expect(columns).toHaveAttribute('aria-pressed', 'true');
  for (const icon of ['arrow-down-a-z', 'star', 'ellipsis', 'pin', 'panel-left-open'])
    await expect(demo.locator(`[data-lucide="${icon}"]`)).toBeVisible();
  const heights = await groups.evaluateAll((nodes) => nodes.map((node) => node.getBoundingClientRect().height));
  expect(new Set(heights).size).toBe(1);
  // Kerf beta.106's PopupMenu trigger is a native button with its own caret span (KF-EMJJGV).
  const popup = demo.locator('.kui-popup-menu__trigger').first();
  const caretSpacing = await popup.evaluate((node) => {
    const button = node as HTMLElement;
    const caret = node.querySelector<HTMLElement>('.kui-popup-menu__caret');
    return caret
      ? {
          gap: getComputedStyle(button).gap,
          margin: getComputedStyle(caret).marginInlineStart,
          width: button.getBoundingClientRect().width,
          height: button.getBoundingClientRect().height,
        }
      : null;
  });
  // Kerf 5.0.0-beta.51 fits the popup trigger to its icon-plus-caret pill (KF-Y3YZBE). The demo stage no
  // longer restyles the trigger's parts, so this is Kerf's own geometry, as production renders it (HS2-4APEJP).
  expect(caretSpacing!.height).toBe(40);
  expect(caretSpacing!.width).toBeGreaterThan(caretSpacing!.height);
  const popupGroupWidth = await groups.nth(1).evaluate((node) => node.getBoundingClientRect().width);
  expect(popupGroupWidth - caretSpacing!.width).toBeCloseTo(4, 0);
  await popup.hover();
  await expect(groups.nth(1)).toHaveCSS('background-color', 'rgb(255, 255, 255)');
  const popupBackground = await popup.evaluate((node) => getComputedStyle(node).backgroundColor);
  expect(popupBackground).toBe('rgba(0, 0, 0, 0)');
  const groupedButton = demo.locator('button[aria-label="Favorite View"]').first();
  await groupedButton.hover();
  await expect(groupedButton).toHaveCSS('background-color', 'rgb(255, 255, 255)');
  const groupedGeometry = await groupedButton.evaluate((node) => {
    return { height: node.getBoundingClientRect().height, background: getComputedStyle(node).backgroundColor };
  });
  expect(groupedGeometry).toEqual({ height: 40, background: 'rgb(255, 255, 255)' });
  const iconAlignment = await groupedButton.evaluate((node) => {
    const icon = node.querySelector<HTMLElement>('[data-lucide]');
    if (!icon) return null;
    const buttonBox = node.getBoundingClientRect();
    const iconBox = icon.getBoundingClientRect();
    return Math.abs(buttonBox.top + buttonBox.height / 2 - (iconBox.top + iconBox.height / 2));
  });
  expect(iconAlignment).toBeLessThan(1);
  const borderless = groups.nth(4);
  await expect(borderless).toHaveAttribute('data-appearance', 'borderless');
  await expect(borderless).toHaveCSS('border-color', 'rgba(0, 0, 0, 0)');
  await expect(borderless).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
  await borderless.getByRole('button').hover();
  await expect(borderless).toHaveCSS('background-color', 'rgba(0, 0, 49, 0.1)');
  const restingPush = demo.getByRole('button', { name: 'Resting Comparison' }).locator('..');
  const pressedPush = demo.getByRole('button', { name: 'Pressed Comparison' }).locator('..');
  await expect(restingPush).toHaveAttribute('data-button-appearance', 'push');
  await expect(pressedPush).toHaveCSS('background-color', 'rgb(72, 72, 74)');
  await expect(pressedPush).toHaveCSS('border-color', 'rgba(0, 0, 13, 0.318)');
  await expect(pressedPush.getByRole('button')).toHaveCSS('color', 'rgb(255, 255, 255)');
  const dark = demo.getByRole('group', { name: 'Dark Navigation' });
  await expect(dark).toHaveAttribute('data-tone', 'dark');
  await expect(dark).toHaveCSS('color', 'rgb(255, 255, 255)');
  await expect(dark).toHaveCSS('border-color', 'rgb(53, 53, 54)');
  await page.screenshot({ path: 'target/visual-captures/hs2-t3m818-dark-toolbar-border-wide.png', fullPage: true });
  await page.setViewportSize({ width: 760, height: 900 });
  await expect(dark).toHaveCSS('border-color', 'rgb(53, 53, 54)');
  await page.screenshot({ path: 'target/visual-captures/hs2-t3m818-dark-toolbar-border-narrow.png', fullPage: true });
  await expect(demo.getByRole('heading', { name: 'Single Button' })).toBeVisible();
});

test('catalogs forced-dark FloatingToolbar children across page themes (HS2-HW02QG)', async ({
  page,
  browserName,
}, testInfo) => {
  // macOS WebKit's default keyboard model skips buttons on Tab; Option+Tab reaches them (HS2-8Z6TYM).
  const tab = browserName === 'webkit' ? 'Alt+Tab' : 'Tab';
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=floating-toolbar');
  const toolbar = page.getByRole('toolbar', { name: 'Preview Zoom Controls' }),
    stage = page.getByRole('region', { name: 'Over Content', exact: true });
  await expect(toolbar).toHaveAttribute('data-component', 'floating-toolbar');
  await expect(toolbar).toHaveAttribute('data-position', 'bottom-end');
  const group = toolbar.locator('[data-component="toolbar-control-group"]');
  await expect(group).toHaveAttribute('data-tone', 'default');
  await expect(toolbar.getByRole('button', { name: 'Zoom Out' })).toBeEnabled();
  await expect(toolbar.getByRole('button', { name: 'Zoom In' })).toBeEnabled();
  const insets = await toolbar.evaluate((node) => {
    const toolbarBounds = node.getBoundingClientRect(),
      stageBounds = node.parentElement!.getBoundingClientRect();
    return { right: stageBounds.right - toolbarBounds.right, bottom: stageBounds.bottom - toolbarBounds.bottom };
  });
  expect(insets.right).toBeCloseTo(16, 0);
  expect(insets.bottom).toBeCloseTo(16, 0);
  await expect(stage).toBeVisible();
  for (const theme of ['light', 'dark', 'light'] as const) {
    if (theme === 'dark') await page.getByRole('button', { name: 'Use Dark Theme', exact: true }).click();
    else if ((await page.locator('html').getAttribute('data-theme')) === 'dark')
      await page.getByRole('button', { name: 'Use Light Theme', exact: true }).click();
    await expect(group).toHaveCSS('color-scheme', 'dark');
    await expect(group).toHaveCSS('background-color', 'rgb(58, 58, 60)');
    await expect(group).toHaveCSS('color', 'rgb(194, 194, 198)');
    const zoom = toolbar.getByRole('button', { name: 'Zoom In' });
    await zoom.hover();
    await expect(zoom).toHaveCSS('background-color', 'rgb(28, 28, 30)');
    await toolbar.getByRole('button', { name: 'Zoom Out' }).focus();
    await page.keyboard.press(tab);
    await expect(zoom).toBeFocused();
    await expect(zoom).not.toHaveCSS('outline-style', 'none');
    await page.mouse.move(0, 0);
    await stage.screenshot({ path: testInfo.outputPath(`floating-toolbar-${theme}-wide.png`) });
  }
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(group).toHaveCSS('background-color', 'rgb(58, 58, 60)');
  await toolbar.scrollIntoViewIfNeeded();
  await expect(toolbar).toBeInViewport();
  await stage.screenshot({ path: testInfo.outputPath('floating-toolbar-light-narrow.png') });
});

test('shows the reader text push state at exactly one and a half times normal size', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=ticket-reader');
  const reader = page.locator('[data-component="ticket-reader"]');
  const paragraph = reader.locator('.ticket-info-panel__details-surface .markdown-preview p').first();
  const ordinarySize = parseFloat(await paragraph.evaluate((node) => getComputedStyle(node).fontSize));
  const toggle = reader.locator('[data-action="toggle-reader-text-size"]');
  await expect(toggle).toHaveAccessibleName('Use large reader text size');
  const pushGroup = toggle.locator('..');
  await expect(pushGroup).toHaveAttribute('data-button-appearance', 'push');
  await toggle.click();
  await expect(reader).toHaveAttribute('data-large-text', 'true');
  await expect(toggle).toHaveAttribute('aria-pressed', 'true');
  await expect(toggle).toHaveAccessibleName('Use standard reader text size');
  await expect
    .poll(async () => parseFloat(await paragraph.evaluate((node) => getComputedStyle(node).fontSize)))
    .toBeCloseTo(ordinarySize * 1.5, 1);
  await expect(pushGroup).toHaveCSS('background-color', 'rgb(72, 72, 74)');
  await expect(pushGroup).toHaveCSS('border-color', 'rgba(0, 0, 13, 0.318)');
  await expect(toggle).toHaveCSS('color', 'rgb(255, 255, 255)');
  await page.screenshot({ path: 'target/visual-captures/hs2-28frr0-reader-pressed-wide.png', fullPage: true });
  await reader
    .locator('.ticket-inspector__header')
    .screenshot({ path: 'target/visual-captures/hs2-28frr0-reader-pressed-header.png' });
  await page.setViewportSize({ width: 1024, height: 700 });
  await reader.locator('[data-component="ticket-notes"]').scrollIntoViewIfNeeded();
  await page.screenshot({ path: 'target/visual-captures/hs2-28frr0-reader-pressed-narrow.png', fullPage: true });
  await toggle.click();
  await expect(reader).toHaveAttribute('data-large-text', 'false');
});

test('shows repository comparison as a shared pressed toolbar control', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=repository-status-popover');
  const dialog = page.locator('[data-repository-surface="repository-status"]');
  await dialog.getByRole('button', { name: /^Commits/ }).click();
  const compare = dialog.getByRole('button', { name: 'Compare Two Commits' });
  const group = compare.locator('..');
  await expect(group).toHaveAttribute('data-button-appearance', 'push');
  await compare.click();
  await expect(compare).toHaveAttribute('aria-pressed', 'true');
  await expect(group).toHaveCSS('background-color', 'rgb(72, 72, 74)');
  await expect(group).toHaveCSS('border-color', 'rgba(0, 0, 13, 0.318)');
  await expect(compare).toHaveCSS('color', 'rgb(255, 255, 255)');
  await dialog.screenshot({ path: 'target/visual-captures/hs2-7cnf5b-compare-pressed-wide.png' });
  await dialog
    .locator('[data-component="toolbar"]:has(.kui-toolbar-text__description)')
    .screenshot({ path: 'target/visual-captures/hs2-7cnf5b-compare-pressed-header.png' });
  await page.addStyleTag({
    content:
      'body{min-width:0}.demo-shell{display:block}.kui-workbench__rail--left,.kui-workbench__main > .kui-pane > .kui-pane__header,.kui-workbench__main > .kui-pane > .kui-pane__footer,.settings-toggle{display:none}.kui-workbench__main{min-height:0;padding:12px}',
  });
  await page.setViewportSize({ width: 760, height: 640 });
  await page.mouse.move(740, 620);
  await waitForSettledMotion(page);
  await dialog.screenshot({ path: 'target/visual-captures/hs2-7cnf5b-compare-pressed-narrow.png' });
  await compare.click();
  await expect(compare).toHaveAttribute('aria-pressed', 'false');
});

test('expands, validates, creates, and cancels through QuickTicketComposer', async ({ page }) => {
  await page.goto('/ux-demo?component=quick-ticket-composer');
  await page.getByRole('button', { name: /New ticket/ }).click();
  const form = page.locator('[data-action="create-ticket-form"]');
  // The actions and source Select are the DialogSurface footer, outside the body form (HS2-QNKA3Z).
  const composer = page.getByRole('dialog', { name: 'Create ticket' });
  const title = form.getByRole('textbox', { name: 'Ticket Title' });
  await expect(title).toBeFocused();
  await composer.getByRole('button', { name: 'Create ticket' }).click();
  expect(await title.evaluate((node: HTMLInputElement) => node.checkValidity())).toBe(false);
  await expect(form).toBeVisible();
  await title.fill('Created from the UX demo');
  const details = form.getByRole('textbox', { name: 'Details' });
  await details.fill('One-line details that can grow.');
  // HS2-9A4ABT: the catalog uses the same named joined control and input preservation.
  const destination = composer.locator('[data-component="split-button"][data-new-ticket-destination]');
  const options = destination.getByRole('button', { name: 'Choose Destination' });
  await options.click();
  await expect(options).toHaveAttribute('aria-expanded', 'true');
  await page.getByRole('menuitemradio', { name: 'Up Next' }).click();
  await expect(options).toHaveAttribute('aria-expanded', 'false');
  const activeDestination = destination.getByRole('button', { name: 'Remove new ticket from Up Next' });
  await expect(activeDestination).toHaveAttribute('aria-pressed', 'true');
  await activeDestination.click();
  await expect(details).toHaveValue('One-line details that can grow.');
  expect(await details.getAttribute('rows')).toBe('1');
  expect(await details.evaluate((node) => getComputedStyle(node).resize)).toBe('vertical');
  const category = form.locator('kui-select[name="new-ticket-category"]');
  await expect(category.locator('.kui-select__icon--selected [data-lucide="list-checks"]')).toBeVisible();
  await category.locator('.kui-select__trigger').click();
  const selectedOption = category.locator('.kui-select__option[data-value="task"]');
  await expect(selectedOption).toHaveCSS('background-color', 'color(srgb 0.84 0.913412 0.977412)');
  // Brand-on-quiet label uses kerf's AA-compliant #1a5dcf on the quiet fill (kerf 5.0.0-beta.15, HS2-228M1N).
  await expect(selectedOption).toHaveCSS('color', 'rgb(26, 93, 207)');
  await expect(selectedOption.locator('.kui-select__icon')).toHaveCSS('color', 'rgb(20, 184, 166)');
  await expect(category.locator('.kui-select__option[data-value="bug"] [data-lucide="bug"]')).toBeVisible();
  await page.keyboard.press('Escape');
  await category.evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'bug';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect(form.locator('.kui-select__icon--selected [data-lucide="bug"]')).toBeVisible();
  // The Up Next toggle shares the category select's form-control radius (HS2-8JYMCK).
  const starRadius = await form
    .getByRole('button', { name: 'Add new ticket to Up Next' })
    .evaluate((node) => getComputedStyle(node).borderTopLeftRadius);
  expect(starRadius).toBe(
    await form
      .locator('.quick-ticket-composer__metadata kui-select')
      .evaluate((node) => getComputedStyle(node.querySelector('.kui-select__trigger')!).borderTopLeftRadius),
  );
  await form.getByRole('button', { name: 'Add new ticket to Up Next' }).click();
  await expect(form.getByRole('button', { name: 'Remove new ticket from Up Next' })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  expect(
    await form.evaluate((node) => {
      const style = getComputedStyle(node),
        metadata = getComputedStyle(node.querySelector('.quick-ticket-composer__metadata')!),
        details = getComputedStyle(node.querySelector('.quick-ticket-composer__details')!),
        textarea = getComputedStyle(node.querySelector('textarea')!),
        attachments = getComputedStyle(node.querySelector('.quick-ticket-composer__attachments')!),
        headerLabel = getComputedStyle(node.querySelector('[data-component="file-picker-trigger"]')!),
        drop = getComputedStyle(node.querySelector('[data-component="file-drop-zone"]')!),
        footer = getComputedStyle(node.closest('dialog')!.querySelector('.quick-ticket-composer__footer')!),
        actions = getComputedStyle(node.closest('dialog')!.querySelector('.quick-ticket-composer__actions')!),
        source = getComputedStyle(node.closest('dialog')!.querySelector('.quick-ticket-composer__source')!);
      return {
        padding: style.paddingTop,
        regionGap: style.gap,
        metadataGap: metadata.gap,
        detailsGap: details.gap,
        textareaPadding: [textarea.paddingTop, textarea.paddingLeft],
        attachmentsGap: attachments.gap,
        headerLabelGap: headerLabel.gap,
        dropPadding: [drop.paddingTop, drop.paddingLeft],
        dropGap: drop.gap,
        footerGap: footer.gap,
        actionGap: actions.gap,
        sourceGap: source.gap,
      };
    }),
  ).toEqual({
    padding: '16px',
    regionGap: '16px',
    metadataGap: '8px',
    detailsGap: '4px',
    textareaPadding: ['8px', '16px'],
    attachmentsGap: '8px',
    headerLabelGap: '4px',
    // The Kerf FileDropZone owns its geometry (HS2-RB7KXZ).
    dropPadding: ['12px', '12px'],
    dropGap: '4px',
    footerGap: '16px',
    actionGap: '8px',
    sourceGap: '8px',
  });
  await composer.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-quick-ticket-composer-wide.png' });
  await page.setViewportSize({ width: 560, height: 760 });
  await expect(form).toBeVisible();
  await composer.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-quick-ticket-composer-narrow.png' });
  await page.setViewportSize({ width: 1280, height: 800 });
  await composer.getByRole('button', { name: 'Create ticket' }).click();
  const createdList = page.getByRole('listbox', { name: 'Recently updated tickets' });
  await expect(createdList).toContainText('Created from the UX demo');
  await expect(
    createdList.locator('[data-component="summary-row"]').first().locator('[data-lucide="bug"]'),
  ).toBeVisible();
  await expect(
    createdList.locator('[data-component="summary-row"]').first().getByRole('button', { name: 'Remove from Up Next' }),
  ).toBeVisible();
  await expect(
    page.locator('[data-demo-event]').filter({ hasText: /HS2-DEMO\d created in Hot Sheet Git/ }),
  ).toBeVisible();
  // HS2-NZMJBJ: several writable sources show a source Select; the last-used one is preselected.
  await page.getByRole('button', { name: /New ticket/ }).click();
  const source = composer.locator('kui-select[name="new-ticket-source"]');
  const sourceWarning = form.locator('.quick-ticket-composer__source-warning [data-component="state-banner"]');
  await expect(source).toHaveJSProperty('value', 'git-local');
  await expect(sourceWarning).toHaveCount(0);
  await source.click();
  await source.locator('.kui-select__option[data-value="github-issues"]').click();
  await expect(source).toHaveJSProperty('value', 'github-issues');
  await expect(sourceWarning).toContainText('Creating in GitHub issues');
  await expect(sourceWarning).toContainText('not the default ticket source (Hot Sheet Git)');
  await form.getByRole('textbox', { name: 'Ticket Title' }).fill('Routed to GitHub');
  await composer.getByRole('button', { name: 'Create ticket' }).click();
  await expect(
    page.locator('[data-demo-event]').filter({ hasText: /HS2-DEMO\d created in GitHub issues/ }),
  ).toBeVisible();
  await page.getByRole('button', { name: /New ticket/ }).click();
  await expect(source).toHaveJSProperty('value', 'github-issues');
  await expect(sourceWarning).toBeVisible();
  await page.getByRole('button', { name: /Cancel/ }).click();
  await expect(source).toHaveCount(0);
  // The demo settings switch to the single-source variant, which keeps the plain label.
  await page.locator('[data-action="toggle-settings"]').first().click();
  const sourceCount = page.locator('[data-settings="quick-ticket-composer"] kui-select[name="composer-source-count"]');
  await expect(sourceCount).toHaveJSProperty('value', 'several');
  await sourceCount.evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'one';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect(sourceCount).toHaveJSProperty('value', 'one');
  await page.getByRole('button', { name: /New ticket/ }).click();
  await expect(composer.locator('.quick-ticket-composer__footer')).toContainText('Creating in Hot Sheet Git');
  await expect(source).toHaveCount(0);
  await expect(sourceWarning).toHaveCount(0);
  await page.getByRole('button', { name: /Cancel/ }).click();
  await sourceCount.evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'several';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await page.getByRole('button', { name: /New ticket/ }).click();
  await expect(source).toHaveJSProperty('value', 'github-issues');
  await expect(sourceWarning).toBeVisible();
  await page.getByRole('button', { name: /Cancel/ }).click();
  // HS2-8HHHK3: files staged for git stay listed but block Create on attachment-less GitHub issues.
  await page.getByRole('button', { name: /New ticket/ }).click();
  await expect(source).toHaveJSProperty('value', 'github-issues');
  await source.click();
  await source.locator('.kui-select__option[data-value="git-local"]').click();
  await expect(source).toHaveJSProperty('value', 'git-local');
  await expect(sourceWarning).toHaveCount(0);
  await form
    .getByLabel('Browse attachments for new ticket', { exact: true })
    .setInputFiles({ name: 'demo-proof.png', mimeType: 'image/png', buffer: Buffer.from('demo') });
  await expect(form.getByText('demo-proof.png')).toBeVisible();
  const demoCreate = composer.locator('button[type="submit"]'),
    demoStranded = form.locator('[data-new-ticket-attachments-stranded="true"]'),
    demoRemoveAll = form.getByRole('button', { name: 'Remove all staged attachments' });
  await expect(demoCreate).toHaveJSProperty('disabled', false);
  await source.click();
  await source.locator('.kui-select__option[data-value="github-issues"]').click();
  await expect(source).toHaveJSProperty('value', 'github-issues');
  await expect(demoStranded).toContainText('GitHub issues does not support attachments');
  await expect(form.getByText('demo-proof.png')).toBeVisible();
  await expect(demoCreate).toHaveJSProperty('disabled', true);
  await form.screenshot({ path: 'target/visual-captures/hs2-8hhhk3-ux-demo-stranded.png' });
  await source.click();
  await source.locator('.kui-select__option[data-value="git-local"]').click();
  await expect(demoStranded).toHaveCount(0);
  await expect(form.getByText('demo-proof.png')).toBeVisible();
  await expect(demoCreate).toHaveJSProperty('disabled', false);
  await source.click();
  await source.locator('.kui-select__option[data-value="github-issues"]').click();
  await demoRemoveAll.click();
  await expect(page.getByText('Staged attachments removed', { exact: true })).toBeVisible();
  await expect(form.getByText('demo-proof.png')).toHaveCount(0);
  await expect(demoCreate).toHaveJSProperty('disabled', false);
  await page.getByRole('button', { name: /Cancel/ }).click();
  await page.getByRole('button', { name: /New ticket/ }).click();
  await page.getByRole('textbox', { name: 'Ticket Title' }).fill('Discard this');
  const cancel = page.getByRole('button', { name: /Cancel/ });
  await expect(cancel.locator('[data-lucide="x"]')).toHaveCount(0);
  await cancel.click();
  await expect(page.getByText('Ticket creation cancelled', { exact: true })).toBeVisible();
  await expect(page.getByRole('textbox', { name: 'Ticket Title' })).toHaveCount(0);
  const launcher = page.getByRole('button', { name: /New ticket/ });
  await expect(launcher).toHaveCSS('cursor', 'pointer');
  await launcher.click();
  await expect(page.getByRole('textbox', { name: 'Ticket Title' })).toBeFocused();
  await expect(page.getByRole('textbox', { name: 'Details' })).toHaveValue('');
  await expect(page.getByRole('button', { name: 'Add new ticket to Up Next' })).toHaveAttribute(
    'aria-pressed',
    'false',
  );
});

test('keeps QuickTicketComposer modal focus and dismissal in Kerf DialogSurface order (HS2-CR912H)', async ({
  page,
  browserName,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/ux-demo?component=quick-ticket-composer');
  const launcher = page.getByRole('button', { name: /New ticket/ });
  const dialog = page.getByRole('dialog', { name: 'Create ticket' });
  // WebKit never focuses a button on a mouse click, so focus would rightly return to the body. Open
  // from the keyboard so both engines assert the return to the launcher (HS2-8Z6TYM).
  const openFromLauncher = async () => {
    await launcher.focus();
    await page.keyboard.press('Enter');
  };
  await openFromLauncher();
  await expect(dialog).toHaveJSProperty('open', true);
  await expect(dialog.getByRole('textbox', { name: 'Ticket Title' })).toBeFocused();
  expect(await dialog.evaluate((node) => node.matches(':modal'))).toBe(true);

  await page.evaluate(() => {
    const target = document.querySelector<HTMLElement>('.kui-workbench__rail--left')!;
    target.tabIndex = -1;
    target.focus();
  });
  expect(await dialog.evaluate((host) => host.contains(document.activeElement))).toBe(true);
  await page.mouse.click(8, 8);
  await expect(dialog).toHaveJSProperty('open', true);
  await expect(launcher).not.toBeFocused();
  const title = dialog.getByRole('textbox', { name: 'Ticket Title' });
  const close = dialog.getByRole('button', { name: 'Close' });
  await title.focus();
  // macOS WebKit's plain Tab stops only at text fields; Option+Tab reaches the Close button (HS2-JF409Z).
  await page.keyboard.press(focusTabKey(browserName, { back: true }));
  await expect(close).toBeFocused();
  await page.keyboard.press(focusTabKey(browserName));
  await expect(title).toBeFocused();

  const category = dialog.locator('kui-select[name="new-ticket-category"]');
  await category.locator('.kui-select__trigger').click();
  await expect(category).toHaveAttribute('open', '');
  await page.keyboard.press('Escape');
  await expect(category).not.toHaveAttribute('open');
  await waitForSettledMotion(page);
  await expect(dialog).toHaveJSProperty('open', true);
  await page.screenshot({ path: 'target/visual-captures/hs2-sq71gk-composer-modal-wide.png', fullPage: true });
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await expect(launcher).toBeFocused();

  await openFromLauncher();
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog).toBeHidden();
  await expect(launcher).toBeFocused();

  await page.addStyleTag({
    content:
      'body{min-width:0}.demo-shell{display:block}.kui-workbench__rail--left,.kui-workbench__main > .kui-pane > .kui-pane__header,.kui-workbench__main > .kui-pane > .kui-pane__footer,.settings-toggle{display:none}.kui-workbench__main{min-height:0;padding:12px}',
  });
  await launcher.click();
  await expect
    .poll(() =>
      dialog.evaluate((node) => ({
        nativeOpen: (node as HTMLDialogElement).open,
        runningAnimations: node.getAnimations().filter((animation) => animation.playState === 'running').length,
      })),
    )
    .toEqual({ nativeOpen: true, runningAnimations: 0 });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(dialog.getByRole('button', { name: 'Create ticket' })).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-sq71gk-composer-modal-390x844.png' });
  // 200% zoom needs a CDP device-metrics override, which only Chromium offers (HS2-8Z6TYM).
  if (browserName === 'chromium') {
    const cdp = await page.context().newCDPSession(page);
    await cdp.send('Emulation.setDeviceMetricsOverride', {
      width: 195,
      height: 422,
      deviceScaleFactor: 2,
      mobile: false,
    });
    await expect(dialog.getByRole('button', { name: 'Create ticket' })).toBeVisible();
    await page.screenshot({ path: 'target/visual-captures/hs2-sq71gk-composer-modal-200-percent.png' });
  }

  await page.goto('/ux-demo?component=ticket-row');
  await expect
    .poll(() => page.evaluate(() => document.documentElement.classList.contains('wa-scroll-lock')))
    .toBe(false);
});

test('enters, autosaves, and re-enters reader title editing in the TicketReader demo (HS2-0VFPD5)', async ({
  page,
}) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=ticket-reader');
    const reader = page.locator('[data-component="ticket-reader"]');
    const heading = reader.getByRole('heading', { name: 'Build TicketReader component and UX demo' });
    await expect(heading).toBeVisible();
    // The editor keeps the static reader title's typography and reading width (HS2-R8M8HB), in both the
    // standard and the large reader text sizes.
    const typography = (node: Element) => {
      const style = getComputedStyle(node);
      return {
        fontSize: style.fontSize,
        fontWeight: style.fontWeight,
        lineHeight: style.lineHeight,
        maxWidth: style.maxWidth,
      };
    };
    const textSizeToggle = reader.locator('[data-action="toggle-reader-text-size"]');
    for (const largeText of [true, false]) {
      await textSizeToggle.click();
      await expect(reader).toHaveAttribute('data-large-text', String(largeText));
      const staticTitle = await heading.evaluate(typography);
      expect(parseFloat(staticTitle.fontSize)).toBeGreaterThan(16);
      await heading.dblclick();
      const editor = reader.locator('.ticket-inspector__title-input');
      await expect(editor).toBeFocused();
      expect(await editor.evaluate(typography)).toEqual(staticTitle);
      await editor.blur();
      await expect(heading).toBeVisible();
    }
    await heading.dblclick();
    const titleEditor = reader.locator('.ticket-inspector__title-input');
    await expect(titleEditor).toBeVisible();
    await expect(titleEditor).toBeFocused();
    await expect(titleEditor).toHaveJSProperty('value', 'Build TicketReader component and UX demo');
    const box = (await titleEditor.boundingBox())!;
    expect(box.x + box.width).toBeLessThanOrEqual(width);
    await reader.screenshot({ path: `target/visual-captures/hs2-0vfpd5-reader-title-editing-${width}.png` });
    await titleEditor.fill(`Reader title at ${width}`);
    await titleEditor.blur();
    await expect(reader.getByRole('heading', { name: `Reader title at ${width}` })).toBeVisible();
    await expect(reader.locator('.ticket-inspector__title-input')).toHaveCount(0);
    // Keyboard re-entry starts from the saved title, and the sidebar inspector's title is untouched.
    await reader.getByRole('heading', { name: `Reader title at ${width}` }).press('Enter');
    await expect(reader.locator('.ticket-inspector__title-input')).toHaveJSProperty(
      'value',
      `Reader title at ${width}`,
    );
    await reader.locator('.ticket-inspector__title-input').blur();
    await page.goto('/ux-demo?component=ticket-inspector');
    await expect(
      page.locator('[data-component="ticket-inspector"]').getByRole('heading', { name: /Build TicketList/ }),
    ).toBeVisible();
  }
});

test('wraps a long title in the reader and sidebar title editors at 1280 and 390 (HS2-98ZVPE)', async ({ page }) => {
  const longTitle = 'Ticket Title editor clips long titles on one line at narrow widths in the reader and the sidebar';
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    for (const component of ['ticket-reader', 'ticket-inspector'] as const) {
      await page.goto(`/ux-demo?component=${component}`);
      const surface = page.locator(`[data-component="${component}"]`).first();
      await editLongTitleThroughWrappingEditor(
        page,
        surface,
        () => surface.locator('[data-action="edit-ticket-title"]').dblclick(),
        longTitle,
      );
      // Keyboard re-entry still opens the editor on the saved single-line title.
      await surface.locator('[data-action="edit-ticket-title"]').press('Enter');
      const editor = surface.getByRole('textbox', { name: 'Ticket Title' });
      await expect(editor).toBeFocused();
      expect(await editor.evaluate((node: HTMLTextAreaElement) => node.value.includes('\n'))).toBe(false);
      await surface
        .locator('[data-component="ticket-inspector-header"]')
        .screenshot({ path: test.info().outputPath(`hs2-98zvpe-${component}-editing-${width}.png`) });
      await editor.blur();
    }
  }
});

test('navigates, toggles, closes, and reopens TicketInspector', async ({ page }) => {
  await page.goto('/ux-demo?component=ticket-inspector');
  const inspector = page.locator('[data-component="ticket-inspector"]');
  await expect(inspector).toContainText('Build TicketList and TicketBoard');
  const detailsParagraph = inspector.locator('.ticket-info-panel__details-surface .markdown-preview > p').first();
  await expect(detailsParagraph).toHaveCSS('margin-top', '16px');
  await expect(detailsParagraph).toHaveCSS('margin-bottom', '16px');
  await inspector.getByRole('heading', { name: /Build TicketList/ }).dblclick();
  const titleEditor = inspector.getByRole('textbox', { name: 'Ticket Title' });
  await titleEditor.fill('Autosaved inspector title');
  await titleEditor.blur();
  await expect(inspector.getByRole('heading', { name: 'Autosaved inspector title' })).toBeVisible();
  await inspector.getByRole('button', { name: 'Add tag' }).click();
  const tagDialog = page.getByRole('dialog', { name: 'Add tag' }),
    tagEditor = tagDialog.getByRole('combobox', { name: 'Tag Name' });
  await expect(tagEditor).toBeFocused();
  expect(
    await tagDialog.evaluate((node) => {
      const editor = getComputedStyle(document.querySelector('[data-component="ticket-tag-editor"]')!),
        list = node.querySelector<HTMLElement>('[data-component="list"]')!,
        field = node.querySelector<HTMLElement>('[data-component="combobox"]')!,
        input = getComputedStyle(field.querySelector('input')!);
      // Kerf List spaces the title from the Combobox; the Combobox owns its field and hint
      // while AnchoredSurface owns the frame (HS2-C32ERK).
      return {
        editorGap: editor.gap,
        titleGap: getComputedStyle(list).gap,
        label: field.querySelector('label')?.textContent,
        inputPadding: input.paddingLeft,
        contained: field.getBoundingClientRect().right <= node.getBoundingClientRect().right,
      };
    }),
  ).toEqual({
    editorGap: '8px',
    titleGap: '16px',
    label: 'Tag Name',
    inputPadding: '8px',
    contained: true,
  });
  await tagDialog.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-ticket-tag-editor-wide.png' });
  const addTagButton = inspector.getByRole('button', { name: 'Add tag' });
  await page.keyboard.press('Escape');
  await page.setViewportSize({ width: 390, height: 844 });
  await addTagButton.scrollIntoViewIfNeeded();
  await addTagButton.click();
  await expect(tagEditor).toBeFocused();
  await tagDialog.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-ticket-tag-editor-narrow.png' });
  await page.keyboard.press('Escape');
  await page.setViewportSize({ width: 1280, height: 720 });
  await addTagButton.scrollIntoViewIfNeeded();
  await addTagButton.click();
  await expect(tagEditor).toBeFocused();
  await tagEditor.fill('regression');
  await tagEditor.press('Enter');
  await expect(inspector.locator('.tag-chip[data-item-id="regression"]')).toBeVisible();
  await inspector.locator('.tag-chip[data-item-id="client"] [data-action="remove-tag-chip"]').click();
  await expect(inspector.locator('.tag-chip[data-item-id="client"]')).toHaveCount(0);
  await expect(inspector.getByRole('tab', { name: 'Info' })).toHaveAttribute('aria-selected', 'true');
  expect(
    await inspector.evaluate((node) => {
      const header = getComputedStyle(node.querySelector('.ticket-inspector__header')!),
        title = getComputedStyle(node.querySelector('.ticket-inspector__title')!),
        tabs = getComputedStyle(node.querySelector('.ticket-inspector__tabs')!),
        tabsFrame = getComputedStyle(node.querySelector('.ticket-inspector__tabs-frame')!),
        tabRail = getComputedStyle(node.querySelector('.ticket-inspector__tabs .kui-tab-bar__tabs')!),
        tabSelect = getComputedStyle(node.querySelector('.ticket-inspector__tabs .kui-tab-bar-item__select')!);
      return {
        headerBottom: header.paddingBottom,
        titleMargin: [title.marginTop, title.marginLeft, title.marginBottom],
        tabsMargin: [tabs.marginRight, tabs.marginBottom],
        tabsInset: [tabsFrame.paddingLeft, tabsFrame.paddingRight, tabsFrame.paddingBottom],
        tabsPadding: tabs.paddingTop,
        tabRailPadding: tabRail.paddingTop,
        tabGap: tabSelect.gap,
      };
    }),
  ).toEqual({
    // The header holds the title, notices, and tabs under the panel toolbar (HS2-QQW6CT), so the
    // title owns the space below it.
    headerBottom: '0px',
    titleMargin: ['4px', '16px', '16px'],
    tabsMargin: ['0px', '0px'],
    tabsInset: ['8px', '8px', '8px'],
    tabsPadding: '0px',
    tabRailPadding: '1px',
    tabGap: '4px',
  });
  await page.keyboard.press('Escape');
  const captureInspectorShell = async (path: string) => {
    await inspector.evaluate((node) => {
      node.style.height = '560px';
      node.style.minHeight = '0';
      node.style.flex = 'none';
    });
    await inspector.screenshot({ path });
    await inspector.evaluate((node) => {
      node.style.height = '';
      node.style.minHeight = '';
      node.style.flex = '';
    });
  };
  await captureInspectorShell('target/visual-captures/hs2-4y6sm9-ticket-inspector-wide.png');
  await page.setViewportSize({ width: 390, height: 844 });
  await captureInspectorShell('target/visual-captures/hs2-4y6sm9-ticket-inspector-narrow.png');
  await page.setViewportSize({ width: 1280, height: 720 });
  await expect(inspector.locator('[data-component="status-badge"]')).toBeVisible();
  await expect(inspector.locator('kui-select[name="inspector-category"] [data-lucide="sparkles"]')).toHaveCount(2);
  await expect(inspector.locator('kui-select[name="inspector-priority"] [data-lucide="chevron-up"]')).toHaveCount(2);
  await expect(
    inspector.locator('.ticket-category-select .kui-select__icon--selected [data-lucide="sparkles"]'),
  ).toBeVisible();
  await expect(
    inspector.locator('.ticket-priority-select .kui-select__icon--selected [data-lucide="chevron-up"]'),
  ).toBeVisible();
  const selectedSpacing = await inspector.locator('kui-select[name="inspector-category"]').evaluate((node) => {
    const icon = node.querySelector<HTMLElement>('.kui-select__icon--selected')!.getBoundingClientRect();
    const input = node.querySelector<HTMLElement>('.kui-select__value')!.getBoundingClientRect();
    return {
      actual: input.left - icon.right,
      expected: Number.parseFloat(getComputedStyle(document.documentElement).fontSize) * 0.5,
    };
  });
  expect(selectedSpacing.actual).toBeCloseTo(selectedSpacing.expected, 1);
  const category = inspector.locator('kui-select[name="inspector-category"]');
  const fieldLabelGeometry = await category.evaluate((node) => {
    const label = node.querySelector<HTMLElement>('.kui-select__label')!;
    const combobox = node.querySelector<HTMLElement>('.kui-select__trigger')!;
    const labelStyle = getComputedStyle(label);
    const comboboxStyle = getComputedStyle(combobox);
    return {
      labelInset: Number.parseFloat(labelStyle.paddingInlineStart),
      valueInset:
        Number.parseFloat(comboboxStyle.borderInlineStartWidth) + Number.parseFloat(comboboxStyle.paddingInlineStart),
      textTransform: labelStyle.textTransform,
      fontWeight: labelStyle.fontWeight,
    };
  });
  expect(fieldLabelGeometry.labelInset).toBeCloseTo(fieldLabelGeometry.valueInset, 1);
  expect(fieldLabelGeometry.labelInset).toBeCloseTo(9, 1);
  expect(fieldLabelGeometry.textTransform).toBe('uppercase');
  expect(fieldLabelGeometry.fontWeight).toBe('650');
  const selectCaret = await category.evaluate((node) => {
    const caret = node.querySelector<HTMLElement>('.kui-select__caret');
    return caret ? { transform: getComputedStyle(caret).transform, width: caret.getBoundingClientRect().width } : null;
  });
  expect(selectCaret?.transform).toContain('0.5');
  await category.locator('.kui-select__trigger').click();
  const longOption = category.locator('.kui-select__option[data-value="requirement_change"]');
  const optionLayout = await longOption.evaluate((node) => {
    const label = node.querySelector<HTMLElement>('.kui-select__option-label');
    return label
      ? { whiteSpace: getComputedStyle(label).whiteSpace, optionHeight: node.getBoundingClientRect().height }
      : null;
  });
  expect(optionLayout?.whiteSpace).toBe('normal');
  expect(optionLayout!.optionHeight).toBeGreaterThan(40);
  for (const value of ['task', 'requirement_change']) {
    const centerDelta = await category.locator(`.kui-select__option[data-value="${value}"]`).evaluate((node) => {
      const label = node.querySelector<HTMLElement>('.kui-select__option-label')!.getBoundingClientRect();
      const start = node.querySelector<HTMLElement>('.kui-select__icon')!.getBoundingClientRect();
      return Math.abs(label.top + label.height / 2 - (start.top + start.height / 2));
    });
    expect(centerDelta).toBeLessThan(1);
  }
  await page.keyboard.press('Escape');
  await category.evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'bug';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect(
    inspector.locator('.ticket-category-select .kui-select__icon--selected [data-lucide="bug"]'),
  ).toBeVisible();
  await expect(
    inspector.locator('.ticket-category-select .kui-select__icon--selected [data-lucide="sparkles"]'),
  ).toHaveCount(0);
  const priority = inspector.locator('kui-select[name="inspector-priority"]');
  await priority.evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'low';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect(
    inspector.locator('.ticket-priority-select .kui-select__icon--selected [data-lucide="chevron-down"]'),
  ).toBeVisible();
  await expect(
    inspector.locator('.ticket-priority-select .kui-select__icon--selected [data-lucide="chevron-up"]'),
  ).toHaveCount(0);
  await inspector
    .locator('.ticket-info-panel__metadata')
    .screenshot({ path: 'target/visual-captures/hs2-trqdh2-inspector-fields-wide.png' });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(inspector.locator('kui-select[name="inspector-category"]')).toBeVisible();
  await expect(inspector.locator('kui-select[name="inspector-priority"]')).toBeVisible();
  await inspector
    .locator('.ticket-info-panel__metadata')
    .screenshot({ path: 'target/visual-captures/hs2-trqdh2-inspector-fields-narrow.png' });
  await page.setViewportSize({ width: 1280, height: 720 });
  const star = inspector.getByRole('button', { name: 'Remove from Up Next' });
  await star.click();
  await expect(inspector.getByRole('button', { name: 'Add to Up Next' })).toBeVisible();
  const statusMenu = inspector.locator('[data-inspector-status-menu]');
  const statusTrigger = statusMenu.locator(':scope > button');
  await expect(statusTrigger).toHaveAccessibleName('Change Status, Planning');
  await expect(statusTrigger.locator('[data-component="status-badge"]')).toHaveAttribute('data-status', 'started');
  await expect(statusTrigger.locator('[data-component="badge"]')).toHaveAttribute('data-tone', 'warning');
  // Kerf's badge-content trigger keeps a visible keyboard focus ring.
  await statusTrigger.evaluate((node: HTMLElement) => {
    node.focus({ focusVisible: true } as FocusOptions);
  });
  await expect
    .poll(() =>
      statusTrigger.evaluate((node) => {
        const style = getComputedStyle(node);
        return style.outlineStyle !== 'none' && parseFloat(style.outlineWidth) > 0;
      }),
    )
    .toBe(true);
  await statusTrigger.evaluate((node: HTMLElement) => {
    node.blur();
  });
  await statusTrigger.click();
  await expect(statusMenu.locator('[data-ticket-status] .kui-popup-menu__icon [data-lucide]')).toHaveCount(6);
  await statusTrigger.click();
  await expect(statusTrigger).toHaveAttribute('aria-expanded', 'false');
  await statusTrigger.click();
  await expect(statusTrigger).toHaveAttribute('aria-expanded', 'true');
  await statusMenu.locator('[data-ticket-status="started"]').click();
  await expect(statusMenu.locator('[data-started-phase="planning"]')).toBeVisible();
  await expect(
    statusMenu.locator('[data-started-phase="planning"]').locator('xpath=ancestor::*[@role="menu"][1]'),
  ).toHaveCSS('opacity', '1');
  await page.screenshot({ path: 'target/visual-captures/hs2-m414z9-status-menu-wide.png' });
  await page.setViewportSize({ width: 390, height: 844 });
  await statusTrigger.scrollIntoViewIfNeeded();
  await page.screenshot({ path: 'target/visual-captures/hs2-m414z9-status-menu-phone.png' });
  await page.setViewportSize({ width: 1280, height: 720 });
  await expect(statusMenu.locator('.kui-popup-menu__divider')).toHaveCount(1);
  expect(
    await statusMenu
      .locator('[data-ticket-status]')
      .evaluateAll((options) => options.map((option) => option.getAttribute('data-ticket-status'))),
  ).toEqual(['not_started', 'started', 'completed', 'verified', 'backlog', 'archive']);
  await statusMenu.locator('[data-ticket-status="completed"]').click();
  await expect(inspector.locator('[data-component="status-badge"]')).toHaveAttribute('data-status', 'completed');
  await expect(statusTrigger).toHaveAccessibleName('Change Status, Completed');
  await expect(statusTrigger.locator('[data-component="status-badge"]')).toHaveAttribute('data-status', 'completed');
  await expect(inspector.locator('[data-component="ticket-info-panel"]')).toBeVisible();
  const sectionRhythm = await inspector.locator('[data-component="ticket-info-panel"]').evaluate((node) =>
    [...node.querySelectorAll<HTMLElement>('.ticket-info-panel__section')].map((section) => ({
      gap: getComputedStyle(section).rowGap,
      headerHeight: section.querySelector('header')?.getBoundingClientRect().height,
    })),
  );
  expect(sectionRhythm).toHaveLength(3);
  expect(sectionRhythm.map((section) => section.gap)).toEqual(['8px', '6px', '8px']);
  expect(sectionRhythm[0]?.headerHeight).toBeUndefined();
  const categoryLabelHeight = await inspector
    .locator('kui-select[name="inspector-category"]')
    .evaluate((node) => node.querySelector('.kui-select__label')!.getBoundingClientRect().height);
  expect(sectionRhythm[1]?.headerHeight).toBeCloseTo(categoryLabelHeight + 16, 1);
  expect(sectionRhythm[2]?.headerHeight).toBeCloseTo(44, 1);
  await expect(inspector.getByRole('button', { name: 'Block ticket' })).toBeVisible();
  await inspector.getByRole('button', { name: 'Block ticket' }).click();
  const blockedReason = inspector.getByRole('textbox', { name: 'Blocked Reason' });
  await expect(blockedReason).toBeFocused();
  await blockedReason.fill('Waiting for API review.');
  await blockedReason.blur();
  await expect(inspector.locator('[data-blocked-badge]')).toHaveText('Blocked');
  await expect(inspector.getByText('Waiting for API review.')).toBeVisible();
  const blockedSection = inspector.locator('.ticket-info-panel__blocked-section');
  const detailsSection = inspector.locator('.ticket-info-panel__details-section');
  expect((await blockedSection.boundingBox())!.y).toBeLessThan((await detailsSection.boundingBox())!.y);
  // READER_NOTES includes the HS2-EWF0FT multi-line and lettered CHOICE note.
  await expect(inspector.locator('[data-component="ticket-notes"] [data-component="note-card"]')).toHaveCount(7);
  const firstNote = inspector.locator('[data-component="ticket-notes"] [data-component="note-card"]').first();
  const firstNoteBody = firstNote.locator('.note-card__body');
  await expect(firstNoteBody).toHaveAttribute('aria-label', 'Edit note');
  await expect(firstNote.locator('[data-action="open-ticket-reader"]')).toHaveCount(0);
  await firstNoteBody.press('Enter');
  await expect(firstNote.getByRole('textbox', { name: 'Note body' })).toBeFocused();
  await firstNote.getByRole('textbox', { name: 'Note body' }).fill('Autosaved inspector note');
  await firstNote.getByRole('textbox', { name: 'Note body' }).blur();
  await expect(firstNote).toContainText('Autosaved inspector note');
  await inspector.getByRole('button', { name: 'Add Note', exact: true }).last().click();
  await expect(page.getByText('Note composer requested')).toBeVisible();
  await inspector.getByRole('tab', { name: 'Timeline' }).click();
  await expect(inspector.locator('[data-component="ticket-timeline"]')).toBeVisible();
  await expect(inspector.getByRole('heading', { name: 'Timeline' })).toBeVisible();
  await expect(inspector.locator('.ticket-timeline__list > li')).toHaveCount(4);
  await expect(inspector.getByText('4 events total')).toBeVisible();
  await expect(inspector.locator('.ticket-timeline__list > li').first()).toContainText('Claude started work');
  await inspector.getByRole('tab', { name: 'Code Review' }).click();
  await expect(inspector.locator('[data-component="ticket-code-review"] .ticket-code-review__commit')).toHaveCount(2);
  await inspector.getByRole('button', { name: 'Open 2 commit bundle 92ed71a through c4a38be in Glassbox' }).click();
  await expect(page.getByText('Commit range opened in Glassbox')).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-pg1hkj-code-review-wide.png', fullPage: true });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(inspector.locator('[data-component="ticket-code-review"]')).toBeVisible();
  await expect(inspector.locator('[data-commit-sha]').first().locator('strong')).toHaveCSS('overflow-wrap', 'anywhere');
  await page.screenshot({ path: 'target/visual-captures/hs2-pg1hkj-code-review-narrow.png', fullPage: true });
  await page.setViewportSize({ width: 1280, height: 720 });
  await inspector.getByRole('tab', { name: 'Attachments' }).click();
  await expect(inspector.locator('[data-component="ticket-attachments"]')).toBeVisible();
  await expect(inspector.getByRole('heading', { name: 'Attachments' })).toBeVisible();
  await expect(inspector.locator('[data-attachment-id]')).toHaveCount(2);
  await expect(inspector.getByLabel('2 attachments')).toBeVisible();
  await expect(inspector.locator('[data-action="toggle-inspector-up-next"]')).toHaveCount(0);
  await inspector.getByRole('button', { name: 'Hide Ticket Inspector' }).click();
  await expect(inspector).toHaveCount(0);
  await page.getByRole('button', { name: 'Open Ticket Inspector' }).click();
  const reopened = page.locator('[data-component="ticket-inspector"]');
  await expect(reopened).toBeVisible();
  await reopened.getByRole('tab', { name: 'Info' }).click();
  await expect(
    reopened.locator('.ticket-category-select .kui-select__icon--selected [data-lucide="bug"]'),
  ).toBeVisible();
  await expect(
    reopened.locator('.ticket-priority-select .kui-select__icon--selected [data-lucide="chevron-down"]'),
  ).toBeVisible();
  await expect(reopened.locator('[data-component="status-badge"]')).toHaveAttribute('data-status', 'completed');
  await expect(reopened.getByRole('button', { name: 'Open Ticket Reader', exact: true })).toBeVisible();
  await reopened.getByRole('button', { name: 'Open Ticket Reader', exact: true }).click();
  await expect(page).toHaveURL('/ux-demo?component=ticket-reader');
  await expect(page.locator('[data-component="ticket-reader"]')).toBeVisible();
});

test('shows the unmerged worktree commit state in the TicketCodeReview demo (HS2-0WZRK5)', async ({ page }) => {
  for (const [width, name] of [
    [1280, 'wide'],
    [390, 'narrow'],
  ] as const) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=ticket-code-review');
    const review = page.locator('[data-component="ticket-code-review"]').first();
    await expect(review.locator('[data-unmerged-notice]')).toHaveText(
      '1 commit is not merged into this checkout yet (worktree-review-follow-up in review-follow-up).',
    );
    const chip = review.locator('li[data-commit-sha="eee5555"] .ticket-code-review__unmerged');
    await expect(chip).toContainText('Unmerged · worktree-review-follow-up in review-follow-up');
    await expect(chip.locator('[data-lucide="folder-git-2"]')).toBeVisible();
    const fits = await chip.evaluate((node) => {
      const box = node.getBoundingClientRect(),
        row = node.closest('li')!.getBoundingClientRect();
      return box.right <= row.right + 0.5 && box.left >= row.left - 0.5;
    });
    await review.screenshot({ path: `target/visual-captures/hs2-0wzrk5-demo-${name}.png` });
    expect(fits).toBe(true);
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
  }
});

test('aligns timeline duration and usage labels through wide and phone widths (HS2-K3Y609, HS2-XQTCBA)', async ({
  page,
}) => {
  for (const [width, name] of [
    [1280, 'wide'],
    [768, 'medium'],
    [390, 'narrow'],
    [1280, 'wide-return'],
  ] as const) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=ticket-timeline');
    // The "With AI Usage" example, which a later "Work Under Way" example follows (HS2-TE86WX).
    const timeline = page.locator('[data-component="ticket-timeline"]').filter({ hasText: 'Initial testing' }),
      duration = timeline.locator('.ticket-timeline__duration').first(),
      usage = timeline.locator('.ticket-timeline__usage').first();
    await expect(duration.locator('[data-component="text"]')).toHaveAttribute('data-size', 'compact');
    await expect(duration).toContainText('48m');
    const fits = await duration.evaluate((node) => {
      const label = node.getBoundingClientRect(),
        rail = node.closest('li')!.getBoundingClientRect();
      return label.left >= rail.left && label.right <= rail.right + 1;
    });
    expect(fits).toBe(true);
    const alignment = await usage.evaluate((node) => {
      const left = (element: Element) => Math.round(element.getBoundingClientRect().left);
      return {
        usage: left(node),
        title: left(node.closest('li')!.querySelector(':scope > div strong')!),
      };
    });
    expect(alignment.usage).toBe(alignment.title);
    await timeline.screenshot({ path: `target/visual-captures/hs2-k3y609-timeline-${name}.png` });
  }
});

test('uses canonical spacing in the standalone TicketCodeReview demo (HS2-4Y6SM9, HS2-737H3X)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=ticket-code-review');
  const review = page.locator('[data-component="ticket-code-review"]').first();
  await expect(review).toBeVisible();
  const spacing = await review.evaluate((node) => {
    const evidence = getComputedStyle(node.querySelector<HTMLElement>('.ticket-code-review__evidence')!),
      evidenceItem = getComputedStyle(node.querySelector<HTMLElement>('.ticket-code-review__evidence-grid span')!),
      range = getComputedStyle(node.querySelector<HTMLElement>('.ticket-code-review__range')!),
      rangeItem = getComputedStyle(node.querySelector<HTMLElement>('.ticket-code-review__range-item')!),
      commit = getComputedStyle(node.querySelector<HTMLElement>('.ticket-code-review__commit')!),
      summary = getComputedStyle(node.querySelector<HTMLElement>('.ticket-code-review__commit-summary')!);
    return {
      evidenceMargin: evidence.marginBottom,
      evidencePadding: evidence.padding,
      evidenceItemGap: evidenceItem.gap,
      rangePadding: range.padding,
      rangeGap: range.gap,
      rangeItemMargin: rangeItem.margin,
      commitPadding: commit.padding,
      commitGap: commit.gap,
      summaryGap: summary.gap,
    };
  });
  expect(spacing).toEqual({
    evidenceMargin: '16px',
    evidencePadding: '8px 16px',
    evidenceItemGap: '4px',
    rangePadding: '8px 16px',
    rangeGap: '8px',
    rangeItemMargin: '8px 0px 4px',
    commitPadding: '8px 17px',
    commitGap: '8px',
    summaryGap: '4px',
  });
  await review.screenshot({ path: 'target/visual-captures/hs2-737h3x-ticket-code-review-wide.png' });
  // One 17px left text/icon edge and one right edge for the evidence, bundles, commits, and the diff
  // tool footnote, with no inspector heading (HS2-XZTWTY, HS2-PB0VY5, HS2-SHV8J7, HS2-E9F1T3).
  const edges = () =>
    review.evaluate((node) => {
      const base = node.querySelector('.ticket-code-review__section')!.getBoundingClientRect(),
        rect = (selector: string) => node.querySelector(selector)!.getBoundingClientRect(),
        text = (target: string | Element) => {
          const range = document.createRange();
          range.selectNodeContents(typeof target === 'string' ? node.querySelector(target)! : target);
          return range.getBoundingClientRect();
        },
        left = (box: DOMRect) => Math.round(box.left - base.left),
        right = (box: DOMRect) => Math.round(base.right - box.right);
      const footnote = node.querySelector('.ticket-code-review__footnotes p')!;
      return {
        left: [
          left(text('.ticket-code-review__evidence h3')),
          left(rect('.ticket-code-review__evidence-grid svg')),
          left(rect('.ticket-code-review__range svg')),
          left(rect('.ticket-code-review__graph svg')),
          left(text(footnote)),
        ],
        right: [
          right(rect('.ticket-code-review__range svg:last-child')),
          right(rect('.ticket-code-review__commit > button svg')),
        ],
        footnoteText: footnote.textContent,
        headings: node.querySelectorAll('.ticket-code-review__header').length,
      };
    });
  const expectedEdges = {
    left: [17, 17, 17, 17, 17],
    right: [17, 17],
    footnoteText: 'Code reviews open in Glassbox.',
    headings: 0,
  };
  await expect.poll(edges).toEqual(expectedEdges);
  await page.setViewportSize({ width: 390, height: 844 });
  await expect.poll(edges).toEqual(expectedEdges);
  await expect
    .poll(() =>
      review.evaluate((node) => {
        const box = node.getBoundingClientRect();
        return box.left >= 0 && box.right <= innerWidth;
      }),
    )
    .toBe(true);
  await review.screenshot({ path: 'target/visual-captures/hs2-737h3x-ticket-code-review-narrow.png' });
});

test('renders standalone ticket metadata and inspector-section demos', async ({ page }) => {
  for (const [id, component] of [
    ['ticket-category-select', 'ticket-category-select'],
    ['ticket-priority-select', 'ticket-priority-select'],
    ['ticket-status-menu', 'ticket-status-menu'],
    ['ticket-info-panel', 'ticket-info-panel'],
    ['ticket-timeline', 'ticket-timeline'],
    ['ticket-code-review', 'ticket-code-review'],
    ['attachment-gallery', 'attachment-gallery'],
    ['ticket-attachments', 'ticket-attachments'],
  ] as const) {
    await page.goto(`/ux-demo?component=${id}`);
    await expect(
      page
        .locator(`[data-component="${component}"]`)
        .or(page.locator(`.${component}`))
        .first(),
    ).toBeVisible();
  }
  await expect(page.getByRole('button', { name: 'Edit Batch Label Brian · Round 1 · Problem evidence' })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Edit Batch Label Corrected implementation' })).toBeVisible();
  await expect(
    page.getByRole('button', { name: 'Edit Batch Label System · Batch 1 · Problem evidence' }),
  ).toBeVisible();
  await expect(page.getByRole('button', { name: 'Edit Batch Label Legacy / Uncategorized' })).toBeVisible();
  const annotatedCard = page
    .getByRole('region', { name: 'Editable' })
    .getByRole('button', { name: 'Open wide-layout.svg in media gallery, 2 annotations' });
  await expect(annotatedCard.locator('.ticket-attachments__annotation-marker [data-lucide="pencil"]')).toBeVisible();
  await page
    .locator('.kui-workbench__main')
    .screenshot({ path: 'target/visual-captures/hs2-6fp1kt-attachment-batches-final-wide.png' });
  await page.evaluate(
    () =>
      new Promise<void>((resolve) =>
        requestAnimationFrame(() =>
          requestAnimationFrame(() => {
            resolve();
          }),
        ),
      ),
  );
  // The demo also renders the append-only variant (HS2-HSA64D); drive the editable one.
  const editableDemo = page.getByRole('region', { name: 'Editable', exact: true }),
    surface = editableDemo.locator('[data-component="ticket-attachments"]').first(),
    dragged = surface.locator('[data-component="ticket-attachment-item"][data-drag-attachment-id="wide"]');
  await dragged.evaluate((node) =>
    node.dispatchEvent(new DragEvent('dragstart', { bubbles: true, dataTransfer: new DataTransfer() })),
  );
  const newGroup = editableDemo.locator('[data-attachment-new-group-drop-target]');
  await expect(newGroup).toBeVisible();
  await expect(page.locator('input[type="checkbox"]')).toHaveCount(0);
  await surface.screenshot({ path: 'target/visual-captures/hs2-c0r4mx-drag-new-group.png' });
  await newGroup.evaluate((node) =>
    node.dispatchEvent(new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: new DataTransfer() })),
  );
  await expect(editableDemo.locator('[data-attachment-group-drop-target]')).toHaveCount(5);
  await expect(page.getByRole('button', { name: 'Edit Batch Label New group' })).toBeVisible();
  await surface.screenshot({ path: 'target/visual-captures/hs2-c0r4mx-regrouped-final.png' });
  const item = page.locator('[data-attachment-id="demo-video"]'),
    trigger = item.getByRole('button', { name: 'More Actions for choppy.mov' });
  await expect(item.getByRole('button')).toHaveCount(1);
  // An icon-only Kerf Button names the trigger (HS2-K9HSXZ).
  await expect(trigger).toBeVisible();
  await expect(item.locator('.kui-button[data-icon-only] [data-lucide="more-horizontal"]')).toBeVisible();
  await trigger.click();
  let menu = page.locator('[data-context-menu="attachment"]');
  await expect(menu.getByRole('menuitem')).toHaveCount(6);
  await expect(menu.getByRole('menuitem').allTextContents()).resolves.toEqual([
    'Open',
    'Download',
    'Copy reference',
    'Rename',
    'Show in file manager',
    'Remove',
  ]);
  const gridVideo = page.locator('.ticket-attachments__image-grid video').first();
  await expect(gridVideo).toBeVisible();
  await expect(gridVideo).toHaveAttribute('poster', '/ux-gallery-preview.svg?variant=video');
  expect(await gridVideo.evaluate((node) => (node as HTMLVideoElement).paused)).toBe(true);
  expect(await gridVideo.evaluate((node) => (node as HTMLVideoElement).autoplay)).toBe(false);
  await menu.getByRole('menuitem', { name: 'Copy reference' }).click();
  await expect(menu).toHaveCount(0);
  await surface.screenshot({ path: 'target/visual-captures/hs2-j978e9-annotation-grid-marker.png' });
  await page.setViewportSize({ width: 390, height: 844 });
  // Kerf 5.0.0-beta.56 collapses the catalog sidebar into a transient overlay on a small screen.
  await expect(page.locator('[data-component="catalog"]')).toHaveAttribute('data-sidebar-collapsed', 'true');
  const batchHeader = page.locator('.ticket-attachments__batch').first(),
    batchTitle = batchHeader.getByRole('heading', { level: 3 }),
    batchPurpose = batchHeader.locator('kui-select[name="attachment-batch-purpose"]');
  await expect
    .poll(async () => ((await batchPurpose.boundingBox())?.y ?? 0) - ((await batchTitle.boundingBox())?.y ?? 0))
    .toBeGreaterThan(0);
  await item.scrollIntoViewIfNeeded();
  await item.click({ button: 'right' });
  menu = page.locator('[data-context-menu="attachment"]');
  await expect(menu.getByRole('menu').first()).toBeVisible();
  await expect(menu.getByRole('menuitem')).toHaveCount(6);
  await page.screenshot({
    path: 'target/visual-captures/hs2-6fp1kt-attachment-batches-final-narrow.png',
    fullPage: true,
  });
});

test('styles and edits attachment group labels while preserving drag regrouping', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=ticket-attachments');
  const surface = page
      .getByRole('region', { name: 'Editable', exact: true })
      .locator('[data-component="ticket-attachments"]'),
    groups = surface.locator('[data-attachment-group-drop-target]'),
    first = groups.first();
  await expect(first).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
  await expect(surface.locator('[data-lucide="grip-vertical"]')).toHaveCount(0);
  const title = first.getByRole('button', { name: /Edit Batch Label/ }),
    purpose = first.locator('kui-select[name="attachment-batch-purpose"]');
  // The medium Kerf Text heading restores the 16px batch title while retaining label wrapping.
  await expect(first.getByRole('heading', { level: 3 })).toHaveCSS('font-size', '16px');
  await expect(first.getByRole('heading', { level: 3 })).toHaveCSS('font-weight', '600');
  await expect(surface.getByRole('button', { name: 'More Actions for choppy.mov' })).toHaveAttribute(
    'title',
    'More actions for choppy.mov',
  );
  expect((await purpose.boundingBox())!.width).toBeLessThan((await first.boundingBox())!.width);
  await title.dblclick();
  const editor = first.getByRole('textbox', { name: /Batch Label/ });
  await expect(editor).toBeFocused();
  await editor.fill('Discarded label');
  await editor.press('Escape');
  await expect(first.getByRole('button', { name: /Brian · Round 1 · Problem evidence/ })).toBeVisible();
  await expect(first.getByRole('button', { name: /Brian · Round 1 · Problem evidence/ })).toBeFocused();
  await first.getByRole('button', { name: /Edit Batch Label/ }).dblclick();
  await editor.fill('Human review evidence');
  await editor.press('Enter');
  await expect(first.getByRole('button', { name: 'Edit Batch Label Human review evidence' })).toBeVisible();
  await expect(first.getByRole('button', { name: 'Edit Batch Label Human review evidence' })).toBeFocused();
  await page.locator('h2').first().click();
  await page.evaluate(
    () =>
      new Promise<void>((resolve) =>
        requestAnimationFrame(() =>
          requestAnimationFrame(() => {
            resolve();
          }),
        ),
      ),
  );
  const dragged = surface.locator('[data-component="ticket-attachment-item"][data-drag-attachment-id]').first();
  await dragged.evaluate((node) =>
    node.dispatchEvent(new DragEvent('dragstart', { bubbles: true, dataTransfer: new DataTransfer() })),
  );
  const activeTarget = groups.nth(1);
  await activeTarget.evaluate((node) =>
    node.dispatchEvent(
      new DragEvent('dragover', { bubbles: true, cancelable: true, dataTransfer: new DataTransfer() }),
    ),
  );
  await expect(activeTarget).toHaveAttribute('data-drag-over', 'true');
  await expect(activeTarget).not.toHaveCSS('outline-style', 'none');
  await expect(surface.locator('[data-attachment-new-group-drop-target]')).toBeVisible();
  await surface.screenshot({ path: 'target/visual-captures/hs2-c0r4mx-feedback-wide.png' });
  await page.setViewportSize({ width: 390, height: 844 });
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.mouse.move(2, 2);
  await expect(first.getByRole('button', { name: 'Edit Batch Label Human review evidence' })).toBeVisible();
  expect((await purpose.boundingBox())!.width).toBeLessThan((await first.boundingBox())!.width);
  await surface.screenshot({ path: 'target/visual-captures/hs2-c0r4mx-feedback-narrow.png' });
});

test('keeps a demo attachment label edit open across a late catalog rerender (HS2-SG0AZY)', async ({ page }) => {
  // A catalog display change rerenders the whole demo. Apply one after the editor is open and typed
  // into, without moving focus, so the rerender deterministically lands mid-edit.
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=ticket-attachments');
  const surface = page
      .getByRole('region', { name: 'Editable', exact: true })
      .locator('[data-component="ticket-attachments"]'),
    first = surface.locator('[data-attachment-group-drop-target]').first();
  await first.getByRole('button', { name: /Edit Batch Label/ }).dblclick();
  const editor = first.getByRole('textbox', { name: /Batch Label/ });
  await expect(editor).toBeFocused();
  await editor.fill('Typed before the rerender');
  await page.evaluate(() => {
    document.querySelector<HTMLElement>('[data-action="catalog-toggle-theme"]')!.click();
  });
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
  await page.evaluate(
    () =>
      new Promise<void>((resolve) =>
        requestAnimationFrame(() =>
          requestAnimationFrame(() => {
            resolve();
          }),
        ),
      ),
  );
  await expect(editor).toBeVisible();
  await expect(editor).toBeFocused();
  await expect(editor).toHaveValue('Typed before the rerender');
  await expect(first).toHaveAttribute('data-editing-label', 'true');
  await editor.press('Escape');
  await expect(first.getByRole('button', { name: /Brian · Round 1 · Problem evidence/ })).toBeFocused();
  await expect(first).not.toHaveAttribute('data-editing-label', /.*/);
});

test('resolves the seeded label conflict in the TicketAttachments demo (HS2-9DQXGY)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=ticket-attachments');
  const example = page.getByRole('region', { name: 'Label Conflict', exact: true }),
    card = example.locator('[data-component="ticket-field-conflict"]');
  await expect(card).toContainText('Resolve attachment label conflict');
  await expect(card).toContainText('Repro on WebKit');
  await expect(card).toContainText('Repro on Safari 17');
  await card.getByRole('textbox', { name: 'Merged attachment label' }).fill('Repro on Safari 17 and WebKit');
  await card.getByRole('button', { name: 'Apply Merged Value' }).click();
  await expect(card).toHaveCount(0);
  await expect(example.getByRole('heading', { level: 3 })).toHaveText('Repro on Safari 17 and WebKit');
});

test('shows append-only and unsupported attachment variants in the TicketAttachments demo (HS2-HSA64D)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=ticket-attachments');
  const appendOnly = page.getByRole('region', { name: 'Append-Only Provider (GitHub Assets Repository)', exact: true }),
    unsupported = page.getByRole('region', { name: 'Provider Without Attachments', exact: true });
  await expect(appendOnly.getByLabel('Browse and add attachments')).toHaveCount(1);
  await expect(appendOnly.getByLabel('Drop or browse attachments')).toHaveCount(1);
  await expect(appendOnly.getByRole('button', { name: /More Actions for/ })).toHaveCount(0);
  await expect(appendOnly.locator('[draggable="true"]')).toHaveCount(0);
  // No regroup targets render where attachments cannot be edited (HS2-0RTH3J).
  await expect(appendOnly.locator('[data-attachment-group-drop-target]')).toHaveCount(0);
  await expect(appendOnly.locator('[data-attachment-new-group-drop-target]')).toHaveCount(0);
  await expect(appendOnly.getByText('New group', { exact: true })).toHaveCount(0);
  await expect(appendOnly.locator('kui-select[name="attachment-batch-purpose"] .kui-select__trigger')).toBeDisabled();
  const link = appendOnly.getByRole('link', { name: 'trace.log' });
  await expect(link).toHaveAttribute('target', '_blank');
  await expect(link).toHaveCSS('cursor', 'pointer');
  await appendOnly.locator('[data-component="ticket-attachment-item"]').first().click({ button: 'right' });
  await expect(page.locator('[data-context-menu="attachment"]')).toHaveCount(0);
  // Media stays viewable in the gallery.
  await expect(appendOnly.locator('[data-action="open-attachment-gallery"]')).toHaveCount(1);
  await expect(unsupported.getByText('This provider does not support attachment actions.')).toBeVisible();
  await expect(unsupported.getByLabel('Browse and add attachments')).toHaveCount(0);
  await appendOnly.scrollIntoViewIfNeeded();
  await appendOnly.screenshot({ path: 'target/visual-captures/hs2-hsa64d-demo-append-only-wide.png' });
  await page.setViewportSize({ width: 390, height: 844 });
  await appendOnly.scrollIntoViewIfNeeded();
  await expect(link).toBeVisible();
  await appendOnly.screenshot({ path: 'target/visual-captures/hs2-hsa64d-demo-append-only-narrow.png' });
});

test('shows the delete-only attachment variant with its reduced row menu (HS2-51ADSG)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=ticket-attachments');
  const deleteOnly = page.getByRole('region', { name: 'Delete-Only Provider (Jira)', exact: true }),
    menu = page.locator('[data-context-menu="attachment"]');
  await expect(deleteOnly.getByRole('button', { name: /More Actions for/ })).toHaveCount(2);
  await expect(deleteOnly.locator('[draggable="true"]')).toHaveCount(0);
  await expect(deleteOnly.locator('[data-attachment-group-drop-target]')).toHaveCount(0);
  await expect(deleteOnly.getByRole('link', { name: 'server.log' })).toHaveAttribute('target', '_blank');
  await deleteOnly.getByRole('button', { name: 'More Actions for server.log' }).click();
  await expect(menu).toHaveAttribute('data-kind', 'remote');
  await expect(menu.locator('[data-item-id]')).toHaveCount(3);
  await expect(menu.locator('[data-item-id="rename"]')).toHaveCount(0);
  await page.keyboard.press('Escape');
  await expect(menu).toHaveCount(0);
  // A right-click on the row opens the same reduced menu at the pointer.
  await deleteOnly.locator('[data-component="ticket-attachment-item"]').first().click({ button: 'right' });
  await expect(menu).toHaveAttribute('data-kind', 'remote');
  await page.keyboard.press('Escape');
  await deleteOnly.scrollIntoViewIfNeeded();
  await deleteOnly.screenshot({ path: 'target/visual-captures/claude/hs2-51adsg-demo-delete-only-wide.png' });
  await page.setViewportSize({ width: 390, height: 844 });
  await deleteOnly.scrollIntoViewIfNeeded();
  await deleteOnly.screenshot({ path: 'target/visual-captures/claude/hs2-51adsg-demo-delete-only-narrow.png' });
});

for (const theme of ['light', 'dark'] as const) {
  test(`keeps the gallery filename legible with Kerf dark tone in ${theme} (HS2-V5VS0A)`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: theme });
    await page.addInitScript((value) => {
      localStorage.setItem('hotsheet.ux-demo.display', JSON.stringify({ theme: value }));
    }, theme);
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto('/ux-demo?component=attachment-gallery');
    const gallery = page.locator('[data-component="attachment-gallery"]'),
      filename = gallery.locator('.attachment-gallery__filename'),
      filenameText = filename.locator('.kui-toolbar-text__text');
    await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
    await expect(filename).toHaveAttribute('data-tone', 'dark');
    await expect(filename).toHaveCSS('color', 'rgb(255, 255, 255)');
    await gallery.screenshot({ path: `target/visual-captures/hs2-v5vs0a-gallery-${theme}-wide.png` });
    await page.setViewportSize({ width: 390, height: 844 });
    await filenameText.evaluate((node) => {
      node.textContent = 'a-very-long-attachment-filename-that-shows-its-ending-in-the-gallery.png';
    });
    await expect(filename).toHaveCSS('color', 'rgb(255, 255, 255)');
    await expect(filenameText).toHaveCSS('text-overflow', 'ellipsis');
    await expect.poll(() => filenameText.evaluate((node) => node.scrollWidth > node.clientWidth)).toBe(true);
    await gallery.screenshot({ path: `target/visual-captures/hs2-v5vs0a-gallery-${theme}-phone.png` });
  });
}

test('navigates and zooms the standalone attachment gallery demo', async ({ page }) => {
  await page.route('**/ux-gallery-preview.svg', async (route) => {
    if (new URL(route.request().url()).search) {
      await route.fallback();
      return;
    }
    await route.fulfill({
      contentType: 'image/svg+xml',
      body: '<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="700"><rect width="1200" height="700" fill="#ffe0a8"/><path d="M0 180V0h180M1020 0h180v180M1200 520v180h-180M180 700H0V520" fill="#c64b2c"/><text x="600" y="375" text-anchor="middle" font-family="sans-serif" font-size="58" fill="#33200f">Source corners preserved</text></svg>',
    });
  });
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=attachment-gallery');
  let gallery = page.locator('[data-component="attachment-gallery"]');
  await expect(gallery).toHaveAttribute('aria-label', /Image 1 of 3/);
  await expect(
    gallery
      .getByRole('button', { name: 'Annotate media, 1 annotation' })
      .locator('.attachment-gallery__annotation-count'),
  ).toHaveText('1');
  const mediaWrap = gallery.locator('.attachment-gallery__media-wrap'),
    image = gallery.locator('[data-gallery-image="true"]');
  await expect(mediaWrap).toHaveCSS('border-radius', '0px');
  await expect(image).toHaveCSS('border-radius', '0px');
  await gallery.screenshot({ path: 'target/visual-captures/hs2-2fm7ed-square-media-wide.png' });
  await expect(gallery.locator('[data-component="toolbar"]')).toBeVisible();
  const darkGroups = gallery.locator('[data-component="toolbar-control-group"]');
  await expect(darkGroups).toHaveCount(4);
  // The header groups are dark-toned; the footer's floating groups take the FloatingToolbar's forced
  // dark scheme instead (HS2-VABS08). Every group reads white on dark.
  for (const group of await darkGroups.all()) {
    const light = await group
      .locator('button:not([disabled])')
      .first()
      .evaluate((node) =>
        getComputedStyle(node)
          .color.match(/\d+/g)!
          .slice(0, 3)
          .every((channel) => Number(channel) > 150),
      );
    expect(light).toBe(true);
    await expect(group).not.toHaveCSS('border-color', 'rgb(209, 209, 214)');
  }
  await expect(gallery.locator('[data-component="toolbar-control-group"][data-tone="dark"]')).toHaveCount(3);
  await expect(gallery.locator('.attachment-gallery__filename')).toHaveCSS('color', 'rgb(255, 255, 255)');
  // At fit the gallery cannot zoom out. Kerf's ToolbarControlGroup owns that disabled button's
  // presentation with no app restyle (KF-FTADQT, HS2-0MH5V1): not-allowed, half opacity, no hover.
  const zoomOut = gallery.getByRole('button', { name: 'Zoom Out' });
  await expect(zoomOut).toBeDisabled();
  await expect(zoomOut).toHaveCSS('cursor', 'not-allowed');
  await expect(zoomOut).toHaveCSS('opacity', '0.5');
  await zoomOut.hover({ force: true });
  await expect(zoomOut).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
  const fitWidth = await image.evaluate((node) => (node as HTMLElement).getBoundingClientRect().width);
  await gallery.getByRole('button', { name: 'Zoom In' }).click();
  expect(await image.evaluate((node) => (node as HTMLElement).getBoundingClientRect().width)).toBeGreaterThan(fitWidth);
  await page.setViewportSize({ width: 760, height: 640 });
  await expect(mediaWrap).toHaveCSS('border-radius', '0px');
  await expect(image).toHaveCSS('border-radius', '0px');
  await gallery.screenshot({ path: 'target/visual-captures/hs2-2fm7ed-square-media-narrow.png' });
  await page.setViewportSize({ width: 1280, height: 900 });
  await gallery.getByRole('button', { name: 'Next image' }).click();
  await expect(gallery).toHaveAttribute('aria-label', /Image 2 of 3/);
  await gallery.screenshot({ path: 'target/visual-captures/hs2-ddpkts-gallery-dark-wide.png' });
  await gallery
    .locator('[data-component="toolbar"]')
    .first()
    .screenshot({ path: 'target/visual-captures/hs2-ddpkts-gallery-dark-toolbar.png' });
  await page.setViewportSize({ width: 760, height: 640 });
  await gallery.getByRole('button', { name: 'Next image' }).click();
  await expect(gallery).toHaveAttribute('aria-label', /Video 3 of 3: walkthrough.mp4/);
  const video = gallery.locator('video');
  await expect(video).not.toHaveAttribute('controls', /.+/);
  await expect(gallery.getByRole('button', { name: 'Play' })).toBeVisible();
  await expect(gallery.getByRole('button', { name: 'Volume Controls' })).toBeVisible();
  await expect(video).toHaveCSS('border-radius', '0px');
  expect(await video.evaluate((node) => (node as HTMLVideoElement).paused)).toBe(true);
  // The catalog serves a playable local clip (HS2-DRDH36); its first frame decodes in place.
  await expect(video).toHaveAttribute('src', '/ux-gallery-video.mp4');
  await expect.poll(() => video.evaluate((node: HTMLVideoElement) => node.readyState)).toBeGreaterThanOrEqual(2);
  await expect(video).toHaveJSProperty('videoWidth', 640);
  const stageBox = (await gallery.locator('.attachment-gallery__stage').boundingBox())!,
    footerBox = (await gallery.locator('.attachment-gallery__footer').boundingBox())!;
  expect(stageBox.y + stageBox.height).toBeLessThanOrEqual(footerBox.y + 0.5);
  await video.hover();
  await gallery.screenshot({ path: 'target/visual-captures/hs2-hz0trg-video-gallery-narrow.png' });
  await gallery.getByRole('button', { name: 'Close video gallery' }).click();
  await expect(gallery).toHaveCount(0);
  await page.getByRole('button', { name: 'Open Gallery' }).click();
  gallery = page.locator('[data-component="attachment-gallery"]');
  await expect(gallery).toBeVisible();
});

test('plays the catalog gallery clip and decodes both local demo videos (HS2-DRDH36)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await page.goto('/ux-demo?component=attachment-gallery');
    const gallery = page.locator('[data-component="attachment-gallery"]'),
      video = gallery.locator('video');
    await gallery.getByRole('button', { name: 'Next image' }).click();
    await gallery.getByRole('button', { name: 'Next image' }).click();
    await expect(gallery).toHaveAttribute('aria-label', /Video 3 of 3: walkthrough.mp4/);
    // The served clip, not a substitute: its metadata, first frame, and the demo's 6 s timeline.
    await expect(video).toHaveAttribute('src', '/ux-gallery-video.mp4');
    await expect(video).toHaveJSProperty('videoWidth', 640);
    await expect(video).toHaveJSProperty('videoHeight', 360);
    await expect.poll(() => video.evaluate((node: HTMLVideoElement) => node.readyState)).toBeGreaterThanOrEqual(2);
    expect(await video.evaluate((node: HTMLVideoElement) => Math.round(node.duration))).toBe(6);
    // It opens at the demo's 1.5 s playhead, then Play runs the real element and moves the playhead.
    await expect.poll(() => video.evaluate((node: HTMLVideoElement) => node.currentTime)).toBeCloseTo(1.5, 1);
    await gallery.getByRole('button', { name: 'Play' }).click();
    await expect(gallery.getByRole('button', { name: 'Pause' })).toBeVisible();
    await expect.poll(() => video.evaluate((node: HTMLVideoElement) => node.currentTime)).toBeGreaterThan(2);
    expect(await video.evaluate((node: HTMLVideoElement) => node.paused)).toBe(false);
    await gallery.screenshot({ path: `target/visual-captures/claude/hs2-drdh36-gallery-playing-${width}.png` });
    await gallery.getByRole('button', { name: 'Pause' }).click();
    await expect(gallery.getByRole('button', { name: 'Play' })).toBeVisible();
    expect(await video.evaluate((node: HTMLVideoElement) => node.paused)).toBe(true);
    const paused = await video.evaluate((node: HTMLVideoElement) => node.currentTime);
    await expect(gallery.locator('input[name="gallery-playhead"]')).toHaveJSProperty(
      'value',
      String(Math.round(paused * 1000)),
    );
    // Leaving the clip mid-playback returns the next item to a stopped timeline.
    await gallery.getByRole('button', { name: 'Play' }).click();
    await expect(gallery.getByRole('button', { name: 'Pause' })).toBeVisible();
    await gallery.getByRole('button', { name: 'Next video' }).click();
    await expect(gallery).toHaveAttribute('aria-label', /Image 1 of 3/);
    await gallery.getByRole('button', { name: 'Next image' }).click();
    await expect(gallery).toHaveAttribute('aria-label', /Image 2 of 3/);
    await expect(gallery.getByRole('button', { name: 'Play' })).toBeVisible();

    // The attachment list's thumbnails point at both served clips; each decodes its first frame.
    await page.goto('/ux-demo?component=ticket-attachments');
    for (const name of ['walkthrough.mp4', 'choppy.mov']) {
      const thumbnail = page.locator(`[data-component="ticket-attachments"] video[aria-label="${name}"]`).first();
      await expect(thumbnail).toHaveAttribute('src', /^\/ux-gallery-video\.(mp4|mov)#t=0\.1$/);
      // Thumbnails wait to load (`preload="none"`); loading one fetches the same served file.
      await thumbnail.evaluate((node: HTMLVideoElement) => {
        node.preload = 'auto';
        node.load();
      });
      await expect
        .poll(() => thumbnail.evaluate((node: HTMLVideoElement) => node.readyState))
        .toBeGreaterThanOrEqual(2);
      await expect(thumbnail).toHaveJSProperty('videoWidth', 640);
    }
  }
});

test('pinches media without moving the gallery toolbar on a phone (HS2-BM78ME)', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/ux-demo?component=attachment-gallery');
  const gallery = page.locator('[data-component="attachment-gallery"]'),
    stage = gallery.locator('[data-gallery-zoom-stage="true"]'),
    image = gallery.locator('.attachment-gallery__media-wrap'),
    toolbar = gallery.locator('.attachment-gallery__toolbar');
  await expect(gallery).toBeVisible();
  await expect(stage).toHaveCSS('touch-action', 'pan-x pan-y');
  const beforeToolbar = (await toolbar.boundingBox())!,
    beforeImage = (await image.boundingBox())!;
  await stage.evaluate((node) => {
    // Desktop WebKit has no Touch or TouchEvent constructor, so send events of the same type carrying
    // the `touches` list the gallery reads (HS2-8Z6TYM).
    const send = (type: string, gap: number, count = 2) => {
      const event = new UIEvent(type, { bubbles: true, cancelable: true });
      const point = (identifier: number, clientX: number) => ({ identifier, target: node, clientX, clientY: 100 });
      Object.defineProperty(event, 'touches', { value: count === 2 ? [point(0, 0), point(1, gap)] : [] });
      node.dispatchEvent(event);
    };
    send('touchstart', 100);
    send('touchmove', 130);
    send('touchend', 0, 0);
  });
  await expect.poll(async () => (await image.boundingBox())!.width).toBeGreaterThan(beforeImage.width);
  expect(await toolbar.boundingBox()).toEqual(beforeToolbar);
  await expect(gallery.getByRole('button', { name: 'Close image gallery' })).toBeVisible();
  await gallery.screenshot({ path: 'target/visual-captures/hs2-bm78me-pinch-phone.png' });
  await page.setViewportSize({ width: 1280, height: 900 });
  await expect(gallery.getByRole('button', { name: 'Close image gallery' })).toBeInViewport();
  await gallery.screenshot({ path: 'target/visual-captures/hs2-bm78me-pinch-wide.png' });
});

test('uses canonical spacing throughout the attachment gallery chrome (HS2-4Y6SM9)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=attachment-gallery');
  const gallery = page.locator('[data-component="attachment-gallery"]');
  await expect(gallery).toBeVisible();
  const imageSpacing = await gallery.evaluate((node) => {
    const toolbar = getComputedStyle(node.querySelector<HTMLElement>('.attachment-gallery__toolbar .kui-toolbar')!),
      trailing = getComputedStyle(node.querySelector<HTMLElement>('.kui-toolbar__trailing')!),
      canvas = getComputedStyle(node.querySelector<HTMLElement>('.attachment-gallery__canvas')!),
      footer = getComputedStyle(node.querySelector<HTMLElement>('.attachment-gallery__footer')!);
    return {
      toolbarPadding: toolbar.padding,
      trailingGap: trailing.gap,
      canvasPadding: canvas.padding,
      footerPadding: footer.padding,
      footerGap: footer.gap,
    };
  });
  expect(imageSpacing).toEqual({
    toolbarPadding: '8px',
    trailingGap: '16px',
    canvasPadding: '24px',
    footerPadding: '8px 16px 16px',
    footerGap: '8px',
  });
  await gallery.getByRole('button', { name: 'Next image' }).click();
  await gallery.getByRole('button', { name: 'Next image' }).click();
  const volumeButton = gallery.getByRole('button', { name: 'Volume Controls' });
  await volumeButton.click();
  await expect(volumeButton).toHaveAttribute('aria-expanded', 'true');
  const videoSpacing = await gallery.evaluate((node) => {
    // The volume popup is a Kerf dark-tone AnchoredSurface that owns its chrome (KF-MN71AB, HS2-HTRFDS).
    const timeline = node.querySelector<HTMLElement>('.attachment-gallery__timeline')!,
      surface = document.querySelector<HTMLElement>('[data-component="anchored-surface"]')!,
      popup = getComputedStyle(surface.querySelector<HTMLElement>('.attachment-gallery__volume-panel')!);
    return {
      // Playback, the track, and volume sit in a Kerf Toolbar that owns their spacing (HS2-1FRWAJ).
      timelineToolbar: timeline.querySelectorAll(
        ':scope > [data-component="toolbar"] [data-component="toolbar-control-group"]',
      ).length,
      popupGap: popup.gap,
      popupHasOwnChrome: popup.backgroundColor !== 'rgba(0, 0, 0, 0)' || popup.padding !== '0px',
      // The mute row is a Kerf ListItem and owns its own geometry (HS2-1FRWAJ).
      muteRow: surface.querySelectorAll('.attachment-gallery__volume-panel [data-component="list-item"]').length,
    };
  });
  expect(videoSpacing).toEqual({
    timelineToolbar: 2,
    popupGap: '8px',
    popupHasOwnChrome: false,
    muteRow: 1,
  });
  await gallery.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-attachment-gallery-wide.png' });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect
    .poll(() =>
      gallery.evaluate((node) => {
        const bounds = [
          node.getBoundingClientRect(),
          ...Array.from(node.querySelectorAll<HTMLElement>('[data-component="toolbar-control-group"]'))
            .filter((element) => getComputedStyle(element).display !== 'none')
            .map((element) => element.getBoundingClientRect()),
        ];
        return bounds.every(
          (box) => box.left >= 0 && box.top >= 0 && box.right <= innerWidth && box.bottom <= innerHeight,
        );
      }),
    )
    .toBe(true);
  await expect(gallery.locator('.attachment-gallery__footer')).toHaveCSS('padding-left', '8px');
  await gallery.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-attachment-gallery-narrow.png' });
});

test('deselects an image annotation when the media canvas is clicked away', async ({ page }) => {
  await page.goto('/ux-demo?component=attachment-gallery');
  const gallery = page.locator('[data-component="attachment-gallery"]');
  await gallery.getByRole('button', { name: 'Annotate media, 1 annotation' }).click();
  const surface = gallery.locator('[data-gallery-annotation-surface="true"]'),
    annotation = surface.getByRole('button', { name: /Review this alignment/ });
  await expect(annotation).toHaveAttribute('data-selected', 'true');
  await expect(annotation.locator('[data-annotation-handle]')).toHaveCount(8);
  const box = (await surface.boundingBox())!;
  await surface.click({ position: { x: box.width * 0.9, y: box.height * 0.9 } });
  await expect(annotation).toHaveAttribute('data-selected', 'false');
  await expect(annotation.locator('[data-annotation-handle]')).toHaveCount(0);
});

test('renders every annotation shape and intent on image and timed video at fixed screen stroke widths', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=attachment-gallery&annotation-shapes');
  const gallery = page.locator('[data-component="attachment-gallery"]'),
    shapes = gallery.locator('.attachment-gallery__annotation'),
    badges = gallery.locator('.attachment-gallery__annotation-badge'),
    media = gallery.locator('.attachment-gallery__media-wrap');
  await expect(shapes).toHaveCount(7);
  await expect(badges).toHaveCount(7);
  for (const [index, shape, color] of [
    [0, 'rect', 'blue'],
    [1, 'rect', 'red'],
    [2, 'freehand', 'orange'],
    [3, 'insertion', 'green'],
    [4, 'strike', 'purple'],
    [5, 'arrow', 'teal'],
    [6, 'rect', 'yellow'],
  ] as const) {
    await expect(shapes.nth(index)).toHaveAttribute('data-shape', shape);
    await expect(shapes.nth(index)).toHaveAttribute('data-intent-color', color);
    await expect(badges.nth(index)).toHaveText(String(index + 1));
    const mediaBox = (await media.boundingBox())!,
      badgeBox = (await badges.nth(index).boundingBox())!;
    expect(badgeBox.x).toBeGreaterThanOrEqual(mediaBox.x - 1);
    expect(badgeBox.y).toBeGreaterThanOrEqual(mediaBox.y - 1);
    expect(badgeBox.x + badgeBox.width).toBeLessThanOrEqual(mediaBox.x + mediaBox.width + 1);
    expect(badgeBox.y + badgeBox.height).toBeLessThanOrEqual(mediaBox.y + mediaBox.height + 1);
  }
  const stroke = shapes.nth(5).locator('.attachment-gallery__annotation-ink');
  await expect(stroke).toHaveCSS('vector-effect', 'non-scaling-stroke');
  const strokeWidth = await stroke.evaluate((node) => getComputedStyle(node).strokeWidth);
  await gallery.getByRole('button', { name: 'Annotate media, 7 annotations' }).click();
  await expect(gallery.getByRole('region', { name: 'Annotation 4 Note' })).toContainText('Add detail');
  await gallery.screenshot({ path: 'target/visual-captures/hs2-n1eh4w-all-shapes-light.png', animations: 'disabled' });
  await page.addStyleTag({ content: '.attachment-gallery__media-wrap > img { filter: brightness(.15); }' });
  await gallery.screenshot({ path: 'target/visual-captures/hs2-n1eh4w-all-shapes-dark.png', animations: 'disabled' });
  await gallery.getByRole('button', { name: 'Zoom In' }).click();
  await expect(stroke).toHaveCSS('stroke-width', strokeWidth);
  await gallery.screenshot({ path: 'target/visual-captures/hs2-n1eh4w-shapes-zoomed.png', animations: 'disabled' });
  await gallery.getByRole('button', { name: 'Zoom Out' }).click();
  await gallery.getByRole('button', { name: 'Next image' }).click();
  await gallery.getByRole('button', { name: 'Next image' }).click();
  await expect(gallery).toHaveAccessibleName(/Video 3 of 3/);
  await expect(shapes).toHaveCount(7);
  await expect(shapes.nth(5)).toHaveAttribute('data-shape', 'arrow');
  await page.addStyleTag({ content: '.attachment-gallery__video { background: #171b24; }' });
  await gallery.screenshot({ path: 'target/visual-captures/hs2-n1eh4w-all-shapes-video.png', animations: 'disabled' });
  await gallery.getByRole('slider', { name: 'Video position' }).fill('4500');
  await expect(shapes.first()).toBeHidden();
  await expect(badges.first()).toBeHidden();
  await page.setViewportSize({ width: 390, height: 844 });
  await gallery.locator('[data-action="previous-gallery-image"]').click();
  await gallery.locator('[data-action="previous-gallery-image"]').click();
  await expect(gallery).toHaveAccessibleName(/Image 1 of 3/);
  await expect(badges).toHaveCount(7);
  await gallery.screenshot({ path: 'target/visual-captures/hs2-n1eh4w-all-shapes-phone.png', animations: 'disabled' });
});

test('previews and manipulates custom video and annotation timeline controls', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=attachment-gallery');
  const gallery = page.locator('[data-component="attachment-gallery"]');
  await gallery.getByRole('button', { name: 'Next image' }).click();
  await gallery.getByRole('button', { name: 'Next image' }).click();
  await expect(gallery).toHaveAccessibleName(/Video 3 of 3/);
  await expect(gallery.locator('video')).not.toHaveAttribute('controls', /.+/);
  const volumeButton = gallery.getByRole('button', { name: 'Volume Controls' });
  await volumeButton.click();
  await expect(volumeButton).toHaveAttribute('aria-expanded', 'true');
  const volumeSurface = page.getByRole('dialog', { name: 'Volume Controls' });
  await expect(volumeSurface).toHaveAttribute('data-component', 'anchored-surface');
  await volumeSurface.getByRole('button', { name: 'Mute video' }).click();
  await expect(volumeSurface.getByRole('button', { name: 'Unmute video' })).toBeVisible();
  const volume = volumeSurface.getByRole('slider', { name: 'Video volume' });
  await volume.fill('0.4');
  await expect(volume).toHaveValue('0.4');
  await page.screenshot({ path: 'target/visual-captures/hs2-35n9rs-volume-popup-wide.png' });
  await gallery.locator('.attachment-gallery__filename').click();
  await expect(volumeButton).toHaveAttribute('aria-expanded', 'false');
  await volumeButton.click();
  await expect(volume).toBeVisible();
  await gallery.getByRole('button', { name: 'Annotate media' }).click();
  await expect(gallery.getByRole('slider', { name: 'Video position' })).toBeVisible();
  const start = gallery.getByRole('button', { name: /Annotation range start/ }),
    end = gallery.getByRole('button', { name: /Annotation range end/ });
  await expect(start).toBeVisible();
  await expect(end).toBeVisible();
  await start.focus();
  await page.keyboard.press('ArrowRight');
  await expect(gallery.getByRole('button', { name: 'Annotation range start at 0:01' })).toBeVisible();
  const track = (await gallery.locator('.attachment-gallery__timeline-track').boundingBox())!;
  await end.hover();
  await page.mouse.down();
  await page.mouse.move(track.x + track.width * 0.75, track.y + track.height / 2);
  await page.mouse.up();
  await expect(gallery.getByRole('button', { name: 'Annotation range end at 0:04' })).toBeVisible();
  await expect(
    gallery.getByRole('region', { name: 'Annotation 1 Note' }).getByText('Transition is abrupt'),
  ).toBeVisible();
  await gallery.screenshot({ path: 'target/visual-captures/hs2-hz0trg-video-annotations-wide.png' });
  await page.setViewportSize({ width: 760, height: 640 });
  await volumeButton.click();
  await page.screenshot({ path: 'target/visual-captures/hs2-35n9rs-volume-popup-narrow.png' });
  await gallery.getByRole('button', { name: 'Close video gallery' }).click();
  await expect(gallery).toHaveCount(0);
  await page.getByRole('button', { name: 'Open Gallery' }).click();
  await expect(page.locator('[data-component="attachment-gallery"]')).toBeVisible();
});

test('represents animated SVG evidence with the shared timed annotation controls', async ({ page }) => {
  await page.route('**/ux-gallery-preview.svg?variant=narrow', (route) =>
    route.fulfill({
      contentType: 'image/svg+xml',
      body: '<svg xmlns="http://www.w3.org/2000/svg" width="640" height="360"><rect width="640" height="360"><animate attributeName="fill" values="#333;#777;#333" dur="4s" repeatCount="indefinite"/></rect></svg>',
    }),
  );
  await page.goto('/ux-demo?component=attachment-gallery');
  const gallery = page.locator('[data-component="attachment-gallery"]');
  await gallery.getByRole('button', { name: 'Next image' }).click();
  await expect(gallery).toHaveAccessibleName(/Image 2 of 3/);
  await expect(gallery.getByRole('slider', { name: 'Video position' })).toBeVisible();
  await gallery.getByRole('button', { name: 'Annotate media' }).click();
  await expect(gallery.getByRole('button', { name: /Annotation range start/ })).toBeVisible();
  await gallery.screenshot({ path: 'target/visual-captures/hs2-jw17a4-animated-svg-annotations.png' });
});

test('opens the shared TicketReader intent when a composed row is double-clicked', async ({ page }) => {
  await page.goto('/ux-demo?component=ticket-list');
  await page.locator('[data-component="summary-row"]').first().dblclick();
  await expect(page.getByRole('heading', { name: 'TicketReader', exact: true })).toBeVisible();
});

test('returns keyboard focus from compact catalog settings (HS2-3GVPNR)', async ({ browserName, page }) => {
  const link = '/ux-demo?component=tag-chip';
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(link);

  const opener = page.getByRole('button', { name: 'Show Settings', exact: true });
  const settings = page.locator('#kui-catalog-right-rail');
  const focusedControl = settings.locator(':focus');
  await expect(opener).toHaveAttribute('aria-controls', 'kui-catalog-right-rail');
  await expect(opener).toHaveAttribute('aria-expanded', 'false');
  await opener.focus();
  for (const key of ['Enter', 'Space']) {
    await page.keyboard.press(key);
    await expect(settings.getByRole('textbox', { name: 'Label', exact: true })).toBeVisible();
    await expect(focusedControl).toHaveCount(1);
    await page.keyboard.press(focusTabKey(browserName));
    await expect(focusedControl).toHaveCount(1);

    await page.keyboard.press('Escape');
    await expect(settings).toHaveAttribute('aria-hidden', 'true');
    await expect(opener).toHaveAttribute('aria-expanded', 'false');
    await expect(opener).toBeFocused();
    await expect(page).toHaveURL(link);
  }
});

test('adjusts and removes TagChip through its settings inspector', async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto('/ux-demo?component=tag-chip');
  const chip = page.locator('.tag-chip'),
    kerfChip = chip; // TagChip renders Kerf's Chip directly, with no wrapper (HS2-ET9109).
  await expect(kerfChip).toHaveAttribute('data-component', 'chip');
  await expect(chip).toContainText('needs-design');
  await expect(kerfChip).toHaveAttribute('data-size', 'compact');
  await expect(kerfChip).toHaveAttribute('data-appearance', 'quiet');
  await expect(kerfChip).toHaveAttribute('data-shape', 'rounded');
  await expect(kerfChip).toHaveAttribute('data-item-id', 'demo-tag');
  const toggle = page.locator('[data-action="toggle-settings"]').first();
  await expect(toggle).toHaveCount(1);
  await expect(toggle).toHaveAttribute('aria-label', 'Show Settings');
  await expect(toggle).toBeVisible();
  await toggle.click();
  await expect(toggle).toHaveCount(1);
  await expect(toggle).toHaveAttribute('aria-label', 'Hide Settings');
  await expect(toggle).toHaveAttribute('aria-expanded', 'true');
  await expect(toggle).toBeVisible();
  const inspector = page.getByRole('complementary', { name: 'TagChip Settings' });
  await expect(inspector).toBeVisible();
  const [detailBox, inspectorBox] = await Promise.all([
    page.locator('.kui-workbench__main').boundingBox(),
    inspector.boundingBox(),
  ]);
  expect(detailBox).not.toBeNull();
  expect(inspectorBox).not.toBeNull();
  expect(detailBox!.x + detailBox!.width).toBeLessThanOrEqual(inspectorBox!.x + 1);
  const label = page.getByRole('textbox', { name: 'Label' });
  await label.fill('server');
  await expect(chip).toContainText('server');
  await expect(inspector).toBeVisible();
  await page.locator('kui-select[name="variant"]').evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'success';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect(kerfChip).toHaveAttribute('data-tone', 'success');
  await expect(inspector).toBeVisible();
  await inspector.locator('input[type="checkbox"][name="pill"]').click();
  await expect(kerfChip).toHaveAttribute('data-shape', 'pill');
  await expect(inspector).toBeVisible();
  await chip.getByRole('button', { name: 'Remove server' }).click();
  await expect(page.getByText('Remove requested for demo-tag')).toBeVisible();
  await expect(inspector).toBeVisible();
  await setDemoSettingsOpen(page, true);
  await inspector.getByRole('button', { name: 'Reset' }).click();
  await expect(label).toHaveJSProperty('value', 'needs-design');
  await expect(page.locator('kui-select[name="variant"]')).toHaveJSProperty('value', 'neutral');
  await expect(page.locator('kui-select[name="appearance"]')).toHaveJSProperty('value', 'filled');
  await expect(page.locator('kui-select[name="size"]')).toHaveJSProperty('value', 'small');
  await expect(inspector.locator('input[type="checkbox"][name="removable"]')).toHaveJSProperty('checked', true);
  await expect(inspector.locator('input[type="checkbox"][name="pill"]')).toHaveJSProperty('checked', false);
  await expect(inspector.locator('input[type="checkbox"][name="disabled"]')).toHaveJSProperty('checked', false);
  await expect(chip).toContainText('needs-design');
  await expect(kerfChip).toHaveAttribute('data-tone', 'neutral');
  await expect(kerfChip).toHaveAttribute('data-shape', 'rounded');
  await expect(page.getByText('No actions yet')).toBeVisible();
  await expect(inspector).toBeVisible();
  await toggle.click();
  await expect(inspector).toBeHidden();
  await expect(toggle).toHaveAttribute('aria-label', 'Show Settings');
  await expect(toggle).toHaveAttribute('aria-expanded', 'false');
});

test('maps the brand tag variant to Kerf info tone at wide and phone widths', async ({ page }, testInfo) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await page.goto('/ux-demo?component=tag-chip');
    await page.locator('[data-action="toggle-settings"]').first().click();
    await page.locator('kui-select[name="variant"]').evaluate((node: HTMLElement & { value: string }) => {
      node.value = 'brand';
      node.dispatchEvent(new Event('change', { bubbles: true }));
    });
    const chip = page.locator('.tag-chip');
    await expect(chip).toHaveAttribute('data-tone', 'info');
    await page.locator('[data-action="toggle-settings"]').first().click();
    await expect(chip).toBeVisible();
    await chip.screenshot({ path: testInfo.outputPath(`tag-chip-brand-${width}.png`) });
  }
});

test('uses semantic cursors across native and Web Awesome interactions', async ({ page }) => {
  await page.goto('/ux-demo?component=ticket-row');
  await expect(page.locator(PRIMARY_DEMO_ROW)).toHaveCSS('cursor', 'pointer');
  await expect(page.locator(PRIMARY_DEMO_ROW).locator('[data-action="toggle-row-up-next"]')).toHaveCSS(
    'cursor',
    'pointer',
  );
  await page.locator('[data-action="toggle-settings"]').first().click();
  const inspector = page.getByRole('complementary', { name: 'TicketRow Settings' });
  await expect(inspector.getByRole('textbox', { name: 'Title' })).toHaveCSS('cursor', 'text');
  const selectCursor = await inspector
    .locator('kui-select[name="status"]')
    .evaluate((node) => getComputedStyle(node.querySelector('.kui-select__trigger')!).cursor);
  expect(selectCursor).toBe('pointer');
  await expect(inspector.locator('.kui-checkbox__row:has(input[name="up-next"])')).toHaveCSS('cursor', 'pointer');
  const buttonCursor = await inspector
    .locator('button[data-action="reset-settings"]')
    .evaluate((node) => getComputedStyle(node).cursor);
  expect(buttonCursor).toBe('pointer');
  await page.locator('[data-action="toggle-settings"]').first().click();
  await page.locator(PRIMARY_DEMO_ROW).click({ button: 'right' });
  await expect(page.locator('[data-context-menu="ticket"]').locator('.kui-popup-menu__item').first()).toHaveCSS(
    'cursor',
    'pointer',
  );
  await page.goto('/ux-demo?component=quick-ticket-composer');
  await page.getByRole('button', { name: /New ticket/ }).click();
  const create = page.locator('button[type="submit"]');
  await create.evaluate((node) => {
    node.setAttribute('disabled', '');
  });
  await expect.poll(() => create.evaluate((node) => getComputedStyle(node).cursor)).toBe('not-allowed');
});

test('exercises the five ProjectSidebar component demos and their controlled transitions', async ({ page }) => {
  await page.goto('/ux-demo?component=project-summary');
  const summaries = page.locator('[data-component="project-summary"]');
  await expect(summaries).toHaveCount(4);
  const selectedSummary = page.locator('[data-component="project-summary"][aria-pressed="true"]');
  await expect(selectedSummary).toHaveCount(1);
  // The compact size is the terminal operations sidebar's per-project summary (HS2-4APEJP).
  const compactSummary = page.locator('[data-component="project-summary"][data-size="compact"]');
  await expect(compactSummary).toHaveCSS('padding', '8px');
  await expect(compactSummary).toHaveCSS('min-height', '68px');
  await expect(compactSummary.locator('.project-summary__chart')).toHaveCSS('height', '44px');
  await expect(compactSummary.locator('[data-background-bar]')).toHaveCount(7);
  const summary = page.locator(
    '[data-component="project-summary"][data-chart-tone="brand"][data-size="default"][aria-pressed="false"]',
  );
  expect(await selectedSummary.evaluate((node) => getComputedStyle(node).backgroundColor)).not.toBe(
    await summary.evaluate((node) => getComputedStyle(node).backgroundColor),
  );
  const aggregateSummary = page.locator('[data-component="project-summary"][data-chart-tone="success"]');
  await expect(aggregateSummary.locator('[data-bar="0"]')).toHaveCSS('background-color', 'rgb(52, 199, 89)');
  await expect(summary).toContainText('6 completed today');
  await expect(summary).toContainText('3 in progress');
  await expect(summary).not.toContainText('%');
  await expect(summary.locator('[data-bar]')).toHaveCount(7);
  await expect(summary.locator('[data-zero="true"]')).toHaveCount(1);
  await expect(summary.locator('[data-zero="true"]')).toHaveCSS('height', '1px');
  await expect(summary.locator('[data-zero="true"]')).toHaveCSS('background-color', 'rgba(0, 0, 13, 0.318)');
  await expect(summary).toHaveCSS('cursor', 'pointer');
  const summaryGeometry = await summary.evaluate((node) => {
    const button = node.getBoundingClientRect(),
      chart = node.querySelector('.project-summary__chart')!.getBoundingClientRect(),
      counts = node.querySelector('.project-summary__counts')!.getBoundingClientRect();
    return {
      button: { top: button.top, bottom: button.bottom },
      contentTop: Math.min(chart.top, counts.top),
      contentBottom: Math.max(chart.bottom, counts.bottom),
    };
  });
  expect(summaryGeometry.button.top).toBeLessThanOrEqual(summaryGeometry.contentTop);
  expect(summaryGeometry.button.bottom).toBeGreaterThanOrEqual(summaryGeometry.contentBottom);
  await summary.hover();
  await page.screenshot({ path: 'target/visual-captures/hs2-j5c5xg-project-summary-hit-area.png', fullPage: true });
  await summary.click();
  await expect(page.getByText('Hot Sheet 2 project statistics requested.')).toBeVisible();

  await page.goto('/ux-demo?component=repository-summary');
  const repository = page.getByRole('button', { name: 'Repository status for feature/client-sidebar' });
  await expect(repository.locator('[data-lucide="git-branch"]')).toHaveCount(1);
  // ListItem's primary label truncates the brand-colored branch Text (HS2-B73RAF).
  await expect(repository.locator('.kui-list-item__primary-label')).toHaveCSS('text-overflow', 'ellipsis');
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await repository.screenshot({ path: `target/visual-captures/hs2-8k7qk7-summary-${width}.png` });
  }
  await page.setViewportSize({ width: 1280, height: 844 });
  await repository.click();
  await expect(page.getByText('Repository status requested.')).toBeVisible();

  await page.goto('/ux-demo?component=view-navigation');
  const views = page.locator('[data-component="view-navigation"]');
  await expect(views.locator(':scope > .kui-list')).toHaveCSS('gap', '4px');
  await expect(views.locator('.view-navigation__list')).toHaveCSS('gap', '0px');
  const navigationGeometry = await views.evaluate((node) => {
    const header = node.querySelector('header')!.getBoundingClientRect();
    const button = node.querySelector('.view-navigation__list button')!.getBoundingClientRect();
    const icon = node.querySelector('.view-navigation__list button svg')!.getBoundingClientRect();
    return {
      headerLeft: header.left,
      buttonLeft: button.left,
      iconLeft: icon.left,
      headerRight: header.right,
      buttonRight: button.right,
    };
  });
  expect(navigationGeometry.headerLeft).toBeCloseTo(navigationGeometry.buttonLeft, 0);
  expect(navigationGeometry.iconLeft - navigationGeometry.buttonLeft).toBeGreaterThan(8);
  expect(navigationGeometry.iconLeft - navigationGeometry.buttonLeft).toBeLessThan(11);
  await expect(views.getByRole('button', { name: /Queue/ })).toHaveAttribute('aria-current', 'page');
  await expect(views.locator('.view-navigation__count').first().locator('[data-component="badge"]')).toHaveAttribute(
    'data-tone',
    'danger',
  );
  await views.getByRole('button', { name: /Needs Review/ }).click();
  await expect(views.getByRole('button', { name: /Needs Review/ })).toHaveAttribute('aria-current', 'page');
  await expect(views.getByRole('button', { name: /Queue/ })).not.toHaveAttribute('aria-current', 'page');
  const addView = views.getByRole('button', { name: 'Add view' });
  await expect(addView).toBeEnabled();
  await expect(addView).toHaveAttribute('title', 'Add view');
  await page.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-view-navigation.png', fullPage: true });
  await addView.click();
  await expect(page.locator('[data-demo-event]')).toContainText('New view editor requested.');

  await page.goto('/ux-demo?component=command-navigation');
  const commands = page.locator('[data-component="command-navigation"]');
  const heading = commands.getByRole('button', { name: /Project commands/ });
  await expect(heading).toHaveAttribute('aria-expanded', 'true');
  const qualityGroup = commands.getByRole('button', { name: 'Quality' }),
    releaseGroup = commands.getByRole('button', { name: 'Release' });
  await expect(qualityGroup).toHaveAttribute('aria-expanded', 'true');
  await expect(releaseGroup).toHaveAttribute('aria-expanded', 'true');
  // The Kerf row paints its own fill through the public ListItem tone tokens; the app wrapper is
  // transparent (HS2-Z5YQWT).
  await expect(commands.getByRole('button', { name: 'Verify project' })).toHaveCSS(
    'background-color',
    'rgb(20, 184, 166)',
  );
  await expect(commands.locator('.command-navigation__command').filter({ hasText: 'Verify project' })).toHaveCSS(
    'background-color',
    'rgba(0, 0, 0, 0)',
  );
  await expect(commands.getByRole('button', { name: 'Verify project' })).toHaveCSS('border-color', 'rgba(0, 0, 0, 0)');
  await commands.getByRole('button', { name: 'Verify project' }).hover();
  await expect(commands.getByRole('button', { name: 'Verify project' })).toHaveCSS('border-color', 'rgba(0, 0, 0, 0)');
  await expect(commands.getByRole('button', { name: 'Build clients' })).toHaveCSS(
    'background-color',
    'rgb(249, 115, 22)',
  );
  // The transparent palette slot has no fill but spans the same extent as the filled rows (HS2-F9JKMJ).
  const transparentCommand = commands.getByRole('button', { name: 'Run everything' });
  await expect(transparentCommand).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
  const [filledCommandBox, transparentCommandBox] = await Promise.all([
    commands.getByRole('button', { name: 'Build clients' }).boundingBox(),
    transparentCommand.boundingBox(),
  ]);
  expect(Math.round(transparentCommandBox!.x)).toBe(Math.round(filledCommandBox!.x));
  expect(Math.round(transparentCommandBox!.width)).toBe(Math.round(filledCommandBox!.width));
  await expect(commands.getByRole('button', { name: 'Publish preview' })).toHaveCSS(
    'background-color',
    'rgb(139, 92, 246)',
  );
  await expect(commands.getByRole('button', { name: 'Build clients' }).getByLabel('Shell Command')).toHaveCSS(
    'opacity',
    '0.5',
  );
  await expect(
    commands.getByRole('button', { name: 'Build clients' }).locator('[data-lucide="square-terminal"]'),
  ).toBeVisible();
  await expect(commands.getByRole('button', { name: 'Publish preview' }).getByLabel('AI command')).toHaveCSS(
    'opacity',
    '0.5',
  );
  await expect(commands.getByRole('button', { name: 'Publish preview' }).locator('[data-lucide="bot"]')).toBeVisible();
  await commands.screenshot({ path: 'target/visual-captures/hs2-a66p03-command-type-icons.png' });
  await commands.getByRole('button', { name: 'Verify project' }).click();
  await expect(commands.getByRole('button', { name: /Running Verify project/ })).toHaveAttribute(
    'aria-pressed',
    'true',
  );
  await expect(commands.getByRole('button', { name: /Running Verify project/ })).toHaveAttribute('aria-busy', 'true');
  await expect(
    commands.getByRole('button', { name: /Running Verify project/ }).locator('[data-component="loading-spinner"]'),
  ).toBeVisible();
  await commands.getByRole('button', { name: /Running Verify project/ }).click();
  await expect(commands.getByRole('button', { name: 'Verify project' })).toHaveAttribute('aria-pressed', 'false');
  // The disclosure arrow turns with each group's state (HS2-DTJ5YZ): down while expanded, right
  // while collapsed.
  const arrowTransform = (group: typeof qualityGroup) =>
    group.locator('.kui-disclosure-arrow').evaluate((node) => getComputedStyle(node).transform);
  const expandedTransform = await arrowTransform(qualityGroup);
  await qualityGroup.click();
  await expect(qualityGroup).toHaveAttribute('aria-expanded', 'false');
  await expect.poll(() => arrowTransform(qualityGroup)).not.toBe(expandedTransform);
  await expect.poll(() => arrowTransform(releaseGroup)).toBe(expandedTransform);
  await commands.screenshot({ path: 'target/visual-captures/hs2-dtj5yz-command-group-collapsed.png' });
  await expect(commands.getByRole('button', { name: 'Verify project' })).toHaveCount(0);
  await expect(commands.getByRole('button', { name: 'Publish preview' })).toBeVisible();
  await qualityGroup.click();
  await expect(commands.getByRole('button', { name: 'Verify project' })).toBeVisible();
  await heading.click();
  await expect(commands.getByRole('button', { name: 'Verify project' })).toHaveCount(0);
  await expect(heading).toHaveAttribute('aria-expanded', 'false');

  await page.goto('/ux-demo?component=drive-control');
  // HS2-99S0ME: the demo's second DriveControl shows the default at its limit, naming the backup.
  const drive = page.locator('[data-component="drive-control"]').first(),
    driveAction = drive.locator('[data-action="toggle-drive"]'),
    limitedAction = page.locator('[data-component="drive-control"]').nth(1).locator('[data-action="toggle-drive"]');
  await expect(driveAction).toHaveAccessibleName('Drive with Codex');
  await expect(limitedAction).toHaveAccessibleName('Drive with Claude Code');
  await expect(limitedAction).toHaveAccessibleDescription(/Codex is at its usage limit/);
  await drive.click();
  await expect(driveAction).toHaveAccessibleName('Codex workflow is running');
  await drive.click();
  await expect(driveAction).toHaveAccessibleName('Drive with Codex');
});

test('keeps the DriveControl label at WCAG AA contrast in both states and schemes (HS2-9G0Y8W)', async ({ page }) => {
  for (const colorScheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme });
    await page.goto('/ux-demo?component=drive-control');
    const drive = page.locator('[data-component="drive-control"]').first(),
      // The Kerf SplitButton paints the fill and label color; its primary half takes clicks (HS2-TQDZET).
      primary = drive.locator('[data-action="toggle-drive"]');
    for (const running of ['false', 'true']) {
      if ((await drive.getAttribute('data-running')) !== running) await primary.click();
      await expect(drive).toHaveAttribute('data-running', running);
      const ratio = await drive.locator('[data-component="split-button"]').evaluate((element) => {
        const canvas = document.createElement('canvas');
        canvas.width = canvas.height = 1;
        const context = canvas.getContext('2d', { willReadFrequently: true });
        if (!context) throw new Error('2d context unavailable');
        const luminance = (color: string) => {
          context.clearRect(0, 0, 1, 1);
          context.fillStyle = color;
          context.fillRect(0, 0, 1, 1);
          const [red = 0, green = 0, blue = 0] = context.getImageData(0, 0, 1, 1).data;
          const channel = (value: number) => {
            const srgb = value / 255;
            return srgb <= 0.03928 ? srgb / 12.92 : ((srgb + 0.055) / 1.055) ** 2.4;
          };
          return 0.2126 * channel(red) + 0.7152 * channel(green) + 0.0722 * channel(blue);
        };
        const style = getComputedStyle(element),
          [light, dark] = [luminance(style.color), luminance(style.backgroundColor)].sort((a, b) => b - a);
        return (light! + 0.05) / (dark! + 0.05);
      });
      expect(ratio, `${colorScheme} running=${running}`).toBeGreaterThanOrEqual(4.5);
    }
    await drive.screenshot({ path: `target/visual-captures/hs2-9g0y8w-drive-${colorScheme}.png` });
  }
});

test('holds the AppShell at its 1024 by 600 supported floor', async ({ page }) => {
  await page.setViewportSize({ width: 800, height: 500 });
  await page.goto('/ux-demo?component=app-shell');
  const shell = page.locator('[data-component="app-shell"]');
  const bounds = await shell.boundingBox();
  expect(bounds?.width).toBeGreaterThanOrEqual(1024);
  expect(bounds?.height).toBeGreaterThanOrEqual(600);
  await expect(shell.locator('#app-left-rail')).toBeVisible();
  await expect(shell.locator('#app-right-rail')).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-501eph-shell-floor.png', fullPage: true });
});

test('keeps the AppShell terminal restore action inside the main column (HS2-3ZGWMN)', async ({ page }) => {
  await page.setViewportSize({ width: 1728, height: 971 });
  await page.goto('/ux-demo?component=app-shell');
  const shell = page.locator('[data-component="app-shell"]'),
    main = shell.locator('.app-shell__main'),
    restore = shell.getByRole('toolbar', { name: 'Terminal Drawer Controls' });
  await expect(restore).toBeVisible();
  await expect
    .poll(async () => {
      const [mainBox, restoreBox] = await Promise.all([main.boundingBox(), restore.boundingBox()]);
      if (!mainBox || !restoreBox) return undefined;
      return {
        rightInset: Math.round(mainBox.x + mainBox.width - restoreBox.x - restoreBox.width),
        bottomInset: Math.round(mainBox.y + mainBox.height - restoreBox.y - restoreBox.height),
      };
    })
    .toEqual({ rightInset: 16, bottomInset: 16 });
  await restore.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  await expect(shell.getByRole('region', { name: 'Example Terminal Drawer' })).toBeVisible();
  await shell.getByRole('button', { name: 'Hide Terminal Drawer' }).click();
  await expect(restore).toBeVisible();
});

test('keeps workspace spacing and the new-ticket action in the project tab bar', async ({ page }) => {
  await page.setViewportSize({ width: 1728, height: 971 });
  await page.goto('/ux-demo?component=app-shell');
  // HS2-9R1F91: desktop project views omit the separate page-header row; the view title lives in
  // the compact main toolbar and the view action sits at the trailing edge of ProjectTabBar.
  const shell = page.locator('[data-component="app-shell"]'),
    workArea = shell.locator('.app-shell__work-area'),
    workspace = shell.locator('.app-shell__workspace'),
    header = shell.locator('.project-tab-bar');
  await expect(workArea).toHaveAttribute('data-has-composer', 'false');
  await expect(shell.locator('[data-component="toolbar"]:has(.kui-toolbar-text__description)')).toHaveCount(0);
  await expect(shell.locator('#app-shell-demo-page-title')).toHaveText('Queue');
  expect(
    await shell.evaluate((node) => {
      const workspace = node.querySelector<HTMLElement>('.app-shell__workspace')!,
        tabBar = node.querySelector<HTMLElement>('.project-tab-bar')!,
        launcher = tabBar.querySelector<HTMLElement>('[data-component="quick-ticket-composer-launcher"]')!,
        tabs = node.querySelector<HTMLElement>('.ticket-inspector__tabs-frame')!,
        content = node.querySelector<HTMLElement>('.ticket-inspector-panel')!,
        bar = tabBar.getBoundingClientRect(),
        action = launcher.getBoundingClientRect();
      return {
        workspacePaddingTop: getComputedStyle(workspace).paddingTop,
        launcherInsideTabBar: action.top >= bar.top - 1 && action.bottom <= bar.bottom + 1,
        launcherCenterOffset: Math.abs(action.top + action.height / 2 - (bar.top + bar.height / 2)),
        launcherTrailing: bar.right - action.right < 64,
        tabsMarginBottom: getComputedStyle(tabs).paddingBottom,
        contentPaddingTop: getComputedStyle(content).paddingTop,
        tabsToContent:
          content.getBoundingClientRect().top -
          node.querySelector<HTMLElement>('.ticket-inspector__tabs')!.getBoundingClientRect().bottom,
      };
    }),
  ).toEqual({
    workspacePaddingTop: '16px',
    launcherInsideTabBar: true,
    launcherCenterOffset: expect.any(Number),
    launcherTrailing: true,
    tabsMarginBottom: '8px',
    contentPaddingTop: '0px',
    tabsToContent: 8,
  });
  const centerOffset = await header.evaluate((node) => {
    const bar = node.getBoundingClientRect(),
      action = node.querySelector('[data-component="quick-ticket-composer-launcher"]')!.getBoundingClientRect();
    return Math.abs(action.top + action.height / 2 - (bar.top + bar.height / 2));
  });
  expect(centerOffset).toBeLessThan(1);
  await shell.getByRole('button', { name: 'Columns View' }).click();
  await expect(workspace).toHaveAttribute('data-presentation', 'edge-to-edge');
  expect(
    await workspace.evaluate((node) => ({
      paddingTop: getComputedStyle(node).paddingTop,
      boardTop: node.querySelector('.ticket-board')!.getBoundingClientRect().top - node.getBoundingClientRect().top,
    })),
  ).toEqual({ paddingTop: '16px', boardTop: 16 });
  await page.screenshot({ path: test.info().outputPath('hs2-f943hj-owned-spacing-wide.png'), fullPage: true });
  await shell.getByRole('button', { name: 'Settings View' }).click();
  await expect(header.getByRole('button', { name: /New ticket/ })).toHaveCount(0);
  await expect(workspace).toHaveCSS('padding-top', '16px');
  await shell.getByRole('button', { name: 'List View' }).click();
  await expect(header.getByRole('button', { name: /New ticket/ })).toHaveCount(1);
  await page.setViewportSize({ width: 1024, height: 600 });
  await page
    .locator(
      '.kui-workbench__rail--left,.kui-workbench__main > .kui-pane > .kui-pane__header,.kui-workbench__main > .kui-pane > .kui-pane__footer',
    )
    .evaluateAll((nodes) => {
      nodes.forEach((node) => {
        (node as HTMLElement).style.display = 'none';
      });
    });
  await page.locator('[data-component="catalog"]').evaluate((node) => {
    (node as HTMLElement).style.gridTemplateColumns = '1fr';
  });
  await page.locator('.kui-workbench__main').evaluateAll((nodes) => {
    nodes.forEach((node) => {
      (node as HTMLElement).style.padding = '0';
      (node as HTMLElement).style.border = '0';
    });
  });
  await expect(workspace).toHaveCSS('padding-top', '16px');
  await page.screenshot({ path: test.info().outputPath('hs2-f943hj-owned-spacing-narrow.png'), fullPage: true });
});

test('composes and operates the complete ProjectSidebar demo', async ({ page }) => {
  await page.goto('/ux-demo?component=project-sidebar');
  const sidebar = page.locator('.project-sidebar');
  const projectPanel = sidebar.getByRole('tabpanel', { name: 'Page 1 of 2: Project' });
  await expect(sidebar).toBeVisible();
  await expect(projectPanel).toBeVisible();
  await expect(sidebar.locator('[data-work-summary]')).toHaveText('17 open, 4 up next, 2 active');
  for (const component of [
    'project-summary',
    'repository-summary',
    'view-navigation',
    'command-navigation',
    'drive-control',
  ])
    await expect(sidebar.locator(`[data-component="${component}"]`)).toHaveCount(1);
  const menuHeaderLefts = await projectPanel
    .locator('[data-component="list-header"]')
    .evaluateAll((headers) => headers.map((header) => header.getBoundingClientRect().left));
  expect(menuHeaderLefts).toHaveLength(4);
  for (const left of menuHeaderLefts.slice(1)) expect(Math.abs(left - defined(menuHeaderLefts[0]))).toBeLessThan(1);
  // Beta.123 aligns ListHeader actions with the shared trailing edge (KF-78N7HE, HS2-T8SPNP).
  const viewActionAlignment = await projectPanel.evaluate((node) => {
    const action = node
      .querySelector<HTMLElement>('.view-navigation [data-component="list-header"] button')!
      .getBoundingClientRect();
    const row = node.querySelector<HTMLElement>('.view-navigation .kui-list-item')!.getBoundingClientRect();
    return { actionRight: action.right, rowRight: row.right };
  });
  expect(Math.abs(viewActionAlignment.actionRight - viewActionAlignment.rowRight)).toBeLessThanOrEqual(1);
  const alignedRows = await projectPanel.evaluate((node) =>
    ['.repository-summary .kui-list-item', '.view-navigation .kui-list-item', '.command-navigation .kui-list-item']
      .map((selector) => node.querySelector(selector)!)
      .map((item) => {
        const bounds = item.getBoundingClientRect();
        const icon = item.querySelector('.kui-list-item__icon')!.getBoundingClientRect();
        const label = item.querySelector('.kui-list-item__label')!.getBoundingClientRect();
        return { left: bounds.left, right: bounds.right, icon: icon.left, label: label.left };
      }),
  );
  expect(alignedRows).toHaveLength(3);
  for (const row of alignedRows.slice(1)) {
    expect(row.left).toBeCloseTo(defined(alignedRows[0]).left, 0);
    expect(row.icon).toBeCloseTo(defined(alignedRows[0]).icon, 0);
    expect(row.label).toBeCloseTo(defined(alignedRows[0]).label, 0);
  }
  // A colored command keeps its own fill and text color on hover: Kerf beta.64 ListItems inherit
  // the tone tokens the app-owned wrapper declares (KF-XD6YH1, HS2-C3SPM6).
  const command = sidebar.getByRole('button', { name: 'Verify project' });
  const commandColors = await command.evaluate((node) => {
    const probe = document.createElement('span');
    probe.style.color = 'var(--command-color)';
    node.closest('.command-navigation__command')!.append(probe);
    const fill = getComputedStyle(probe).color;
    probe.remove();
    return { color: getComputedStyle(node).color, background: getComputedStyle(node).backgroundColor, fill };
  });
  expect(commandColors.background).toBe(commandColors.fill);
  await command.hover();
  await expect(command).toHaveCSS('color', commandColors.color);
  await expect(command).toHaveCSS('background-color', commandColors.fill);
  await page.screenshot({ path: test.info().outputPath('project-sidebar-command-hover.png') });
  // The conversation toggle exposes its pressed and disabled states through demo settings (HS2-PK67QK).
  const conversation = sidebar.getByRole('button', { name: 'Open Codex Conversation' });
  await expect(conversation).toHaveAttribute('data-component', 'button');
  await expect(conversation).toHaveCSS('cursor', 'pointer');
  const toggleSize = await conversation.boundingBox();
  expect(toggleSize?.width).toBe(44);
  expect(toggleSize?.height).toBe(44);
  await page.locator('[data-action="toggle-settings"]').first().click();
  const settings = page.getByRole('complementary', { name: 'ProjectSidebar Settings' });
  await expect(settings).toBeVisible();
  await expect(conversation).toHaveAttribute('aria-pressed', 'false');
  await expect(conversation).toBeEnabled();
  await settings.locator('input[type="checkbox"][name="conversation-open"]').click();
  await expect(conversation).toHaveAttribute('aria-pressed', 'true');
  await settings.locator('input[type="checkbox"][name="conversation-disabled"]').click();
  await expect(conversation).toBeDisabled();
  await expect(conversation).toHaveCSS('cursor', 'not-allowed');
  await page.setViewportSize({ width: 1280, height: 900 });
  await conversation.scrollIntoViewIfNeeded();
  await page.screenshot({ path: test.info().outputPath('project-sidebar-conversation-states.png') });
  await page.setViewportSize({ width: 390, height: 1000 });
  await conversation.scrollIntoViewIfNeeded();
  await expect(conversation).toBeInViewport();
  await expect(conversation).toHaveCSS('cursor', 'not-allowed');
  await page.screenshot({ path: test.info().outputPath('project-sidebar-conversation-disabled-phone.png') });
  await page.setViewportSize({ width: 1280, height: 900 });
  await settings.locator('input[type="checkbox"][name="conversation-disabled"]').click();
  await conversation.click();
  await expect(conversation).toHaveAttribute('aria-pressed', 'false');
  expect(
    await settings
      .locator('input[type="checkbox"][name="conversation-open"]')
      .evaluate((node) => (node as HTMLInputElement).checked),
  ).toBe(false);
  await settings.getByRole('button', { name: 'Reset' }).click();
  await expect(conversation).toHaveAttribute('aria-pressed', 'false');
  await expect(conversation).toBeEnabled();
  // Unread chat messages badge the toggle with a Kerf Badge and join its name (HS2-59CXAC).
  const unreadBadge = sidebar.locator('.project-sidebar__conversation-badge'),
    chooseUnread = (value: string) =>
      settings.locator('[name="conversation-unread"]').evaluate((node: HTMLElement & { value: string }, next) => {
        node.value = next;
        node.dispatchEvent(new Event('change', { bubbles: true }));
      }, value);
  await expect(unreadBadge).toHaveCount(0);
  await chooseUnread('3');
  await expect(unreadBadge).toHaveText('3');
  await expect(conversation).toHaveAccessibleName('Open Codex Conversation, 3 unread messages');
  await expect(unreadBadge.locator('[data-component="badge"]')).toHaveAttribute('aria-hidden', 'true');
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    const row = (await sidebar.locator('.project-sidebar__drive-row').boundingBox())!;
    await page.screenshot({
      path: `target/visual-captures/hs2-59cxac-demo-unread-${width}.png`,
      clip: { x: Math.max(0, row.x - 16), y: row.y - 48, width: row.width + 32, height: row.height + 64 },
    });
  }
  await page.setViewportSize({ width: 1280, height: 900 });
  await chooseUnread('120');
  await expect(unreadBadge).toHaveText('99+');
  await expect(conversation).toHaveAccessibleName('Open Codex Conversation, 120 unread messages');
  // Opening the conversation reads it, so the badge clears.
  await conversation.click();
  await expect(unreadBadge).toHaveCount(0);
  await settings.getByRole('button', { name: 'Reset' }).click();
  await expect(conversation).toHaveAttribute('aria-pressed', 'false');
  await page.locator('[data-action="toggle-settings"]').first().click();
  await expect(settings).toBeHidden();
  await sidebar.getByRole('button', { name: /Backlog/ }).click();
  await expect(sidebar.getByRole('button', { name: /Backlog/ })).toHaveAttribute('aria-current', 'page');
  await command.click();
  await expect(sidebar.getByRole('button', { name: /Running Verify project/ })).toHaveAttribute('aria-pressed', 'true');
  await sidebar.getByRole('button', { name: 'Drive with Codex' }).click();
  await expect(sidebar.getByRole('button', { name: 'Codex workflow is running' })).toBeVisible();
  const handle = page.getByRole('separator', { name: 'Resize project sidebar' });
  await expect(handle).toHaveAttribute('aria-valuenow', '640');
  const assertDrivePinned = async () => {
    const geometry = await sidebar.evaluate((node) => ({
      sidebarBottom: node.getBoundingClientRect().bottom,
      driveBottom: node.querySelector('[data-component="drive-control"]')!.getBoundingClientRect().bottom,
    }));
    expect(geometry.sidebarBottom - geometry.driveBottom).toBeLessThan(16);
  };
  await assertDrivePinned();
  await handle.scrollIntoViewIfNeeded();
  const handleBox = await handle.boundingBox();
  expect(handleBox).not.toBeNull();
  await page.mouse.move(handleBox!.x + handleBox!.width / 2, handleBox!.y + handleBox!.height / 2);
  await page.mouse.down();
  await page.mouse.move(handleBox!.x + handleBox!.width / 2, handleBox!.y - 230, { steps: 5 });
  await page.mouse.up();
  await expect(handle).toHaveAttribute('aria-valuenow', '400');
  const { scrollHeight, clientHeight } = await projectPanel.evaluate((node) => ({
    scrollHeight: node.scrollHeight,
    clientHeight: node.clientHeight,
  }));
  expect(scrollHeight).toBeGreaterThan(clientHeight);
  await assertDrivePinned();
  await handle.focus();
  // Kerf's separator keyboard step is 16px (HS2-TH52Y3).
  await page.keyboard.press('ArrowDown');
  await expect(handle).toHaveAttribute('aria-valuenow', '416');
  await assertDrivePinned();
  for (let index = 0; index < 30; index += 1) await page.keyboard.press('ArrowDown');
  await expect(handle).toHaveAttribute('aria-valuenow', '768');
  await assertDrivePinned();
});

test('catalogs project-tab states, progress, activity, and responsive geometry', async ({ page }) => {
  test.setTimeout(45_000);
  await page.goto('/ux-demo?component=project-tab');
  const tabStates = page.locator('[data-tab-kind="project"]');
  await expect(tabStates).toHaveCount(17);
  // A still-opening remembered project is Kerf's named pending tab: visible, accessible name, busy, with close
  // and drag off and a decorative spinner (HS2-2BEJXD, HS2-XGSSK1).
  const pendingTab = page.locator('[data-tab-kind="project"][data-project-pending="true"]');
  await expect(pendingTab).toHaveCount(1);
  await expect(pendingTab).toHaveAttribute('aria-busy', 'true');
  await expect(pendingTab).toHaveAttribute('data-pending', 'true');
  await expect(pendingTab).toHaveAttribute('draggable', 'false');
  await expect(pendingTab.getByRole('tab', { name: 'Still opening', exact: true })).toBeEnabled();
  await expect(pendingTab.getByRole('button', { name: 'Close Still opening' })).toHaveCount(0);
  await expect(pendingTab.getByRole('img')).toHaveCount(0);
  const measured = tabStates.filter({ hasText: 'Copying database' });
  await expect(measured.locator('.project-tab__operation')).toHaveAttribute(
    'aria-label',
    'Copying database, 50 percent',
  );
  await expect(measured.locator('.project-tab__operation')).toContainText('50%');
  await expect(measured.locator('.project-tab__work-count')).toHaveText('3');
  await expect(tabStates.filter({ hasText: 'Opening database' }).locator('.project-tab__operation')).not.toContainText(
    '%',
  );
  await expect(tabStates.filter({ hasText: 'Import failed' }).locator('.project-tab__operation')).toHaveAttribute(
    'data-state',
    'failed',
  );
  await expect(tabStates.filter({ hasText: 'Imported' }).locator('.project-tab__operation')).toHaveAttribute(
    'data-state',
    'succeeded',
  );
  const selectedLocal = tabStates.filter({ hasText: 'Selected local' });
  await expect(selectedLocal).toHaveAttribute('data-selected', 'true');
  const standaloneLabelCenterOffset = async () =>
    selectedLocal.evaluate((node) => {
      const tab = node.getBoundingClientRect(),
        label = node.querySelector('.kui-tab-bar-item__name')!.getBoundingClientRect();
      return Math.abs(tab.x + tab.width / 2 - label.x - label.width / 2);
    });
  await expect.poll(standaloneLabelCenterOffset).toBeLessThanOrEqual(4);
  await expect(selectedLocal.locator('[data-lucide="folder-git-2"]')).toHaveCount(0);
  await expect(tabStates.filter({ hasText: 'Remote project' }).locator('[data-lucide="cloud"]')).toHaveCount(1);
  await expect(
    tabStates.filter({ hasText: 'Busy project' }).locator('.project-tab__busy .kui-loading-spinner'),
  ).toHaveCount(1);
  // Kerf LoadingSpinner `size` gives the busy spinner its 12.8px box, centered in the 16px slot (HS2-JVPPVV).
  // Since Kerf beta.139 the whole svg rotates with `transform` (KF-M4WWRW), so the rendered box of a
  // mid-turn spinner is the rotated square's bounds: measure at the start of a turn (HS2-23GC8C).
  const busySpinner = await tabStates
    .filter({ hasText: 'Busy project' })
    .locator('.project-tab__busy .kui-loading-spinner')
    .evaluate((node) => {
      const turns = node.getAnimations();
      for (const turn of turns) {
        turn.pause();
        turn.currentTime = 0;
      }
      const box = node.getBoundingClientRect(),
        slot = node.parentElement!.getBoundingClientRect();
      for (const turn of turns) turn.play();
      return [box.width, box.height, box.left - slot.left, box.top - slot.top].map((n) => Math.round(n * 10) / 10);
    });
  expect(busySpinner).toEqual([12.8, 12.8, 1.6, 1.6]);
  const activeQueue = tabStates.filter({ hasText: 'Active queue' });
  await expect(activeQueue.locator('.project-tab__work')).toHaveAttribute(
    'aria-label',
    '3 Up Next tickets, 2 active tickets',
  );
  await expect(activeQueue.locator('.project-tab__activity-ring')).toBeVisible();
  await expect(activeQueue.locator('.project-tab__work-count')).toHaveText('3');
  const activeQueueCenters = await activeQueue.locator('.project-tab__work').evaluate((node) => {
    const outer = node.getBoundingClientRect(),
      count = node.querySelector('.project-tab__work-count')!.getBoundingClientRect(),
      ring = node.querySelector('svg')!.getBoundingClientRect();
    return {
      countX: Math.abs(outer.x + outer.width / 2 - count.x - count.width / 2),
      countY: Math.abs(outer.y + outer.height / 2 - count.y - count.height / 2),
      ringX: Math.abs(outer.x + outer.width / 2 - ring.x - ring.width / 2),
      ringY: Math.abs(outer.y + outer.height / 2 - ring.y - ring.height / 2),
    };
  });
  expect(Math.max(...Object.values(activeQueueCenters))).toBeLessThan(1);
  const activeWork = tabStates.filter({ hasText: 'Active work' });
  await expect(activeWork.locator('.project-tab__work')).toHaveAttribute('aria-label', '1 active ticket');
  await expect(activeWork.locator('.project-tab__work-count')).toHaveText('0');
  for (const [label, segments, dash] of [
    ['Active work', '1', '42.4115 14.1372'],
    ['Active queue', '2', '21.2058 7.0686'],
    ['Three active', '3', '14.1372 4.7124'],
    ['Four active', '4', '10.6029 3.5343'],
    ['Capped active', '8', '5.3014 1.7671'],
  ] as const) {
    const ring = tabStates.filter({ hasText: label }).locator('.project-tab__activity-ring');
    await expect(ring).toHaveAttribute('data-segments', segments);
    await expect(ring.locator('.project-tab__activity-segments')).toHaveAttribute('stroke-dasharray', dash);
  }
  const cappedActive = tabStates.filter({ hasText: 'Capped active' });
  await expect(cappedActive.locator('.project-tab__work')).toHaveAttribute(
    'aria-label',
    '7 Up Next tickets, 12 active tickets',
  );
  await expect(cappedActive.locator('.project-tab__work-count')).toHaveText('7');
  // The whole svg box rotates, never the segments shape inside it: WebKit composites a box transform but
  // repaints an animated SVG shape every frame (HS2-GFZYCZ).
  const activeRing = activeWork.locator('svg.project-tab__activity-ring');
  await expect(activeRing).toHaveCSS('animation-name', 'project-tab-activity-rotate');
  await expect(activeRing).toHaveCSS('animation-duration', '1.7s');
  await expect(activeRing).toHaveCSS('animation-iteration-count', 'infinite');
  await expect(activeWork.locator('.project-tab__activity-segments')).toHaveCSS('animation-name', 'none');
  await expect(tabStates.filter({ hasText: 'Needs attention' }).locator('[data-lucide="circle-alert"]')).toHaveCount(1);
  await expect(tabStates.filter({ hasText: 'Disconnected' }).locator('[data-lucide="wifi-off"]')).toHaveCount(1);
  await expect(tabStates.filter({ hasText: 'Not closable' }).getByRole('button', { name: /Close/ })).toHaveCount(0);
  await expect(tabStates.filter({ hasText: 'Not closable' }).locator('.project-tab__work-count')).toHaveText('99+');
  for (const [label, selector] of [
    ['Busy project', '.project-tab__busy'],
    ['Needs attention', '.project-tab__state--attention'],
    ['Disconnected', '.project-tab__state'],
  ] as const) {
    const tab = tabStates.filter({ hasText: label });
    const geometry = await tab.evaluate((node, stateSelector) => {
      const tab = node.getBoundingClientRect();
      const name = node.querySelector<HTMLElement>('.kui-tab-bar-item__name')!.getBoundingClientRect();
      const state = node.querySelector<HTMLElement>(stateSelector)!.getBoundingClientRect();
      return { rightInset: tab.right - state.right, labelGap: state.left - name.right };
    }, selector);
    expect(geometry.rightInset).toBeGreaterThan(7);
    expect(geometry.labelGap).toBeGreaterThan(0);
  }
  await page.setViewportSize({ width: 1280, height: 720 });
  await page
    .getByRole('tablist', { name: 'ProjectTab states' })
    .screenshot({ path: 'target/visual-captures/hs2-9b7z7j-project-tab-segments-wide.png' });
  await page.setViewportSize({ width: 560, height: 844 });
  await expect
    .poll(() =>
      page.getByRole('tablist', { name: 'ProjectTab states' }).evaluate((node) => node.scrollWidth <= node.clientWidth),
    )
    .toBe(true);
  await page
    .getByRole('tablist', { name: 'ProjectTab states' })
    .screenshot({ path: 'target/visual-captures/hs2-9b7z7j-project-tab-segments-narrow.png' });
});

test('catalogs the drawer phone focus-mode text-size control with and without the keyboard (HS2-01D4JP)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 1100 });
  await page.goto('/ux-demo?component=terminal-drawer');
  const shown = page.getByRole('region', { name: 'Phone focus mode', exact: true }),
    underKeyboard = page.getByRole('region', { name: 'Phone focus mode, keyboard presented' }),
    control = shown.getByRole('button', { name: /^Text Size: \d+ Columns/ });
  await expect(shown.locator('[data-component="terminal-drawer"]')).toHaveAttribute('data-focus-mode', 'true');
  await expect(control).toBeVisible();
  await expect(control).toHaveAttribute('data-columns', '60');
  await expect(control).toHaveCSS('cursor', 'pointer');
  await expect(shown.getByRole('button', { name: 'Exit terminal focus' })).toBeVisible();
  await expect(underKeyboard.getByRole('button', { name: /^Text size/ })).toBeHidden();
  await expect(underKeyboard.getByRole('button', { name: 'Exit terminal focus' })).toBeVisible();
  // Each fixed focus surface (and its blackout backdrop) stays inside its stage instead of covering the page.
  for (const variant of [shown, underKeyboard]) {
    const contained = await variant.evaluate((node) => {
      const stage = node.querySelector('.terminal-drawer-focus-demo__stage')!.getBoundingClientRect(),
        drawer = node.querySelector('[data-component="terminal-drawer"]')!.getBoundingClientRect();
      return (
        drawer.left >= stage.left - 1 &&
        drawer.top >= stage.top - 1 &&
        drawer.right <= stage.right + 1 &&
        drawer.bottom <= stage.bottom + 1
      );
    });
    expect(contained).toBe(true);
  }
  const drawerDemo = page
    .getByRole('region', { name: 'Interactive', exact: true })
    .locator('[data-component="terminal-drawer"]');
  await expect(drawerDemo).toBeVisible();
  // The drawer configures its dedicated TerminalSession through `focus`: inset in the drawer, edge to
  // edge in focus mode, with no drawer CSS reaching into the session (HS2-YNW0B3).
  const dedicated = (scope: typeof drawerDemo) =>
    scope.locator('[data-component="terminal-session"]:not([hidden]) [data-component="terminal-viewport"]');
  await expect(drawerDemo.locator('[data-component="terminal-session"]:not([hidden])')).toHaveAttribute(
    'data-focus',
    'false',
  );
  await expect(dedicated(drawerDemo)).toHaveCSS('padding', '8px');
  await expect(shown.locator('[data-component="terminal-session"]:not([hidden])')).toHaveAttribute(
    'data-focus',
    'true',
  );
  await expect(dedicated(shown)).toHaveCSS('padding', '0px');
  await expect(dedicated(shown)).toHaveCSS('overflow', 'hidden');
  // The control cycles the column fixture; both variants share it.
  await control.click();
  await expect(control).toHaveAttribute('data-columns', '50');
  await expect(control).toHaveAccessibleName('Text Size: 50 Columns. Change Text Size');
  await shown.screenshot({ path: test.info().outputPath('drawer-focus-demo.png') });
});

test('catalogs shared application tabs and terminal-drawer tabs', async ({ page }) => {
  test.setTimeout(45_000);
  await page.goto('/ux-demo?component=tab-bar-item');
  await expect(
    page
      .getByRole('region', { name: 'Project and Terminal Tabs' })
      .locator('[data-component="tab-bar"]')
      .getByRole('tablist', {
        name: 'Shared Application Tab Demo',
      }),
  ).toBeVisible();
  const sharedTabs = page.locator('[data-component="tab-bar-item"]');
  await expect(sharedTabs).toHaveCount(2);
  await expect(page.getByRole('tab', { name: /Project tab/ })).toHaveAttribute('aria-selected', 'true');
  await expect(page.getByRole('button', { name: 'Close Terminal tab' })).toBeAttached();
  await page
    .getByRole('region', { name: 'Project and Terminal Tabs' })
    .screenshot({ path: 'target/visual-captures/hs2-gx51f7-app-tabs-wide.png' });
  await page.setViewportSize({ width: 390, height: 844 });
  await page
    .getByRole('region', { name: 'Project and Terminal Tabs' })
    .screenshot({ path: 'target/visual-captures/hs2-gx51f7-app-tabs-narrow.png' });
  const demoTabStrip = page.getByRole('region', { name: 'Project and Terminal Tabs' }).locator('[data-kui-tab-list]');
  // Two short tabs only just overflow 390 px: by 1 px in the macOS UI font and not at all in the CI
  // runner's Arial-metric Liberation Sans (HS2-8YHY6V). Check the scroll at the 320 px phone floor. How
  // far the strip overflows there is engine-specific: WebKit shrinks both tabs to Kerf's few-character
  // minimum (13 px over), Chromium keeps the selected tab whole (45 px over), so assert the overflow and
  // that scrolling reaches the last tab (HS2-8Z6TYM).
  await page.setViewportSize({ width: 320, height: 844 });
  await expect.poll(() => demoTabStrip.evaluate((node) => node.scrollWidth - node.clientWidth)).toBeGreaterThan(0);
  await demoTabStrip.evaluate((node) => (node.scrollLeft = node.scrollWidth));
  await expect(page.getByRole('tab', { name: /Terminal tab/ })).toBeInViewport();
  await page.goto('/ux-demo?component=terminal-drawer');
  const terminalDrawer = page
    .getByRole('region', { name: 'Interactive', exact: true })
    .locator('[data-component="terminal-drawer"]');
  await expect(terminalDrawer).toBeVisible();
  await expect(terminalDrawer.locator('[data-tab-kind="terminal"]')).toHaveCount(1);
  await expect(terminalDrawer.locator('.kui-tab-bar__trailing [data-component="toolbar-control-group"]')).toHaveCount(
    1,
  );
  await expect(terminalDrawer.locator('.kui-tab-bar__end [data-component="toolbar-control-group"]')).toHaveCount(1);
  await expect(terminalDrawer.getByRole('button', { name: 'Close Development' })).toBeAttached();
  const gridTab = terminalDrawer.getByRole('button', { name: 'Project Grid' }),
    // Kerf beta.123 removed pinned tabs (KF-K6GKN3): the control sits in TabBar's fixed leading zone (HS2-T8SPNP).
    gridRoot = terminalDrawer.locator('.kui-tab-bar__leading'),
    gridWidth = (await gridTab.boundingBox())!.width;
  // The catalog drawer opens on its terminal, so the grid control is present but not pressed.
  await expect(gridRoot.getByRole('button', { name: 'Project Grid' })).toHaveAttribute('aria-pressed', 'false');
  await expect(terminalDrawer.locator('[data-kui-tab-list]').getByRole('button', { name: 'Project Grid' })).toHaveCount(
    0,
  );
  await expect(gridTab.locator('[data-lucide="layout-grid"]')).toBeVisible();
  await expect(gridTab.locator('[data-lucide="grid-3x3"]')).toHaveCount(0);
  await terminalDrawer.evaluate((node) => {
    node.style.width = '520px';
    const tabs = node.querySelector('.kui-tab-bar__tabs')!,
      source = tabs.querySelector('[data-tab-kind="terminal"]')!;
    for (let index = 0; index < 8; index += 1) tabs.append(source.cloneNode(true));
  });
  await expect(terminalDrawer.locator('[data-tab-kind="terminal"]')).toHaveCount(9);
  expect((await gridTab.boundingBox())!.width).toBeCloseTo(gridWidth, 0);
  // The strip overflows once its tabs have laid out; poll rather than sample one frame (HS2-MHPHZB).
  await expect
    .poll(() => terminalDrawer.locator('.kui-tab-bar__tabs').evaluate((node) => node.scrollWidth - node.clientWidth))
    .toBeGreaterThan(0);
  await terminalDrawer
    .locator('.terminal-drawer__rail')
    .screenshot({ path: 'target/visual-captures/hs2-e3j0vv-fixed-layout-grid-tab.png' });
});

test('catalogs the terminal drawer search states with settings and reset (HS2-174S6X)', async ({ page }) => {
  test.setTimeout(90_000);
  const example = page.getByRole('region', { name: 'Terminal Search', exact: true }),
    drawer = example.locator('[data-component="terminal-drawer"]'),
    field = drawer.locator('[data-component="search-field"][data-search-field-id="terminal-search"]'),
    editor = drawer.locator('[data-search-field-editor="terminal-search"]'),
    count = drawer.locator('[data-terminal-search-count]'),
    // A phone-width rail shows the count as a visually hidden polite status instead (HS2-HPDX81).
    status = drawer.locator('[data-terminal-search-count-status]'),
    hide = drawer.getByRole('button', { name: 'Hide Terminal Drawer' }),
    prepare = drawer.getByRole('button', { name: 'Prepare Terminal Text…' }),
    inspector = page.getByRole('complementary', { name: 'TerminalDrawer Settings' }),
    state = inspector.locator('kui-select[name="search-state"]');
  const setState = async (next: string) => {
    await setDemoSettingsOpen(page, true);
    await state.evaluate((node: HTMLElement & { value: string }, to) => {
      node.value = to;
      node.dispatchEvent(new Event('change', { bubbles: true }));
    }, next);
    await expect(state).toHaveJSProperty('value', next);
    // The narrow catalog's settings overlay covers the stage; close it before reading the drawer.
    await setDemoSettingsOpen(page, false);
  };
  const noPageOverflow = () =>
    page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  // The rail's controls lie inside the drawer's own box: nothing is clipped past its edge (HS2-HPDX81).
  const expectInsideDrawer = async (...controls: ReturnType<typeof page.locator>[]) => {
    const bounds = (await drawer.boundingBox())!;
    for (const control of controls) {
      const box = (await control.boundingBox())!;
      expect(box.width).toBeGreaterThan(0);
      expect(box.x).toBeGreaterThanOrEqual(bounds.x);
      expect(box.x + box.width).toBeLessThanOrEqual(bounds.x + bounds.width);
    }
  };
  // The count reads through the visible control on a wide rail and the compact status on a phone rail.
  const expectCount = async (phone: boolean, text: string) => {
    if (phone) {
      await expect(count).toHaveCount(0);
      await expect(status).toHaveText(text);
      await expect(status).toHaveAttribute('role', 'status');
    } else {
      await expect(count).toHaveText(text);
      await expect(status).toHaveCount(0);
    }
  };
  for (const [width, name] of [
    [1280, 'wide'],
    [390, 'phone'],
  ] as const) {
    const phone = name === 'phone';
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=terminal-drawer');
    await expect(drawer).toBeVisible();
    // The other drawer specimens take no search prop, so the field id stays unique on the page.
    await expect(page.locator('[data-search-field-id="terminal-search"]')).toHaveCount(1);

    // Collapsed: only the iconic trigger, and no count.
    await expect(field).toHaveAttribute('data-expanded', 'false');
    await expect(count).toHaveCount(0);
    await expect(prepare).toBeVisible();
    await example.screenshot({ path: `target/visual-captures/hs2-174s6x-search-collapsed-${name}.png` });

    // Open, empty: the field is open and nothing is searched, so no count.
    await setState('open');
    await expect(field).toHaveAttribute('data-expanded', 'true');
    await expect(editor).toBeVisible();
    await expect(editor).toHaveText('');
    await expect(count).toHaveCount(0);
    await example.screenshot({ path: `target/visual-captures/hs2-174s6x-search-open-${name}.png` });

    // Open with a count: the count control steps forward, and Shift steps back.
    await setState('count');
    await expect(editor).toHaveText('root');
    await expectCount(phone, '3 of 12');
    await expect.poll(noPageOverflow).toBeLessThanOrEqual(0);
    await expectInsideDrawer(field, hide, ...(phone ? [] : [count]));
    await example.screenshot({ path: `target/visual-captures/hs2-174s6x-search-count-${name}.png` });
    if (!phone) {
      await expect(count).toBeEnabled();
      await expect(count).toHaveAccessibleName('Next Match, 3 of 12');
      await count.click();
      await expect(count).toHaveText('4 of 12');
      await count.click({ modifiers: ['Shift'] });
      await expect(count).toHaveText('3 of 12');
    }
    // Enter in the field steps through matches instead of submitting, as in production.
    await editor.focus();
    await page.keyboard.press('Enter');
    await expectCount(phone, '4 of 12');
    await expect(editor).toBeFocused();

    // No matches: the count reads so and cannot step.
    await setState('none');
    await expect(editor).toHaveText('webpack');
    await expectCount(phone, 'No matches');
    await expect(prepare).toHaveCount(phone ? 0 : 1);
    if (!phone) await expect(count).toBeDisabled();
    await expect.poll(noPageOverflow).toBeLessThanOrEqual(0);
    await expectInsideDrawer(field, hide, ...(phone ? [] : [count]));
    await example.screenshot({ path: `target/visual-captures/hs2-174s6x-search-none-${name}.png` });

    // The highlight limit caps the count.
    await setState('limit');
    await expectCount(phone, '1000+ matches');
    if (!phone) await expect(count).toBeEnabled();
    await expectInsideDrawer(field, hide, ...(phone ? [] : [count]));

    // Kerf's clear empties the real model, which clears the count as production's search does.
    const typed = drawer.locator(
      '[data-search-field-editor="terminal-search"] [data-search-field-text]:not([data-empty="true"])',
    );
    await expect(typed).toHaveCount(1);
    await drawer.getByRole('button', { name: 'Clear Terminal Search' }).click();
    await expect(count).toHaveCount(0);
    // The editor stays mounted (Kerf 5.0.0-beta.158); its text marks itself empty.
    await expect(typed).toHaveCount(0);

    // Reset restores the collapsed state and the live Settings control.
    await setState('count');
    await setDemoSettingsOpen(page, true);
    await inspector.getByRole('button', { name: 'Reset' }).click();
    await expect(state).toHaveJSProperty('value', 'collapsed');
    await setDemoSettingsOpen(page, false);
    await expect(field).toHaveAttribute('data-expanded', 'false');
    await expect(count).toHaveCount(0);
    // A further edit after Reset applies.
    await setState('none');
    await expectCount(phone, 'No matches');
    await setState('collapsed');
    await expect(field).toHaveAttribute('data-expanded', 'false');
    await expect(status).toHaveCount(0);
    await expect(prepare).toBeVisible();
  }

  // Wide again after the phone width (HS2-HPDX81): the full count control returns, inside the drawer.
  await page.setViewportSize({ width: 1280, height: 900 });
  await setState('none');
  await expectCount(false, 'No matches');
  await expectInsideDrawer(field, count, prepare, hide);
});

test('operates the project tab bar across pointer, keyboard, and responsive states', async ({ page }) => {
  test.setTimeout(45_000);
  await page.goto('/ux-demo?component=project-tabs');
  await page.setViewportSize({ width: 1600, height: 900 });
  const tabBar = page.locator('.project-tab-bar').first();
  // Workspace-action variant: + stays beside the last tab while Kerf's TabBar `end` zone pins the
  // workspace action at the far edge of the bar (HS2-NE8JBS, KF-A59SC4, HS2-T44PFW).
  const withAction = page.getByRole('navigation', { name: 'Open Projects with Workspace Action' });
  // Kerf recomputes the strip fit on a resize animation frame (HS2-G01M5P).
  await expect(async () => {
    const actionGeometry = await withAction.evaluate((bar) => {
      const tabs = bar.querySelector('.kui-tab-bar__tabs')!.getBoundingClientRect(),
        add = bar.querySelector('[data-action="choose-project"]')!.getBoundingClientRect(),
        action = bar
          .querySelector('.kui-tab-bar__end > [data-component="quick-ticket-composer-launcher"]')!
          .getBoundingClientRect(),
        edge = bar.getBoundingClientRect();
      return { addGap: add.left - tabs.right, actionGap: action.left - add.right, edgeGap: edge.right - action.right };
    });
    expect(actionGeometry.addGap).toBeLessThan(24);
    expect(actionGeometry.actionGap).toBeGreaterThan(48);
    expect(actionGeometry.edgeGap).toBeLessThan(24);
  }).toPass({ timeout: 10_000 });
  await page.setViewportSize({ width: 1280, height: 900 });
  await withAction.screenshot({ path: 'target/visual-captures/hs2-h2aswt-tab-bar-1280.png' });
  await page.setViewportSize({ width: 1600, height: 900 });
  // The app strip adds the outer 4px inline inset; Kerf's TabBar pads and gaps by its 4px gap token.
  await expect(tabBar).toHaveCSS('padding', '0px 4px');
  await expect(tabBar.locator('[data-component="tab-bar"]')).toHaveCSS('padding', '4px');
  await expect(tabBar.locator('[data-component="tab-bar"]')).toHaveCSS('gap', '4px');
  await expect(tabBar.getByRole('tab')).toHaveCount(5);
  // The tabs strip does not stretch, so the trailing Add-project (+) button follows the tabs instead of
  // being pushed to the far right (HS2-HV52WR).
  expect(await tabBar.locator('.kui-tab-bar__tabs').evaluate((n) => getComputedStyle(n).flexGrow)).toBe('0');
  expect(
    await page.evaluate(() => {
      const t = document.querySelector('.project-tab-bar .kui-tab-bar__tabs'),
        p = document.querySelector('.project-tab-bar__actions [data-action="choose-project"]');
      return t && p ? p.getBoundingClientRect().left - t.getBoundingClientRect().right : -1;
    }),
  ).toBeLessThan(24);
  await expect(tabBar.getByRole('tab', { name: /Hot Sheet 2/ }).locator('.project-tab__work')).toHaveCount(0);
  await expect(tabBar.getByRole('tab', { name: /Small Tale Website/ }).locator('.project-tab__work')).toHaveAttribute(
    'aria-label',
    '3 Up Next tickets, 1 active ticket',
  );
  await expect(tabBar.getByRole('tab', { name: /Internal API/ }).locator('.project-tab__work-count')).toHaveText('99+');
  await expect(tabBar.locator('[data-tab-kind="project"]').first()).toHaveCSS('border-radius', '22px');
  const firstClose = tabBar.getByRole('button', { name: 'Close Hot Sheet 2' });
  await expect(firstClose).toHaveCSS('opacity', '0');
  await tabBar.getByRole('tab', { name: /Hot Sheet 2/ }).hover();
  await expect(firstClose).toHaveCSS('opacity', '1');
  const closeGeometry = await tabBar
    .locator('[data-tab-kind="project"]')
    .first()
    .evaluate((node) => {
      const close = node.querySelector<HTMLElement>('.kui-tab-bar-item__close')!.getBoundingClientRect();
      const select = node.querySelector<HTMLElement>('.kui-tab-bar-item__select')!.getBoundingClientRect();
      const name = node.querySelector<HTMLElement>('.kui-tab-bar-item__name')!.getBoundingClientRect();
      return {
        closeWidth: close.width,
        closeLeft: close.left,
        selectLeft: select.left,
        nameLeft: name.left,
        closeBackground: getComputedStyle(node.querySelector('.kui-tab-bar-item__close')!).backgroundColor,
        selectPaddingRight: getComputedStyle(node.querySelector('.kui-tab-bar-item__select')!).paddingRight,
      };
    });
  expect(closeGeometry.closeWidth).toBeCloseTo(20.4, 0);
  expect(closeGeometry.closeLeft).toBeLessThan(closeGeometry.selectLeft);
  expect(closeGeometry.nameLeft).toBeGreaterThan(closeGeometry.selectLeft);
  expect(closeGeometry.closeBackground).toBe('rgba(0, 0, 0, 0)');
  expect(closeGeometry.selectPaddingRight).toBe('8px');
  const firstTab = tabBar.locator('[data-tab-kind="project"]').first(),
    firstSelect = firstTab.getByRole('tab');
  const naturalLabelCenterOffset = async () =>
    firstTab.evaluate((node) => {
      const tab = node.getBoundingClientRect(),
        label = node.querySelector('.kui-tab-bar-item__name')!.getBoundingClientRect();
      return Math.abs(tab.x + tab.width / 2 - label.x - label.width / 2);
    });
  await expect.poll(naturalLabelCenterOffset).toBeLessThanOrEqual(4);
  await firstSelect.focus();
  await expect(firstSelect).toBeFocused();
  const focusPresentation = await firstTab.evaluate((node) => {
    const root = getComputedStyle(node),
      select = getComputedStyle(node.querySelector('.kui-tab-bar-item__select')!);
    return {
      rootOutlineStyle: root.outlineStyle,
      rootOutlineWidth: root.outlineWidth,
      rootOutlineOffset: root.outlineOffset,
      selectOutlineStyle: select.outlineStyle,
    };
  });
  expect(focusPresentation).toMatchObject({
    rootOutlineStyle: 'solid',
    rootOutlineWidth: '3px',
    rootOutlineOffset: '-2px',
    selectOutlineStyle: 'none',
  });
  await firstTab.screenshot({ path: 'target/visual-captures/hs2-3n470h-project-tab-centered-wide.png' });
  await tabBar.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-project-tab-bar.png' });
  await page.screenshot({ path: 'target/visual-captures/hs2-mrz10b-project-tab-focus-wide.png', fullPage: true });
  const tabActionCenters = await tabBar.evaluate((node) => {
    const tab = node.querySelector('[data-tab-kind="project"]')!.getBoundingClientRect();
    const add = node.querySelector('[data-action="choose-project"] svg')!.getBoundingClientRect();
    return { tab: tab.y + tab.height / 2, add: add.y + add.height / 2 };
  });
  expect(tabActionCenters.add).toBeCloseTo(tabActionCenters.tab, 0);
  const order = await tabBar
    .locator('[data-component="tab-bar"] > *')
    .evaluateAll((nodes) => nodes.map((node) => node.className));
  expect(order).toEqual(['kui-tab-bar__leading', 'kui-tab-bar__tabs', 'kui-tab-bar__trailing']);
  await expect(tabBar.getByRole('button', { name: 'More projects' })).toHaveCount(0);
  const busySpinner = tabBar.getByRole('tab', { name: /Small Tale Website/ }).locator('.project-tab__work');
  const spinnerAlignment = await busySpinner.evaluate((node) => {
    const outer = node.getBoundingClientRect();
    const icon = node.querySelector('svg')!.getBoundingClientRect();
    const tab = node.closest('[data-tab-kind="project"]')!.getBoundingClientRect();
    return {
      x: Math.abs(outer.left + outer.width / 2 - (icon.left + icon.width / 2)),
      y: Math.abs(outer.top + outer.height / 2 - (icon.top + icon.height / 2)),
      tabY: Math.abs(outer.top + outer.height / 2 - (tab.top + tab.height / 2)),
    };
  });
  expect(spinnerAlignment.x).toBeLessThan(1);
  expect(spinnerAlignment.y).toBeLessThan(1);
  expect(spinnerAlignment.tabY).toBeLessThan(1);
  const animatedCenters = await busySpinner.evaluate(async (node) => {
    const centers: Array<[number, number]> = [];
    for (let frame = 0; frame < 12; frame++)
      await new Promise<void>((resolve) =>
        requestAnimationFrame(() => {
          const box = node.querySelector('svg')!.getBoundingClientRect();
          centers.push([box.x + box.width / 2, box.y + box.height / 2]);
          resolve();
        }),
      );
    return centers;
  });
  // A rotating box's bounds round differently per engine (WebKit drifts about 0.11 px); an off-center
  // transform origin wobbles by whole pixels, which 0.25 px still catches (HS2-Y45SRZ).
  const wobble = (axis: 0 | 1) =>
    Math.max(...animatedCenters.map((center) => center[axis])) -
    Math.min(...animatedCenters.map((center) => center[axis]));
  expect(wobble(0)).toBeLessThan(0.25);
  expect(wobble(1)).toBeLessThan(0.25);
  // Kerf's max-content tabs never truncate a project name; the strip scrolls instead.
  for (const name of await tabBar.locator('.kui-tab-bar-item__name').all()) {
    expect(await name.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
  }
  await page.setViewportSize({ width: 760, height: 900 });
  const overflowState = await tabBar.evaluate((node) => {
    const strip = node.querySelector<HTMLElement>('.kui-tab-bar__tabs')!;
    const selected = node
      .querySelector<HTMLElement>('[data-tab-kind="project"][data-selected="true"]')!
      .getBoundingClientRect();
    const viewport = strip.getBoundingClientRect();
    strip.scrollLeft = 100;
    return {
      clientWidth: strip.clientWidth,
      scrollWidth: strip.scrollWidth,
      scrollLeft: strip.scrollLeft,
      overflowX: getComputedStyle(strip).overflowX,
      shadowClearance: viewport.bottom - selected.bottom,
    };
  });
  expect(overflowState.scrollWidth).toBeGreaterThan(overflowState.clientWidth);
  expect(overflowState.scrollLeft).toBeGreaterThan(0);
  expect(overflowState.overflowX).toBe('auto');
  expect(overflowState.shadowClearance).toBeGreaterThanOrEqual(3);
  await tabBar.locator('.kui-tab-bar__tabs').evaluate((node) => {
    node.scrollLeft = 0;
  });
  await firstSelect.focus();
  await expect(firstSelect).toBeFocused();
  await expect.poll(naturalLabelCenterOffset).toBeLessThanOrEqual(4);
  await page.screenshot({ path: 'target/visual-captures/hs2-mrz10b-project-tab-focus-narrow.png', fullPage: true });
  await firstSelect.blur();
  await page.mouse.move(750, 899);
  await expect(firstClose).toHaveCSS('opacity', '0');
  await expect.poll(naturalLabelCenterOffset).toBeLessThanOrEqual(4);
  await firstTab.screenshot({ path: 'target/visual-captures/hs2-3n470h-project-tab-centered-narrow.png' });
  await page.setViewportSize({ width: 1280, height: 900 });
  await tabBar.getByRole('tab', { name: /Unavailable project/ }).click({ button: 'right' });
  const tabMenu = page.locator('[data-context-menu="app-tab"]');
  await expect(tabMenu.getByRole('menuitem')).toHaveCount(1);
  await expect(tabMenu.getByRole('menuitem', { name: 'Close Tab' })).toBeVisible();
  await tabBar.getByRole('tab', { name: /Hot Sheet 2/ }).click({ button: 'right' });
  // HS2-P6TAZ8: Minimize Tab is the fifth action, and the demo wires it through the real shell.
  await expect(tabMenu.locator('.kui-popup-menu__item')).toHaveCount(5);
  await expect(tabMenu.locator('[data-lucide]')).toHaveCount(5);
  await tabMenu.getByRole('menuitem', { name: 'Minimize Tab' }).click();
  await expect(tabBar.getByRole('tab')).toHaveCount(4);
  await tabBar.getByRole('button', { name: 'Minimized Projects' }).click();
  await page.getByRole('menuitem', { name: 'Hot Sheet 2' }).click();
  await expect(tabBar.getByRole('tab')).toHaveCount(5);
  await expect(tabBar.getByRole('button', { name: 'Minimized Projects' })).toHaveCount(0);
  await tabBar.getByRole('tab', { name: /Hot Sheet 2/ }).click({ button: 'right' });
  await tabMenu.locator('.kui-popup-menu__item', { hasText: 'Close Tabs to the Right' }).click();
  await expect(tabBar.getByRole('tab')).toHaveCount(1);
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.reload();
  await expect(tabBar.getByRole('tab')).toHaveCount(5);
  await tabBar.getByRole('tab', { name: /Internal API/ }).click();
  await expect(tabBar.getByRole('tab', { name: /Internal API/ })).toHaveAttribute('aria-selected', 'true');
  // Project tabs use the application's manual activation through Kerf's wireTabBars (HS2-KB5PJQ):
  // arrows move roving focus only, and Enter selects the focused project.
  await page.keyboard.press('ArrowLeft');
  await expect(tabBar.getByRole('tab', { name: /Small Tale Website/ })).toBeFocused();
  await expect(tabBar.getByRole('tab', { name: /Internal API/ })).toHaveAttribute('aria-selected', 'true');
  await page.keyboard.press('Enter');
  await expect(tabBar.getByRole('tab', { name: /Small Tale Website/ })).toHaveAttribute('aria-selected', 'true');
  await expect(tabBar.getByRole('tab', { name: /Small Tale Website/ })).toBeFocused();
  await tabBar.getByRole('tab', { name: /Internal API/ }).click();
  await tabBar.getByRole('button', { name: 'Close Internal API' }).click();
  await expect(tabBar.getByRole('tab', { name: /Internal API/ })).toHaveCount(0);
  await tabBar.getByRole('button', { name: 'Add Project' }).click();
  await expect(tabBar.getByRole('tab', { name: /New Project 1/ })).toHaveAttribute('aria-selected', 'true');
  await tabBar.getByRole('button', { name: 'Workspace Grid' }).click();
  await expect(tabBar.getByRole('button', { name: 'Workspace Grid' })).toHaveAttribute('aria-pressed', 'true');
  await expect(
    tabBar.getByRole('button', { name: 'Workspace Grid' }).locator('[data-lucide="grid-3x3"]'),
  ).toBeVisible();
  await expect(tabBar.getByRole('tab', { selected: true })).toHaveCount(0);
  await tabBar.screenshot({ path: 'target/visual-captures/hs2-hpy5r0-workspace-grid-launcher.png' });
  await tabBar.getByRole('tab', { name: /Hot Sheet 2/ }).click();
  await expect(tabBar.getByRole('button', { name: 'Workspace Grid' })).toHaveAttribute('aria-pressed', 'false');
});

test('operates resizable-region keyboard and collapse transitions', async ({ page }) => {
  test.setTimeout(45_000);
  await page.goto('/ux-demo?component=resizable-region');
  const horizontalRegion = page.locator('[data-region-id="resize-demo-horizontal"]');
  const horizontalHandle = horizontalRegion.locator('.kui-resizable-region__handle');
  const horizontal = page.getByRole('separator', { name: 'Resize Example sidebar' });
  const vertical = page.getByRole('separator', { name: 'Resize Example drawer' });
  await expect(horizontal).toHaveAttribute('aria-orientation', 'vertical');
  await expect(vertical).toHaveAttribute('aria-orientation', 'horizontal');
  await horizontal.focus();
  await page.keyboard.press('ArrowRight');
  await expect(horizontal).toHaveAttribute('aria-valuenow', '276');
  for (let index = 0; index < 20; index += 1) await page.keyboard.press('ArrowLeft');
  await expect(horizontal).toHaveAttribute('aria-valuenow', '250');
  await vertical.focus();
  await page.keyboard.press('ArrowDown');
  await expect(vertical).toHaveAttribute('aria-valuenow', '196');
  await expect(horizontal).toHaveCSS('cursor', 'col-resize');
  await expect(vertical).toHaveCSS('cursor', 'row-resize');
  // The Kerf Button keeps its leading Lucide icon on the label's line.
  const collapseHost = page.locator('button[data-action="toggle-resizable-collapse"]');
  const iconPlacement = () =>
    collapseHost.evaluate((button) => {
      const icon = button.querySelector('.kui-button__icon svg');
      const label = button.querySelector('.kui-button__label');
      if (!icon || !label) return null;
      const iconBox = icon.getBoundingClientRect();
      const labelBox = label.getBoundingClientRect();
      return {
        icon: icon.getAttribute('data-lucide'),
        label: button.textContent.trim(),
        sameLine: iconBox.right <= labelBox.left && iconBox.top < labelBox.bottom && iconBox.bottom > labelBox.top,
      };
    });
  await expect
    .poll(iconPlacement)
    .toEqual({ icon: 'panel-left-close', label: 'Collapse horizontal region', sameLine: true });
  await page.getByRole('button', { name: 'Collapse horizontal region' }).click();
  await expect(horizontal).toHaveCount(0);
  await expect
    .poll(iconPlacement)
    .toEqual({ icon: 'panel-left-open', label: 'Restore horizontal region', sameLine: true });
  await expect(horizontalHandle).toHaveAttribute('aria-valuenow', '0');
  await expect(horizontalHandle).toHaveAttribute('aria-valuemin', '0');
  await expect(horizontalHandle).toHaveAttribute('aria-hidden', 'true');
  await page.getByRole('button', { name: 'Restore horizontal region' }).click();
  await expect(page.getByRole('separator', { name: 'Resize Example sidebar' })).toHaveAttribute('aria-valuenow', '250');
});

test('resizes ResizableRegion demos through Kerf wireResizableRegions pointer and keyboard paths (HS2-KB5PJQ)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=resizable-region');
  const demo = page.getByRole('region', { name: 'ResizableRegion Examples' });
  const horizontal = page.getByRole('separator', { name: 'Resize Example sidebar' });
  const vertical = page.getByRole('separator', { name: 'Resize Example drawer' });
  await expect(horizontal).toHaveAttribute('aria-valuenow', '260');
  // Hover the live separator so layout shifts under concurrent load cannot leave the pointer
  // at a stale bounding-box coordinate before Kerf receives pointerdown (HS2-PYRH81).
  await horizontal.hover();
  const box = (await horizontal.boundingBox())!;
  await page.mouse.down();
  await expect(
    page.locator('[data-component="resizable-region"][data-region-id="resize-demo-horizontal"]'),
  ).toHaveAttribute('data-resizing', 'true');
  await page.mouse.move(box.x + box.width / 2 + 60, box.y + box.height / 2, { steps: 4 });
  await expect(horizontal).toHaveAttribute('aria-valuenow', '320');
  await page.mouse.move(box.x + box.width / 2 + 600, box.y + box.height / 2, { steps: 4 });
  await expect(horizontal).toHaveAttribute('aria-valuenow', '420');
  await page.mouse.up();
  await expect(demo.getByText('420px')).toBeVisible();
  await horizontal.focus();
  await page.keyboard.press('Home');
  await expect(horizontal).toHaveAttribute('aria-valuenow', '250');
  await expect(demo.getByText('250px')).toBeVisible();
  await page.keyboard.press('Shift+ArrowRight');
  await expect(horizontal).toHaveAttribute('aria-valuenow', '314');
  await page.keyboard.press('End');
  await expect(horizontal).toHaveAttribute('aria-valuenow', '420');
  await vertical.hover();
  const verticalBox = (await vertical.boundingBox())!;
  await page.mouse.down();
  await expect(
    page.locator('[data-component="resizable-region"][data-region-id="resize-demo-vertical"]'),
  ).toHaveAttribute('data-resizing', 'true');
  await page.mouse.move(verticalBox.x + verticalBox.width / 2, verticalBox.y + verticalBox.height / 2 - 40, {
    steps: 4,
  });
  await page.mouse.up();
  await expect(vertical).toHaveAttribute('aria-valuenow', '140');
  await expect(demo.getByText('140px')).toBeVisible();
  // Reset through collapse/restore and drag again: the controlled size and the wiring stay in sync.
  await page.getByRole('button', { name: 'Collapse horizontal region' }).click();
  await page.getByRole('button', { name: 'Restore horizontal region' }).click();
  const restored = page.getByRole('separator', { name: 'Resize Example sidebar' });
  await expect(restored).toHaveAttribute('aria-valuenow', '420');
  const restoredBox = (await restored.boundingBox())!;
  await page.mouse.move(restoredBox.x + restoredBox.width / 2, restoredBox.y + restoredBox.height / 2);
  await page.mouse.down();
  await page.mouse.move(restoredBox.x + restoredBox.width / 2 - 100, restoredBox.y + restoredBox.height / 2, {
    steps: 4,
  });
  await page.mouse.up();
  await expect(restored).toHaveAttribute('aria-valuenow', '320');
  await expect(demo.getByText('320px')).toBeVisible();
});

// HS2-B0RJBY: the folded Global Dashboards menu offers every dashboard, checks the current one, and
// switches the shell like the buttons it replaces.
test('HS2-B0RJBY folds the project strip dashboards into one menu', async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto('/ux-demo?component=project-tabs');
  const folded = page.locator('[data-catalog-example] .project-tab-bar').filter({
      has: page.getByRole('navigation', { name: 'Open Projects with Folded Dashboards', exact: true }),
    }),
    menu = folded.locator('[data-dashboard-menu]'),
    choice = (mode: string) => folded.locator(`[data-action="set-shell-mode"][data-shell-mode="${mode}"]`);
  await expect(menu).toHaveAttribute('data-dashboard-menu', 'project');
  await expect(folded.getByRole('button', { name: 'Systems', exact: true })).toHaveCount(0);
  await expect(folded.locator('[data-component="quick-ticket-composer-launcher"]')).toHaveText('New ticket…');
  for (const mode of ['systems', 'terminals', 'stats']) {
    await menu.getByRole('button', { name: 'Global Dashboards' }).click();
    await expect(choice('terminals')).toContainText('Workspace Grid');
    await expect(choice('systems')).toContainText('Systems');
    await expect(choice('stats')).toContainText('Cross-Project Stats');
    await choice(mode).click();
    await expect(menu).toHaveAttribute('data-dashboard-menu', mode);
  }
  await menu.getByRole('button', { name: 'Global Dashboards' }).click();
  await expect(choice('stats')).toHaveAttribute('aria-checked', 'true');
  await expect(choice('systems')).toHaveAttribute('aria-checked', 'false');
  await page.keyboard.press('Escape');
  await expect(
    page
      .locator('[data-catalog-example] .project-tab-bar')
      .filter({
        has: page.getByRole('navigation', {
          name: 'Open Projects with Folded Dashboards and a Compact Launcher',
          exact: true,
        }),
      })
      .locator('[data-component="quick-ticket-composer-launcher"]'),
  ).toHaveText('Ticket…');
});

test('reorders demo project tabs through Kerf wireTabBars by keyboard and drag (HS2-KB5PJQ)', async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto('/ux-demo?component=project-tabs');
  const bar = page.getByRole('navigation', { name: 'Open Projects', exact: true });
  const names = () =>
    bar
      .locator('[data-tab-kind="project"]')
      .evaluateAll((tabs) => tabs.map((tab) => (tab as HTMLElement).dataset.tabId));
  await expect.poll(names).toEqual(['hotsheet', 'website', 'api', 'archive', 'unavailable']);
  await bar.getByRole('tab', { name: /Hot Sheet 2/ }).focus();
  await page.keyboard.press('Alt+Shift+ArrowRight');
  await expect.poll(names).toEqual(['website', 'hotsheet', 'api', 'archive', 'unavailable']);
  await expect(bar.getByRole('tab', { name: /Hot Sheet 2/ })).toBeFocused();
  // Both ProjectTabBar demos render the same controlled order.
  const second = page.getByRole('navigation', { name: 'Open Projects with Workspace Action' });
  await expect
    .poll(() =>
      second
        .locator('[data-tab-kind="project"]')
        .evaluateAll((tabs) => tabs.map((tab) => (tab as HTMLElement).dataset.tabId)),
    )
    .toEqual(['website', 'hotsheet', 'api', 'archive', 'unavailable']);
  // The shell-column variant shares the column surface and draws no bottom rule (HS2-DR549A).
  const shellColumn = page.locator('[data-catalog-example] .project-tab-bar').filter({
    has: page.getByRole('navigation', { name: 'Open Projects in the Shell Column' }),
  });
  await expect(shellColumn).toHaveAttribute('data-surface', 'default');
  await expect(shellColumn).toHaveAttribute('data-divider', 'false');
  await expect(shellColumn).toHaveCSS('border-bottom-width', '0px');
  await expect(page.locator('[data-catalog-example] .project-tab-bar').first()).toHaveCSS('border-bottom-width', '1px');
  await expect
    .poll(() =>
      shellColumn
        .locator('[data-tab-kind="project"]')
        .evaluateAll((tabs) => tabs.map((tab) => (tab as HTMLElement).dataset.tabId)),
    )
    .toEqual(['website', 'hotsheet', 'api', 'archive', 'unavailable']);
  await expect(page.locator('[data-demo-event]')).toHaveText('Moved hotsheet after website by keyboard.');
  await bar
    .locator('[data-component="tab-bar-item"][data-tab-id="archive"]')
    .dragTo(bar.locator('[data-component="tab-bar-item"][data-tab-id="website"]'), { targetPosition: { x: 4, y: 10 } });
  await expect.poll(names).toEqual(['archive', 'website', 'hotsheet', 'api', 'unavailable']);
  await expect(page.locator('[data-demo-event]')).toHaveText('Moved archive before website by pointer.');
  // Delete closes the focused tab through the same wiring.
  await bar.getByRole('tab', { name: /Internal API/ }).focus();
  await page.keyboard.press('Delete');
  await expect.poll(names).toEqual(['archive', 'website', 'hotsheet', 'unavailable']);
});

test('renders and reconnects the connection-state banner variants', async ({ page }) => {
  test.setTimeout(45_000);
  await page.goto('/ux-demo?component=connection-state-banner');
  const banners = page.locator('[data-component="state-banner"]');
  await expect(banners).toHaveCount(5);
  await expect(page.locator('.connection-state-banner--connecting')).toHaveAttribute('role', 'status');
  await expect(page.locator('.connection-state-banner--offline')).toContainText('Working from offline data');
  await expect(page.locator('.connection-state-banner--incompatible')).toContainText('Server update required');
  await expect(page.locator('.connection-state-banner--authentication')).toContainText('Authentication required');
  await page.screenshot({ path: 'target/visual-captures/hs2-hygwcm-shared-state-banners-wide.png', fullPage: true });
  await page.setViewportSize({ width: 390, height: 844 });
  await page.screenshot({ path: 'target/visual-captures/hs2-hygwcm-shared-state-banners-narrow.png', fullPage: true });
  await page.getByRole('button', { name: 'Reconnect' }).click();
  await expect(page.getByText('Connection retry requested.')).toBeVisible();
});

test('exercises the application-shell responsive composition', async ({ page }) => {
  test.setTimeout(45_000);
  await page.setViewportSize({ width: 1440, height: 1000 });
  await page.goto('/ux-demo?component=app-shell');
  const shell = page.locator('[data-component="app-shell"]');
  await expect(shell).toBeVisible();
  for (const component of ['state-banner', 'quick-ticket-composer-launcher', 'ticket-list', 'ticket-inspector-header'])
    await expect(shell.locator(`[data-component="${component}"]`)).toHaveCount(1);
  // The header identity and controls are Toolbar zone children, not wrapper components (HS2-EZ1N7Z).
  await expect(shell.locator('.kui-toolbar__leading > .workspace-header__identity')).toHaveCount(1);
  await expect(shell.locator('.kui-toolbar__trailing > .view-mode-switcher')).toHaveCount(1);
  await expect(shell.locator('#app-left-rail [data-component="pane"]')).toHaveCount(1);
  await expect(shell.locator('[data-component="tab-bar"]')).toHaveCount(2);
  const shellHierarchy = await shell.evaluate((node) => {
    const shellRect = node.getBoundingClientRect();
    const toolbarNode = node.querySelector('[data-component="toolbar"][aria-label="Workspace Toolbar"]')!;
    const toolbar = toolbarNode.getBoundingClientRect();
    const leading = toolbarNode.querySelector('.kui-toolbar__leading')!.getBoundingClientRect();
    const trailing = toolbarNode.querySelector('.kui-toolbar__trailing')!.getBoundingClientRect();
    const identity = toolbarNode.querySelector('.workspace-header__identity')!.getBoundingClientRect();
    const controls = [...toolbarNode.querySelector('.kui-toolbar__trailing')!.children]
      .filter((child) => getComputedStyle(child).display !== 'none')
      .at(-1)!
      .getBoundingClientRect();
    const tabs = node.querySelector('.project-tab-bar')!.getBoundingClientRect();
    const workArea = node.querySelector('.app-shell__work-area')!.getBoundingClientRect();
    const inspector = node.querySelector('#app-right-rail')!.getBoundingClientRect();
    return {
      shellTop: shellRect.top,
      toolbarTop: toolbar.top,
      toolbarBottom: toolbar.bottom,
      toolbarRight: toolbar.right,
      toolbarGap: getComputedStyle(toolbarNode).columnGap,
      leadingLeft: leading.left,
      identityLeft: identity.left,
      trailingRight: trailing.right,
      controlsRight: controls.right,
      tabsTop: tabs.top,
      tabsBottom: tabs.bottom,
      workAreaTop: workArea.top,
      inspectorTop: inspector.top,
    };
  });
  expect(shellHierarchy.toolbarTop - shellHierarchy.shellTop).toBeLessThanOrEqual(1);
  expect(shellHierarchy.identityLeft).toBeGreaterThanOrEqual(shellHierarchy.leadingLeft);
  expect(shellHierarchy.controlsRight).toBeCloseTo(shellHierarchy.trailingRight, 0);
  expect(shellHierarchy.toolbarRight - shellHierarchy.trailingRight).toBeCloseTo(8, 0);
  expect(shellHierarchy.toolbarGap).toBe('8px');
  await expect(shell.locator('[data-component="toolbar"][aria-label="Workspace Toolbar"]')).toHaveAttribute(
    'data-has-center',
    'false',
  );
  await expect(shell.locator('[data-component="toolbar"][aria-label="Workspace Toolbar"]')).toHaveCSS(
    'box-shadow',
    /^(rgba\(0, 0, 0, 0\) [^,]+)(, rgba\(0, 0, 0, 0\) [^,]+){3}$/,
  );
  expect(shellHierarchy.tabsTop).toBeCloseTo(shellHierarchy.toolbarBottom, 0);
  expect(shellHierarchy.workAreaTop).toBeGreaterThanOrEqual(shellHierarchy.tabsBottom);
  expect(shellHierarchy.inspectorTop - shellHierarchy.shellTop).toBeLessThanOrEqual(1);
  await expect(shell.locator('#app-shell-demo-page-title')).toHaveText('Queue');
  await expect(shell.locator('#app-shell-demo-page-title')).toHaveAttribute('data-size', 'large');
  await expect(shell.locator('.project-tab-bar [data-component="quick-ticket-composer-launcher"]')).toHaveCount(1);
  await page.screenshot({ path: 'target/visual-captures/hs2-501eph-toolbar-wide.png', fullPage: true });
  await expect(
    shell.getByRole('button', { name: 'Hide Ticket Inspector' }).locator('[data-lucide="panel-right-close"]'),
  ).toHaveCount(1);
  await expect(shell.locator('.project-tab-bar')).toHaveCSS('background-color', 'rgb(255, 255, 255)');
  await expect(shell.locator('.project-tab-bar')).toHaveCSS('border-bottom-width', '0px');
  await expect(shell.locator('#app-left-rail')).toHaveCSS('background-color', 'rgb(255, 255, 255)');
  await shell.getByRole('button', { name: /New ticket/ }).click();
  const shellComposer = page.getByRole('dialog', { name: 'Create ticket' });
  await expect(shellComposer.getByRole('textbox', { name: 'Ticket Title' })).toBeFocused();
  const composerControlHeights = await shellComposer.evaluate((node) => {
    const input = node
      .querySelector<HTMLElement>('[data-component="text-field"] .kui-text-field__box')!
      .getBoundingClientRect();
    const select = node
      .querySelector('kui-select')!
      .querySelector<HTMLElement>('.kui-select__trigger')!
      .getBoundingClientRect();
    return { input: input.height, select: select.height };
  });
  expect(composerControlHeights.input).toBeCloseTo(composerControlHeights.select, 0);
  await shellComposer.getByRole('button', { name: 'Cancel' }).click();
  await expect(shellComposer).toBeHidden();
  await shell.getByRole('button', { name: /New ticket/ }).click();
  await expect(shellComposer.getByRole('textbox', { name: 'Ticket Title' })).toBeFocused();
  await shellComposer.getByRole('button', { name: 'Cancel' }).click();
  await expect(shellComposer).toBeHidden();
  const inspectorToolbarAlignment = await shell
    .locator('#app-right-rail [data-component="toolbar"][aria-label="Ticket Inspector Toolbar"]')
    .evaluate((node) => {
      const slug = node.querySelector('[data-component="toolbar-text"]')!.getBoundingClientRect();
      const controls = node.querySelector('[data-component="toolbar-control-group"]')!.getBoundingClientRect();
      return Math.abs(slug.top + slug.height / 2 - (controls.top + controls.height / 2));
    });
  expect(inspectorToolbarAlignment).toBeLessThan(1);
  const compactInspectorTab = shell.getByRole('tab', { name: 'Timeline' });
  await expect(compactInspectorTab.locator('svg')).toHaveCSS('flex-shrink', '0');
  expect(
    await compactInspectorTab.locator('.kui-tab-bar-item__name').evaluate((label) => {
      const style = getComputedStyle(label);
      return { position: style.position, width: style.width, clipPath: style.clipPath };
    }),
  ).toEqual({ position: 'absolute', width: '1px', clipPath: 'inset(50%)' });
  const sidebarHandle = shell.getByRole('separator', { name: 'Resize Sidebar rail' });
  await expect(sidebarHandle).toHaveAttribute('aria-valuemin', '250');
  await expect(sidebarHandle).toHaveAttribute('aria-valuenow', '272');
  await sidebarHandle.focus();
  await expect(sidebarHandle).toBeFocused();
  await page.keyboard.press('ArrowRight');
  await expect(sidebarHandle).toHaveAttribute('aria-valuenow', '288');
  const inspectorHandle = shell.getByRole('separator', { name: 'Resize Inspector rail' });
  await inspectorHandle.focus();
  await expect(inspectorHandle).toBeFocused();
  await page.keyboard.press('ArrowLeft');
  await expect(inspectorHandle).toHaveAttribute('aria-valuenow', '368');
  await shell.screenshot({ path: 'target/visual-captures/hs2-ptm2rt-app-shell-keyboard-resize.png' });
  await page.keyboard.press('ArrowRight');
  await expect(inspectorHandle).toHaveAttribute('aria-valuenow', '352');
  const inspectorHandleBox = await inspectorHandle.boundingBox();
  expect(inspectorHandleBox).not.toBeNull();
  await shell
    .locator('[data-component="summary-row"]')
    .first()
    .evaluate((node) => {
      (node as HTMLElement).dataset.resizeStability = 'same-node';
    });
  await page.mouse.move(inspectorHandleBox!.x + inspectorHandleBox!.width / 2, inspectorHandleBox!.y + 80);
  const inspectorRegion = shell.locator('#app-right-rail');
  // HS2-4KZBTT: the region width must never animate — animating it reflows the whole ticket list
  // per frame. The content still slides via a compositor-only transform.
  await expect(inspectorRegion).toHaveCSS('transition-duration', '0s');
  await page.mouse.down();
  // While dragging, Kerf's wiring marks the rail as resizing (the Workbench stylesheet does not yet
  // suppress the content transform transition on that mark the way ResizableRegion does: KF request
  // filed on HS2-P289N2).
  await expect(inspectorRegion).toHaveAttribute('data-resizing', 'true');
  await page.mouse.move(inspectorHandleBox!.x - 32, inspectorHandleBox!.y + 80);
  await expect(shell.locator('[data-resize-stability="same-node"]')).toHaveCount(1);
  await page.mouse.up();
  // After the drag ends the resizing mark clears, and the region width stays un-animated.
  await expect(inspectorRegion).not.toHaveAttribute('data-resizing');
  await expect(inspectorRegion.locator('.kui-workbench__panel-content')).not.toHaveCSS('transition-duration', '0s');
  await expect(inspectorRegion).toHaveCSS('transition-duration', '0s');
  await expect.poll(async () => Number(await inspectorHandle.getAttribute('aria-valuenow'))).toBeGreaterThan(352);
  await shell.getByRole('tab', { name: 'Timeline' }).click();
  await expect(shell.getByRole('tab', { name: 'Timeline' })).toHaveAttribute('aria-selected', 'true');
  await expect(shell.locator('[data-component="ticket-timeline"]')).toBeVisible();
  await shell.getByRole('tab', { name: 'Attachments' }).click();
  await expect(shell.locator('[data-component="ticket-attachments"]')).toBeVisible();
  await shell.getByRole('tab', { name: 'Info' }).click();
  await expect(shell.locator('[data-component="ticket-info-panel"]')).toBeVisible();
  const inspectorExpandedWidth = Number(await inspectorHandle.getAttribute('aria-valuenow'));
  await shell.getByRole('button', { name: 'Hide Ticket Inspector' }).click();
  const showInspector = shell.getByRole('button', { name: 'Show Ticket Inspector' });
  await expect(showInspector).toBeVisible();
  const collapsedInspector = shell.locator('#app-right-rail');
  await expect(collapsedInspector).toHaveAttribute('data-collapsed', 'true');
  await expect(collapsedInspector).toHaveCSS('width', '0px');
  await expect(collapsedInspector.locator('.kui-workbench__panel-content')).toHaveCSS(
    'width',
    `${inspectorExpandedWidth}px`,
  );
  await expect(collapsedInspector.locator('.kui-workbench__panel-content')).not.toHaveCSS('transform', 'none');
  await expect(showInspector.locator('[data-lucide="panel-right-open"]')).toHaveCount(1);
  await expect(showInspector.locator('xpath=ancestor::*[@data-component="tab-bar"]')).toHaveCount(0);
  await expect(showInspector.locator('xpath=ancestor::*[@data-component="toolbar"]')).toHaveCount(1);
  await showInspector.click();
  await expect(shell.locator('[data-component="ticket-inspector-header"]')).toBeVisible();
  const hideSidebar = shell.getByRole('button', { name: 'Hide Project Sidebar' });
  const crampedToolbar = await shell
    .locator('[data-component="toolbar"][aria-label="Workspace Toolbar"]')
    .evaluate((toolbar) => {
      const toolbarRect = toolbar.getBoundingClientRect();
      const actionsRect = toolbar.querySelector('.kui-toolbar__trailing')!.getBoundingClientRect();
      return {
        toolbarLeft: toolbarRect.left,
        toolbarRight: toolbarRect.right,
        actionsLeft: actionsRect.left,
        actionsRight: actionsRect.right,
      };
    });
  expect(crampedToolbar.actionsLeft).toBeGreaterThanOrEqual(crampedToolbar.toolbarLeft);
  expect(crampedToolbar.actionsRight).toBeLessThanOrEqual(crampedToolbar.toolbarRight);
  const sidebarCollapseHit = await hideSidebar.evaluate((button) => {
    const rect = button.getBoundingClientRect();
    const hit = document.elementFromPoint(rect.left + rect.width / 2, rect.top + rect.height / 2);
    return {
      ownsHit: hit?.closest('[aria-label="Hide Project Sidebar"]') === button,
      hitLabel: hit?.closest('[aria-label]')?.getAttribute('aria-label'),
    };
  });
  expect(sidebarCollapseHit).toEqual({ ownsHit: true, hitLabel: 'Hide Project Sidebar' });
  await page.screenshot({ path: 'target/visual-captures/hs2-501eph-toolbar-narrow.png', fullPage: true });
  await hideSidebar.click();
  await expect(shell.locator('#app-left-rail')).toHaveAttribute('data-collapsed', 'true');
  await expect(shell.locator('#app-left-rail')).toHaveCSS('width', '0px');
  const collapsedSidebarContent = shell.locator('#app-left-rail .kui-workbench__panel-content');
  await expect(collapsedSidebarContent).toHaveCSS('width', '288px');
  await expect(collapsedSidebarContent).not.toHaveCSS('transform', 'none');
  const showSidebar = shell.getByRole('button', { name: 'Show Project Sidebar' });
  await expect(showSidebar.locator('xpath=ancestor::*[@data-component="tab-bar"]')).toHaveCount(0);
  await expect(showSidebar.locator('xpath=ancestor::*[@data-component="toolbar"]')).toHaveCount(1);
  await showSidebar.click();
  await expect(shell.locator('#app-left-rail')).toBeVisible();
  await expect(shell.locator('#app-left-rail')).toHaveAttribute('data-collapsed', 'false');
  await expect(shell.locator('#app-left-rail')).toHaveAttribute('data-separator', 'auto');
  // The Workbench rail draws its separator as its own inline-end border.
  const sidebarSeparator = await shell.locator('#app-left-rail').evaluate((node) => ({
    width: getComputedStyle(node).borderInlineEndWidth,
    background: getComputedStyle(node).borderInlineEndColor,
  }));
  expect(sidebarSeparator).toEqual({ width: '1px', background: 'rgba(0, 0, 28, 0.18)' });
  await shell.getByRole('button', { name: 'Columns View' }).click();
  const shellWorkspace = shell.locator('.app-shell__workspace');
  await expect(shellWorkspace).toHaveAttribute('data-presentation', 'edge-to-edge');
  const boardGeometry = await shellWorkspace.evaluate((node) => {
    const board = node.querySelector('.ticket-board')!;
    const workspaceRect = node.getBoundingClientRect();
    const boardRect = board.getBoundingClientRect();
    return {
      workspaceLeft: workspaceRect.left,
      workspaceRight: workspaceRect.right,
      workspaceBottom: workspaceRect.bottom,
      boardLeft: boardRect.left,
      boardRight: boardRect.right,
      boardBottom: boardRect.bottom,
      boardClientWidth: board.clientWidth,
      boardScrollWidth: board.scrollWidth,
    };
  });
  expect(boardGeometry.boardLeft - boardGeometry.workspaceLeft).toBeCloseTo(0, 0);
  expect(boardGeometry.workspaceRight - boardGeometry.boardRight).toBeCloseTo(0, 0);
  expect(boardGeometry.workspaceBottom - boardGeometry.boardBottom).toBeCloseTo(0, 0);
  expect(boardGeometry.boardScrollWidth).toBeGreaterThanOrEqual(boardGeometry.boardClientWidth);
  await shell.getByRole('button', { name: 'List View' }).click();
  await shell.getByRole('tab', { name: /Small Tale Website/ }).click();
  await expect(shell.locator('[data-tab-kind="project"][data-project-id="website"] [role="tab"]')).toHaveAttribute(
    'aria-selected',
    'true',
  );
  await shell.getByRole('button', { name: 'Settings View' }).click();
  await expect(shell.getByRole('region', { name: 'Project Settings' })).toBeVisible();
  await expect(shell.locator('[data-component="ticket-list"]')).toHaveCount(0);
  await expect(shell.locator('[data-dialog-component="quick-ticket-composer"]')).toHaveCount(0);
  await expect(shell.locator('#app-right-rail [data-ticket-inspector-placeholder="true"]')).toBeVisible();
  for (const name of ['Sort Tickets', 'Favorite View', 'More workspace actions', 'Search tickets']) {
    const control = shell.getByRole('button', { name });
    if (await control.count()) await expect(control).toHaveAttribute('disabled', '');
  }
  await shell.getByRole('button', { name: 'List View' }).click();
  await expect(shell.locator('[data-component="ticket-list"]')).toBeVisible();
  await expect(shell.locator('[data-component="quick-ticket-composer-launcher"]')).toBeVisible();
  await expect(shell.locator('[data-component="ticket-inspector-header"]')).toBeVisible();
  await shell.getByRole('button', { name: 'Search tickets' }).click();
  const shellSearch = shell.getByRole('searchbox', { name: 'Search tickets' });
  await expect(shellSearch).toBeFocused();
  await shellSearch.fill('long-tag-example');
  await expect(shell.locator('[data-component="summary-row"]')).toHaveCount(1);
  await shellSearch.fill('');
  await expect(shell.locator('[data-component="summary-row"]')).not.toHaveCount(1);
  // Escape collapses an empty collapsible field (Kerf's `collapseOnEscape`).
  await shellSearch.press('Escape');
  await expect(shell.getByRole('searchbox', { name: 'Search tickets' })).toHaveCount(0);
  await expect(shell.getByRole('button', { name: 'Search tickets' })).toBeVisible();
  await shell.getByRole('button', { name: 'Workspace Grid' }).click();
  await expect(shell).toHaveAttribute('data-mode', 'terminals');
  await expect(shell.getByRole('region', { name: 'Project sidebar' })).toHaveCount(0);
  await expect(shell.getByRole('region', { name: 'Terminal operations sidebar' })).toBeVisible();
  await expect(shell.getByRole('button', { name: 'Hide operations sidebar' })).toBeVisible();
  await expect(shell.locator('#app-right-rail')).toHaveAttribute('aria-label', 'Tickets rail');
  await expect(shell.locator('#app-right-rail')).toBeVisible();
  await expect(shell.locator('[data-component="ticket-inspector-header"]')).toBeVisible();
  await expect(shell.locator('[data-dialog-component="quick-ticket-composer"]')).toHaveCount(0);
  await expect(shell.locator('.workspace-header__identity').getByText('Workspace Grid', { exact: true })).toBeVisible();
  await expect(shell.getByRole('region', { name: 'Workspace Grid Workspace' })).toBeVisible();
  await expect(shell.locator('.view-mode-switcher')).toHaveCount(0);
  await shell.getByRole('button', { name: 'Cross-Project Stats' }).click();
  await expect(shell).toHaveAttribute('data-mode', 'stats');
  await expect(shell.getByText('Stats', { exact: true })).toBeVisible();
  await expect(shell.getByRole('region', { name: 'Cross-Project Stats Workspace' })).toBeVisible();
  await shell.getByRole('tab', { name: /Hot Sheet 2/ }).click();
  await expect(shell).toHaveAttribute('data-mode', 'project');
  await expect(shell.locator('#app-left-rail')).toBeVisible();
  await expect(shell.locator('[data-component="ticket-inspector-header"]')).toBeVisible();
  await expect(shell.locator('.view-mode-switcher')).toBeVisible();
  await shell.locator('[data-component="project-summary"]').click();
  await expect(shell).toHaveAttribute('data-mode', 'stats');
  await expect(shell.getByRole('region', { name: 'Hot Sheet 2 Project Statistics' })).toBeVisible();
  await shell.getByRole('tab', { name: /Hot Sheet 2/ }).click();
  await expect(shell).toHaveAttribute('data-mode', 'project');
  await page.setViewportSize({ width: 760, height: 900 });
  await expect(shell.locator('#app-left-rail')).toBeVisible();
  await expect(shell.locator('#app-right-rail')).toBeVisible();
  // Keep all three user-controlled regions mounted at the supported floor. The
  // center can be clipped until the user explicitly collapses a side region.
  await expect(shell.locator('[data-component="ticket-list"]')).toHaveCount(1);
});

test('projects the feedback-needed indicator through list and board compositions', async ({ page }) => {
  await page.goto('/ux-demo?component=ticket-list');
  const listFeedback = page
    .getByRole('listbox', { name: 'Example ticket list' })
    .locator('[data-ticket-slug="HS2-R76MMW"] .ticket-list-row__feedback');
  await expect(listFeedback).toContainText('Needs review');
  await expect(listFeedback.locator('[data-lucide="circle-alert"]')).toHaveCount(1);
  const listRow = page.getByRole('listbox', { name: 'Example ticket list' }).locator('[data-ticket-slug="HS2-R76MMW"]');
  await expect(listRow).toHaveAttribute('data-rail', 'pop');
  await expect(listRow.locator('.kui-summary-row__rail')).toBeVisible();
  // A ticket without a feedback_needed note shows no indicator.
  await expect(
    page
      .getByRole('listbox', { name: 'Example ticket list' })
      .locator('[data-ticket-slug="HS2-RPVFA4"] .ticket-list-row__feedback'),
  ).toHaveCount(0);

  await page.goto('/ux-demo?component=ticket-board');
  const columnRow = page
    .getByRole('group', { name: 'Example status board' })
    .locator('[data-ticket-slug="HS2-R76MMW"]');
  await expect(columnRow.locator('.ticket-list-row__feedback')).toContainText('Needs review');
  await expect(columnRow).toHaveAttribute('data-rail', 'pop');
  await expect(columnRow.locator('.kui-summary-row__rail')).toBeVisible();

  await page.goto('/ux-demo?component=ticket-inspector');
  const inspector = page.locator('[data-component="ticket-inspector"]');
  await expect(inspector).toHaveAttribute('data-needs-review', 'true');
  await expect(inspector.locator('.ticket-inspector__feedback')).toContainText('Needs Review');
  expect(
    await inspector.evaluate((node) => {
      const rail = getComputedStyle(node, '::before');
      return { background: rail.backgroundColor, width: rail.width };
    }),
  ).toEqual({ background: 'rgba(0, 0, 0, 0)', width: 'auto' });
});

test('dims finished tickets in the list and uses the shared Tags menu header', async ({ page }) => {
  await page.goto('/ux-demo?component=ticket-list');
  const list = page.getByRole('listbox', { name: 'Example ticket list' });
  // Completed/verified rows are dimmed in list mode; active rows are not (HS2-AMBE59).
  await expect(list.locator('[data-ticket-slug="HS2-K00QPZ"]')).toHaveCSS('opacity', '0.55');
  await expect(list.locator('[data-ticket-slug="HS2-RPVFA4"]')).toHaveCSS('opacity', '0.55');
  await expect(list.locator('[data-ticket-slug="HS2-R76MMW"]')).toHaveCSS('opacity', '1');

  // Tags uses the same section-header primitive and trailing action as Views.
  await page.goto('/ux-demo?component=ticket-info-panel');
  // The demo also shows the value-free placeholder variant (HS2-XBHADT), which deliberately keeps the
  // Tags header as loading chrome; the interactive header belongs to the loaded panel (HS2-C7FY1B).
  const tagsHeader = page
    .locator('[data-component="ticket-info-panel"]:not([data-placeholder]) [data-component="list-header"]')
    .filter({ hasText: 'Tags' });
  // Two loaded panels: the main one and HS2-0MET3B's description feedback specimen (HS2-BJS41W).
  await expect(tagsHeader).toHaveCount(2);
  await expect(
    tagsHeader.first().getByRole('button', { name: 'Add tag' }).locator('[data-lucide="plus"]'),
  ).toBeVisible();
  await expect(tagsHeader.first().getByRole('button', { name: 'Add tag' })).toBeEnabled();
  const placeholderTags = page
    .locator('[data-component="ticket-info-panel"][data-placeholder="true"] [data-component="list-header"]')
    .filter({ hasText: 'Tags' });
  await expect(placeholderTags).toHaveCount(1);
  await expect(placeholderTags.locator('button[aria-label="Add tag"]')).toBeDisabled();
  await expect(page.locator('.ticket-tag-editor__add')).toHaveCount(0);
});

test('resolves the shared Web Awesome and Hot Sheet semantic theme', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=ticket-list');
  const row = page.locator('[data-ticket-slug="HS2-R76MMW"]');
  const feedback = row.locator('.ticket-list-row__feedback');
  await expect(row).toBeVisible();
  await expect(feedback).toBeVisible();

  expect(
    await row.evaluate((node) => {
      const root = getComputedStyle(document.documentElement);
      const probe = document.createElement('span');
      probe.style.backgroundColor = 'var(--wa-color-surface-default)';
      document.body.append(probe);
      const surface = getComputedStyle(probe).backgroundColor;
      probe.style.backgroundColor = 'var(--wa-color-warning-fill-quiet)';
      const warning = getComputedStyle(probe).backgroundColor;
      probe.style.backgroundColor = 'var(--kui-color-pop-fill-loud)';
      const review = getComputedStyle(probe).backgroundColor;
      probe.remove();
      const feedbackNode = node.querySelector('.ticket-list-row__feedback');
      const railNode = node.querySelector('.kui-summary-row__rail');
      return {
        aliases: [
          root.getPropertyValue('--hs-ticket-state-needs-review').trim(),
          root.getPropertyValue('--hs-ticket-state-up-next').trim(),
        ],
        reviewMatches: railNode !== null && getComputedStyle(railNode).backgroundColor === review,
        surfaceMatches: getComputedStyle(node).backgroundColor === surface,
        // The Needs review pill is a warning-toned Kerf Badge (HS2-P5597T).
        warningMatches:
          feedbackNode?.querySelector('[data-component="badge"]')?.getAttribute('data-tone') === 'warning' &&
          warning !== surface,
      };
    }),
  ).toEqual({
    aliases: ['#cb30e0', '#ffcc00'],
    reviewMatches: true,
    surfaceMatches: true,
    warningMatches: true,
  });

  await page.goto('/ux-demo?component=app-shell');
  const workArea = page.locator('.app-shell__work-area');
  await expect(workArea).toBeVisible();
  // The wrapper is transparent; Kerf's sunken Pane paints the work surface.
  await expect(workArea).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)');
  const workPane = page.locator('.app-shell__main').locator('xpath=ancestor::*[@data-component="pane"][1]');
  await expect(workPane).toHaveAttribute('data-appearance', 'sunken');
  await expect(workPane.locator('.kui-pane__content').first()).toHaveCSS(
    'background-color',
    await page.evaluate(() => {
      const probe = document.createElement('span');
      probe.style.backgroundColor = 'var(--wa-color-surface-lowered)';
      document.body.append(probe);
      const color = getComputedStyle(probe).backgroundColor;
      probe.remove();
      return color;
    }),
  );
  const sidebarRegion = page.locator('#app-left-rail');
  expect(
    await sidebarRegion.evaluate((node) => {
      // The Workbench rail draws its separator as its own border in the semantic border token.
      const probe = document.createElement('span');
      probe.style.background = 'var(--kui-color-neutral-border-normal)';
      node.append(probe);
      const result = {
        divider: getComputedStyle(node).borderInlineEndColor,
        dividerMatches: getComputedStyle(node).borderInlineEndColor === getComputedStyle(probe).backgroundColor,
      };
      probe.remove();
      return result;
    }),
  ).toEqual({ divider: 'rgba(0, 0, 28, 0.18)', dividerMatches: true });
  await page.screenshot({ path: 'target/visual-captures/hs2-66m88k-semantic-theme-wide.png', fullPage: true });
  await page.setViewportSize({ width: 940, height: 844 });
  await expect(sidebarRegion).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-66m88k-semantic-theme-narrow.png', fullPage: true });
  await page.setViewportSize({ width: 1280, height: 900 });

  await page.goto('/ux-demo?component=permission-request');
  const details = page.locator('.notification-card__details');
  await expect(details).toBeVisible();
  await expect(details).toHaveCSS(
    'background-color',
    await page.evaluate(() => {
      const probe = document.createElement('span');
      probe.style.backgroundColor = 'var(--wa-color-surface-lowered)';
      document.body.append(probe);
      const color = getComputedStyle(probe).backgroundColor;
      probe.remove();
      return color;
    }),
  );
  await page.screenshot({ path: 'target/visual-captures/hotsheet-semantic-theme-wide.png', fullPage: true });

  await page.setViewportSize({ width: 760, height: 900 });
  await expect(details).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hotsheet-semantic-theme-narrow.png', fullPage: true });
});

test('previews and resets important PermissionRequestCard variants', async ({ page }) => {
  await page.setViewportSize({ width: 1728, height: 971 });
  await page.goto('/ux-demo?component=permission-request');
  await page.getByRole('button', { name: 'Show Settings' }).first().click();
  const settings = page.getByRole('complementary', { name: 'PermissionRequestCard Settings' });
  const card = page.locator('[data-component="permission-request-card"]');
  const presentation = settings.locator('[name="presentation"]');
  const variant = settings.locator('[name="variant"]');
  const request = settings.locator('[name="request"]');
  const automation = settings.locator('[name="automation"]');
  const alwaysSupported = settings.locator('input[type="checkbox"][name="always-supported"]');
  const explanation = settings.locator('input[type="checkbox"][name="explanation"]');
  const choose = async (control: typeof variant, value: string) =>
    control.evaluate((node: HTMLElement & { value: string }, selected) => {
      node.value = selected;
      node.dispatchEvent(new Event('change', { bubbles: true }));
    }, value);

  await expect(page.locator('[data-component="permission-request-popup"]')).toBeVisible();
  await expect(card).toHaveAttribute('data-state', 'pending');
  await expect(card).toContainText('Wants permission to edit');
  await expect(card).toContainText('Auto-allow in');
  await presentation.evaluate(async (node) => {
    await customElements.whenDefined('kui-select');
    await (node as HTMLElement & { updateComplete?: Promise<unknown> }).updateComplete;
  });
  await presentation.evaluate((node) => {
    (window as typeof window & { __permissionPresentation?: Element }).__permissionPresentation = node;
  });
  await presentation.locator('.kui-select__trigger').click();
  await expect(presentation).toHaveAttribute('open', '');
  const initialCountdown = await card.locator('.permission-request-card__timer').textContent();
  await expect.poll(() => card.locator('.permission-request-card__timer').textContent()).not.toBe(initialCountdown);
  await expect(presentation).toHaveAttribute('open', '');
  expect(
    await presentation.evaluate(
      (node) => (window as typeof window & { __permissionPresentation?: Element }).__permissionPresentation === node,
    ),
  ).toBe(true);
  await page.keyboard.press('Escape');
  await expect(presentation).not.toHaveAttribute('open');
  // Only composition rows carry a status tag, like Kerf UI's catalog (HS2-AEHES7).
  await expect(
    page.locator('[data-action="catalog-select"][data-item-id="permission-request"] .kui-list-item__status'),
  ).toHaveCount(0);
  await expect(
    page.locator('[data-action="catalog-select"][data-item-id="app-shell"] .kui-list-item__status'),
  ).toHaveText('Composition');
  await choose(presentation, 'list');
  await expect(page.locator('[data-component="permission-request-popup"]')).toHaveCount(0);
  // The shell popup variant is a manual popover lifted into the top layer, anchored to the stage that
  // stands in for the main column (HS2-ZESCM2).
  await choose(presentation, 'top-layer');
  const topLayerPopup = page.locator('[data-component="permission-request-popup"][data-layer="top"]');
  await expect(topLayerPopup).toBeVisible();
  expect(await topLayerPopup.evaluate((element) => element.matches(':popover-open'))).toBe(true);
  const [stageBox, topLayerCardBox] = await Promise.all([
    // Kerf's CatalogExample frame carries the `--app-shell-main` anchor (KF-D532S2, HS2-NE9R8S).
    page.locator('[data-permission-request-demo] [data-catalog-example-viewport]').boundingBox(),
    card.boundingBox(),
  ]);
  expect(Math.round(topLayerCardBox!.y - stageBox!.y)).toBe(56);
  expect(Math.round(stageBox!.x + stageBox!.width - (topLayerCardBox!.x + topLayerCardBox!.width))).toBe(16);
  await page.screenshot({ path: 'target/visual-captures/hs2-zescm2-permission-demo-top-layer.png', fullPage: true });
  // The in-flow variant is laid out by its host (the AI conversation's foreground), not anchored to a
  // corner, and stays interactive inside a pointer-transparent host (HS2-M2W2DP).
  await choose(presentation, 'flow');
  const flowPopup = page.locator('[data-component="permission-request-popup"][data-layer="flow"]');
  await expect(flowPopup).toBeVisible();
  await expect(flowPopup).toHaveCSS('position', 'relative');
  await expect(flowPopup).toHaveCSS('pointer-events', 'auto');
  // The frame's centered 640px content column stands in for the conversation foreground (KF-D532S2).
  const [flowFrame, flowBox] = await Promise.all([
    page.locator('[data-permission-request-demo] [data-catalog-example-viewport]').boundingBox(),
    flowPopup.boundingBox(),
  ]);
  expect(Math.round(flowBox!.width)).toBe(Math.min(640, Math.round(flowFrame!.width)));
  expect(
    Math.abs(flowBox!.x - flowFrame!.x - (flowFrame!.x + flowFrame!.width - (flowBox!.x + flowBox!.width))),
  ).toBeLessThanOrEqual(2);
  await choose(presentation, 'popup');
  await expect(page.locator('[data-component="permission-request-popup"]')).toHaveAttribute('data-layer', 'inline');
  await expect(page.locator('[data-component="permission-request-popup"]')).toBeVisible();
  const stopAutomation = card.getByRole('button', { name: 'Stop auto-allow Countdown' });
  await expect(stopAutomation).toHaveAttribute('title', 'Stop auto-allow countdown for this request');
  // The icon-only Kerf button carries its Lucide glyph within the native button (HS2-EH5HEP).
  const stopAutomationHost = card.locator('button.permission-request-card__stop-automation');
  await expect(stopAutomationHost.locator('[data-lucide="pause"]')).toBeVisible();
  expect((await stopAutomationHost.textContent())?.trim()).toBe('');
  await expect(card.locator('.permission-request-card__countdown')).toHaveCSS('border-top-style', 'none');
  const [timerBox, denyBox, actionsBox] = await Promise.all([
    card.locator('.permission-request-card__countdown').boundingBox(),
    card.getByRole('button', { name: 'Deny' }).boundingBox(),
    card.locator('.permission-request-card__actions').boundingBox(),
  ]);
  expect(timerBox!.y).toBeGreaterThan(denyBox!.y + denyBox!.height);
  expect(Math.abs(timerBox!.x + timerBox!.width / 2 - (actionsBox!.x + actionsBox!.width / 2))).toBeLessThanOrEqual(1);
  await page.screenshot({ path: 'target/visual-captures/hs2-xrva64-permission-countdown-wide.png', fullPage: true });
  await stopAutomation.click();
  await expect(card.locator('.permission-request-card__countdown')).toHaveCount(0);
  await expect(automation).toHaveJSProperty('value', 'none');
  await choose(automation, 'allow');
  await expect(card.getByRole('button', { name: 'Always Allow' })).toBeVisible();
  await expect(card.locator('.permission-request-card__explanation')).toBeVisible();

  await choose(presentation, 'list');
  await expect(page.locator('[data-component="permission-request-popup"]')).toHaveCount(0);
  await expect(card).toHaveAttribute('data-presentation', 'list');
  await choose(variant, 'resolving');
  await expect(card).toHaveAttribute('data-state', 'resolving');
  await expect(card.getByRole('button', { name: 'Deny' })).toBeDisabled();
  await choose(variant, 'failed');
  await expect(card).toContainText('could not be delivered');
  await choose(variant, 'disconnected');
  await expect(card).toContainText('disconnected before this request was answered');
  await choose(variant, 'allowed');
  await expect(card).toHaveAttribute('data-state', 'allow');
  await expect(card).toContainText('allowed this kind of request');
  await expect(card.getByRole('button', { name: 'Deny' })).toHaveCount(0);
  await choose(request, 'tool-without-details');
  await expect(card.locator('.notification-card__details')).toHaveCount(0);
  await expect(card.locator('.notification-card__footer')).toHaveCount(0);
  // Without a footer, the shared NotificationCard keeps the footer's 16px bottom inset (HS2-XS71FB).
  await expect
    .poll(() =>
      card.evaluate((node) => {
        const last = node.lastElementChild!.getBoundingClientRect(),
          border = Number.parseFloat(getComputedStyle(node).borderBottomWidth);
        return Math.round(node.getBoundingClientRect().bottom - last.bottom - border);
      }),
    )
    .toBe(16);
  await choose(variant, 'denied');
  await expect(card).toHaveAttribute('data-state', 'deny');
  await choose(variant, 'external');
  await expect(card).toContainText('Decision made outside Hot Sheet');

  await choose(variant, 'pending');
  await choose(request, 'command');
  await expect(card).toContainText('Wants permission to run a command');
  await expect(card.locator('.notification-card__details')).toContainText('npm run test:unit');
  await choose(request, 'read');
  await expect(card).toContainText('Wants permission to read');
  await choose(request, 'tool-without-details');
  await expect(card).toContainText('Wants permission to use ToolSearch');
  await expect(card.locator('.notification-card__details')).toHaveCount(0);
  await choose(automation, 'deny');
  await expect(card).toContainText('Auto-deny in');
  await choose(automation, 'none');
  await expect(card.locator('.permission-request-card__countdown')).toHaveCount(0);
  await alwaysSupported.click();
  await expect(card.getByRole('button', { name: 'Always Allow' })).toHaveCount(0);
  await expect(card.getByRole('button', { name: 'Allow', exact: true })).toBeVisible();
  await explanation.click();
  await expect(card.locator('.permission-request-card__explanation')).toHaveCount(0);
  await page.screenshot({ path: 'target/visual-captures/hotsheet-permission-settings-wide.png', fullPage: true });

  await setDemoSettingsOpen(page, true);

  await settings.getByRole('button', { name: 'Reset' }).click();
  await expect(presentation).toHaveJSProperty('value', 'popup');
  await expect(variant).toHaveJSProperty('value', 'pending');
  await expect(request).toHaveJSProperty('value', 'edit');
  await expect(automation).toHaveJSProperty('value', 'allow');
  await expect(alwaysSupported).toHaveJSProperty('checked', true);
  await expect(explanation).toHaveJSProperty('checked', true);
  await expect(page.locator('[data-component="permission-request-popup"]')).toBeVisible();
  await expect(card).toContainText('Auto-allow in');
  await page.setViewportSize({ width: 760, height: 900 });
  await page.screenshot({ path: 'target/visual-captures/hs2-xrva64-permission-countdown-narrow.png', fullPage: true });
  await choose(variant, 'external');
  await expect(card).toContainText('Decision made outside Hot Sheet');
  await expect(settings).toBeVisible();
  await expect(card).toBeVisible();
  await expect(page.getByRole('button', { name: 'Hide Settings' })).toBeVisible();
  const [cardBox, settingsBox] = await Promise.all([card.boundingBox(), settings.boundingBox()]);
  expect(cardBox!.x + cardBox!.width).toBeLessThanOrEqual(settingsBox!.x);
  await page.screenshot({ path: 'target/visual-captures/hotsheet-permission-settings-narrow.png', fullPage: true });
});

test('answers, ignores, and resets the standalone permission and notification demos (HS2-RCVZZ9)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=permission-request');
    const demo = page.locator('[data-permission-request-demo]'),
      card = demo.locator('[data-component="permission-request-card"]'),
      popup = demo.locator('[data-component="permission-request-popup"]'),
      report = demo.locator('[data-demo-event]'),
      variant = page.locator('[data-settings="permission-request"] [name="variant"]');
    // Always Allow first opens its confirmation; Back returns; Confirm answers into history.
    await card.getByRole('button', { name: 'Always Allow', exact: true }).click();
    await expect(card.getByRole('button', { name: 'Confirm Always Allow' })).toBeVisible();
    await card.getByRole('button', { name: 'Back' }).click();
    await expect(card.getByRole('button', { name: 'Deny' })).toBeVisible();
    await card.getByRole('button', { name: 'Always Allow', exact: true }).click();
    await card.getByRole('button', { name: 'Confirm Always Allow' }).click();
    await expect(card).toHaveAttribute('data-state', 'allow');
    await expect(variant).toHaveJSProperty('value', 'allowed');
    await expect(report).toContainText('Always allowed');
    await page.screenshot({ path: `target/visual-captures/claude/hs2-rcvzz9-request-allowed-${width}.png` });
    // Phone width: the corner popup covers the catalog's settings toggle, so a reload stands in for Reset.
    const wide = width === 1280,
      restart = async () => {
        if (!wide) return page.reload();
        // Reset presents the pending request again with its live control restored.
        await setDemoSettingsOpen(page, true);
        await page.locator('[data-settings="permission-request"] [data-action="reset-settings"]').click();
        await setDemoSettingsOpen(page, false);
      };
    await restart();
    await expect(card).toHaveAttribute('data-state', 'pending');
    await expect(variant).toHaveJSProperty('value', 'pending');
    await card.getByRole('button', { name: 'Deny' }).click();
    await expect(card).toHaveAttribute('data-state', 'deny');
    await expect(report).toContainText('Denied');
    // Choosing Pending again presents the request; Ignore closes the popup and pauses the countdown.
    if (wide) {
      await setDemoSettingsOpen(page, true);
      await variant.evaluate((node: HTMLElement & { value: string }) => {
        node.value = 'pending';
        node.dispatchEvent(new Event('change', { bubbles: true }));
      });
      await setDemoSettingsOpen(page, false);
    } else await restart();
    await expect(card).toHaveAttribute('data-state', 'pending');
    await expect(report).toHaveText('\u00a0');
    await card.getByRole('button', { name: 'Ignore' }).click();
    await expect(popup).toHaveCount(0);
    await expect(report).toContainText('the request waits in Notifications');
    await page.screenshot({ path: `target/visual-captures/claude/hs2-rcvzz9-request-ignored-${width}.png` });

    await page.goto('/ux-demo?component=notification-center');
    const center = page.locator('[data-notification-center-demo]'),
      pending = center.locator('[data-component="permission-request-card"]:not([data-resolved])'),
      resolved = center.locator('[data-component="permission-request-card"][data-resolved="true"]');
    await expect(pending).toHaveCount(1);
    await expect(resolved).toHaveCount(2);
    await pending.getByRole('button', { name: 'Ignore' }).click();
    await expect(center.locator('[data-demo-event]')).toContainText('stays here until answered');
    await expect(pending).toHaveCount(1);
    await pending.getByRole('button', { name: 'Allow Once' }).click();
    await expect(pending).toHaveCount(0);
    await expect(resolved).toHaveCount(3);
    await expect(resolved.first()).toHaveAttribute('data-state', 'allow');
    await page.screenshot({ path: `target/visual-captures/claude/hs2-rcvzz9-center-answered-${width}.png` });
    await setDemoSettingsOpen(page, true);
    await page.locator('[data-settings="notification-center"] [data-action="reset-settings"]').click();
    await expect(pending).toHaveCount(1);
    await expect(resolved).toHaveCount(2);
  }
});

test('edits the remembered-rule pattern in the standalone permission demos (HS2-9TA5HH)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=permission-request');
    const demo = page.locator('[data-permission-request-demo]'),
      card = demo.locator('[data-component="permission-request-card"]'),
      report = demo.locator('[data-demo-event]');
    // The request type control drives the demo whether or not the settings rail is open.
    await page
      .locator('[data-settings="permission-request"] [name="request"]')
      .evaluate((node: HTMLElement & { value: string }) => {
        node.value = 'secret-command';
        node.dispatchEvent(new Event('change', { bubbles: true }));
      });
    await card.getByRole('button', { name: 'Always Allow', exact: true }).click();
    const kind = card.getByLabel('Permission rule type'),
      pattern = card.getByLabel('Reviewed permission pattern'),
      spans = card.locator('[data-permission-suggestion-index]');
    await expect(kind).toHaveValue('exact');
    await spans.first().click();
    await expect(kind).toHaveValue('template');
    await expect(pattern).toHaveValue(
      "curl -H 'Authorization: Bearer {{token}}' https://api.example.test --token=demo0secret02",
    );
    await expect(spans.first()).toHaveText('Remove');
    await spans.last().click();
    await expect(pattern).toHaveValue(
      "curl -H 'Authorization: Bearer {{token}}' https://api.example.test --token={{token}}",
    );
    await page.screenshot({ path: `target/visual-captures/claude/hs2-9ta5hh-request-spans-${width}.png` });
    await spans.first().click();
    await spans.last().click();
    await expect(kind).toHaveValue('exact');
    await expect(pattern).toHaveCount(0);
    await kind.selectOption('regex');
    await expect(pattern).toHaveValue(
      "^curl -H 'Authorization: Bearer demo0token0001' https://api\\.example\\.test --token=demo0secret02$",
    );
    await kind.selectOption('template');
    // Select the bearer token in the pattern and replace it with the placeholder.
    await pattern.evaluate((node: HTMLTextAreaElement) => {
      const start = node.value.indexOf('demo0token0001');
      node.focus();
      node.setSelectionRange(start, start + 'demo0token0001'.length);
    });
    await card.getByRole('button', { name: 'Replace selected text with {{token}}' }).click();
    await expect(pattern).toHaveValue(
      "curl -H 'Authorization: Bearer {{token}}' https://api.example.test --token=demo0secret02",
    );
    await expect(pattern).toBeFocused();
    await pattern.fill("curl -H 'Authorization: Bearer {{token}}' https://api.example.test");
    // Typing keeps the field under the caret (no re-render, as in production); the confirmed rule carries it.
    await card.getByRole('button', { name: 'Confirm Always Allow' }).click();
    await expect(card).toHaveAttribute('data-state', 'allow');
    await expect(report).toContainText(
      "Remembered pattern: curl -H 'Authorization: Bearer {{token}}' https://api.example.test",
    );

    await page.goto('/ux-demo?component=notification-center');
    const center = page.locator('[data-notification-center-demo]'),
      queued = center.locator('[data-component="permission-request-card"]:not([data-resolved])');
    await queued.getByRole('button', { name: 'Allow This AI Session' }).click();
    await queued.getByLabel('Permission rule type').selectOption('template');
    await expect(queued.getByLabel('Reviewed permission pattern')).toHaveValue(/^~\/Documents\/hotsheet2/);
    await page.screenshot({ path: `target/visual-captures/claude/hs2-9ta5hh-center-pattern-${width}.png` });
    await queued.getByRole('button', { name: 'Confirm Allow This AI Session' }).click();
    await expect(center.locator('[data-demo-event]')).toContainText('Remembered pattern: ~/Documents/hotsheet2');
  }
});

test('top-layer permission popup paints its rounded shadow outside its short-viewport scroller', async ({ page }) => {
  await page.setViewportSize({ width: 1568, height: 832 });
  await page.goto('/ux-demo?component=permission-request');
  await page.getByRole('button', { name: 'Show Settings' }).first().click();
  const presentation = page
    .getByRole('complementary', { name: 'PermissionRequestCard Settings' })
    .locator('[name="presentation"]');
  await presentation.evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'top-layer';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  const popup = page.locator('[data-component="permission-request-popup"][data-layer="top"]');
  const card = popup.locator('[data-component="permission-request-card"]');
  await expect(popup).toBeVisible();
  await expect(popup).toHaveCSS('overflow-y', 'auto');
  await expect(popup).not.toHaveCSS('box-shadow', 'none');
  await expect(card).toHaveAttribute('data-elevation', 'popup-contained');
  await expect(card).toHaveCSS('box-shadow', 'none');
  await expect(popup).toHaveCSS('border-radius', '16px');
  const [popupBox, cardBox] = await Promise.all([popup.boundingBox(), card.boundingBox()]);
  expect(Math.round(popupBox!.width - cardBox!.width)).toBe(0);
  expect(Math.round(popupBox!.x)).toBe(Math.round(cardBox!.x));
  await page.screenshot({ path: 'target/visual-captures/hs2-q3r273-permission-shadow-wide.png', fullPage: true });

  await page.setViewportSize({ width: 1660, height: 1070 });
  await page.screenshot({
    path: 'target/visual-captures/hs2-q3r273-permission-shadow-review-viewport.png',
    fullPage: true,
  });

  await page.setViewportSize({ width: 390, height: 844 });
  await expect(card).toBeVisible();
  // The stage stands in for the main column: on a phone the popup opens 8px below the 60px project
  // strip at the column's top (HS2-5FNTY7), so bring the stage's top into view first.
  const stage = page.locator('[data-permission-request-demo] [data-catalog-example-viewport]');
  await stage.evaluate((node) => {
    node.scrollIntoView({ block: 'start' });
  });
  await expect
    .poll(async () => {
      const [stageBox, box] = await Promise.all([stage.boundingBox(), popup.boundingBox()]);
      return stageBox && box ? Math.round(box.y - stageBox.y) : undefined;
    })
    .toBe(68);
  const phoneBox = await popup.boundingBox();
  expect(Math.round(phoneBox!.x)).toBe(8);
  expect(Math.round(390 - phoneBox!.x - phoneBox!.width)).toBe(8);
  await page.screenshot({ path: 'target/visual-captures/hs2-q3r273-permission-shadow-phone.png', fullPage: true });

  await page.setViewportSize({ width: 390, height: 420 });
  await stage.evaluate((node) => {
    node.scrollIntoView({ block: 'start' });
  });
  await expect(popup).toHaveCSS('overflow-y', 'auto');
  expect(await popup.evaluate((node) => node.scrollHeight > node.clientHeight)).toBe(true);
  await card.getByRole('button', { name: 'Allow Once' }).scrollIntoViewIfNeeded();
  await expect(card.getByRole('button', { name: 'Allow Once' })).toBeInViewport();
  await page.screenshot({
    path: 'target/visual-captures/hs2-q3r273-permission-shadow-short-phone.png',
    fullPage: true,
  });
});

type AIConversationScenarioValue =
  | 'empty'
  | 'running-tool'
  | 'stuck'
  | 'permission'
  | 'completed'
  | 'usage-unpriced'
  | 'failed'
  | 'interrupted'
  | 'saved'
  | 'repair-question';

/**
 * Open the AIConversation demo at a wide size and return its locators and state controls. The public
 * states were one test that walked nine scenarios and five viewport changes; under full-suite load,
 * and on the GPU-less macOS runner, its total length crossed the 60 s timeout at whichever step was
 * running. Each state is now its own test with its own budget (HS2-GCQV13, HS2-R0CJWC).
 */
async function openAIConversationStates(page: Page, viewport = { width: 1280, height: 800 }) {
  await page.setViewportSize(viewport);
  await page.goto('/ux-demo?component=ai-conversation');
  const conversationHost = page.locator(
      '[data-component="ai-conversation"], [data-dialog-component="ai-conversation"]',
    ),
    dialog = page.locator('dialog[data-dialog-component="ai-conversation"]'),
    transcript = conversationHost.locator('.ai-conversation__transcript'),
    scenario = page.locator('[data-settings="ai-conversation"] [name="scenario"]');
  // The demo opens its modal a microtask after mount (HS2-5WXJNG); wait for it before closing it.
  await expect(dialog).toBeVisible();
  const close = async () => {
    await page.keyboard.press('Escape');
    await expect(dialog).toBeHidden();
  };
  /** Close the mount-time modal, toggle the settings pane, and show one public state. */
  const show = async (value: AIConversationScenarioValue, viewport?: { width: number; height: number }) => {
    if (await dialog.isVisible()) await close();
    if (viewport) await page.setViewportSize(viewport);
    await scenario.evaluate((node: HTMLElement & { value: string }, next) => {
      node.value = next;
      node.dispatchEvent(new Event('change', { bubbles: true }));
    }, value);
    await expect(dialog).toBeVisible();
  };
  const openSettings = async () => {
    await close();
    await page.locator('[data-action="toggle-settings"]').first().click();
  };
  return { conversationHost, dialog, transcript, close, show, openSettings };
}

test('HS2-W3SJDZ the standalone note repair prompt demo exercises the production dialog', async ({ page }) => {
  await page.goto('/ux-demo?component=note-repair-problem-dialog');
  const problem = page.getByRole('dialog', { name: 'AI Fix This Note' });
  const proceed = problem.getByRole('button', { name: 'Continue' });
  await expect(problem).toBeVisible();
  await expect(proceed).toBeDisabled();
  await problem.getByRole('radio', { name: 'Wrong section' }).check();
  await expect(proceed).toBeEnabled();
  await proceed.click();
  await expect(problem).toBeHidden();
  await page.getByRole('button', { name: 'AI Fix This Note' }).click();
  await expect(problem).toBeVisible();
  await expect(proceed).toBeDisabled();
  await page.keyboard.press('Escape');
  await expect(problem).toBeHidden();
});

test('HS2-TTYCWS mocks the note repair problem prompt and highlighted in-chat preview', async ({ page }, testInfo) => {
  const { dialog, openSettings } = await openAIConversationStates(page, { width: 1440, height: 900 });
  await openSettings();
  const scenario = page.locator('[data-settings="ai-conversation"] [name="scenario"]');
  const problem = page.getByRole('dialog', { name: 'AI Fix This Note' });
  const preview = dialog.locator('[data-note-repair-highlight-design]');
  for (const scheme of ['light', 'dark'] as const) {
    await page.setViewportSize({ width: 1440, height: 900 });
    if ((await page.locator('html').getAttribute('data-theme')) !== scheme) {
      const toggle = page.getByRole('button', {
        name: `Use ${scheme === 'dark' ? 'Dark' : 'Light'} Theme`,
        exact: true,
      });
      if (await toggle.isVisible()) await toggle.click();
    }
    if (scheme === 'dark') await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
    for (const width of [1440, 900, 390]) {
      await page.setViewportSize({ width, height: 900 });
      await scenario.evaluate((node: HTMLElement & { value: string }) => {
        node.value = 'repair-problem-design';
        node.dispatchEvent(new Event('change', { bubbles: true }));
      });
      await expect(problem).toBeVisible();
      await expect(problem.getByRole('button', { name: 'Continue' })).toBeDisabled();
      if (width === 1440)
        await page.screenshot({
          path: testInfo.outputPath(`note-repair-problem-empty-${width}-${scheme}-v2.png`),
          animations: 'disabled',
        });
      if (width === 1440 && scheme === 'light') {
        const details = problem.getByRole('textbox', { name: 'Describe the Problem' });
        await details.fill('A free-text-only problem.');
        await expect(problem.getByRole('button', { name: 'Continue' })).toBeEnabled();
        await details.fill('');
        await expect(problem.getByRole('button', { name: 'Continue' })).toBeDisabled();
        await problem.getByRole('radio', { name: 'Something else' }).check();
        await expect(problem.getByRole('button', { name: 'Continue' })).toBeDisabled();
        await problem.getByRole('button', { name: 'Cancel' }).click();
        await expect(problem).toBeHidden();
        await page.getByRole('button', { name: 'AI Fix This Note' }).click();
        await expect(problem).toBeVisible();
      }
      const choose = problem.getByRole('radio', { name: 'Duplicated text' });
      await choose.check();
      await expect(choose).toBeChecked();
      await problem.getByRole('textbox', { name: 'Describe the Problem' }).fill('Keep the original meaning.');
      await expect(problem.getByRole('button', { name: 'Continue' })).toBeEnabled();
      await page.screenshot({
        path: testInfo.outputPath(`note-repair-problem-${width}-${scheme}-v2.png`),
        animations: 'disabled',
      });
      await problem.getByRole('button', { name: 'Continue' }).click();
      await expect(problem).toBeHidden();
      await expect(dialog).toBeVisible();
      await expect(dialog.locator('[data-key="ai-conversation-transcript"]')).toContainText(
        'Duplicated text. Keep the original meaning.',
      );
      await expect(preview).toContainText('Proposed changes');
      await expect(preview.locator('u mark')).toHaveText(['the', 'its']);
      await expect(preview.getByRole('region', { name: 'Before', exact: true })).toContainText('Build package package');
      const handle = dialog.getByRole('separator', { name: 'Resize sheet' });
      await handle.focus();
      await page.keyboard.press('End');
      await waitForSettledMotion(page);
      await preview.getByRole('button', { name: 'Apply Changes' }).scrollIntoViewIfNeeded();
      await expect(preview.locator('mark').first()).toBeInViewport();
      await expect(preview.getByRole('button', { name: 'Apply Changes' })).toBeInViewport();
      await expect(preview.getByRole('button', { name: 'Discuss' })).toBeInViewport();
      await expect(dialog.getByRole('textbox', { name: 'Message Codex' })).toHaveValue('');
      await page.screenshot({
        path: testInfo.outputPath(`note-repair-highlight-${width}-${scheme}-v2.png`),
        animations: 'disabled',
      });
      await preview.getByRole('button', { name: 'Close Without Applying' }).click();
      await expect(dialog).toBeHidden();
    }
  }
});

test('previews the AIConversation streaming public state at wide size', async ({ page }) => {
  const { conversationHost, dialog, transcript, close } = await openAIConversationStates(page);
  // The running turn's timed progress sits above the composer (HS2-XV1VCR).
  await expect(conversationHost.locator('.ai-conversation__composer .ai-conversation__turn-progress')).toHaveText(
    'Working · 3m 12s · last activity just now',
  );
  await expect(conversationHost.getByRole('button', { name: 'Stop Codex' })).toBeVisible();
  await expect(conversationHost.locator('.ai-conversation__message--user .markdown-preview').first()).toHaveCSS(
    'color',
    'rgb(255, 255, 255)',
  );
  const assistantMessage = transcript.locator('.ai-conversation__message--assistant').first();
  await expect(assistantMessage).toHaveAccessibleName('AI-generated response by Codex');
  await expect(assistantMessage.locator(':scope > strong')).toHaveCount(0);
  await expect(assistantMessage.locator('[data-component="ai-content-label"]')).toHaveCount(0);
  await expect(assistantMessage.getByRole('group', { name: 'Feedback on AI-generated by Codex' })).toBeVisible();
  await dialog.screenshot({ path: 'target/visual-captures/hs2-s3j29e-ai-conversation-demo-wide.png' });
  await close();
});

for (const value of [
  'empty',
  'running-tool',
  'stuck',
  'permission',
  'completed',
  'usage-unpriced',
  'failed',
  'interrupted',
  'saved',
  'repair-question',
] as const) {
  test(`previews the AIConversation ${value} public state`, async ({ page }) => {
    const { conversationHost, dialog, transcript, show, openSettings } = await openAIConversationStates(page);
    await openSettings();
    await show(value);
    if (value === 'empty') await expect(conversationHost).toContainText('Start a Conversation');
    const turnProgress = conversationHost.locator('.ai-conversation__composer .ai-conversation__turn-progress');
    if (value === 'running-tool') {
      await expect(turnProgress).toHaveAttribute('data-state', 'tool');
      await expect(turnProgress).toHaveText('Running Bash · 2m 5s · last activity 8s ago');
      await expect(conversationHost.locator('.kui-toolbar-text__description')).toHaveText('Running Bash · 2m');
    }
    if (value === 'stuck') {
      await expect(turnProgress).toHaveAttribute('data-state', 'stuck');
      await expect(turnProgress).toContainText('No activity for 6m — may be stuck');
      // Whole units, like the title (HS2-2F5K7F).
      await expect(turnProgress).toContainText(/Running Bash · 7m(?! \d)/);
      for (const width of [1280, 390]) {
        await page.setViewportSize({ width, height: 900 });
        await expect(turnProgress.getByRole('button', { name: 'Stop Codex' })).toBeInViewport({ ratio: 1 });
        await dialog.screenshot({ path: `target/visual-captures/hs2-xv1vcr-demo-stuck-${width}.png` });
      }
    }
    if (value === 'permission') {
      await expect(turnProgress).toHaveText('Waiting for permission · 3m 12s');
      await expect(conversationHost.locator('[data-component="permission-request-card"]')).toBeVisible();
      // HS2-AP142N: the dialog docks its one request in Kerf's companion, which draws the only frame.
      await expect(
        dialog.locator('.ai-conversation__sidecar [data-component="permission-request-card"]'),
      ).toHaveAttribute('data-elevation', 'docked');
      await page.screenshot({ path: 'target/visual-captures/hs2-ap142n-demo-permission.png' });
    }
    if (value === 'completed') {
      await expect(conversationHost).toContainText('≈$0.04');
      await expect(conversationHost).toContainText('AI-generated · may contain errors');
      // Conversation totals sit inline with the message count, with no separate pill (HS2-P415F0).
      await expect(conversationHost.locator('.kui-toolbar-text__description')).toHaveText(
        '2 messages • 20K tokens • $0.04',
      );
      await expect(conversationHost.locator('.ai-conversation__header-usage')).toHaveCount(0);
      for (const width of [1280, 390]) {
        await page.setViewportSize({ width, height: 900 });
        await expect(conversationHost.locator('.kui-toolbar-text__description')).toBeVisible();
        await dialog.screenshot({ path: `target/visual-captures/hs2-p415f0-dialog-header-${width}.png` });
      }
    }
    if (value === 'usage-unpriced') {
      await expect(conversationHost).toContainText('Cost unavailable');
      await expect(conversationHost.locator('.kui-toolbar-text__description')).toHaveText('2 messages • 9K tokens');
    }
    if (value === 'failed') {
      await expect(conversationHost).toContainText('Conversation Unavailable');
      await expect(conversationHost).toContainText('The tool turn failed.');
      await transcript.evaluate((node) => {
        node.scrollTop = node.scrollHeight;
      });
      await expect(conversationHost.getByRole('alert')).toBeInViewport();
      await dialog.screenshot({ path: 'target/visual-captures/hs2-1kqjbk-ai-conversation-failed-wide.png' });
    }
    if (value === 'interrupted') await expect(conversationHost).toContainText('Stopped before the suite completed.');
    if (value === 'repair-question') {
      // HS2-YP9WXV: the question follows the proposal inside the transcript; nothing sits beside the sheet.
      const review = transcript.locator('[data-component="note-repair-review"]');
      await expect(review).toContainText('Apply these changes to the note?');
      await expect(review.getByRole('button')).toHaveText(['Close Without Applying', 'Discuss', 'Apply Changes']);
      await expect(conversationHost.locator('.ai-conversation__sidecar')).toHaveCount(0);
      for (const width of [1280, 390]) {
        await page.setViewportSize({ width, height: 900 });
        await review.scrollIntoViewIfNeeded();
        await expect(review.getByRole('button', { name: 'Apply Changes' })).toBeInViewport({ ratio: 1 });
        await dialog.screenshot({ path: `target/visual-captures/hs2-yp9wxv-demo-repair-question-${width}.png` });
      }
    }
    if (value === 'saved') {
      // A reopened non-contiguous saved selection marks where messages were left out (HS2-BZB93V).
      const skipped = conversationHost.locator('[data-skipped-count]');
      await expect(skipped).toHaveText('3 messages skipped');
      for (const width of [1280, 390]) {
        await page.setViewportSize({ width, height: 900 });
        await skipped.scrollIntoViewIfNeeded();
        const [box, transcriptBox] = await Promise.all([skipped.boundingBox(), transcript.boundingBox()]);
        expect(box!.x).toBeGreaterThanOrEqual(transcriptBox!.x);
        expect(box!.x + box!.width).toBeLessThanOrEqual(transcriptBox!.x + transcriptBox!.width);
        await dialog.screenshot({ path: `target/visual-captures/hs2-bzb93v-saved-skipped-${width}.png` });
      }
    }
  });
}

test('labels completed AIConversation activity at wide size (HS2-HYABT6)', async ({ page }) => {
  const { conversationHost, show, openSettings } = await openAIConversationStates(page);
  await openSettings();
  await show('completed');
  const activityCard = conversationHost.locator('.ai-conversation__activity');
  const label = activityCard.locator('[data-component="ai-content-label"]'),
    feedback = activityCard.locator('.ai-content-label__feedback').first();
  await expect(label).toHaveCount(1);
  await expect(feedback).toBeVisible();
  expect(
    await label.evaluate((node) => {
      // The attribution glyph flows inline with the compact attribution text.
      const glyph = node.querySelector('svg')!.getBoundingClientRect();
      return { gap: getComputedStyle(node).gap, glyphFitsText: glyph.height >= 9 && glyph.height <= 13 };
    }),
  ).toEqual({ gap: '4px', glyphFitsText: true });
  // Feedback composes plain, compact Kerf buttons with decorative Lucide glyphs (HS2-T3SE2Z).
  expect(
    await feedback.evaluate((node) => {
      const buttons = [...node.querySelectorAll('button.kui-button')],
        glyph = buttons[0]!.querySelector('svg')!.getBoundingClientRect();
      return {
        buttons: buttons.map((button) => [button.getAttribute('data-emphasis'), button.getAttribute('data-size')]),
        glyphFitsButton: glyph.height >= 9 && glyph.height <= 13,
      };
    }),
  ).toEqual({
    buttons: [
      ['plain', 'compact'],
      ['plain', 'compact'],
    ],
    glyphFitsButton: true,
  });
  await activityCard.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-ai-content-label-wide.png' });
});

test('labels completed AIConversation activity at narrow size (HS2-HYABT6)', async ({ page }) => {
  const { conversationHost, dialog, show, openSettings } = await openAIConversationStates(page, {
    width: 430,
    height: 760,
  });
  await openSettings();
  await show('completed');
  const activityCard = conversationHost.locator('.ai-conversation__activity');
  await expect(activityCard.locator('[data-component="ai-content-label"]')).toHaveCount(1);
  await expect(activityCard).toContainText('AI-generated · may contain errors');
  const command = activityCard.locator('code');
  await expect(command).toContainText('npm run test');
  expect((await command.evaluate((node) => getComputedStyle(node).fontFamily)).toLowerCase()).toContain('mono');
  const activitySize = await activityCard.evaluate((node) => ({
    clientWidth: node.clientWidth,
    scrollWidth: node.scrollWidth,
  }));
  expect(activitySize.scrollWidth).toBeLessThanOrEqual(activitySize.clientWidth + 1);
  await activityCard.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-ai-content-label-narrow.png' });
  await dialog.screenshot({ path: 'target/visual-captures/hs2-ai-activity-contained-narrow.png' });
});

test('keeps the failed AIConversation alert in view at a medium size', async ({ page }) => {
  const { conversationHost, dialog, transcript, show, openSettings } = await openAIConversationStates(page);
  await openSettings();
  await show('failed', { width: 760, height: 640 });
  await transcript.evaluate((node) => {
    node.scrollTop = node.scrollHeight;
  });
  await expect(conversationHost.getByRole('alert')).toBeInViewport();
  await dialog.screenshot({ path: 'target/visual-captures/hs2-1kqjbk-ai-conversation-failed-narrow.png' });
});

test('renders the real inspector chrome as a value-free loading placeholder', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 800 });
  await page.goto('/ux-demo?component=ticket-inspector-skeleton');
  const skeleton = page.locator('[data-component="ticket-inspector-skeleton"]');
  await expect(skeleton).toBeVisible();
  await expect(skeleton).toHaveAttribute('aria-busy', 'true');
  // It IS the inspector: same aside chrome, working collapse control, real icon-only tab bar.
  await expect(skeleton).toHaveClass(/\bticket-inspector--placeholder\b/);
  await expect(skeleton.getByRole('button', { name: 'Hide Ticket Inspector' })).toBeVisible();
  await expect(skeleton.locator('.ticket-inspector__tabs [data-component="tab-bar-item"]')).toHaveCount(4);
  // Real controls/section headers are drawn; only the per-ticket values are placeholders.
  for (const label of ['Category', 'Priority', 'Status', 'Block ticket', 'Details', 'Tags', 'Notes', 'Activity']) {
    await expect(skeleton.getByText(label, { exact: true }).first()).toBeVisible();
  }
  // Category and Priority use native Select placeholders; Status uses a value-free Skeleton.
  await expect(skeleton.locator('.kui-select--placeholder')).toHaveCount(2);
  await expect(skeleton.locator('.kui-skeleton')).not.toHaveCount(0);
  const [category, priority] = await skeleton
    .locator('.ticket-info-panel__metadata > .kui-select')
    .evaluateAll((nodes) => nodes.map((node) => Math.round(node.getBoundingClientRect().y)));
  expect(category).toBe(priority); // Category and Priority render side by side, not stacked (HS2-KWWSWY).
  // No stale prior-ticket values; the known slug of the loading ticket is shown as chrome.
  await expect(skeleton.locator('.ticket-info-panel__details-surface')).not.toContainText(/\w/);
  await expect(skeleton).toContainText('HS2-4J50K3');
  await skeleton.screenshot({ path: 'target/visual-captures/hs2-reg3a2-ticket-inspector-skeleton.png' });
  // The chrome is non-interactive through `inert` on its own wrappers, not CSS reaching into Kerf (HS2-MGVE50).
  await expect(skeleton.locator('.ticket-inspector__header')).toHaveJSProperty('inert', true);
  const infoPlaceholder = skeleton.locator('[data-component="ticket-info-panel"][data-placeholder="true"]');
  await expect(infoPlaceholder).toHaveJSProperty('inert', true);
  // The body composes the TicketInfoPanel and TicketNotes placeholder variants (HS2-XBHADT).
  await expect(infoPlaceholder.locator('[data-component="ticket-notes"][data-placeholder="true"]')).toBeVisible();
  // The loading tabs are the loaded sidebar inspector's icon-only strip, so all four fit at every
  // width instead of clipping wide name skeletons at phone width (HS2-MYS1MR).
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    const tabs = skeleton.locator('.ticket-inspector__tabs [data-component="tab-bar-item"]');
    await expect(tabs).toHaveCount(4);
    await expect(tabs.first()).toHaveAttribute('data-presentation', 'icon-only');
    const fit = await skeleton.evaluate((root) => {
      const bar = root.querySelector('.ticket-inspector__tabs')!.getBoundingClientRect();
      return [...root.querySelectorAll('.ticket-inspector__tabs [data-component="tab-bar-item"]')].every((tab) => {
        const box = tab.getBoundingClientRect();
        return box.width > 0 && box.left >= bar.left - 0.5 && box.right <= bar.right + 0.5;
      });
    });
    expect(fit).toBe(true);
    await skeleton.screenshot({ path: `target/visual-captures/hs2-mys1mr-ticket-inspector-skeleton-${width}.png` });
  }
});

test('loads the shared touch textarea tokens so catalog textareas auto-grow under a coarse pointer (HS2-YBBJEN)', async ({
  browser,
}) => {
  for (const coarse of [true, false]) {
    const context = await browser.newContext({
        viewport: { width: coarse ? 390 : 1280, height: 844 },
        hasTouch: coarse,
        isMobile: coarse,
      }),
      page = await context.newPage();
    await page.goto('/ux-demo?component=note-composer');
    expect(await page.evaluate(() => matchMedia('(pointer: coarse)').matches)).toBe(coarse);
    const textarea = page.locator('[data-component="note-composer"] textarea').first();
    await expect(textarea).toBeVisible();
    // Coarse pointers size to content with no resize grip, exactly as production does; fine pointers keep
    // the fixed height and vertical grip.
    await expect(textarea).toHaveCSS('resize', coarse ? 'none' : 'vertical');
    const sizing = await textarea.evaluate((node) => getComputedStyle(node).getPropertyValue('field-sizing'));
    expect(sizing).toBe(coarse ? 'content' : 'fixed');
    if (coarse) {
      const before = (await textarea.boundingBox())!.height;
      await textarea.fill(Array.from({ length: 8 }, (_, index) => `Line ${index + 1}`).join('\n'));
      await expect.poll(async () => (await textarea.boundingBox())!.height).toBeGreaterThan(before);
      await textarea.screenshot({ path: 'target/visual-captures/hs2-ybbjen-note-composer-coarse-390.png' });
    } else {
      await textarea.screenshot({ path: 'target/visual-captures/hs2-ybbjen-note-composer-fine-1280.png' });
    }
    await context.close();
  }
});

test('exposes the TicketInfoPanel placeholder variant beside the loaded panel (HS2-XBHADT)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=ticket-info-panel');
    const loaded = page.getByRole('region', { name: 'Loaded', exact: true });
    const placeholder = page.getByRole('region', { name: 'Placeholder', exact: true });
    await expect(loaded.locator('[data-component="ticket-info-panel"]')).not.toHaveAttribute('data-placeholder');
    await expect(loaded).toContainText('Hot Sheet Git');
    const panel = placeholder.locator('[data-component="ticket-info-panel"][data-placeholder="true"]');
    await expect(panel).toHaveJSProperty('inert', true);
    await expect(panel.locator('.kui-select--placeholder')).toHaveCount(2);
    await expect(panel.locator('[data-component="ticket-notes"][data-placeholder="true"]')).toHaveCount(1);
    await expect(panel).not.toContainText('Hot Sheet Git');
    const box = await panel.boundingBox();
    expect(box!.width).toBeLessThanOrEqual(width);
    await page.screenshot({ path: `target/visual-captures/hs2-26e5p7-info-panel-${width}.png` });
  }
});

test('lets inspector Markdown keep its own typography in sidebar and reader (HS2-MGVE50)', async ({ page }) => {
  for (const [component, root] of [
    ['ticket-inspector', '[data-component="ticket-inspector"]'],
    ['ticket-reader', '[data-component="ticket-reader"]'],
  ] as const) {
    for (const width of [1280, 390]) {
      await page.setViewportSize({ width, height: 900 });
      await page.goto(`/ux-demo?component=${component}`);
      const details = page.locator(`${root} .ticket-info-panel__details-surface .markdown-preview`).first();
      // A Markdown heading is a Markdown heading, not an uppercase inspector section label.
      await expect(details.locator('h2').first()).toHaveCSS('text-transform', 'none');
      const [paragraph, quote] = await Promise.all([
        details
          .locator('p')
          .first()
          .evaluate((node) => getComputedStyle(node).lineHeight),
        details
          .locator('blockquote p')
          .first()
          .evaluate((node) => getComputedStyle(node).fontSize),
      ]);
      expect(paragraph).toBe('22.4px');
      expect(quote).toBe('12px');
      // The flush editor puts Details text on the surface's own 8px inset.
      await expect(
        page.locator(`${root} .ticket-info-panel__details-surface .markdown-editor__preview`).first(),
      ).toHaveCSS('padding-left', '0px');
    }
  }
});

test('sizes inspector note and blocked reason editors and titles (HS2-DYAR0S)', async ({ browser }) => {
  const heights = {
    '--hs-blocked-reason-sidebar-height': '77px',
    '--hs-blocked-reason-reader-height': '143px',
    '--hs-note-sidebar-height': '99px',
    '--hs-note-reader-height': '187px',
  };
  const editorHeights = async (root: import('@playwright/test').Locator) => {
    const note = root.locator('[data-component="note-card"] .note-card__body[aria-label="Edit note"]').first();
    await note.click({ position: { x: 4, y: 4 } });
    const noteHeight = await root
      .getByRole('textbox', { name: 'Note body' })
      .first()
      .evaluate((node) => getComputedStyle(node).height);
    await root.getByRole('button', { name: 'Block ticket' }).click();
    const blockedHeight = await root
      .getByRole('textbox', { name: 'Blocked Reason' })
      .evaluate((node) => getComputedStyle(node).height);
    return { note: noteHeight, blocked: blockedHeight };
  };
  for (const coarse of [false, true]) {
    for (const [component, presentation] of [
      ['ticket-inspector', 'sidebar'],
      ['ticket-reader', 'reader'],
    ] as const) {
      // Touch is emulated the way the mobile layout specs do: a phone context reports a coarse pointer.
      const context = await browser.newContext({
          viewport: coarse ? { width: 390, height: 844 } : { width: 1280, height: 900 },
          hasTouch: coarse,
          isMobile: coarse,
        }),
        page = await context.newPage();
      await page.goto(`/ux-demo?component=${component}`);
      expect(await page.evaluate(() => matchMedia('(pointer: coarse)').matches)).toBe(coarse);
      const root = page.locator(`[data-component="${component}"]`).first();
      await expect(root).toBeVisible();
      await page.evaluate((values) => {
        for (const [name, value] of Object.entries(values)) document.documentElement.style.setProperty(name, value);
      }, heights);
      // The title is the inspector's own element: its class carries the presentation variant.
      const title = root.locator('.ticket-inspector__title');
      await expect(title).toHaveCSS('font-size', presentation === 'reader' ? '20px' : '16px');
      await expect(title).toHaveCSS('cursor', 'text');
      // The note and blocked reason keep their app-owned sizing tokens. The real-app
      // resize regression exercises the Details frame's restored height prop.
      const measured = await editorHeights(root);
      expect(measured).toEqual(
        coarse
          ? { note: '80px', blocked: '64px' }
          : presentation === 'reader'
            ? { note: '187px', blocked: '143px' }
            : { note: '99px', blocked: '77px' },
      );
      await context.close();
    }
  }
});

test('keeps AI chat activity borderless until the selected range spans it (HS2-72GEX0)', async ({ page }) => {
  await page.goto('/ux-demo?component=ai-conversation');
  const host = page.locator('[data-component="ai-conversation"], [data-dialog-component="ai-conversation"]'),
    dialog = page.locator('dialog[data-dialog-component="ai-conversation"]');
  await page
    .locator('[data-settings="ai-conversation"] [name="scenario"]')
    .evaluate((node: HTMLElement & { value: string }) => {
      node.value = 'completed';
      node.dispatchEvent(new Event('change', { bubbles: true }));
    });
  await expect(dialog).toBeVisible();
  const grid = host.getByRole('grid', { name: 'Conversation Messages' }),
    messageRows = grid.locator('[data-selection-mode="multiple"]'),
    staticRow = grid.locator('[data-grid-row="true"]');
  await expect(messageRows).toHaveCount(2);
  await expect(staticRow).toHaveCount(1);
  await expect(grid.getByRole('row')).toHaveCount(3);
  await expect(grid.getByRole('gridcell')).toHaveCount(3);
  await expect(staticRow.getByRole('gridcell')).toHaveCount(1);
  await expect(staticRow).not.toHaveAttribute('aria-selected', /./);
  await expect(staticRow).not.toHaveAttribute('tabindex', /./);
  await messageRows.first().focus();
  await expect
    .poll(() => messageRows.evaluateAll((nodes) => nodes.map((node) => node.getAttribute('tabindex'))))
    .toEqual(['0', '-1']);
  await page.keyboard.press('ArrowDown');
  await expect(messageRows.last()).toBeFocused();
  await expect
    .poll(() => messageRows.evaluateAll((nodes) => nodes.map((node) => node.getAttribute('tabindex'))))
    .toEqual(['-1', '0']);
  const activity = host.locator('.ai-conversation__activity'),
    frame = () =>
      activity.evaluate((node) => {
        const style = getComputedStyle(node);
        return { background: style.backgroundColor, border: style.borderTopColor };
      });
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await expect(activity).toHaveAttribute('data-selected-range', 'false');
    // Transparent fill and an unpainted border, like the sidebar's activity notes.
    await expect.poll(frame).toEqual({ background: 'rgba(0, 0, 0, 0)', border: 'rgba(0, 0, 0, 0)' });
    await activity.screenshot({ path: `target/visual-captures/hs2-72gex0-activity-${width}.png` });
  }
  await page.setViewportSize({ width: 1280, height: 900 });
  // The question, then its answer: the activity between them joins the selected span and is outlined.
  await host.locator('[data-message-id="question-1"]').click();
  await expect(activity).toHaveAttribute('data-selected-range', 'false');
  await host.locator('[data-message-id="answer-1"]').click({ modifiers: ['Shift'] });
  await expect(activity).toHaveAttribute('data-selected-range', 'true');
  await expect.poll(async () => (await frame()).border).not.toBe('rgba(0, 0, 0, 0)');
  await expect.poll(async () => (await frame()).background).toBe('rgba(0, 0, 0, 0)');
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await dialog.screenshot({ path: `target/visual-captures/hs2-72gex0-activity-selected-${width}.png` });
  }
  await host.getByRole('button', { name: 'Clear Message Selection' }).click();
  await expect(activity).toHaveAttribute('data-selected-range', 'false');
});

test('collapses AI chat activity to its latest item and toggles it at wide and narrow sizes (HS2-Y3SGH3)', async ({
  page,
}) => {
  await page.goto('/ux-demo?component=ai-conversation');
  const host = page.locator('[data-component="ai-conversation"], [data-dialog-component="ai-conversation"]'),
    dialog = page.locator('dialog[data-dialog-component="ai-conversation"]');
  await page
    .locator('[data-settings="ai-conversation"] [name="scenario"]')
    .evaluate((node: HTMLElement & { value: string }) => {
      node.value = 'completed';
      node.dispatchEvent(new Event('change', { bubbles: true }));
    });
  await expect(dialog).toBeVisible();
  const group = host.locator('.ai-conversation__activity'),
    rows = group.locator('[data-activity-id]'),
    toggle = group.getByRole('button', { name: /activity/i });
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await expect(group).toHaveAttribute('data-expanded', 'false');
    await expect(rows).toHaveCount(1);
    await expect(rows.first()).toHaveAttribute('data-activity-id', 'activity-2');
    await expect(toggle).toHaveAccessibleName('Activity, 2 activity items');
    await expect(toggle).toHaveCSS('cursor', 'pointer');
    await group.screenshot({ path: `target/visual-captures/hs2-y3sgh3-activity-collapsed-${width}.png` });
    await toggle.click();
    await expect(rows).toHaveCount(2);
    await expect(toggle).toHaveAttribute('aria-expanded', 'true');
    await group.screenshot({ path: `target/visual-captures/hs2-y3sgh3-activity-expanded-${width}.png` });
    // A row click (not on its feedback) collapses it again; feedback stays a separate action.
    await rows.first().locator('.markdown-preview').click();
    await expect(rows).toHaveCount(1);
  }
  // Rating an item is its own action and leaves the expanded group open.
  await page.setViewportSize({ width: 1280, height: 900 });
  await toggle.click();
  await expect(group).toHaveAttribute('data-expanded', 'true');
  await rows.first().getByRole('button').first().click();
  await expect(group).toHaveAttribute('data-expanded', 'true');
  await expect(rows).toHaveCount(2);
});

test('shows the chat model in the trigger and effort in the settings menu (HS2-XWSXWD, HS2-PP5ZN7)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1000, height: 800 });
  await page.goto('/ux-demo?component=ai-conversation');
  const control = page.locator('[data-component="conversation-model-control"]').first();
  await expect(control).toBeVisible();
  await expect(control.locator('[data-component="text"][data-wrap="truncate"]')).toContainText('GPT-5.6');
  await expect(control.locator('[data-component="badge"]')).toHaveCount(0);
  const trigger = page.locator('[data-conversation-model-menu] > .kui-popup-menu__trigger').first();
  await expect(trigger.locator('[data-component="conversation-model-control"]')).toBeVisible();
  await expect(trigger).toContainText('GPT-5.6');
  await expect(trigger).not.toContainText('high');
  expect((await trigger.locator('[data-component="text"]').boundingBox())!.height).toBeGreaterThan(10);
  await trigger.click();
  await expect(page.getByRole('menuitem', { name: /Provider/ })).toBeVisible();
  await expect(page.getByRole('menuitem', { name: /Model/ })).toBeVisible();
  await expect(page.getByRole('menuitem', { name: /Effort/ })).toContainText('high');
  await page.screenshot({ path: 'target/visual-captures/hs2-r5f7a5-chat-model-popup.png' });
  // Selecting a different provider from the submenu switches the chat (HS2-PRBGRB). The nested
  // Web Awesome submenu reveal is the library's; our contract is the data-action item + handler, so
  // fire a real bubbling click on it rather than depending on hover-to-expand timing.
  // HS2-RH6AJ3 adds context reading examples, each with its own menu; this reads the interactive one.
  const interactive = page.getByRole('region', { name: 'Interactive' });
  await interactive.locator('[data-action="select-conversation-provider"][data-value="claude"]').dispatchEvent('click');
  await expect(
    interactive.locator('[data-component="ai-conversation"], [data-dialog-component="ai-conversation"]'),
  ).toContainText('Claude Conversation');
});

test('exposes a General app-settings entry in the settings navigator', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 800 });
  await page.goto('/ux-demo?component=settings-navigation');
  // HS2-BZHMEV adds a second example (pairing requests waiting); this test reads the interactive navigator.
  const interactive = page.getByRole('region', { name: 'Interactive' });
  const general = interactive.locator('[data-item-id="general"]');
  await expect(general).toBeVisible();
  await expect(general).toContainText('General');
  await expect(interactive.getByText('App Settings', { exact: true })).toBeVisible();
});

test('keeps element ids unique across the command settings editor examples', async ({ page }) => {
  // The ready, loading, and failed-load examples each mount an editor dialog; they once shared
  // `command-editor-dialog` (HS2-CP5F46).
  await page.goto('/ux-demo?component=command-settings-editor');
  await expect(page.locator('[data-component="command-settings-editor"]')).toHaveCount(4);
  await expect(page.locator('[data-command-editor-dialog]')).toHaveCount(4);
  const duplicates = await page.evaluate(() => {
    const counts = new Map<string, number>();
    for (const element of document.querySelectorAll('[id]')) counts.set(element.id, (counts.get(element.id) ?? 0) + 1);
    return [...counts].filter(([, count]) => count > 1).map(([id]) => id);
  });
  expect(duplicates).toEqual([]);
});

test('edits custom command color and icon in the command settings editor', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=command-settings-editor');
  const editor = page.locator('[data-component="command-settings-editor"][data-load-state="ready"]').first();
  await editor.scrollIntoViewIfNeeded();
  await expect(editor).toBeVisible();
  // The WYSIWYG list groups draggable, selectable rows with no row "…" (HS2-D9JBXT, HS2-8VAEM7).
  await expect(editor.locator('.command-settings-editor__row')).toHaveCount(3);
  await expect(editor.locator('.command-settings-editor__row[draggable="true"]')).toHaveCount(3);
  await expect(editor.locator('[data-command-group] [data-component="list-header"]')).toHaveText([
    'Quality',
    'Release',
  ]);
  await page.screenshot({ path: 'target/visual-captures/hs2-656xj2-command-list.png' });
  // Add group… and the brand Add command… moved to the workspace toolbar (HS2-YKB7HS); providers.spec
  // exercises them in the real app.
  // Details, including the color and icon pickers, live in the Edit command dialog opened from the selection menu.
  const verifyRow = editor.locator('.command-settings-editor__row', { hasText: 'Verify project' });
  // HS2-8VAEM7: right-click selects the row and opens the Commands selection menu.
  await verifyRow.click({ button: 'right' });
  await page.locator('[data-command-settings-menu] [data-action="edit-command-setting"]').click();
  // The id is unique on the page now that each demo editor names its own dialog (HS2-CP5F46).
  const dialog = page.locator('#command-editor-dialog');
  await expect(dialog).toBeVisible();
  const commandHeadingGroup = dialog
    .locator('[data-component="toolbar"]:has(.kui-toolbar-text__description) [data-component="toolbar-control-group"]')
    .first();
  await expect(commandHeadingGroup).toHaveAttribute('data-appearance', 'borderless');
  await expect(commandHeadingGroup.locator('.command-settings-editor__dialog-icon > svg')).toBeVisible();
  const iconInset = () =>
    commandHeadingGroup.evaluate((group) => {
      const outer = group.getBoundingClientRect(),
        inner = group.querySelector('.command-settings-editor__dialog-icon')!.getBoundingClientRect();
      return { left: inner.left - outer.left, right: outer.right - inner.right };
    });
  const wideIconInset = await iconInset();
  expect(Math.abs(wideIconInset.left - wideIconInset.right)).toBeLessThan(1);
  await expect(dialog.getByRole('radiogroup', { name: 'Button color' }).getByRole('radio')).toHaveCount(9);
  // The icon field is the reusable searchable Lucide picker (HS2-5VSNV3), not a fixed radio grid.
  await expect(dialog.locator('[data-component="lucide-icon-picker"]')).toBeVisible();
  // Kerf owns the compact icon radio grid while the picker keeps its 18px icon glyphs (HS2-XA11C3).
  const picker = dialog.locator('[data-component="lucide-icon-picker"]'),
    pickerIcon = picker.locator('[data-choice-value]').first();
  await expect(picker.locator('[data-component="choice-chips"]')).toHaveAttribute('data-presentation', 'icons');
  await expect(pickerIcon.locator('svg')).toHaveCSS('width', '18px');
  await picker.screenshot({ path: 'target/visual-captures/hs2-xa11c3-picker-wide.png' });
  await dialog.getByRole('radio', { name: 'Blue', exact: true }).check();
  await picker.getByRole('radio', { name: 'wand', exact: true }).check();
  await expect(dialog.getByRole('radiogroup', { name: 'Button color' }).locator('input:checked')).toHaveValue(
    '#3b82f6',
  );
  await expect(picker.getByRole('radio', { name: 'wand', exact: true })).toBeChecked();
  const done = page.getByRole('button', { name: 'Done', exact: true });
  await expect(done).toHaveCSS('border-top-color', 'rgba(0, 0, 0, 0)');
  await expect(done).toHaveCSS('height', '40px');
  await page.screenshot({ path: 'target/visual-captures/hs2-656xj2-command-editor-color-icon.png' });
  await page.setViewportSize({ width: 390, height: 844 });
  await picker.getByRole('radio', { name: 'wand', exact: true }).scrollIntoViewIfNeeded();
  await picker.screenshot({ path: 'target/visual-captures/hs2-xa11c3-picker-phone.png' });
  await expect(commandHeadingGroup.locator('.command-settings-editor__dialog-icon > svg')).toBeVisible();
  const phoneIconInset = await iconInset();
  expect(Math.abs(phoneIconInset.left - phoneIconInset.right)).toBeLessThan(1);
  await page.screenshot({ path: 'target/visual-captures/hs2-rxxxph-command-editor-phone.png' });
  await dialog.getByRole('button', { name: 'Done' }).click();
  await expect.poll(() => dialog.evaluate((node) => node.matches(':popover-open'))).toBe(false);
  await expect(dialog).toBeEmpty();
});

test('keeps the Markdown preview focus ring inset so an overflow-hidden editor cannot clip it (HS2-0WD3YK)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1000, height: 800 });
  await page.goto('/ux-demo?component=markdown-editor');
  const preview = page.locator('.markdown-editor__preview');
  await expect(preview).toBeVisible();
  // Keyboard focus so :focus-visible applies, then verify the ring is inset and within the editor's clip box.
  await preview.evaluate((node) => {
    node.focus();
  });
  const geometry = await preview.evaluate((node) => {
    const cs = getComputedStyle(node),
      editor = node.closest('[data-component="editor-frame"]')!,
      er = editor.getBoundingClientRect(),
      r = node.getBoundingClientRect(),
      width = parseFloat(cs.outlineWidth) || 0,
      offset = parseFloat(cs.outlineOffset);
    return {
      focusVisible: node.matches(':focus-visible'),
      offset,
      width,
      frame: { left: er.left, top: er.top, right: er.right, bottom: er.bottom },
      preview: { left: r.left, top: r.top, right: r.right, bottom: r.bottom },
      scroll: node.parentElement?.scrollTop,
      within:
        r.left - (offset + width) >= er.left - 0.5 &&
        r.top - (offset + width) >= er.top - 0.5 &&
        r.right + (offset + width) <= er.right + 0.5 &&
        r.bottom + (offset + width) <= er.bottom + 0.5,
    };
  });
  expect(geometry.focusVisible).toBe(true);
  expect(geometry.offset).toBeLessThan(0);
  expect(geometry.within, JSON.stringify(geometry)).toBe(true);
  await page.locator('[data-component="editor-frame"]').screenshot({
    path: test.info().outputPath('0WD3YK-markdown-preview-focus-inset.png'),
  });
  const lastLine = preview.getByText('for a future keyboard save shortcut.', { exact: false });
  await expect(lastLine).not.toBeInViewport();
  await lastLine.scrollIntoViewIfNeeded();
  await expect(lastLine).toBeInViewport();
});

test('opens the ProjectCloseDialog on its Cancel action, not the running-items scroller (HS2-9YGNMX)', async ({
  page,
}) => {
  for (const width of [1440, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await page.goto('/ux-demo?component=project-close-dialog');
    const dialog = page.locator('[data-dialog-component="project-close-dialog"]');
    await expect(dialog).toHaveJSProperty('open', true);
    await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeFocused();
    const resources = dialog.getByRole('complementary', { name: 'Running Terminals and AI Chats' });
    expect(await resources.evaluate((aside) => aside.matches(':focus-within'))).toBe(false);
  }
});

test('previews a running terminal through the shared TerminalPreview in the ProjectCloseDialog demo (HS2-148B5C)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=project-close-dialog');
  const dialog = page.locator('[data-dialog-component="project-close-dialog"]');
  await expect(dialog).toHaveJSProperty('open', true);
  await dialog.getByRole('button', { name: /Tests/ }).click();
  await expect(dialog.getByRole('button', { name: /Tests/ })).toHaveAttribute('aria-current', 'page');
  const region = dialog.getByRole('region', { name: 'Tests Terminal Preview' }),
    preview = region.locator('[data-component="terminal-preview"]'),
    viewport = preview.locator('[data-component="terminal-viewport"]'),
    fallback = preview.getByText('Connecting to the live terminal…');
  await expect(viewport).toHaveAttribute('data-connection', 'connected');
  await expect(fallback).toBeHidden();
  const geometry = () =>
    region.evaluate((section) => {
      const box = section.getBoundingClientRect(),
        frame = section.querySelector<HTMLElement>('[data-component="terminal-viewport"]')!.parentElement!,
        frameBox = frame.getBoundingClientRect();
      return {
        inset: Math.round(frameBox.left - box.left),
        bottom: Math.round(box.bottom - frameBox.bottom),
        radius: getComputedStyle(frame).borderTopLeftRadius,
        overflow: getComputedStyle(frame).overflow,
        canvas: getComputedStyle(frame.firstElementChild!).width,
      };
    });
  // The dialog tunes the preview's public inset token; the preview owns the frame and 1280px canvas.
  expect(await geometry()).toEqual({ inset: 24, bottom: 24, radius: '6px', overflow: 'hidden', canvas: '1280px' });
  // Until the live terminal attaches, the preview shows its own connecting fallback.
  await viewport.evaluate((node) => {
    node.removeAttribute('data-connection');
  });
  await expect(fallback).toBeVisible();
  await viewport.evaluate((node) => {
    node.setAttribute('data-connection', 'reconnecting');
  });
  await expect(fallback).toBeHidden();
  await page.setViewportSize({ width: 390, height: 844 });
  await expect.poll(async () => (await geometry()).inset).toBe(16);
  // Selecting the chat again swaps the preview back to the embedded conversation.
  await dialog.getByRole('button', { name: /Codex/ }).click();
  await expect(dialog.locator('[data-component="ai-conversation"]')).toBeVisible();
  await expect(preview).toHaveCount(0);
});

test('scales the ProjectCloseDialog TerminalPreview canvas to fit its frame at wide and phone widths (HS2-S7E53Q)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=project-close-dialog');
  const dialog = page.locator('[data-dialog-component="project-close-dialog"]');
  await expect(dialog).toHaveJSProperty('open', true);
  await dialog.getByRole('button', { name: /Tests/ }).click();
  const region = dialog.getByRole('region', { name: 'Tests Terminal Preview' }),
    viewport = region.locator('[data-component="terminal-viewport"]');
  await expect(viewport).toHaveAttribute('data-connection', 'connected');
  const fit = () =>
    viewport.evaluate((node) => {
      const frame = node.parentElement!.getBoundingClientRect(),
        rows = [...node.querySelectorAll<HTMLElement>('.xterm-rows > div')].filter((row) => row.textContent.trim()),
        outside = rows
          .map((row) => row.getBoundingClientRect())
          .filter(
            (box) =>
              box.left < frame.left - 0.5 ||
              box.top < frame.top - 0.5 ||
              box.right > frame.right + 0.5 ||
              box.bottom > frame.bottom + 0.5,
          ).length,
        screen = node.querySelector('.xterm-screen')!.getBoundingClientRect();
      return {
        scale: Number(node.dataset.previewScale),
        transform: getComputedStyle(node).transform,
        rows: rows.length,
        outside,
        screenInside: screen.right <= frame.right + 0.5 && screen.bottom <= frame.bottom + 0.5,
      };
    });
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
    await expect
      .poll(async () => {
        const result = await fit();
        return result.rows > 0 && result.outside === 0 && result.screenInside;
      }, `every preview line fits inside the frame at ${width}px`)
      .toBe(true);
    const result = await fit();
    // The canvas takes the dashboard tile's preview scale: shrunk to the frame, never enlarged.
    expect(result.scale).toBeGreaterThan(0);
    expect(result.scale).toBeLessThanOrEqual(1);
    expect(result.transform).not.toBe('none');
    await region.screenshot({
      path: test.info().outputPath(`s7e53q-close-preview-${width}.png`),
    });
  }
});

test('renders the ProjectCloseDialog TerminalPreview at a legible glyph size at wide and phone widths (HS2-XHBDRV)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=project-close-dialog');
  const dialog = page.locator('[data-dialog-component="project-close-dialog"]');
  await expect(dialog).toHaveJSProperty('open', true);
  await dialog.getByRole('button', { name: /Tests/ }).click();
  const region = dialog.getByRole('region', { name: 'Tests Terminal Preview' }),
    viewport = region.locator('[data-component="terminal-viewport"]');
  await expect(viewport).toHaveAttribute('data-connection', 'connected');
  // Wait on deterministic render signals before measuring (HS2-5114VH): under full-suite load xterm can
  // connect before it writes its first text row or before the scaled-preview transform is applied.
  await expect(viewport).toHaveAttribute('data-preview-scale', /^\d/);
  await expect(viewport.locator('.xterm-rows > div').filter({ hasText: /\S/ }).first()).toBeVisible();
  const glyphs = () =>
    viewport.evaluate((node) => {
      const frame = node.parentElement!.getBoundingClientRect(),
        screenNode = node.querySelector('.xterm-screen'),
        row = [...node.querySelectorAll<HTMLElement>('.xterm-rows > div')].find((item) => item.textContent.trim());
      // Not rendered yet (for example while a resize re-renders the grid): report a not-ready result the
      // poll below retries instead of throwing out of the evaluate.
      if (!screenNode || !row) return { gridSize: node.dataset.gridSize, rowHeight: 0, fill: 0, inside: false };
      const screen = screenNode.getBoundingClientRect();
      return {
        gridSize: node.dataset.gridSize,
        // The rendered (post-transform) height of one terminal row: the on-screen glyph size.
        rowHeight: row.getBoundingClientRect().height,
        // How much of the frame the scaled grid fills along its bound axis.
        fill: Math.max(screen.width / frame.width, screen.height / frame.height),
        inside: screen.right <= frame.right + 0.5 && screen.bottom <= frame.bottom + 0.5,
      };
    });
  // A phone-width frame is about a quarter of the 1280px canvas; the 80x24 grid at the dashboard font
  // must still render rows of about 7px instead of the 177-column fit's 3px glyphs.
  for (const [width, minimumRow] of [
    [1280, 12],
    [390, 6],
  ] as const) {
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
    await expect
      .poll(async () => {
        const result = await glyphs();
        return result.inside && result.rowHeight >= minimumRow;
      }, `the preview renders legible rows inside the frame at ${width}px`)
      .toBe(true);
    const result = await glyphs();
    expect(result.gridSize).toBe('80x24');
    // The grid fills the frame along its bound axis instead of a corner of the canvas.
    expect(result.fill).toBeGreaterThan(0.95);
    if (width === 390) {
      // The phone frame takes a canvas-like aspect, so the grid is width-bound and its rows grow from
      // about 6.7px to about 8px; the consequences and actions still fit without scrolling (HS2-28EVHV).
      const measurePhone = () =>
        viewport.evaluate((node) => {
          const frame = node.parentElement!.getBoundingClientRect(),
            screen = node.querySelector('.xterm-screen')!.getBoundingClientRect(),
            host = node.closest('[data-dialog-component="project-close-dialog"]')!,
            body = host.querySelector<HTMLElement>(':scope > .kui-dialog-surface__body')!;
          return {
            aspect: frame.width / frame.height,
            gridAspect: Number(node.closest<HTMLElement>('[data-component="terminal-preview"]')!.dataset.gridAspect),
            widthFill: screen.width / frame.width,
            heightFill: screen.height / frame.height,
            bodyOverflow: body.scrollHeight - body.clientHeight,
            panelBottom: host.getBoundingClientRect().bottom,
          };
        });
      // Under full-suite load the preview publishes `data-grid-aspect` and the frame adopts it a few frames
      // after the rows become legible (HS2-ENDRZ8): wait until the aspect is published and the frame has
      // settled onto it before asserting, instead of reading a not-yet-published NaN.
      await expect
        .poll(async () => {
          const settled = await measurePhone();
          return Number.isFinite(settled.gridAspect) && Math.abs(settled.aspect - settled.gridAspect) < 0.005;
        }, 'the phone frame settles onto the published grid aspect')
        .toBe(true);
      const phone = await measurePhone();
      // The frame then takes the mirrored grid's own published aspect, so the grid fills it on both
      // axes instead of staying slightly height-bound inside 5:3 (HS2-RBS46R).
      expect(phone.gridAspect).toBeGreaterThan(1.5);
      expect(phone.gridAspect).toBeLessThan(5 / 3);
      expect(phone.aspect).toBeCloseTo(phone.gridAspect, 2);
      expect(phone.widthFill).toBeGreaterThan(0.98);
      expect(phone.heightFill).toBeGreaterThan(0.98);
      expect(result.rowHeight).toBeGreaterThan(7.5);
      expect(phone.bodyOverflow).toBeLessThanOrEqual(1);
      expect(phone.panelBottom).toBeLessThanOrEqual(844);
      await expect(dialog.locator('[data-project-close-consequences]')).toBeInViewport({ ratio: 1 });
      await expect(dialog.getByRole('button', { name: 'Stop & Close' })).toBeInViewport({ ratio: 1 });
    }
    await region.screenshot({ path: test.info().outputPath(`xhbdrv-close-preview-${width}.png`) });
  }
});

test('renders the ProjectCloseDialog and ConversationExportDialog demos (HS2-QKKS05)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=project-close-dialog');
  const projectClose = page.locator('[data-dialog-component="project-close-dialog"]');
  await expect(projectClose).toHaveJSProperty('open', true);
  await expect(projectClose).toHaveAttribute('data-has-resources', 'true');
  await expect(projectClose.locator('.project-close-dialog__resources > [data-component="list"]')).toHaveCSS(
    'overflow',
    'auto',
  );
  // The selected AI-chat resource renders its embedded conversation preview.
  await expect(projectClose.locator('[data-component="ai-conversation"]')).toBeVisible();
  // The embedded presentation fills the chat preview by itself; the dialog does not size it (HS2-29Q3XG).
  const chatFill = await projectClose.locator('.project-close-dialog__chat').evaluate((node) => ({
    section: node.getBoundingClientRect().height,
    chat: node.querySelector('[data-component="ai-conversation"]')!.getBoundingClientRect().height,
  }));
  expect(chatFill.section).toBeGreaterThan(0);
  expect(chatFill.chat).toBeCloseTo(chatFill.section, 0);
  await expect(projectClose).toContainText('Kerf');
  await projectClose.evaluate((node) =>
    Promise.all(node.getAnimations({ subtree: true }).map((animation) => animation.finished.catch(() => undefined))),
  );
  await expect(
    projectClose.locator('[data-component="state-banner"]:not(.ai-conversation__saved-notice *)'),
  ).toHaveAttribute('data-tone', 'warning');
  await expect(projectClose.locator('.kui-dialog-surface__footer > [data-component="row"]')).toHaveAttribute(
    'data-wrap',
    'true',
  );
  await page.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-project-close-wide.png', fullPage: true });
  await page.screenshot({ path: 'target/visual-captures/hs2-qkks05-project-close-dialog.png', fullPage: true });
  await page.setViewportSize({ width: 390, height: 844 });
  await expect
    .poll(() =>
      projectClose.evaluate((node) => {
        const surface = node.getBoundingClientRect();
        return surface.left >= 0 && surface.top >= 0 && surface.right <= innerWidth && surface.bottom <= innerHeight;
      }),
    )
    .toBe(true);
  await page.screenshot({ path: 'target/visual-captures/hs2-4y6sm9-project-close-narrow.png', fullPage: true });
  for (const [width, gutter] of [
    [672, 8],
    [673, 16],
  ]) {
    await page.setViewportSize({ width: defined(width), height: 844 });
    await expect
      .poll(() => projectClose.evaluate((node) => node.getBoundingClientRect().left))
      .toBeCloseTo(defined(gutter), 0);
  }
  await page.setViewportSize({ width: 1280, height: 900 });

  await page.goto('/ux-demo?component=conversation-export-dialog');
  const exportDialog = page.locator('[data-dialog-component="conversation-export-dialog"]');
  await expect(exportDialog).toHaveJSProperty('open', true);
  // Fixture opens on step 2 (destination + format + bundle options).
  await expect(exportDialog).toHaveAttribute('data-step', '2');
  await expect(exportDialog).toContainText('Bundle contents');
  await waitForSettledMotion(page);
  await page.screenshot({ path: 'target/visual-captures/hs2-qkks05-conversation-export-dialog.png', fullPage: true });
});

test('renders the CommandRunDialog demo opened in a DialogSurface (HS2-Z0CTHN)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=command-run-dialog');
  const dialog = page.locator('[data-dialog-component="command-run-dialog"]');
  // Kerf DialogSurface is the native modal dialog itself, open while mounted (HS2-Z7C27E, Kerf beta.106).
  await expect(dialog).toHaveJSProperty('tagName', 'DIALOG');
  await expect(dialog).toHaveJSProperty('open', true);
  await expect(dialog).toHaveAttribute('data-component', 'dialog-surface');
  expect(await dialog.evaluate((node) => node.matches(':modal'))).toBe(true);
  await expect(dialog).toContainText('Run checks');
  await expect(dialog).toContainText('completed');
  await expect(dialog).toContainText('Exit 0');
  await expect(dialog.locator('[aria-label="Command output"]')).toContainText('All checks passed in 4.2s');
  // stderr lines carry the 'error: ' prefix in the output presentation.
  await expect(dialog.locator('[aria-label="Command output"]')).toContainText('error: note: 2 files skipped');
  await expect(dialog.getByRole('button', { name: 'Close' })).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/claude/hs2-z0cthn-command-run-dialog.png', fullPage: true });
});

test('swaps the CommandRunDialog demo between run output and stop confirmation (HS2-CWWX7S)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=command-run-dialog');
    const output = page.locator('[data-dialog-component="command-run-dialog"]'),
      stop = page.locator('[data-dialog-component="command-cancellation-dialog"]'),
      event = page.locator('[data-demo-event]'),
      presentation = page.locator('[data-settings="command-run-dialog"] [name="presentation"]');
    await expect(output).toHaveJSProperty('open', true);
    await expect(stop).toHaveCount(0);

    // Close is wired to the demo's dismiss stand-in; the modal must close before the settings are reachable.
    await output.getByRole('button', { name: 'Close' }).click();
    await expect(output).toHaveCount(0);
    await expect(event).toHaveText('Closed Run checks output');
    await page.locator('[data-action="toggle-settings"]').first().click();
    await expect(presentation).toHaveJSProperty('value', 'output');

    // Swapping the presentation mounts the open modal DialogSurface with the stop confirmation.
    await presentation.evaluate((control: HTMLElement & { value: string }) => {
      control.value = 'stop';
      control.dispatchEvent(new Event('change', { bubbles: true }));
    });
    await expect(stop).toHaveJSProperty('open', true);
    await expect(stop).toBeVisible();
    await expect(output).toHaveCount(0);
    await expect(stop.getByRole('heading', { name: 'Stop Run checks?' })).toBeVisible();
    await expect(stop.getByRole('button', { name: 'Keep Running' })).toBeVisible();
    await expect(stop.locator('[data-action="confirm-stop-command"]')).toHaveAttribute('data-run-id', 'run-43');
    const box = await stop.boundingBox();
    expect(box!.x).toBeGreaterThanOrEqual(0);
    expect(box!.x + box!.width).toBeLessThanOrEqual(width);
    await page.screenshot({ path: `target/visual-captures/claude/hs2-cwwx7s-stop-confirmation-${width}.png` });

    await stop.getByRole('button', { name: 'Keep Running' }).click();
    await expect(stop).toHaveCount(0);
    await expect(event).toHaveText('Kept Run checks running');
    // With settings open at phone width the stage is a sliver beside the inspector; reopen by keyboard.
    await page.locator('[data-action="open-command-run-dialog-demo"]').focus();
    await page.keyboard.press('Enter');
    await expect(stop).toHaveJSProperty('open', true);
    await stop.getByRole('button', { name: 'Stop Command' }).click();
    await expect(stop).toHaveCount(0);
    await expect(event).toHaveText('Stop requested for run-43');
    await expect(presentation).toHaveJSProperty('value', 'stop');

    // Reset restores the run-output presentation in both the dialog and the live control, then edits again.
    await setDemoSettingsOpen(page, true);
    await page.locator('[data-settings="command-run-dialog"] [data-action="reset-settings"]').click();
    await expect(output).toHaveJSProperty('open', true);
    await expect(output).toContainText('All checks passed in 4.2s');
    await expect(presentation).toHaveJSProperty('value', 'output');
    // Escape would first dismiss the phone-width settings overlay, so close it before dismissing the dialog.
    await setDemoSettingsOpen(page, false);
    await page.keyboard.press('Escape');
    await expect(output).toHaveCount(0);
    await setDemoSettingsOpen(page, true);
    await presentation.evaluate((control: HTMLElement & { value: string }) => {
      control.value = 'stop';
      control.dispatchEvent(new Event('change', { bubbles: true }));
    });
    await expect(stop).toHaveJSProperty('open', true);
  }
});

for (const theme of ['light', 'dark'] as const) {
  test(`uses native AI toolbar actions in dialog and embedded views in ${theme} (HS2-WXVAF3)`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: theme });
    await page.addInitScript((value) => {
      localStorage.setItem('hotsheet.ux-demo.display', JSON.stringify({ theme: value }));
    }, theme);
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto('/ux-demo?component=ai-conversation');
    const host = page.locator('[data-component="ai-conversation"], [data-dialog-component="ai-conversation"]');
    let save = host.getByRole('button', { name: 'Save Conversation' }),
      stop = host.getByRole('button', { name: 'Stop Codex' });
    await expect(page.locator('dialog[data-dialog-component="ai-conversation"]')).toBeVisible();
    await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
    await expect(save).toHaveJSProperty('tagName', 'BUTTON');
    await expect(save).toBeDisabled();
    await expect(stop).toHaveJSProperty('tagName', 'BUTTON');
    await stop.focus();
    await expect(stop).toBeFocused();
    await expect(stop).toHaveCSS('outline-style', 'solid');
    await page
      .locator('dialog[data-dialog-component="ai-conversation"]')
      .screenshot({ path: `target/visual-captures/hs2-wxvaf3-dialog-${theme}-wide.png` });
    await page.setViewportSize({ width: 390, height: 850 });
    await page
      .locator('dialog[data-dialog-component="ai-conversation"]')
      .screenshot({ path: `target/visual-captures/hs2-wxvaf3-dialog-${theme}-narrow.png` });
    await page.setViewportSize({ width: 1280, height: 900 });
    await stop.press('Space');
    await expect(stop).toHaveCount(0);
    await expect(host).toContainText('Stopped before the suite completed.');
    await expect(save).toBeEnabled();
    await save.focus();
    await save.press('Enter');
    await page.keyboard.press('Escape');
    await expect(page.locator('.ai-conversation-demo > [data-demo-event]')).toContainText(
      'Prepared 1 conversation export.',
    );
    await page.locator('[data-action="toggle-settings"]').first().click();
    const settings = page.locator('[data-settings="ai-conversation"]');
    await settings.locator('[name="presentation"]').evaluate((node: HTMLElement & { value: string }) => {
      node.value = 'embedded';
      node.dispatchEvent(new Event('change', { bubbles: true }));
    });
    await expect(host).toHaveAttribute('data-presentation', 'embedded');
    // Embedded, the conversation has no title bar; its Save and Stop render in the drawer tab toolbar,
    // which the demo composes above it (HS2-DMH8MX, HS2-59F7WK).
    await expect(host.getByRole('button', { name: 'Save Conversation' })).toHaveCount(0);
    const demo = page.locator('.ai-conversation-demo');
    save = demo.getByRole('button', { name: 'Save Conversation' });
    stop = demo.getByRole('button', { name: 'Stop Codex' });
    await settings.locator('[name="scenario"]').evaluate((node: HTMLElement & { value: string }) => {
      node.value = 'streaming';
      node.dispatchEvent(new Event('change', { bubbles: true }));
    });
    await setDemoSettingsOpen(page, false);
    await demo.screenshot({ path: `target/visual-captures/hs2-wxvaf3-embedded-${theme}-wide.png` });
    await page.setViewportSize({ width: 390, height: 850 });
    await expect(save).toBeDisabled();
    await expect(stop).toBeVisible();
    await expect(stop).toHaveJSProperty('tagName', 'BUTTON');
    await expect
      .poll(async () => {
        const box = await stop.boundingBox();
        return box ? box.x >= 0 && box.x + box.width <= 390 : false;
      })
      .toBe(true);
    await demo.screenshot({ path: `target/visual-captures/hs2-wxvaf3-embedded-${theme}-narrow.png` });
    await stop.click();
    await expect(save).toBeEnabled();
    await save.click();
    await expect(page.locator('.ai-conversation-demo > [data-demo-event]')).toContainText(
      'Prepared 2 conversation exports.',
    );
  });
}

test('exposes the short drawer chat variant of the embedded conversation (HS2-SZZGC6)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=ai-conversation');
  await setDemoSettingsOpen(page, true);
  const settings = page.locator('[data-settings="ai-conversation"]'),
    host = page.locator('[data-component="ai-conversation"], [data-dialog-component="ai-conversation"]'),
    line = host.locator('.ai-conversation__turn-progress'),
    choose = (name: string, value: string) =>
      settings.locator(`[name="${name}"]`).evaluate((node: HTMLElement & { value: string }, next) => {
        node.value = next;
        node.dispatchEvent(new Event('change', { bubbles: true }));
      }, value);
  await choose('presentation', 'embedded');
  await choose('scenario', 'stuck');
  await expect(line).toHaveAttribute('data-state', 'stuck');
  await expect(line).not.toHaveAttribute('data-density', 'compact');
  await expect(line).toContainText('may be stuck');
  await expect(settings.locator('[name="chat-height"]')).toHaveJSProperty('value', 'full');
  await choose('chat-height', 'short');
  await expect(line).toHaveAttribute('data-density', 'compact');
  await expect(line).toContainText('May be stuck · no activity for 6m');
  await expect(host.locator('.ai-conversation__selection')).toHaveCount(0);
  await setDemoSettingsOpen(page, false);
  await page
    .locator('.ai-conversation-demo')
    .screenshot({ path: 'target/visual-captures/hs2-szzgc6-demo-short-1280.png' });
  await setDemoSettingsOpen(page, true);
  await choose('chat-height', 'full');
  await expect(line).not.toHaveAttribute('data-density', 'compact');
  // Reset restores the tall chat with the rest of the canonical settings.
  await choose('chat-height', 'short');
  await settings.locator('[data-action="reset-settings"]').click();
  await expect(page.locator('dialog[data-dialog-component="ai-conversation"]')).toHaveCount(1);
  await choose('presentation', 'embedded');
  await expect(settings.locator('[name="chat-height"]')).toHaveJSProperty('value', 'full');
});

test('keeps equal notification card gaps across pending and history groups (HS2-D38KZF)', async ({ page }) => {
  await page.goto('/ux-demo?component=notification-center');
  const center = page.locator('[data-component="notification-center"]'),
    cards = center.locator('[data-component="permission-request-card"]');
  for (const width of [1280, 560]) {
    await page.setViewportSize({ width, height: 1200 });
    await expect(cards).toHaveCount(3);
    const geometry = await cards.evaluateAll((nodes) =>
      nodes.map((node) => {
        const rect = node.getBoundingClientRect();
        return { top: rect.top, bottom: rect.bottom };
      }),
    );
    expect(defined(geometry[1]).top - defined(geometry[0]).bottom).toBeCloseTo(12, 1);
    expect(defined(geometry[2]).top - defined(geometry[1]).bottom).toBeCloseTo(12, 1);
    await expect(center.locator(':scope > [data-component="list"]')).toHaveCSS('gap', '12px');
    await center.screenshot({
      path: `target/visual-captures/hs2-d38kzf-notification-spacing-${width}.png`,
      animations: 'disabled',
    });
  }
});

test('catalogs the TerminalKeyBar rows, sticky modifiers, and sent bytes (HS2-CKS78M)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=terminal-key-bar');
  const demo = page.locator('[data-catalog-example-stack]'),
    bars = demo.locator('[data-component="terminal-key-bar"]'),
    keys = bars.nth(0),
    output = demo.locator('[data-key-bar-demo-output]');
  await expect(bars).toHaveCount(2);
  await expect(keys).toHaveAttribute('data-function-row', 'false');
  await expect(bars.nth(1)).toHaveAttribute('data-function-row', 'true');
  await expect(bars.nth(1).getByRole('button', { name: 'Alt (locked)' })).toHaveAttribute('aria-pressed', 'true');
  for (const name of ['Escape', 'Tab', 'Ctrl', 'Alt', 'Up arrow', 'More Terminal Keys'])
    await expect(keys.getByRole('button', { name, exact: true })).toBeVisible();
  await expect(keys.getByRole('button', { name: 'Shift' })).toHaveCount(0);
  const ctrl = keys.getByRole('button', { name: /^Ctrl/ });
  await ctrl.click();
  await expect(ctrl).toHaveAttribute('data-state', 'once');
  await keys.getByRole('button', { name: 'Right arrow' }).click();
  await expect(output).toHaveText('ArrowRight → \\u001b[1;5C');
  await expect(ctrl).toHaveAttribute('data-state', 'off');
  await keys.getByRole('button', { name: 'More Terminal Keys' }).click();
  await expect(keys).toHaveAttribute('data-function-row', 'true');
  await keys.getByRole('button', { name: 'F12', exact: true }).click();
  await expect(output).toHaveText('F12 → \\u001b[24~');
  await expect(keys.getByRole('button', { name: 'Escape' })).toHaveCSS('cursor', 'pointer');
  await demo.screenshot({ path: test.info().outputPath('hs2-cks78m-demo.png') });
  // HS2-FRB545: the extra row's clipboard group reports what production does.
  await keys.getByRole('button', { name: 'Paste' }).click();
  await expect(output).toHaveText('Paste → sends the clipboard to the terminal');
  await keys.getByRole('button', { name: 'Copy Terminal Text' }).click();
  await expect(output).toHaveText('Copy → opens the terminal Copy sheet');
});

test('catalogs the touch-first desktop Copy and Paste variants (HS2-5DHHPV)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=terminal-drawer');
  const touchDrawer = page.getByRole('region', { name: 'Touch-First Desktop' }),
    rail = touchDrawer.locator('.terminal-drawer__rail');
  await expect(rail.getByRole('button', { name: 'Copy Terminal Text' })).toBeVisible();
  await expect(rail.getByRole('button', { name: 'Paste', exact: true })).toBeVisible();
  await expect(rail.getByRole('button', { name: 'Hide Terminal Drawer' })).toBeVisible();
  // The ordinary drawer variant keeps its single Hide action.
  await expect(
    page
      .getByRole('region', { name: 'Interactive', exact: true })
      .locator('.terminal-drawer__rail')
      .getByRole('button', { name: 'Copy Terminal Text' }),
  ).toHaveCount(0);
  await touchDrawer.screenshot({ path: test.info().outputPath('hs2-5dhhpv-drawer-demo.png') });
  await page.goto('/ux-demo?component=fixed-aspect-terminal-card');
  const tablet = page.getByRole('region', { name: 'Magnified, Touch-First Desktop' });
  await expect(tablet.getByRole('button', { name: 'Copy Terminal Text' })).toBeVisible();
  await expect(tablet.getByRole('button', { name: 'Paste', exact: true })).toBeVisible();
  await expect(tablet.getByRole('button', { name: 'Open Development in Project Terminal Drawer' })).toBeVisible();
});

test('catalogs the long-press terminal edit menu and its actions (HS2-KKP8YJ)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=terminal-edit-menu');
    const demo = page.getByRole('region', { name: 'Interactive', exact: true }),
      output = demo.locator('[data-edit-menu-demo-output]'),
      menu = page.locator('[data-context-menu="terminal-edit"]');
    await expect(output).toHaveText('Open the menu, then choose an action.');
    await demo.getByRole('button', { name: 'Long-Press Here' }).click();
    const copy = menu.getByRole('menuitem', { name: 'Copy Text…' });
    await expect(copy).toBeVisible();
    await expect(copy.locator('[data-lucide="text-select"]')).toHaveCount(1);
    await expect(menu.getByRole('menuitem', { name: 'Paste' }).locator('[data-lucide="clipboard-paste"]')).toHaveCount(
      1,
    );
    await expect(menu.getByRole('menuitem')).toHaveText(['Copy Text…', 'Paste']);
    await expect(copy).toHaveCSS('cursor', 'pointer');
    await waitForSettledMotion(page);
    await page.screenshot({ path: test.info().outputPath(`hs2-kkp8yj-demo-${width}.png`) });
    await copy.click();
    await expect(output).toHaveText('Copy Text… → opens the terminal Copy sheet');
    await expect(menu).toHaveCount(0);
    // Reopen after an action, then choose the other item.
    await demo.getByRole('button', { name: 'Long-Press Here' }).click();
    await menu.getByRole('menuitem', { name: 'Paste' }).click();
    await expect(output).toHaveText('Paste → sends the clipboard to the terminal');
    await expect(menu).toHaveCount(0);
    // Escape dismisses without acting.
    await demo.getByRole('button', { name: 'Long-Press Here' }).click();
    await expect(copy).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(menu).toHaveCount(0);
    await expect(output).toHaveText('Paste → sends the clipboard to the terminal');
    // After a long-press selected a word, the menu leads with Copy (HS2-EYR96N).
    await demo.getByRole('button', { name: 'Long-Press a Word' }).click();
    const copySelection = menu.getByRole('menuitem', { name: 'Copy', exact: true });
    await expect(menu.getByRole('menuitem')).toHaveText(['Copy', 'Copy Text…', 'Paste']);
    await expect(copySelection.locator('[data-lucide="copy"]')).toHaveCount(1);
    await waitForSettledMotion(page);
    await page.screenshot({ path: test.info().outputPath(`hs2-eyr96n-demo-${width}.png`) });
    await copySelection.click();
    await expect(output).toHaveText('Copy → copies the selected terminal text');
    await expect(menu).toHaveCount(0);
    // Reset back to the plain menu: Copy is gone again.
    await demo.getByRole('button', { name: 'Long-Press Here' }).click();
    await expect(menu.getByRole('menuitem')).toHaveText(['Copy Text…', 'Paste']);
    await page.keyboard.press('Escape');
  }
});

test('catalogs the terminal Copy and Paste sheets with every variant (HS2-FRB545)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=terminal-copy-dialog');
    const copyDemo = page.getByRole('region', { name: 'Interactive', exact: true }),
      copySheet = copyDemo.locator('[data-dialog-component="terminal-copy-dialog"]'),
      output = copyDemo.locator('[data-clipboard-demo-output]'),
      field = copySheet.getByRole('textbox', { name: 'Terminal text' });
    await copyDemo.getByRole('button', { name: 'Open Copy Sheet' }).click();
    await expect(copySheet).toHaveJSProperty('open', true);
    await expect(field).toHaveJSProperty('readOnly', true);
    await expect(field).toHaveValue(/All 1504 tests passed\./);
    await waitForSettledMotion(page);
    await page.screenshot({ path: test.info().outputPath(`hs2-frb545-copy-demo-${width}.png`) });
    await field.evaluate((node: HTMLTextAreaElement) => {
      node.setSelectionRange(0, 'line 1'.length);
    });
    await copySheet.getByRole('button', { name: 'Copy', exact: true }).click();
    await expect(copySheet).toHaveJSProperty('open', false);
    await expect(output).toHaveText('Copied selection (1 line)');
    await copyDemo.getByRole('button', { name: 'Open Copy Sheet' }).click();
    await copySheet.getByRole('button', { name: 'Copy', exact: true }).click();
    await expect(output).toHaveText('Copied terminal text (43 lines)');

    await page.goto('/ux-demo?component=terminal-paste-dialog');
    const pasteDemo = page.getByRole('region', { name: 'Interactive', exact: true }),
      pasteSheet = pasteDemo.locator('[data-dialog-component="terminal-paste-dialog"]'),
      pasteOutput = pasteDemo.locator('[data-clipboard-demo-output]'),
      pasteField = pasteSheet.getByRole('textbox', { name: 'Text to paste' });
    await pasteDemo.getByRole('button', { name: 'Clipboard Denied' }).click();
    await expect(pasteSheet).toContainText('Clipboard access was not allowed.');
    await pasteField.fill('ls\npwd');
    await waitForSettledMotion(page);
    await page.screenshot({ path: test.info().outputPath(`hs2-frb545-paste-demo-${width}.png`) });
    await pasteSheet.getByRole('button', { name: 'Paste', exact: true }).click();
    await expect(pasteSheet).toHaveJSProperty('open', false);
    await expect(pasteOutput).toHaveText('Pasted → ls\\rpwd');
    await pasteDemo.getByRole('button', { name: 'Clipboard Unavailable' }).click();
    await expect(pasteSheet).toContainText('This browser does not let Hot Sheet read the clipboard.');
    await expect(pasteField).toHaveValue('');
    await pasteSheet.getByRole('button', { name: 'Cancel' }).click();
    await expect(pasteSheet).toHaveJSProperty('open', false);
  }
});

test('renders project-owned ticket sources and machine-wide accounts at wide and phone widths (HS2-SM9PM8)', async ({
  page,
}) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=ticket-sources-settings');
    const sources = page.locator('[data-component="ticket-sources-settings"]').first();
    await expect(sources.locator('kui-select[name="project-default-source"]')).toHaveJSProperty('value', 'github-main');
    // Colors are edited in each source's dialog; the settings list shows the chosen marks.
    await expect(sources.locator('input[name="project-source-color"]')).toHaveCount(0);
    await expect(sources.locator('[data-component="ticket-source-icon"]')).toHaveCount(3);
    const gitSourceCopy = sources.locator(
      '[data-source-row][data-source-provider="git"] .ticket-provider-settings__connection-copy',
    );
    expect((await gitSourceCopy.boundingBox())!.width).toBeGreaterThan(100);
    await expect(sources).toContainText('Some ticket sources look alike.');
    await expect(sources.locator('[data-component="ticket-source-icon"][data-provider="github"]').first()).toHaveCSS(
      'color',
      'rgb(59, 130, 246)',
    );
    // HS2-PWVG2Q: rows have no remove action of their own; the selection menu offers it.
    await expect(sources.locator('[data-action="remove-project-source"]')).toHaveCount(0);
    await expect(sources).toContainText('Also used by marketing-site');
    // Never another project's sources to attach.
    await expect(sources.locator('[data-action="attach-project-source"]')).toHaveCount(0);
    await expect(sources.locator('[data-state="disabled"]')).toHaveText('Disabled');
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
    await page.screenshot({ path: test.info().outputPath(`project-sources-${width}.png`), fullPage: true });
    await page.goto('/ux-demo?component=accounts-settings');
    const accounts = page.locator('[data-component="accounts-settings"]').first();
    await expect(accounts.locator('[data-account-id="github-app-01demo"]')).toContainText(
      'small-tale/hotsheet-docs · Used by hotsheet2, marketing-site',
    );
    await expect(accounts.locator('[data-account-id="jira-token"]')).toContainText('dev@acme.test');
    // Only the unused sign-in can be signed out, and its control fits the card.
    const signOut = accounts.locator('[data-account-id="github-app-01unused"] [data-action="sign-out-account"]');
    await expect(signOut).toBeVisible();
    await expect(accounts.locator('[data-action="sign-out-account"]')).toHaveCount(1);
    const card = (await accounts.locator('[data-account-id="github-app-01unused"]').boundingBox())!,
      button = (await signOut.boundingBox())!;
    expect(button.x + button.width).toBeLessThanOrEqual(card.x + card.width);
    expect(await signOut.evaluate((node) => getComputedStyle(node).cursor)).toBe('pointer');
    await expect(page.locator('[data-component="accounts-settings"]').nth(1)).toContainText('No accounts yet.');
    // The load-error alert keeps the danger color; only footnotes are quiet (HS2-JCPM76).
    const errored = page.locator('[data-component="accounts-settings"]').nth(1),
      alertColor = await errored.getByRole('alert').evaluate((node) => getComputedStyle(node).color),
      footnoteColor = await errored
        .locator('.ticket-provider-settings__footnote')
        .evaluate((node) => getComputedStyle(node).color),
      dangerColor = await errored.evaluate((node) => {
        const probe = document.createElement('span');
        probe.style.color = 'var(--wa-color-danger-on-quiet)';
        node.append(probe);
        const color = getComputedStyle(probe).color;
        probe.remove();
        return color;
      });
    expect(alertColor).toBe(dangerColor);
    expect(alertColor).not.toBe(footnoteColor);
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
    await page.screenshot({ path: test.info().outputPath(`accounts-${width}.png`), fullPage: true });
  }
});

test('shows the source mark after the type on cards and beside the inspector number (HS2-068Q55)', async ({ page }) => {
  await page.goto('/ux-demo?component=ticket-row');
  const row = page.locator(PRIMARY_DEMO_ROW);
  await expect(row.locator('[data-component="ticket-source-icon"]')).toHaveAttribute('data-provider', 'github');
  await expect(row.locator('[data-component="ticket-source-icon"]')).toHaveCSS('color', 'rgb(59, 130, 246)');
  await page.locator('[data-action="toggle-settings"]').first().click();
  const multipleSources = page
    .locator('[data-settings="ticket-list-row"] .kui-checkbox__row')
    .filter({ has: page.locator('input[name="show-source-icon"]') });
  await multipleSources.click();
  await expect(page.locator('input[name="show-source-icon"]')).not.toBeChecked();
  await expect(row.locator('[data-component="ticket-source-icon"]')).toHaveCount(0);
  await expect(row.locator('.ticket-list-row__identifier .ticket-list-row__category')).toBeVisible();
  await multipleSources.click();
  await expect(page.locator('input[name="show-source-icon"]')).toBeChecked();
  await expect(row.locator('[data-component="ticket-source-icon"]')).toBeVisible();
  await page.setViewportSize({ width: 390, height: 844 });
  await setDemoSettingsOpen(page, false);
  await expect(row.locator('[data-component="ticket-source-icon"]')).toBeVisible();
  await row.screenshot({ path: 'target/visual-captures/hs2-myw20v-multiple-list-phone.png' });
  await page.goto('/ux-demo?component=ticket-inspector');
  const inspector = page.locator('[data-component="ticket-inspector"]');
  await expect(inspector.locator('[data-source-identity] [data-component="ticket-source-icon"]')).toHaveAttribute(
    'data-provider',
    'git',
  );
});

test('sidebar component demos render at the 272px production rail width (HS2-5K0VN4, KF-DH5MH8)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    for (const component of [
      'project-summary',
      'repository-summary',
      'view-navigation',
      'command-navigation',
      'settings-navigation',
      'notification-navigation',
      'drive-control',
      'drive-options-menu',
      'terminal-operations-sidebar',
    ]) {
      await page.goto(`/ux-demo?component=${component}`);
      const frames = page.locator('[data-width="sidebar"]');
      await expect(frames.first()).toBeVisible();
      for (const box of await frames.evaluateAll((nodes) =>
        nodes.map((node) => ({
          width: node.getBoundingClientRect().width,
          overflow: node.scrollWidth > node.clientWidth + 1,
        })),
      ))
        expect(box, component).toEqual({ width: 272, overflow: false });
    }
  }
});

test('a selected repository file row keeps its selected tint while hovered (HS2-PG85W9, KF-Z737D0)', async ({
  page,
}) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=repository-status-popover');
    const files = page.locator('.kui-list-action-row[data-item-id]');
    if (!(await files.first().isVisible())) await page.getByText('Staged', { exact: true }).first().click();
    await files.first().locator('.kui-list-action-row__primary').click();
    await page.mouse.move(0, 0);
    const selected = page.locator(
      '.kui-list-action-row[data-pressed="true"], .kui-list-action-row[data-selected="true"]',
    );
    await expect(selected).toHaveCount(1);
    const tint = () => selected.evaluate((row) => getComputedStyle(row).backgroundColor);
    const rest = await tint();
    expect(rest).not.toBe('rgba(0, 0, 0, 0)');
    await selected.locator('.kui-list-action-row__primary').hover();
    await expect.poll(tint).toBe(rest);
  }
});

test('git and external source rows share one leading-icon edge in the shared settings list (HS2-MWSKFQ, HS2-PWVG2Q)', async ({
  page,
}) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 1000 });
    await page.goto('/ux-demo?component=ticket-sources-settings');
    // HS2-PWVG2Q: every source row is the same selectable ListItem in the shared settings list, whose
    // grouped Kerf List owns the card, separators and row inset (HS2-MM4VN2), so the git and external
    // rows' icons sit on one edge inside the card and no app CSS sizes the rows.
    const card = page.locator('[data-ticket-source-list]').first();
    await expect(card.locator('.kui-list-item__icon')).toHaveCount(3);
    await expect(card.locator('.kui-list-action-row__icon')).toHaveCount(0);
    const frameLeft = await card.evaluate((node) => node.getBoundingClientRect().left);
    const iconLefts = await card
      .locator('.kui-list-item__icon')
      .evaluateAll((icons) => icons.map((icon) => icon.getBoundingClientRect().left));
    for (const left of iconLefts) expect(Math.abs(left - iconLefts[0]!)).toBeLessThanOrEqual(1);
    expect(iconLefts[0]!).toBeGreaterThan(frameLeft);
    // A hovered row fills inside the card's frame.
    const rows = card.locator('[data-settings-page="sources"]');
    await rows.first().hover();
    const cardBox = (await card.boundingBox())!,
      rowBox = (await rows.first().boundingBox())!;
    expect(rowBox.x).toBeGreaterThanOrEqual(cardBox.x);
    expect(rowBox.x + rowBox.width).toBeLessThanOrEqual(cardBox.x + cardBox.width + 0.5);
  }
});

test('aligns the TicketSearchFormField with a Web Awesome input and keeps its search actions (HS2-E40KC0)', async ({
  page,
}) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 1000 });
    await page.goto('/ux-demo?component=ticket-search-field');
    const section = page.locator('[data-search-demo="form"]');
    await section.scrollIntoViewIfNeeded();
    const query = section.getByRole('searchbox', { name: 'View query' });
    await expect(query).toHaveAttribute('aria-required', 'true');
    await expect(
      section.getByText('Use the same words, fields, operators, and filter chips as ticket search.'),
    ).toBeVisible();
    await expect
      .poll(async () =>
        section.evaluate((node) => {
          const input = node.querySelector<HTMLElement>('[data-component="text-field"]')!,
            inputLabel = input.querySelector<HTMLElement>('.kui-text-field__label')!,
            inputBox = input.querySelector<HTMLElement>('.kui-text-field__box')!.getBoundingClientRect(),
            queryLabel = node.querySelector<HTMLElement>('[data-search-field-form-label]')!,
            queryBox = node.querySelector<HTMLElement>('[data-component="search-field"]')!.getBoundingClientRect(),
            style = (element: HTMLElement) => {
              const computed = getComputedStyle(element);
              return [computed.fontSize, computed.fontWeight, computed.textTransform].join(' ');
            };
          return {
            typography: style(inputLabel) === style(queryLabel),
            edges: Math.abs(inputBox.left - queryBox.left) < 1 && Math.abs(inputBox.right - queryBox.right) < 1,
          };
        }),
      )
      .toEqual({ typography: true, edges: true });
    // The shared delegated wiring reaches the form field: a chip, syntax help, and clear.
    await query.click();
    await page.keyboard.type('tag:docs ');
    await expect(section.locator('[data-component="search-field-token"]')).toContainText('tag:docs');
    // Its chips share the grouped field's quiet tint through the same className hook, in light and dark
    // themes (KF-5G8WJ0, HS2-RXHZVR).
    const grouped = page.getByRole('searchbox', { name: 'Search query', exact: true }).first();
    await grouped.click();
    await page.keyboard.type('tag:docs ');
    const chipTints = () =>
      page.evaluate(() => {
        const background = (selector: string) =>
            getComputedStyle(document.querySelector<HTMLElement>(`${selector} [data-component="search-field-token"]`)!)
              .backgroundColor,
          probe = document.body.appendChild(document.createElement('div'));
        probe.style.background = 'var(--wa-color-brand-fill-quiet)';
        const quiet = getComputedStyle(probe).backgroundColor;
        probe.remove();
        return {
          form: background('[data-search-demo="form"]'),
          grouped: background('[data-search-field-id="ticket-search-demo"]'),
          quiet,
        };
      });
    for (const theme of ['dark', 'light'] as const) {
      await page
        .getByRole('button', { name: `Use ${theme === 'dark' ? 'Dark' : 'Light'} Theme`, exact: true })
        .evaluate((button: HTMLElement) => {
          button.click();
        });
      await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
      const tints = await chipTints();
      expect(tints.form).toBe(tints.quiet);
      expect(tints.grouped).toBe(tints.quiet);
    }
    await page.locator('[data-search-field-id="ticket-search-demo"] [data-action="clear-ticket-search"]').click();
    await expect(
      page.locator('[data-search-field-id="ticket-search-demo"] [data-component="search-field-token"]'),
    ).toHaveCount(0);
    await section.getByRole('button', { name: 'Search Syntax Help' }).click();
    await expect(page.getByRole('dialog', { name: 'Search syntax' })).toBeVisible();
    await page.screenshot({ path: test.info().outputPath(`ticket-search-form-field-${width}.png`) });
    await section.getByRole('button', { name: 'Search Syntax Help' }).click();
    await expect(page.getByRole('dialog', { name: 'Search syntax' })).toHaveCount(0);
    await section.getByRole('button', { name: 'Clear form search query' }).click();
    await expect(section.locator('[data-component="search-field-token"]')).toHaveCount(0);
  }
});

test('completes tags, applies dates, and explains syntax in the TicketSearchField demo (HS2-N5G6JS)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 1100 });
  await page.goto('/ux-demo?component=ticket-search-field');
  const demo = page.locator('[data-catalog-example-stack]');
  const fields = demo.locator('.ticket-search-field');
  await expect(fields).toHaveCount(5);
  expect(
    await fields.evaluateAll((nodes) =>
      nodes.every((node) => node.getAttribute('data-expanded-overflow') === 'visible'),
    ),
  ).toBe(true);
  expect(await fields.evaluateAll((nodes) => nodes.every((node) => node.closest('[data-component="toolbar"]')))).toBe(
    true,
  );
  const query = demo.getByRole('searchbox', { name: 'Search query', exact: true }).first();
  await query.fill('parser tag:');
  // Kerf's model renders the in-place tag completion inside the field (HS2-5JXBQY).
  const suggestions = fields.first().locator('.kui-search-field__suggestions');
  await expect(suggestions.getByRole('button')).toHaveText([
    'tag:client',
    'tag:docs',
    'tag:"needs design"',
    'tag:parser',
    'tag:server',
    'tag:ui',
  ]);
  // Replace the whole query with one multi-character insertText, as macOS text replacement,
  // dictation, autocomplete and Playwright's WebKit `fill` do. Kerf beta 152 keeps the trailing
  // token pending with its completions instead of committing it (KF-BDFQYY, HS2-JV6P59).
  await query.press('ControlOrMeta+a');
  await page.keyboard.insertText('parser tag:NE');
  await expect(suggestions.getByRole('button')).toHaveText(['tag:"needs design"']);
  await expect(demo.locator('[data-component="search-field-token"]')).toHaveCount(0);
  // Playwright's own fill takes the same path.
  await query.fill('parser tag:NE');
  await expect(suggestions.getByRole('button')).toHaveText(['tag:"needs design"']);
  await expect(demo.locator('[data-component="search-field-token"]')).toHaveCount(0);
  await suggestions.getByRole('button', { name: 'tag:"needs design"' }).click();
  const chips = demo.locator('[data-component="search-field-token"]');
  await expect(chips).toHaveCount(1);
  await expect(chips.first()).toHaveAttribute('data-token-value', 'tag:"needs design"');
  await expect(chips.first()).toContainText('tag:needs design');
  await expect(suggestions).toHaveCount(0);
  await expect(demo.locator('[data-demo-event]')).toHaveText('Added tag:"needs design"');
  // Chip edit returns the raw filter to text; remove drops it.
  await chips.first().getByRole('button', { name: 'Edit tag:needs design' }).click();
  await expect(chips).toHaveCount(0);
  await expect(query).toContainText('tag:"needs design"');
  await demo.getByRole('button', { name: 'Clear search query' }).first().click();
  await expect(query).toHaveText('');
  // A trailing lifecycle filter opens the date helper; Apply commits the chip.
  await query.fill('updated-after:');
  // The helper is a Kerf anchored surface outside the demo's flow that never takes focus (HS2-8TE69P).
  const helper = page.getByRole('group', { name: 'Date and time helper' });
  await expect(helper).toBeVisible();
  await expect(query).toBeFocused();
  expect(await helper.evaluate((node) => node.closest('.ticket-search-field') === null)).toBe(true);
  await helper.getByLabel('Date').fill('2026-09-01');
  await helper.getByLabel('Time (Optional)').fill('11:05');
  await helper.getByRole('button', { name: 'Apply' }).click();
  await expect(chips).toHaveCount(1);
  await expect(chips.first()).toHaveAttribute('data-token-value', 'updated-after:2026-09-01T11:05');
  await expect(helper).toHaveCount(0);
  await chips
    .first()
    .getByRole('button', { name: /^Remove/ })
    .click();
  await expect(chips).toHaveCount(0);
  // Syntax help toggles from the field's trailing button.
  const helpButton = demo.getByRole('button', { name: 'Search Syntax Help' }).first();
  await helpButton.click();
  const help = page.getByRole('dialog', { name: 'Search syntax' });
  await expect(help.locator('[data-syntax-group]')).toHaveText([
    'Tags',
    'Groups',
    'Types',
    'Priorities', // HS2-QZQQAD
    'Milestones',
    'Git Branches',
    'Creators', // HS2-F3WJ5Z, HS2-8RCS5A
    'Content',
    'Workflow',
    'Dates',
  ]);
  await expect(helpButton).toHaveAttribute('aria-expanded', 'true');
  // Kerf's anchored surface floats below the field's end edge, outside the clipped group (HS2-8TE69P).
  const placement = await help.evaluate(
    (node, field) => {
      const box = node.getBoundingClientRect(),
        anchor = field.getBoundingClientRect();
      return {
        tall: box.height > 200,
        below: box.top >= anchor.bottom,
        endAligned: Math.abs(box.right - anchor.right) <= 2,
        fixed: getComputedStyle(node).position === 'fixed',
      };
    },
    await fields.first().elementHandle(),
  );
  expect(placement).toEqual({ tall: true, below: true, endAligned: true, fixed: true });
  // Pressing inside the help keeps it open; an outside press dismisses it through the toggle state.
  await help.locator('[data-syntax-group="Tags"]').click();
  await expect(help).toBeVisible();
  await expect(fields.first()).toHaveCSS('overflow', 'visible');
  await page.screenshot({ path: 'target/visual-captures/hs2-pv2ag1-search-wide.png', fullPage: true });
  await page.screenshot({
    path: 'target/visual-captures/hs2-n5g6js-ticket-search-field-demo-wide.png',
    fullPage: true,
  });
  await page.setViewportSize({ width: 600, height: 760 });
  await help.scrollIntoViewIfNeeded();
  await expect
    .poll(() =>
      help.evaluate((node) => {
        const box = node.getBoundingClientRect();
        return box.left >= 0 && box.right <= innerWidth;
      }),
    )
    .toBe(true);
  await page.screenshot({
    path: 'target/visual-captures/hs2-n5g6js-ticket-search-field-demo-narrow.png',
    fullPage: true,
  });
  // On a short phone Kerf keeps an 8px viewport gutter and fits the help's height to the room
  // beside the field, scrolling it, with no app media queries (KF-K4GE6K, HS2-GZBJQP).
  await page.setViewportSize({ width: 390, height: 520 });
  await expect
    .poll(() =>
      help.evaluate((node) => {
        const box = node.getBoundingClientRect();
        return {
          gutter: box.left >= 7.5 && innerWidth - box.right >= 7.5,
          fits: box.top >= 7.5 && innerHeight - box.bottom >= 7.5,
          scrolls: node.scrollHeight > node.clientHeight,
        };
      }),
    )
    .toEqual({ gutter: true, fits: true, scrolls: true });
  await page.setViewportSize({ width: 600, height: 760 });
  await helpButton.click();
  await expect(help).toHaveCount(0);
  await page.setViewportSize({ width: 1280, height: 1100 });
  // The collapsible variant opens from its magnifier and collapses again on Escape.
  const collapsible = fields.nth(1);
  await expect(collapsible).toHaveAttribute('data-expanded', 'false');
  await expect(collapsible).toHaveCSS('overflow', 'hidden');
  await demo.getByRole('button', { name: 'Search tickets' }).click();
  await expect(collapsible).toHaveAttribute('data-expanded', 'true');
  await expect(collapsible).toHaveCSS('overflow', 'visible');
  const collapsibleQuery = demo.getByRole('searchbox', { name: 'Search tickets' });
  await collapsibleQuery.fill('tag:s');
  await expect(collapsible.locator('.kui-search-field__suggestions').getByRole('button')).toHaveText(['tag:server']);
  await collapsible.getByRole('button', { name: 'Clear search' }).click();
  await expect(collapsibleQuery).toHaveText('');
  await collapsibleQuery.press('Escape');
  await expect(collapsible).toHaveAttribute('data-expanded', 'false');
  await expect(collapsible).toHaveCSS('overflow', 'hidden');
  // Each `layout` sizes the open field through TicketSearchField's own policy (Kerf group props,
  // HS2-DAMHD1), open -> closed -> open again, with no consumer stylesheet involved (HS2-8FS5BJ).
  const grow = fields.nth(2),
    row = fields.nth(3);
  for (let pass = 0; pass < 2; pass += 1) {
    await demo.getByRole('button', { name: 'Search grow layout' }).click();
    await expect(grow).toHaveAttribute('data-expanded', 'true');
    await expect(grow).toHaveAttribute('data-sizing', 'grow');
    await expect(grow).toHaveAttribute('data-visibility', 'hide-collapsed-tiny');
    // The 19rem floor holds beside the leading title on a wide toolbar.
    await expect.poll(async () => Math.round((await grow.boundingBox())?.width ?? 0)).toBeGreaterThanOrEqual(304);
    await demo.getByRole('searchbox', { name: 'Search grow layout' }).press('Escape');
    await expect(grow).toHaveAttribute('data-expanded', 'false');
    await expect(grow).toHaveAttribute('data-sizing', 'grow');
    await expect.poll(async () => Math.round((await grow.boundingBox())?.width ?? 0)).toBe(44);
  }
  const rowZone = row.locator('xpath=..');
  // Collapsed, the row layout's icon sits at its zone's trailing edge.
  const rowZoneBox = (await rowZone.boundingBox())!,
    rowBox = (await row.boundingBox())!;
  expect(Math.abs(rowZoneBox.x + rowZoneBox.width - (rowBox.x + rowBox.width))).toBeLessThanOrEqual(1);
  await expect(row).toHaveAttribute('data-placement', 'end');
  await demo.getByRole('button', { name: 'Search row layout' }).click();
  await expect(row).toHaveAttribute('data-expanded', 'true');
  await expect(row).toHaveAttribute('data-sizing', 'fill');
  await expect(row.locator('[data-component="search-field"]')).toHaveAttribute('data-fill', 'true');
  // It enters its new row with Kerf's stacked fill-search motion, not an app keyframe (KF-XFPJSY).
  expect(await row.evaluate((node) => getComputedStyle(node).animationName)).toBe('kui-toolbar-fill-search-enter');
  // Open, it fills a row of its own (Kerf `fill`).
  await expect
    .poll(async () => Math.round((await row.boundingBox())?.width ?? 0))
    .toBe(Math.round((await rowZone.boundingBox())!.width));
  await demo.getByRole('searchbox', { name: 'Search row layout' }).press('Escape');
  await expect(row).toHaveAttribute('data-expanded', 'false');
  // The disabled variant keeps its chrome but refuses input.
  await expect(demo.getByRole('searchbox', { name: 'Search query', exact: true }).nth(1)).toHaveAttribute(
    'aria-disabled',
    'true',
  );
  await expect(fields.nth(4)).toHaveAttribute('data-expanded', 'true');
});

test('pushes and pops ticket detail on the TerminalTicketRail NavStack with one toolbar row (HS2-FY06N4)', async ({
  page,
}) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=terminal-ticket-rail');
    const rail = page.locator('[data-component="terminal-ticket-rail"]'),
      chromeToolbars = rail.locator(
        '[data-nav-stack-chrome] [data-component="toolbar"]:not([data-nav-stack-header] *)',
      ),
      root = rail.locator('.kui-nav-stack__view[data-nav-key="root"]');
    await expect(root).toHaveAttribute('data-nav-active', 'true');
    await expect(chromeToolbars).toHaveCount(1);
    await expect(rail.getByRole('button', { name: 'Back to ticket list' })).toHaveCount(0);
    await rail.locator('[data-component="summary-row"][data-ticket-slug="HS2-R76MMW"]').click();
    const pushed = rail.locator('.kui-nav-stack__view[data-nav-key="ticket:HS2-R76MMW"]');
    await expect(pushed).toHaveAttribute('data-nav-active', 'true');
    await expect(root).toHaveAttribute('data-nav-active', 'false');
    // Wait for the NavStack push to settle (its chrome cross-fade copies are gone).
    await expect(rail.locator('[data-component="nav-stack"]')).not.toHaveAttribute(
      'data-nav-chrome-transition',
      'true',
    );
    await expect(rail.locator('[data-nav-chrome-copy]')).toHaveCount(0);
    // One toolbar row: Kerf's back control, the centered ticket number, the actions, and the toggle.
    await expect(chromeToolbars).toHaveCount(1);
    const back = chromeToolbars.getByRole('button', { name: 'Back to ticket list' });
    await expect(back).toBeVisible();
    await expect(chromeToolbars.getByRole('button', { name: /Copy ticket number HS2-R76MMW/ })).toBeVisible();
    await expect(chromeToolbars.getByRole('button', { name: 'Open Ticket Reader' })).toBeVisible();
    await expect(chromeToolbars.getByRole('button', { name: 'Hide ticket rail' })).toBeVisible();
    const row = await chromeToolbars.evaluate((node) => {
      const center = (selector: string) => {
        const box = node.querySelector<HTMLElement>(selector)!.getBoundingClientRect();
        return Math.round(box.top + box.height / 2);
      };
      return [center('[data-nav-back]'), center('.ticket-inspector__slug'), center('[aria-label="Hide ticket rail"]')];
    });
    expect(Math.max(...row) - Math.min(...row)).toBeLessThanOrEqual(1);
    // The inspector header stays pinned while the detail body scrolls.
    await expect(rail.locator('[data-nav-stack-header] [data-component="ticket-inspector-header"]')).toBeVisible();
    await expect(pushed.locator('[data-component="ticket-inspector-body"]')).toBeVisible();
    // Focus moved into the pushed view.
    expect(await pushed.evaluate((node) => node.contains(document.activeElement))).toBe(true);
    await page.screenshot({ path: `target/visual-captures/hs2-fy06n4-rail-detail-${width}.png` });
    await back.click();
    await expect(root).toHaveAttribute('data-nav-active', 'true');
    await expect(pushed).toHaveCount(0);
    await expect(rail.locator('[data-terminal-rail-project]')).toBeVisible();
    await page.screenshot({ path: `target/visual-captures/hs2-fy06n4-rail-root-${width}.png` });
  }
});

test('composes startup and inspector feedback without app CSS (HS2-JMYRT3)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=app-empty-state');
    const variants = page.getByRole('region', { name: 'AppEmptyState Examples' });
    // Startup restore, the selected still-opening project panel (HS2-XGSSK1), empty, and message.
    await expect(variants.locator('[data-component="empty-state"]')).toHaveCount(4);
    const busy = variants.locator('[data-busy="true"]');
    await expect(busy).toHaveCount(2);
    await expect(busy.nth(0)).toContainText('Opening Hot Sheet');
    await expect(busy.nth(1)).toContainText('Opening alpha…');
    for (const state of await busy.all())
      await expect(state.locator('[data-component="loading-spinner"]')).toBeVisible();
    await expect(variants.getByRole('button', { name: 'Open Project' })).toBeVisible();
    await expect(variants).toContainText('Project unavailable');
    const bounds = await variants.boundingBox();
    expect(bounds!.x).toBeGreaterThanOrEqual(0);
    expect(bounds!.x + bounds!.width).toBeLessThanOrEqual(width);
    if (width === 390) {
      for (const [index, state] of (await variants.locator('[data-component="empty-state"]').all()).entries()) {
        await state.scrollIntoViewIfNeeded();
        await expect(state).toBeVisible();
        await state.screenshot({
          path: test.info().outputPath(`hs2-jmyrt3-empty-${width}-${index}.png`),
          animations: 'disabled',
        });
      }
    } else {
      await variants.screenshot({
        path: test.info().outputPath(`hs2-jmyrt3-empty-${width}.png`),
        animations: 'disabled',
      });
    }
  }
});

test('drives every ChoiceCard presentation from its demo settings (HS2-V7PCS6)', async ({ page }) => {
  const setSetting = (name: string, value: string) =>
    page
      .locator(`[data-settings="choice-card"] [name="${name}"]`)
      .first()
      .evaluate((node: HTMLElement & { value: string }, next) => {
        node.value = next;
        node.dispatchEvent(new Event('change', { bubbles: true }));
      }, value);
  const setChecked = (name: string, checked: boolean) =>
    page
      .locator(`[data-settings="choice-card"] [name="${name}"]`)
      .first()
      .evaluate((node: HTMLElement & { checked: boolean }, next) => {
        node.checked = next;
        node.dispatchEvent(new Event('change', { bubbles: true }));
      }, checked);
  for (const width of [1440, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await page.goto('/ux-demo?component=choice-card');
    const stage = page.locator('[data-catalog-example-stack]'),
      cards = stage.locator('[data-component="choice-card"]'),
      event = stage.locator('[data-demo-event]');
    await expect(cards).toHaveCount(3);
    // Radio cards: one checked, brand tone, and equal full-width cards in their column.
    await expect(stage.getByRole('radio', { name: /Entire conversation/ })).toBeChecked();
    await stage.getByText('Selected messages').click();
    await expect(stage.getByRole('radio', { name: /Selected messages/ })).toBeChecked();
    await expect(event).toHaveText('Checked: selected');
    const widths = await cards.evaluateAll((nodes) =>
      nodes.map((node) => Math.round(node.getBoundingClientRect().width)),
    );
    expect(new Set(widths).size).toBe(1);
    await expect(cards.nth(1)).toHaveCSS('cursor', 'pointer');
    // The danger tone on a checked card, then applied through the Tone setting.
    await stage.getByText('Overwrite the existing bundle').click();
    await expect(cards.nth(2)).toHaveAttribute('data-tone', 'danger');
    const dangerBorder = await cards.nth(2).evaluate((node) => getComputedStyle(node).borderTopColor);
    await setSetting('tone', 'danger');
    await stage.getByText('Entire Conversation').click();
    await expect(cards.first()).toHaveAttribute('data-tone', 'danger');
    await expect(cards.first()).toHaveCSS('border-top-color', dangerBorder);
    await page.screenshot({ path: `target/visual-captures/hs2-v7pcs6-choice-card-radio-${width}.png` });
    // Checkbox cards toggle independently.
    await setSetting('type', 'checkbox');
    await stage.getByText('Selected messages').click();
    await expect(event).toHaveText('Checked: entire, selected');
    await stage.getByText('Entire Conversation').click();
    await expect(event).toHaveText('Checked: selected');
    // Without descriptions, then disabled.
    await setChecked('description', false);
    await expect(stage.locator('.choice-card__copy small')).toHaveCount(0);
    await setChecked('disabled', true);
    await expect(stage.getByRole('checkbox', { name: /Selected messages/ })).toBeDisabled();
    await expect(cards.first()).toHaveCSS('cursor', 'not-allowed');
    await page.screenshot({ path: `target/visual-captures/hs2-v7pcs6-choice-card-checkbox-${width}.png` });
  }
});

test('stacks the AI command configuration label above its menu at phone width', async ({ page }) => {
  // The label used to share a Toolbar row with the menu trigger and truncate to "AI config…" (HS2-XZ6Q5A).
  await page.setViewportSize({ width: 390, height: 900 });
  await page.goto('/ux-demo?component=command-settings-editor');
  const editor = page.locator('[data-component="command-settings-editor"][data-load-state="ready"]');
  const publishRow = editor.locator('.command-settings-editor__row', { hasText: 'Publish preview' });
  // HS2-8VAEM7: right-click selects the row and opens the Commands selection menu.
  await publishRow.click({ button: 'right' });
  await page.locator('[data-command-settings-menu] [data-action="edit-command-setting"]').click();
  const dialog = page.locator('#command-editor-dialog');
  const label = dialog.getByRole('heading', { name: 'AI Configuration', exact: true });
  await expect(label).toBeVisible();
  expect(await label.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
  const trigger = dialog.locator('[data-command-ai-menu="true"]');
  await expect(trigger).toBeVisible();
  const labelBox = await label.boundingBox(),
    triggerBox = await trigger.boundingBox();
  expect(triggerBox!.y).toBeGreaterThanOrEqual(labelBox!.y + labelBox!.height);
});

test('aligns TicketAttachments text on the inset edge and bordered elements on the row edge (HS2-KRFY2H, HS2-HMX9YH, HS2-Q9SGTC)', async ({
  page,
}) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 1200 });
    await page.goto('/ux-demo?component=ticket-attachments');
    const root = page.locator('[data-component="ticket-attachments"]').first();
    await expect(root).toBeVisible();
    const edges = await root.evaluate((node) => {
      const base = node.getBoundingClientRect().left,
        left = (selector: string) => Math.round(node.querySelector(selector)!.getBoundingClientRect().left - base),
        range = document.createRange();
      range.selectNodeContents(node.querySelector('.ticket-attachments__batch h3')!);
      return {
        // Nested text and icons share the inset text edge (HS2-KRFY2H, HS2-K9HSXZ).
        text: [Math.round(range.getClientRects()[0]!.left - base), left('.ticket-attachments__item svg')],
        // Bordered and filled elements share the attachment rows' border edge (HS2-HMX9YH).
        bordered: [
          left('.ticket-attachments__item [data-component="content-item"]'),
          left('.ticket-attachments__batch kui-select [data-component="badge"]'),
          left('.ticket-attachments__image-grid button'),
        ],
        // A full first row of previews ends on the rows' right border edge (HS2-Q9SGTC).
        rightEdges: (() => {
          const row = node.querySelector('.ticket-attachments__item [data-component="content-item"]')!,
            grid = node.querySelector<HTMLElement>('.ticket-attachments__image-grid')!,
            tiles = [...grid.querySelectorAll('button')].map((tile) => tile.getBoundingClientRect()),
            columns = getComputedStyle(grid).gridTemplateColumns.split(' ').length,
            firstRow = tiles.filter((tile) => Math.round(tile.top) === Math.round(tiles[0]!.top));
          return {
            columns,
            full: firstRow.length === columns,
            row: Math.round(row.getBoundingClientRect().right - base),
            tile: Math.round(firstRow.at(-1)!.right - base),
          };
        })(),
      };
    });
    expect(new Set(edges.text).size).toBe(1);
    expect(new Set(edges.bordered).size).toBe(1);
    expect(edges.text[0]).toBeGreaterThan(defined(edges.bordered[0]));
    if (edges.rightEdges.full) expect(edges.rightEdges.tile).toBe(edges.rightEdges.row);
  }
});

test('never wraps workspace toolbar siblings while the search is opening (HS2-9XJ2BD)', async ({ page }) => {
  // Kerf leaves expanded-search fit to apps (KF-BV3AFZ): sibling groups yield, so the header keeps one row
  // through every frame of the opening transition, not just at rest.
  for (const width of [390, 520, 640, 760, 900, 1100, 1280]) {
    await page.setViewportSize({ width, height: 700 });
    await page.goto('/ux-demo?component=workspace-header');
    const header = page.locator('.workspace-header').first();
    await header.getByRole('button', { name: 'Search tickets' }).click();
    const heights = await header.evaluate(
      (node) =>
        new Promise<number[]>((resolve) => {
          const samples: number[] = [],
            start = performance.now();
          const sample = () => {
            samples.push(Math.round(node.getBoundingClientRect().height));
            if (performance.now() - start < 600) requestAnimationFrame(sample);
            else resolve(samples);
          };
          requestAnimationFrame(sample);
        }),
    );
    expect(new Set(heights), `header heights at ${width}px`).toEqual(new Set([60]));
  }
});

test('aligns TicketCloseDialog copy with its field labels (HS2-0CTEP7)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=ticket-close-dialog');
    const form = page.locator('[data-dialog-component="ticket-close-dialog"] form');
    await expect(form.locator('kui-select')).toBeVisible();
    // HS2-CQ8K0A: measure after the dialog's entrance settles; under load WebKit was still moving it.
    await waitForSettledMotion(page);
    const edges = await form.evaluate((node) => {
      const textLeft = (element: Element) => {
        const range = document.createRange();
        range.selectNodeContents(element);
        return Math.round(range.getClientRects()[0]!.left);
      };
      const label = node.querySelector('kui-select')!.querySelector('.kui-select__label')!;
      return [...node.querySelectorAll('p'), label].map(textLeft);
    });
    expect(edges.length).toBe(4);
    expect(new Set(edges).size).toBe(1);
  }
});

test('rounds the AppShell list surface with its first row in list mode (HS2-3239MS)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=app-shell');
    const row = page.locator('[data-component="summary-row"][data-presentation="row"]').first();
    await expect(row).toHaveAttribute('data-list-edge', 'start');
    const [rowRadius, listRadius] = await row.evaluate((node) => [
      getComputedStyle(node).borderTopLeftRadius,
      getComputedStyle(node.closest('.ticket-list')!).borderTopLeftRadius,
    ]);
    expect(listRadius).toBe(rowRadius);
    await page.screenshot({ path: `target/visual-captures/hs2-3239ms-list-mode-${width}.png` });
  }
});

test('places AppShell state banners on the header surface above the separator (HS2-STTE4M)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=app-shell');
  const banner = page.locator('.app-shell__banner').first();
  await expect(banner).toBeVisible();
  const placement = await banner.evaluate((node) => {
    const separator = node.parentElement!.querySelector('.app-shell__work-area')!.getBoundingClientRect().top;
    return {
      background: getComputedStyle(node).backgroundColor,
      surface: getComputedStyle(
        node.parentElement!.querySelector('[data-component="project-tab-bar"], .project-tab-bar')!,
      ).backgroundColor,
      gap: Math.round(separator - node.firstElementChild!.getBoundingClientRect().bottom),
    };
  });
  expect(placement.background).toBe(placement.surface);
  expect(placement.gap).toBe(8);
  await page.screenshot({ path: 'target/visual-captures/hs2-stte4m-app-shell-banner.png' });
});

test('shows every host-only control disabled in the remote-device demo states (HS2-NWWF1Z)', async ({ page }) => {
  test.setTimeout(120_000);
  const remoteReason = /isn't available from this device/;
  const reasonsIn = (scope: Locator) =>
    scope.evaluate((node) =>
      [...node.querySelectorAll('[title], [data-disabled-reason], [aria-description]')]
        .map((item) =>
          [item.getAttribute('title'), item.getAttribute('data-disabled-reason'), item.getAttribute('aria-description')]
            .filter(Boolean)
            .join(' '),
        )
        .join('\n'),
    );
  const setDevice = async (component: string, name: string, device: string) => {
    await setDemoSettingsOpen(page, true);
    const control = page.getByRole('complementary', { name: `${name} Settings` }).locator('kui-select[name="device"]');
    await control.evaluate((node: HTMLElement & { value: string }, next) => {
      node.value = next;
      node.dispatchEvent(new Event('change', { bubbles: true }));
    }, device);
    await expect(control, component).toHaveJSProperty('value', device);
    return control;
  };

  // Settings-driven states: switch to the remote device, see the disabled reason, then Reset restores the host.
  // The repository surfaces show their host-only Open/Reveal actions in the file menu.
  for (const [component, name] of [
    ['repository-status-popover', 'RepositoryStatusPopover'],
    ['change-evidence-dialog', 'ChangeEvidenceDialog'],
    ['hs1-migration-dialog', 'Hs1MigrationDialog'],
    ['ai-conversation', 'AIConversation'],
    ['ticket-source-setup-dialog', 'TicketSourceSetupDialog'],
  ] as const) {
    await page.goto(`/ux-demo?component=${component}`);
    const fileMenu = page.locator('[data-action="open-repository-file-menu-trigger"]').first(),
      usesFileMenu = component === 'repository-status-popover' || component === 'change-evidence-dialog',
      // HS2-5WXJNG: the conversation demo opens its modal dialog a microtask after mount, a device
      // change, and Reset. A blind Escape can land before it opens; the modal then makes the
      // settings pane inert and intercepts clicks. Wait for the open state, close, and wait for closed.
      conversation = page.locator('dialog[data-key="ai-conversation"]');
    const closeConversation = async () => {
      await expect(conversation, component).toHaveAttribute('open', '');
      await page.keyboard.press('Escape');
      await expect(conversation, component).not.toHaveAttribute('open');
    };
    // HS2-5WXJNG: mount the file menu with one real click and wait for its items, then poll only
    // reads. The device switch re-renders the mounted items with their disabled reason; Reset
    // clears the menu, so it is mounted again before the host check. Re-pressing Escape and
    // re-clicking inside a poll raced the menu's own open and close under load.
    const fileActions = page.locator('[data-context-menu="repository-file"] [data-repository-file-action="open"]');
    const mountFileMenu = async () => {
      await setDemoSettingsOpen(page, false);
      await fileMenu.click();
      await expect(fileActions, component).toHaveCount(1);
    };
    const reasons = () => reasonsIn(page.locator('body'));
    if (component === 'ai-conversation') await closeConversation();
    if (usesFileMenu) await mountFileMenu();
    expect(await reasons(), component).not.toMatch(remoteReason);
    const control = await setDevice(component, name, 'remote');
    await expect.poll(reasons, component).toMatch(remoteReason);
    if (component === 'ai-conversation') await closeConversation();
    else await page.keyboard.press('Escape');
    await setDemoSettingsOpen(page, true);
    await page
      .getByRole('complementary', { name: `${name} Settings` })
      .getByRole('button', { name: 'Reset' })
      .click();
    await expect(control, component).toHaveJSProperty('value', 'host');
    if (component === 'ai-conversation') await closeConversation();
    if (component === 'hs1-migration-dialog') await page.keyboard.press('Escape');
    if (usesFileMenu) await mountFileMenu();
    await expect.poll(reasons, component).not.toMatch(remoteReason);
  }

  // Specimen states: a dedicated Remote device example beside the host examples.
  for (const component of ['terminal-drawer', 'ticket-attachments']) {
    await page.goto(`/ux-demo?component=${component}`);
    const remote = page.locator('[data-catalog-example]', {
      has: page.locator('[data-catalog-example-label]', { hasText: 'Remote Device' }),
    });
    await expect(remote, component).toHaveCount(1);
    if (component === 'terminal-drawer') {
      await expect.poll(() => reasonsIn(remote), component).toMatch(remoteReason);
    } else if (component === 'ticket-attachments') {
      await remote.locator('[data-action="open-attachment-menu"]').first().click();
      const menu = page.locator('[data-context-menu="attachment"]');
      await expect.poll(() => reasonsIn(menu), component).toMatch(remoteReason);
      await page.keyboard.press('Escape');
      await expect(menu).toHaveCount(0);
      await page
        .locator('[data-catalog-example]')
        .first()
        .locator('[data-action="open-attachment-menu"]')
        .first()
        .click();
      await expect.poll(() => reasonsIn(menu), component).not.toMatch(remoteReason);
    } else await expect.poll(() => reasonsIn(remote), component).toMatch(remoteReason);
  }

  // ProjectDialog: the local dialog opened from a remote device disables Browse.
  await page.goto('/ux-demo?component=project-dialog');
  // The demo opens the remote-projects dialog first; close it to reach the variant buttons.
  await page.keyboard.press('Escape');
  await expect(page.locator('[data-remote-project-dialog]')).not.toHaveAttribute('open');
  await page.locator('[data-action="show-project-dialog-demo"][data-variant="local-remote"]').click();
  const browse = page.locator('[data-action="browse-project-path"]').first();
  await expect(browse).toHaveJSProperty('disabled', true);
  await expect(browse).toHaveAttribute('title', remoteReason);
  await page.keyboard.press('Escape');
  await page.locator('[data-action="show-project-dialog-demo"][data-variant="local"]').click();
  await expect(browse).toHaveJSProperty('disabled', false);
});

test('toggles search syntax help and applies dates in the SavedViewDialog demo (HS2-DF6N61)', async ({ page }) => {
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/ux-demo?component=saved-view-dialog');
    const dialog = page.locator('[data-catalog-example]').first();
    const helpButton = dialog.getByRole('button', { name: 'Search Syntax Help' });
    await helpButton.click();
    const help = page.getByRole('dialog', { name: 'Search syntax' });
    await expect(help).toBeVisible();
    await page.screenshot({ path: `target/visual-captures/hs2-df6n61-saved-view-help-${width}.png` });
    await helpButton.click();
    await expect(help).toHaveCount(0);
    const query = dialog.locator('[data-search-field-editor="saved-view-query"]');
    await query.click();
    await page.keyboard.press('End');
    await page.keyboard.type(' updated-after:');
    const helper = page.getByRole('group', { name: 'Date and time helper' });
    await expect(helper).toBeVisible();
    await helper.getByLabel('Date').fill('2026-09-01');
    await helper.getByRole('button', { name: 'Apply' }).click();
    await expect(helper).toHaveCount(0);
    await expect(dialog.locator('input[name="saved-view-query"]')).toHaveValue(/updated-after:2026-09-01/);
  }
});

test('scrolls the AIConversation dialog transcript beneath its floating composer (HS2-HVZVEA)', async ({ page }) => {
  for (const [width, height] of [
    [1440, 900],
    [390, 844],
  ]) {
    await page.setViewportSize({ width: defined(width), height: defined(height) });
    await page.goto('/ux-demo?component=ai-conversation');
    const dialog = page.locator('dialog[data-dialog-component="ai-conversation"]').first();
    const transcript = dialog.locator('.ai-conversation__transcript');
    await expect(transcript).toBeVisible();
    // Kerf's block-end scrollClearance (KF-913AT2): the scroller runs under the composer, and the last
    // item still rests above it when scrolled to the end.
    await expect
      .poll(() =>
        transcript.evaluate((node) => {
          node.scrollTop = node.scrollHeight;
          const composer = node
              .closest('dialog')!
              .querySelector('[data-component="message-composer"]')!
              .getBoundingClientRect(),
            last = node
              .querySelector('.ai-conversation__transcript-content')!
              .lastElementChild!.getBoundingClientRect();
          return {
            beneath: node.getBoundingClientRect().bottom > composer.top + 1,
            clear: last.bottom <= composer.top + 1,
          };
        }),
      )
      .toEqual({ beneath: true, clear: true });
  }
});

test('opens row, thumbnail, and gallery attachment menus through production opener wiring (HS2-1RQA1E)', async ({
  page,
}) => {
  const menu = page.locator('[data-context-menu="attachment"]'),
    insideViewport = async () => {
      const box = (await menu.getByRole('menu').first().boundingBox())!,
        viewport = page.viewportSize()!;
      return box.x >= 0 && box.y >= 0 && box.x + box.width <= viewport.width && box.y + box.height <= viewport.height;
    };
  for (const viewport of [
    { width: 1280, height: 900, name: 'wide' },
    { width: 390, height: 844, name: 'phone' },
  ]) {
    await page.setViewportSize(viewport);
    await page.goto('/ux-demo?component=ticket-attachments');
    const editable = page.getByRole('region', { name: 'Editable', exact: true }),
      item = editable.locator('[data-attachment-id="demo-video"]');
    await item.getByRole('button', { name: 'More Actions for choppy.mov' }).click();
    await expect(menu).toHaveAttribute('data-kind', 'item');
    expect(await insideViewport()).toBe(true);
    await page.keyboard.press('Escape');
    await expect(menu).toHaveCount(0);
    await item.click({ button: 'right' });
    await expect(menu).toHaveAttribute('data-kind', 'item');
    await page.keyboard.press('Escape');
    // A media thumbnail is a reference to the attachment: the host menu, as in production.
    const thumbnail = editable.locator('[data-action="open-attachment-gallery"][data-attachment-url]').first();
    await thumbnail.click({ button: 'right' });
    await expect(menu).toHaveAttribute('data-kind', 'host');
    expect(await menu.getByRole('menuitem').allTextContents()).toContain('Copy path');
    expect(await insideViewport()).toBe(true);
    await page.screenshot({ path: `target/visual-captures/hs2-1rqa1e-demo-thumbnail-menu-${viewport.name}.png` });
    await page.keyboard.press('Escape');
    await page.goto('/ux-demo?component=attachment-gallery');
    const gallery = page.locator('[data-component="attachment-gallery"]');
    await gallery.getByRole('button', { name: /More (image|video) actions/ }).click();
    await expect(menu).toHaveAttribute('data-kind', 'host');
    await expect(menu.getByRole('menu').first()).toBeVisible();
    expect(await insideViewport()).toBe(true);
    await page.screenshot({ path: `target/visual-captures/hs2-1rqa1e-demo-gallery-menu-${viewport.name}.png` });
    await menu.getByRole('menuitem', { name: 'Download' }).click();
    await expect(menu).toHaveCount(0);
  }
});

test('keeps an Escape-dismissed attachment menu closed when a render lands before its toggle (HS2-SP5Q1W)', async ({
  page,
}) => {
  for (const [viewport, escapeBeforeOpeningToggle] of [
    [{ width: 1280, height: 900 }, false],
    [{ width: 390, height: 844 }, false],
    [{ width: 1280, height: 900 }, true],
    [{ width: 390, height: 844 }, true],
  ] as const) {
    await page.setViewportSize(viewport);
    await page.goto('/ux-demo?component=ticket-attachments');
    const menu = page.locator('[data-context-menu="attachment"]'),
      item = page.getByRole('region', { name: 'Editable', exact: true }).locator('[data-attachment-id="demo-video"]'),
      more = item.getByRole('button', { name: 'More Actions for choppy.mov' });
    // Record the attachment menu's own popover toggles from before it opens. Hosted macOS runners landed an
    // unrelated catalog render between Kerf's synchronous hide and the popover's queued `toggle`; the demo
    // reopened the hidden menu and the close coalesced away. Model that render as a child mutation right
    // after the hide.
    await page.evaluate(() => {
      const toggles: string[] = [];
      (window as unknown as { sp5q1wToggles: string[] }).sp5q1wToggles = toggles;
      const hide = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'hidePopover')!.value as (
        this: HTMLElement,
      ) => void;
      HTMLElement.prototype.hidePopover = function (this: HTMLElement) {
        hide.call(this);
        this.parentElement?.append(document.createComment('render'));
      };
      document.addEventListener(
        'toggle',
        (event) => {
          if (
            event instanceof ToggleEvent &&
            event.target instanceof Element &&
            event.target.closest('[data-context-menu="attachment"]')
          )
            toggles.push(`${event.oldState}->${event.newState}`);
        },
        { capture: true },
      );
    });
    if (escapeBeforeOpeningToggle) {
      // Hosted macOS input beat the opening `toggle` task, so the spec's toggle task tracker coalesced
      // closed->open and open->closed into one closed->closed (HS2-J9V84J). Press Escape in the opening
      // click's task, before that toggle can fire.
      await more.evaluate(async (button) => {
        if (!(button instanceof HTMLElement)) throw new Error('More Actions is not an HTML button');
        button.click();
        for (let turn = 0; turn < 50; turn++) {
          if (document.querySelector('[data-context-menu="attachment"] :popover-open')) break;
          await Promise.resolve();
        }
        if (!document.querySelector('[data-context-menu="attachment"] :popover-open'))
          throw new Error('The attachment menu did not open in the click task');
        (document.activeElement ?? document.body).dispatchEvent(
          new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }),
        );
      });
    } else {
      await more.click();
      await expect(menu.getByRole('menu').first()).toBeVisible();
      await page.keyboard.press('Escape');
    }
    await expect(menu).toHaveCount(0);
    // A toggle's oldState is the first pending state, so the close is open->closed or, when it coalesces with
    // the pending open, closed->closed. A reopen leaves the last toggle ->open (HS2-J9V84J).
    const toggles = await page.evaluate(() => (window as unknown as { sp5q1wToggles: string[] }).sp5q1wToggles);
    expect(toggles.at(-1), JSON.stringify(toggles)).toMatch(/->closed$/);
    expect(toggles).not.toContain('open->open');
    // Which of the two closes a real key press yields depends on the host's input and task timing.
    if (escapeBeforeOpeningToggle) expect(toggles).toEqual(['closed->closed']);
  }
});

test('answers the shared ConfirmationDialog demo through production wiring, one queued request at a time (HS2-6S1346)', async ({
  page,
}) => {
  page.on('dialog', (dialog) => {
    throw new Error(`Unexpected native dialog: ${dialog.type()}`);
  });
  await page.goto('/ux-demo?component=confirmation-dialog');
  const ask = page.getByRole('button', { name: 'Ask…' }),
    dialog = page.getByRole('alertdialog', { name: 'Delete the old Hot Sheet 1 files?' }),
    event = page.locator('[data-demo-event]');
  await ask.press('Enter');
  await expect(dialog).toHaveAccessibleDescription(
    'This deletes the old Hot Sheet 1 files from this project. Backups are kept.',
  );
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  await expect(event).toHaveText('Question: cancelled');
  await expect(ask).toBeFocused();
  await ask.click();
  await dialog.getByRole('button', { name: 'Delete Old Files' }).click();
  await expect(event).toHaveText('Question: confirmed');

  await page.getByRole('button', { name: 'Ask Twice…' }).click();
  await dialog.getByRole('button', { name: 'Delete Old Files (1 of 2)' }).click();
  await expect(event).toHaveText('Questions: 1 confirmed');
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog).toHaveCount(0);
  await expect(event).toHaveText('Questions: 1 confirmed, 2 cancelled');

  await setDemoSettingsOpen(page, true);
  const settings = page.locator('[data-settings="confirmation-dialog"]');
  await settings.locator('[name="message"]').click();
  await settings.locator('[name="cancel-label"]').click();
  await ask.click();
  await expect(dialog.getByRole('button', { name: 'Keep Files' })).toBeVisible();
  await expect(dialog).not.toContainText('Backups are kept.');
  await dialog.getByRole('button', { name: 'Keep Files' }).click();
  await settings.getByRole('button', { name: 'Reset' }).click();
  await expect(dialog).toHaveCount(0);
  await ask.click();
  await expect(dialog).toContainText('Backups are kept.');
  await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeVisible();
  await dialog.getByRole('button', { name: 'Cancel' }).click();

  await page.getByRole('button', { name: 'Open Ticket Reader…' }).click();
  const reader = page.getByRole('dialog', { name: 'Ticket Reader' });
  const openLinkedProject = reader.getByRole('button', { name: 'Open Linked Project…' });
  const followUp = page.getByRole('alertdialog', { name: 'Open Elsewhere from studio?' });
  await openLinkedProject.press('Enter');
  await followUp.getByRole('button', { name: 'Cancel' }).click();
  await expect(followUp).toHaveCount(0);
  await expect(reader).toBeVisible();
  await expect(openLinkedProject).toBeFocused();
  await expect(event).toHaveText('Follow-up: cancelled');
  await page.keyboard.press('Escape');
  await expect(reader).toHaveCount(0);
});

test('drives the KeyboardSettings demo through the production shortcut editor in isolation (HS2-60YA8A)', async ({
  page,
}, testInfo) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=keyboard-settings');
  const demo = page.locator('[data-keyboard-settings-demo]'),
    event = page.locator('[data-demo-event]'),
    row = (id: string) => demo.locator(`[data-component="list-item"][data-shortcut-id="${id}"]`),
    chord = (id: string) => row(id).locator('kbd'),
    capture = demo.locator('[data-shortcut-capture]');
  await expect(chord('open-search')).toHaveText('⌘K');
  await expect(chord('new-ticket')).toHaveText('C');

  // Record: modifier-only keys keep waiting on the focused capture control; a real key commits.
  await demo.getByRole('button', { name: 'Change Shortcut for New Ticket' }).click();
  await expect(row('new-ticket')).toHaveAttribute('data-capturing', 'true');
  await expect(capture).toBeFocused();
  await expect(event).toHaveText('Recording a new shortcut for New Ticket');
  await page.keyboard.press('Meta');
  await expect(row('new-ticket')).toHaveAttribute('data-capturing', 'true');
  await expect(event).toHaveText('Still recording New Ticket: add a non-modifier key');
  await page.keyboard.press('Meta+Shift+U');
  await expect(chord('new-ticket')).toHaveText('⌘⇧U');
  await expect(row('new-ticket')).toHaveAttribute('data-overridden', 'true');
  await expect(event).toHaveText('Set New Ticket to ⌘⇧U (demo only, not saved)');

  // Conflict: Open Search onto the same chord warns on both rows.
  await demo.getByRole('button', { name: 'Change Shortcut for Open Search' }).click();
  await expect(capture).toBeFocused();
  await page.keyboard.press('Meta+Shift+U');
  await expect(row('open-search').locator('[role="status"]')).toHaveText(/Also used by “New Ticket”/);
  await expect(row('new-ticket').locator('[role="status"]')).toHaveText(/Also used by “Open Search”/);
  await page.screenshot({ path: testInfo.outputPath('hs2-60ya8a-keyboard-settings-conflict-1280.png') });

  // Cancel by Escape and by the Cancel button keeps the chord, then edits again.
  await demo.getByRole('button', { name: 'Change Shortcut for Undo' }).click();
  await expect(capture).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(row('undo')).toHaveAttribute('data-capturing', 'false');
  await expect(event).toHaveText('Kept the Undo shortcut');
  await demo.getByRole('button', { name: 'Change Shortcut for Undo' }).click();
  await demo.getByRole('button', { name: 'Cancel Editing Undo' }).click();
  await expect(chord('undo')).toHaveText('⌘Z');

  // Reset one, then all; nothing reaches the app's device storage.
  await demo.getByRole('button', { name: 'Reset Open Search to Its Default' }).click();
  await expect(chord('open-search')).toHaveText('⌘K');
  await expect(row('new-ticket').locator('[role="status"]')).toHaveCount(0);
  await expect(event).toHaveText('Reset Open Search to its default (demo only, not saved)');
  await demo.getByRole('button', { name: 'Reset All to Defaults' }).click();
  await expect(chord('new-ticket')).toHaveText('C');
  await expect(demo.getByRole('button', { name: 'Reset All to Defaults' })).toBeDisabled();
  expect(await page.evaluate(() => localStorage.getItem('hotsheet.keyboard-shortcuts'))).toBeNull();

  // Platform projection: Ctrl is the primary modifier off Apple, for display and recording.
  await setDemoSettingsOpen(page, true);
  const platform = page.locator('[data-settings="keyboard-settings"] [name="platform"]'),
    preset = page.locator('[data-settings="keyboard-settings"] [name="preset"]');
  await platform.evaluate((control: HTMLElement & { value: string }) => {
    control.value = 'other';
    control.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect(chord('open-search')).toHaveText('Ctrl+K');
  await demo.getByRole('button', { name: 'Change Shortcut for Undo' }).click();
  await expect(capture).toBeFocused();
  await page.keyboard.press('Control+Y');
  await expect(chord('undo')).toHaveText('Ctrl+Y');

  // The conflicting starting binding, then Reset restores the defaults in state and live controls.
  await preset.evaluate((control: HTMLElement & { value: string }) => {
    control.value = 'conflict';
    control.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect(row('toggle-left-sidebar').locator('[role="status"]')).toHaveText(/Also used by “Open Search”/);
  await expect(chord('undo')).toHaveText('Ctrl+Z');
  await page.locator('[data-settings="keyboard-settings"] [data-action="reset-settings"]').click();
  await expect(platform).toHaveJSProperty('value', 'apple');
  await expect(preset).toHaveJSProperty('value', 'defaults');
  await expect(chord('open-search')).toHaveText('⌘K');
  await expect(demo.locator('[role="status"]')).toHaveCount(0);
  expect(await page.evaluate(() => localStorage.getItem('hotsheet.keyboard-shortcuts'))).toBeNull();

  // Narrow: the same editor records without horizontal overflow, and survives wide → narrow → wide.
  await setDemoSettingsOpen(page, false);
  for (const width of [390, 1280]) {
    await page.setViewportSize({ width, height: 900 });
    await demo.getByRole('button', { name: 'Change Shortcut for Redo' }).click();
    await expect(capture).toBeFocused();
    await page.keyboard.press(`Meta+Alt+${width === 390 ? 'N' : 'M'}`);
    await expect(chord('redo')).toHaveText(width === 390 ? '⌘⌥N' : '⌘⌥M');
    const box = await demo.boundingBox();
    expect(box!.x + box!.width).toBeLessThanOrEqual(width);
    await waitForSettledMotion(page);
    await page.screenshot({ path: testInfo.outputPath(`hs2-60ya8a-keyboard-settings-${width}.png`) });
  }
});

test('records a shortcut in the SettingsWorkspace demo Keyboard category in isolation (HS2-0DST65)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=settings-workspace');
  const workspace = page.locator('[data-settings-workspace-demo] [data-component="settings-workspace"]'),
    category = page.locator('[data-settings="settings-workspace"] [name="workspace-category"]'),
    row = (id: string) => workspace.locator(`[data-component="list-item"][data-shortcut-id="${id}"]`),
    chord = (id: string) => row(id).locator('kbd'),
    capture = workspace.locator('[data-shortcut-capture]');
  await category.evaluate((control: HTMLElement & { value: string }) => {
    control.value = 'keyboard';
    control.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect(workspace).toHaveAttribute('data-settings-category', 'keyboard');
  await setDemoSettingsOpen(page, false);
  await expect(chord('new-ticket')).toHaveText('C');

  // One chord records through production's editor; a modifier alone keeps waiting.
  await workspace.getByRole('button', { name: 'Change Shortcut for New Ticket' }).click();
  await expect(row('new-ticket')).toHaveAttribute('data-capturing', 'true');
  await expect(capture).toBeFocused();
  await page.keyboard.press('Shift');
  await expect(row('new-ticket')).toHaveAttribute('data-capturing', 'true');
  await page.keyboard.press('Meta+Shift+U');
  await expect(chord('new-ticket')).toHaveText('⌘⇧U');
  await expect(row('new-ticket')).toHaveAttribute('data-overridden', 'true');
  await expect(row('new-ticket')).toHaveAttribute('data-capturing', 'false');
  await row('new-ticket').scrollIntoViewIfNeeded();
  await waitForSettledMotion(page);
  await page.screenshot({ path: 'target/visual-captures/claude/hs2-0dst65-settings-workspace-keyboard-1280.png' });

  // Reset one, record again, then Reset All; nothing reaches the app's device storage.
  await workspace.getByRole('button', { name: 'Reset New Ticket to Its Default' }).click();
  await expect(chord('new-ticket')).toHaveText('C');
  await workspace.getByRole('button', { name: 'Change Shortcut for Undo' }).click();
  await expect(capture).toBeFocused();
  await page.keyboard.press('Meta+Y');
  await expect(chord('undo')).toHaveText('⌘Y');
  await workspace.getByRole('button', { name: 'Reset All to Defaults' }).click();
  await expect(chord('undo')).toHaveText('⌘Z');
  await expect(workspace.getByRole('button', { name: 'Reset All to Defaults' })).toBeDisabled();
  expect(await page.evaluate(() => localStorage.getItem('hotsheet.keyboard-shortcuts'))).toBeNull();

  // The entry's Reset clears a recorded chord along with the category.
  await workspace.getByRole('button', { name: 'Change Shortcut for Redo' }).click();
  // HS2-CQ8K0A: the chord goes to the capture control once it holds focus; WebKit moves it a frame later.
  await expect(capture).toBeFocused();
  await page.keyboard.press('Meta+Alt+M');
  await expect(chord('redo')).toHaveText('⌘⌥M');
  await setDemoSettingsOpen(page, true);
  await page.locator('[data-settings="settings-workspace"] [data-action="reset-settings"]').click();
  await expect(workspace).toHaveAttribute('data-settings-category', 'sources');
  await category.evaluate((control: HTMLElement & { value: string }) => {
    control.value = 'keyboard';
    control.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect(chord('redo')).not.toHaveText('⌘⌥M');
  await expect(workspace.locator('li[data-overridden="true"]')).toHaveCount(0);
});
