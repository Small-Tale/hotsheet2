import { expect, test } from '@playwright/test';

import { isMobileViewport } from '../src/mobile-layout';
import { desktopApp, dialog, openNewTicket } from './desktop-draft-files-fixture';

// The real server lists every pending ask machine-wide; each project tab must badge only the asks whose
// checkout permission identity names that project (HS2-H8TDMP).
test('shows the project tab bell only on projects with their own pending permissions (HS2-H8TDMP)', async ({
  context,
  baseURL,
}) => {
  test.setTimeout(120_000);
  const app = await desktopApp(context, baseURL!);
  const pending = new Set<AbortController>();
  try {
    const page = await app.launch();
    await openNewTicket(page, true);
    await dialog(page).getByRole('button', { name: 'Cancel', exact: true }).click();
    const first = app.server.checkoutId,
      other = await app.addProject(page);
    // A hook's ask stays open until it is answered; aborting it withdraws the prompt like a closed hook.
    const ask = (checkout: string, action: string) => {
      const controller = new AbortController();
      pending.add(controller);
      const answer = fetch(`${app.server.url}/permissions/ask`, {
        method: 'POST',
        headers: { 'content-type': 'application/json', 'X-Hotsheet-Secret': app.server.secret },
        body: JSON.stringify({
          project: `checkout:${checkout}`,
          connection: `synthetic-${checkout}`,
          tool: 'Bash',
          action,
        }),
        signal: controller.signal,
      })
        .then((response) => response.json() as Promise<{ decision: string }>)
        .catch(() => ({ decision: 'withdrawn' }))
        .finally(() => {
          pending.delete(controller);
        });
      return {
        answer,
        withdraw: () => {
          controller.abort();
        },
      };
    };
    const projectTab = (name: string) =>
      page
        .locator('[data-tab-kind="project"]')
        .filter({ has: page.locator('.kui-tab-bar-item__name', { hasText: new RegExp(`^${name}$`, 'u') }) });
    const bell = (name: string) => projectTab(name).locator('.project-tab__notification');
    // Absence is only meaningful once both projects have read the feed that holds the latest change.
    const refreshed = () =>
      Promise.all(
        [first, other].map((checkout) =>
          page.waitForResponse(
            (response) =>
              response.url().includes(`/__hotsheet/project-api/${checkout}/permissions`) &&
              response.request().method() === 'GET',
          ),
        ),
      );
    const expectBells = async (firstLabel: string | undefined, otherLabel: string | undefined) => {
      for (const [name, label] of [
        ['drafts', firstLabel],
        ['other-project', otherLabel],
      ] as const)
        if (label) await expect(bell(name)).toHaveAttribute('aria-label', label);
        else await expect(bell(name)).toHaveCount(0);
    };
    const popup = page.locator('[data-component="permission-request-popup"]');

    // One ask in the unselected first project badges only that tab.
    let read = refreshed();
    const firstAsk = ask(first, 'echo synthetic first project');
    await read;
    await expectBells('1 pending notification', undefined);
    await expect(popup).toContainText('synthetic first project');

    // Asks in different projects count toward their own project only.
    const otherAsk = ask(other, 'echo synthetic other project one');
    const otherSecond = ask(other, 'echo synthetic other project two');
    await expectBells('1 pending notification', '2 pending notifications');

    // Answering the first project's ask clears its bell and leaves the other project's count.
    await expect(popup).toContainText('synthetic first project');
    read = refreshed();
    await popup.getByRole('button', { name: 'Deny', exact: true }).click();
    await read;
    expect(await firstAsk.answer).toEqual({ decision: 'deny' });
    await expectBells(undefined, '2 pending notifications');

    // A withdrawn ask clears from its project, and a new ask badges the first project again.
    read = refreshed();
    otherSecond.withdraw();
    await read;
    await expectBells(undefined, '1 pending notification');
    read = refreshed();
    const again = ask(first, 'echo synthetic first project again');
    await read;
    await expectBells('1 pending notification', '1 pending notification');

    // Switching projects keeps each tab's own count.
    await projectTab('drafts').getByRole('tab').click();
    await expectBells('1 pending notification', '1 pending notification');
    otherAsk.withdraw();
    again.withdraw();
    await expectBells(undefined, undefined);
  } finally {
    for (const controller of pending) controller.abort();
    await app.stop();
  }
});

