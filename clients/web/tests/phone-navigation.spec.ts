import { expect, type Page, test } from '@playwright/test';

import { mockLayeredProjects, openProjects } from './layered-projects-fixture';
import { openDemoProject } from './mobile-project-fixture';

/** HS2-AZTESX: below the phone breakpoint the work area is a navigation stack that pushes what the
 * desktop shows in the right rail or the reader modal. Every step goes through the shipped app. */

const stack = (page: Page) => page.locator('#app-compact-navigation');
const activeView = (page: Page) =>
  stack(page).locator('[data-nav-key][data-nav-active="true"]:not([data-nav-exiting]):not([data-nav-chrome-copy])');
const row = (page: Page, slug: string) =>
  page.locator(`[data-action="select-ticket-row"][data-ticket-slug="${slug}"]`).first();
const back = (page: Page) => page.locator('#app-compact-navigation [data-nav-back]').first();

async function openOnPhone(page: Page, width: number, mutations: Parameters<typeof mockLayeredProjects>[1] = []) {
  await mockLayeredProjects(page, mutations);
  // The project tabs fold into a Select on a phone; open the three projects at a desktop width.
  await page.setViewportSize({ width: 1200, height: 844 });
  await openProjects(page);
  await page.setViewportSize({ width, height: 844 });
  await expect(page.locator('section#app')).toHaveAttribute('data-compact-navigation-active', 'true');
}

for (const width of [390, 768] as const) {
  test(`HS2-AZTESX pushes a tapped ticket and linked tickets at any depth, and Back pops them at ${width}`, async ({
    page,
  }) => {
    await openOnPhone(page, width);
    // The phone has no right rail, reader modal, or scrim.
    await expect(page.locator('#app-right-rail')).toHaveCount(0);
    await expect(page.locator('.app-shell__scrim')).toHaveCount(0);
    const historyStart = await page.evaluate(() => history.length);

    await row(page, 'KF-ROOT01').click();
    await expect(activeView(page)).toHaveAttribute('data-nav-key', 'reader:workspace-reader');
    await expect(page.locator('dialog[data-reader-dialog]')).toHaveCount(0);
    const pushed = activeView(page);
    await expect(pushed.getByRole('heading', { name: 'Original workspace selection' })).toBeVisible();
    // No Minimize or Close: Back dismisses the pushed view.
    await expect(pushed.getByRole('button', { name: 'Minimize Ticket Reader' })).toHaveCount(0);
    await expect(page.getByRole('button', { name: 'Close Ticket Reader' })).toHaveCount(0);
    await expect(back(page)).toHaveAccessibleName('Back to Queue');
    expect(await page.evaluate(() => history.length)).toBe(historyStart + 1);

    // A linked ticket from another project pushes another view naming its project.
    await pushed.getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
    const linked = activeView(page);
    await expect(linked).toContainText('First linked reader');
    await expect(linked).toContainText('Hot Sheet 2');
    await expect(back(page)).toHaveAccessibleName('Back to KF-ROOT01');
    // And a link inside that one pushes a third view.
    await linked.getByRole('link', { name: '@third-project/HS2-LINK01' }).click();
    await expect(activeView(page)).toContainText('Same slug, different project');
    await expect(activeView(page)).toContainText('Deep Work');
    await expect(stack(page).locator('[data-nav-key^="reader:"]')).toHaveCount(3);
    expect(await page.evaluate(() => history.length)).toBe(historyStart + 3);
    await expect(stack(page).locator('[data-nav-revealed="true"]')).toHaveCount(0);
    await page.screenshot({
      path: test.info().outputPath(`hs2-aztesx-linked-depth-${width}.png`),
      animations: 'disabled',
    });

    // Kerf's Back pops one view.
    await back(page).click();
    await expect(activeView(page)).toContainText('First linked reader');
    // The browser's Back (Android Back, the iOS edge swipe) pops the next.
    await page.goBack();
    await expect(activeView(page)).toHaveAttribute('data-nav-key', 'reader:workspace-reader');
    await page.goBack();
    await expect(stack(page).locator('[data-nav-key^="reader:"]')).toHaveCount(0);
    // Back keeps the selection and returns focus to the originating row.
    await expect(row(page, 'KF-ROOT01')).toHaveAttribute('aria-selected', 'true');
    await expect(row(page, 'KF-ROOT01')).toBeFocused();
  });
}

for (const activation of ['pointer', 'keyboard'] as const) {
  test(`opens a linked ticket on the first ${activation} activation after a note blur (HS2-SWSSGB)`, async ({
    page,
  }, testInfo) => {
    const mutations: Parameters<typeof mockLayeredProjects>[1] = [],
      draft = 'A synthetic workspace note with an unfinished second line.\nThe draft is still in progress.';
    await openOnPhone(page, 390, mutations);
    await row(page, 'KF-ROOT01').click();
    await expect(activeView(page)).toHaveAttribute('data-nav-key', 'reader:workspace-reader');

    const reader = activeView(page),
      composer = reader.getByRole('textbox', { name: 'New note' }),
      pane = reader.locator('[data-scroll-clearance="block-end"] > .kui-pane__content'),
      link = reader.getByRole('link', { name: '@target-project/HS2-LINK01' });
    await reader.locator('[data-action="add-ticket-note"]').first().click();
    await expect(composer).toBeFocused();
    await composer.fill(draft);
    await pane.evaluate((element) => {
      element.scrollTo({ top: element.scrollHeight, behavior: 'instant' });
    });
    expect(mutations).toEqual([]);

    let linkLookups = 0;
    page.on('request', (request) => {
      const url = new URL(request.url());
      if (url.pathname.includes('/project-api/target-project/') && url.searchParams.get('text') === 'HS2-LINK01')
        linkLookups += 1;
    });

    if (activation === 'pointer') {
      await link.hover();
      await page.mouse.down();
      await page.mouse.move(10, 10);
      await page.mouse.up();
      await expect(composer).toBeFocused();
      expect(mutations).toEqual([]);
      expect(linkLookups).toBe(0);
      await link.click();
    } else {
      await link.focus();
      await expect(link).toBeFocused();
      await page.keyboard.press('Enter');
    }
    await expect(activeView(page)).toContainText('First linked reader');
    expect(linkLookups).toBe(1);
    await expect
      .poll(() => mutations.map(({ projectId, ticketId, patch }) => [projectId, ticketId, patch.note]))
      .toEqual([['source-project', 'git-source:source', draft]]);
    await page.screenshot({ path: testInfo.outputPath(`hs2-swssgb-${activation}-390.png`), animations: 'disabled' });
  });
}

test('HS2-AZTESX resets the stack on a row tap and settles history on reload', async ({ page }) => {
  await openOnPhone(page, 390);
  await row(page, 'KF-ROOT01').click();
  await activeView(page).getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
  await expect(activeView(page)).toContainText('First linked reader');
  await back(page).click();
  await back(page).click();
  await expect(stack(page).locator('[data-nav-key^="reader:"]')).toHaveCount(0);
  // A row tap pushes just that ticket: the list plus one view.
  await row(page, 'KF-ROOT01').click();
  await expect(stack(page).locator('[data-nav-key^="reader:"]')).toHaveCount(1);
  await expect(back(page)).toHaveAccessibleName('Back to Queue');
  // Forward history into a closed view lands back on the stack's top.
  await back(page).click();
  await expect(stack(page).locator('[data-nav-key^="reader:"]')).toHaveCount(0);
  await expect
    .poll(() =>
      page.evaluate(() => (history.state as { hotsheetPhoneNavigation?: number } | null)?.hotsheetPhoneNavigation ?? 0),
    )
    .toBe(0);
});

test('HS2-AZTESX keeps an unsent draft through Back and saves it', async ({ page }) => {
  const mutations: Parameters<typeof mockLayeredProjects>[1] = [];
  await openOnPhone(page, 390, mutations);
  await row(page, 'KF-ROOT01').click();
  await activeView(page).getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
  const linked = activeView(page);
  await linked.getByText('Continue to').click();
  await linked.getByRole('textbox', { name: 'Ticket details' }).fill('Phone draft survives Back.');
  await back(page).click();
  await expect(activeView(page)).toHaveAttribute('data-nav-key', 'reader:workspace-reader');
  await expect
    .poll(() =>
      mutations.some(
        (item) => item.projectId === 'target-project' && item.patch.details === 'Phone draft survives Back.',
      ),
    )
    .toBe(true);
});

test('HS2-AZTESX keeps the list and leaves the desktop layout unchanged at 1440', async ({ page }) => {
  await mockLayeredProjects(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await openProjects(page);
  await expect(page.locator('section#app')).not.toHaveAttribute('data-compact-navigation-active', 'true');
  await expect(page.locator('#app-right-rail')).toBeVisible();
  await expect(page.locator('#app-right-rail')).toContainText('Original workspace selection');
  const historyStart = await page.evaluate(() => history.length);
  await row(page, 'KF-ROOT01').dblclick();
  await expect(page.getByRole('dialog', { name: 'Read and edit KF-ROOT01 in Kerf' })).toBeVisible();
  expect(await page.evaluate(() => history.length)).toBe(historyStart);
  // 1440 → 390 → 1440: the open reader becomes the pushed view and back again.
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(activeView(page)).toHaveAttribute('data-nav-key', 'reader:workspace-reader');
  await page.setViewportSize({ width: 1440, height: 900 });
  await expect(page.getByRole('dialog', { name: 'Read and edit KF-ROOT01 in Kerf' })).toBeVisible();
});

for (const width of [390, 768] as const)
  test(`HS2-AZTESX keeps the list scroll and never pushes a multi-selection at ${width}`, async ({ page }) => {
    await page.setViewportSize({ width, height: 700 });
    await openDemoProject(page, false, 40);
    await expect(row(page, 'HS2-M30')).toBeAttached();
    const scroller = () =>
      row(page, 'HS2-M30').evaluate((element) => {
        let node: HTMLElement | null = element.parentElement;
        while (node && !(node.scrollHeight > node.clientHeight && getComputedStyle(node).overflowY !== 'visible'))
          node = node.parentElement;
        return node ? node.scrollTop : -1;
      });
    await row(page, 'HS2-M30').scrollIntoViewIfNeeded();
    const before = await scroller();
    expect(before).toBeGreaterThan(0);
    await row(page, 'HS2-M30').click();
    await expect(activeView(page)).toHaveAttribute('data-nav-key', 'reader:workspace-reader');
    await back(page).click();
    await expect(stack(page).locator('[data-nav-key^="reader:"]')).toHaveCount(0);
    expect(await scroller()).toBe(before);
    await expect(row(page, 'HS2-M30')).toHaveAttribute('aria-selected', 'true');
    // Range and toggle selections never push; bulk actions stay in the toolbar.
    await row(page, 'HS2-M32').click({ modifiers: ['Shift'] });
    await row(page, 'HS2-M28').click({ modifiers: ['ControlOrMeta'] });
    await expect(page.locator('[data-action="select-ticket-row"][aria-selected="true"]')).toHaveCount(4);
    await expect(stack(page).locator('[data-nav-key^="reader:"]')).toHaveCount(0);
  });