// HS2-90JEXX: on a phone the project tabs become the Project select; each option and the closed
// trigger carry the same per-project bell and count the tabs show at wide widths. Each option's
// count is a warning choice badge, and its accessible name spells it (HS2-49NJRA).
test('shows per-project pending permission bells in the phone Project select (HS2-90JEXX)', async ({
  context,
  baseURL,
}, testInfo) => {
  test.setTimeout(150_000);
  const app = await desktopApp(context, baseURL!);
  const pending = new Set<AbortController>();
  try {
    const page = await app.launch();
    await openNewTicket(page, true);
    await dialog(page).getByRole('button', { name: 'Cancel', exact: true }).click();
    const first = app.server.checkoutId,
      other = await app.addProject(page);
    const ask = (checkout: string, action: string) => {
      const controller = new AbortController();
      pending.add(controller);
      void fetch(`${app.server.url}/permissions/ask`, {
        method: 'POST',
        headers: { 'content-type': 'application/json', 'X-Hotsheet-Secret': app.server.secret },
        body: JSON.stringify({
          project: `checkout:${checkout}`,
          connection: `synthetic-${checkout}`,
          tool: 'Bash',
          action,
        }),
        signal: controller.signal,
      })
        .catch(() => undefined)
        .finally(() => {
          pending.delete(controller);
        });
      return () => {
        controller.abort();
      };
    };
    await page.setViewportSize({ width: 390, height: 844 });
    const select = page.getByRole('combobox', { name: 'Project' }),
      triggerBell = page.locator('[data-project-notification-count]'),
      option = (name: string) => page.getByRole('option', { name: new RegExp(`^${name}(?: |$)`, 'u') });
    const expectOptions = async (drafts: string, otherProject: string) => {
      await select.focus();
      await page.keyboard.press('ArrowDown');
      await expect(option('drafts')).toHaveAccessibleName(drafts);
      await expect(option('other-project')).toHaveAccessibleName(otherProject);
      for (const [name, accessible] of [
        ['drafts', drafts],
        ['other-project', otherProject],
      ] as const) {
        // The visible label stays the project name; the count shows only as the warning badge.
        await expect(option(name)).not.toContainText('pending');
        const count = / (\d+) pending notifications?$/u.exec(accessible)?.[1];
        const badge = option(name).locator('.kui-select__option-badge');
        if (count === undefined) await expect(badge).toHaveCount(0);
        else {
          await expect(badge).toBeVisible();
          await expect(badge).toHaveAttribute('data-tone', 'warning');
          await expect(badge).toHaveText(count);
        }
      }
      await page.keyboard.press('Escape');
      await expect(page.getByRole('listbox', { name: 'Project', exact: true })).toBeHidden();
    };
    // The selected other-project has nothing pending; drafts' request shows on its own option only.
    const withdrawFirst = ask(first, 'echo synthetic first project');
    await expectOptions('drafts — 1 pending notification', 'other-project');
    await expect(triggerBell).toHaveCount(0);
    await page.screenshot({ path: testInfo.outputPath('hs2-90jexx-narrow-closed.png'), animations: 'disabled' });
    await select.focus();
    await page.keyboard.press('ArrowDown');
    await expect(option('drafts')).toBeVisible();
    await page.screenshot({ path: testInfo.outputPath('hs2-90jexx-narrow-open.png'), animations: 'disabled' });
    await page.keyboard.press('Escape');

    // Requests in the selected project show on its trigger and its option, each project counting its own.
    const withdrawOther = ask(other, 'echo synthetic other project one');
    const withdrawOtherSecond = ask(other, 'echo synthetic other project two');
    await expect(triggerBell).toHaveAttribute('data-project-notification-count', '2');
    await expect(triggerBell).toHaveAccessibleName('2 pending notifications');
    await expectOptions('drafts — 1 pending notification', 'other-project — 2 pending notifications');
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await select.focus();
      await page.keyboard.press('ArrowDown');
      await expect(option('other-project')).toBeVisible();
      await page.screenshot({
        path: testInfo.outputPath(`hs2-90jexx-narrow-open-both-${scheme}.png`),
        animations: 'disabled',
      });
      await page.keyboard.press('Escape');
    }
    await page.emulateMedia({ colorScheme: 'light' });

    // Wide shows the same counts on the tabs; back to narrow keeps the select in step.
    for (const [label, width] of [
      ['wide', 1280],
      ['medium', 900],
      ['narrow-again', 390],
    ] as const) {
      await page.setViewportSize({ width, height: 844 });
      if (!isMobileViewport(width))
        await expect(
          page
            .locator('[data-tab-kind="project"]')
            .filter({ has: page.locator('.kui-tab-bar-item__name', { hasText: /^other-project$/u }) })
            .locator('.project-tab__notification'),
        ).toHaveAttribute('aria-label', '2 pending notifications');
      else await expect(triggerBell).toHaveAttribute('data-project-notification-count', '2');
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
      await page.screenshot({ path: testInfo.outputPath(`hs2-90jexx-${label}.png`), animations: 'disabled' });
      if (isMobileViewport(width)) {
        // Each picker width keeps the option badges beside their names (HS2-49NJRA).
        await expectOptions('drafts — 1 pending notification', 'other-project — 2 pending notifications');
        await select.focus();
        await page.keyboard.press('ArrowDown');
        await expect(option('other-project')).toBeVisible();
        await page.screenshot({ path: testInfo.outputPath(`hs2-49njra-${label}-open.png`), animations: 'disabled' });
        await page.keyboard.press('Escape');
      }
    }
    // The phone popup covers the strip; ignoring each prompt uncovers the closed trigger's bell and count.
    const popup = page.locator('[data-component="permission-request-popup"]');
    while (await popup.isVisible()) await popup.getByRole('button', { name: 'Ignore', exact: true }).first().click();
    await expect(triggerBell).toBeVisible();
    await expect(triggerBell).toHaveAttribute('data-project-notification-count', '2');
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await page.screenshot({
        path: testInfo.outputPath(`hs2-90jexx-narrow-trigger-${scheme}.png`),
        animations: 'disabled',
      });
    }
    await page.emulateMedia({ colorScheme: 'light' });
    await page.setViewportSize({ width: 1280, height: 844 });
    await expect(page.locator('[data-tab-kind="project"] .project-tab__notification')).toHaveCount(2);
    await page.screenshot({ path: testInfo.outputPath('hs2-90jexx-wide-again.png'), animations: 'disabled' });
    await page.setViewportSize({ width: 390, height: 844 });

    // Withdrawn requests clear their own project's count; the last one clears every bell.
    withdrawOtherSecond();
    await expect(triggerBell).toHaveAttribute('data-project-notification-count', '1');
    await expectOptions('drafts — 1 pending notification', 'other-project — 1 pending notification');
    withdrawFirst();
    await expectOptions('drafts', 'other-project — 1 pending notification');
    withdrawOther();
    await expect(triggerBell).toHaveCount(0);
    await expectOptions('drafts', 'other-project');
  } finally {
    for (const controller of pending) controller.abort();
    await app.stop();
  }
});
