import { expect, type Locator, type Page, test } from '@playwright/test';

import type { TerminalLimits } from '../src/api';
import type { StandbySettingsView } from '../src/standby';
import { openMockedProject } from './open-mocked-project';
import { installTerminalFixture } from './terminal-feedback-fixture';
import { expectOnTextEdge } from './text-edge-geometry';

const wide = { width: 1440, height: 900 };
const toast = (page: Page) => page.locator('[data-app-toast]');
const storedStandby: StandbySettingsView = {
  defaults: { enabled: true, idle_minutes: 15 },
  configured: { enabled: null, idle_minutes: null },
  effective: { enabled: true, idle_minutes: 15 },
};
const storedLimits: TerminalLimits = {
  physical_memory_bytes: 16 * 1024 ** 3,
  defaults: { history_lines: 5_000, replay_bytes: 960_000, warm_terminals: 12 },
  configured: { history_lines: null, replay_bytes: null, warm_terminals: null },
  effective: { history_lines: 5_000, replay_bytes: 960_000, warm_terminals: 12 },
};
const standbyChange = { enabled: false, idle_minutes: 15 };
const limitsChange = { history_lines: 2_500, replay_bytes: null, warm_terminals: null };
const standbySwitch = (section: Locator) => section.getByRole('switch', { name: 'Enter standby when idle' });
const terminalHistory = (section: Locator) => section.locator('kui-select[name="terminal-history-lines"]');

const settings = [
  {
    name: 'Standby',
    category: 'General',
    component: 'standby-settings',
    endpoint: 'standby-settings',
    before: storedStandby,
    change: standbyChange,
    after: {
      ...storedStandby,
      configured: standbyChange,
      effective: standbyChange,
    },
    disable: (section: Locator) => expect(standbySwitch(section)).toBeDisabled(),
    choose: (section: Locator) => standbySwitch(section).click(),
    stored: (section: Locator, changed: boolean) => expect(standbySwitch(section)).toBeChecked({ checked: !changed }),
  },
  {
    name: 'Terminal memory',
    category: 'Terminal memory',
    component: 'terminal-memory-settings',
    endpoint: 'terminal-limits',
    before: storedLimits,
    change: limitsChange,
    after: {
      ...storedLimits,
      configured: limitsChange,
      effective: { ...storedLimits.effective, history_lines: 2_500, replay_bytes: 480_000 },
    },
    disable: (section: Locator, loading: boolean) =>
      loading
        ? expect(terminalHistory(section)).toHaveCount(0)
        : expect(terminalHistory(section)).toHaveAttribute('disabled', ''),
    choose: async (section: Locator) => {
      const history = terminalHistory(section);
      await history.locator('.kui-select__trigger').click();
      await history.getByRole('option', { name: '2,500 lines', exact: true }).click();
    },
    stored: (section: Locator, changed: boolean) =>
      expect(terminalHistory(section)).toHaveJSProperty('value', changed ? '2500' : 'default'),
  },
];

async function openSettings(page: Page, spec: (typeof settings)[number]): Promise<Locator> {
  await page.setViewportSize(wide);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByLabel('Settings View').click();
  await page
    .getByRole('navigation', { name: 'App Settings' })
    .getByRole('button', { name: spec.category, exact: true })
    .click();
  const section = page.locator(`[data-component="${spec.component}"]`);
  await expect(section.getByRole('heading', { name: spec.name, exact: true })).toBeVisible();
  return section;
}

/** HS2-R9EDXN: the inline message starts on the section heading's text edge, wide → 390 → wide. */
async function textEdgeStep(page: Page, section: Locator, message: Locator, state: string) {
  await test.step(`HS2-R9EDXN ${state} message sits on the section text edge, wide → 390 → wide`, async () => {
    const heading = section.getByRole('heading').first();
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [label, width] of [
        ['1440', 1440],
        ['900', 900],
        ['390', 390],
        ['1440-return', 1440],
      ] as const) {
        await page.setViewportSize({ width, height: 900 });
        await message.scrollIntoViewIfNeeded();
        await expectOnTextEdge(message, heading);
        await page.screenshot({
          path: test.info().outputPath(`hs2-r9edxn-${state}-${scheme}-${label}.png`),
          animations: 'disabled',
        });
      }
    }
    await page.emulateMedia({ colorScheme: 'light' });
    await page.setViewportSize(wide);
  });
}

async function captureWidths(
  page: Page,
  section: Locator,
  state: string,
  check: () => Promise<void>,
  narrowEvidence = section,
) {
  for (const [index, viewport] of [wide, { width: 1100, height: 900 }, { width: 390, height: 844 }, wide].entries()) {
    await page.setViewportSize(viewport);
    if (viewport.width === 390) {
      await expect(page.getByRole('button', { name: 'Show Settings Sidebar', exact: true })).toBeVisible();
    }
    await check();
    await (viewport.width === 390 ? narrowEvidence : section).scrollIntoViewIfNeeded();
    const box = await section.boundingBox();
    expect(box).toBeTruthy();
    expect(box!.x).toBeGreaterThanOrEqual(0);
    expect(box!.x + box!.width).toBeLessThanOrEqual(viewport.width);
    await page.screenshot({
      path: test.info().outputPath(`hs2-z10cyv-${state}-${viewport.width}${index === 3 ? '-after-390' : ''}.png`),
      animations: 'disabled',
    });
  }
}

for (const spec of settings) {
  test(`HS2-Z10CYV ${spec.name} keeps loading and unavailable reads inline`, async ({ page }) => {
    await installTerminalFixture(page);
    let releaseRead!: () => void;
    const pending = new Promise<void>((resolve) => {
      releaseRead = resolve;
    });
    const writes: unknown[] = [];
    const unavailable = `${spec.name} settings are unavailable on this server.`;
    await page.route(`**/${spec.endpoint}`, async (route) => {
      if (route.request().method() === 'PUT') writes.push(route.request().postDataJSON());
      await pending;
      await route.fulfill({ status: 404, json: { error: unavailable } });
    });
    try {
      const requested = page.waitForRequest(
        (request) => request.url().endsWith(`/${spec.endpoint}`) && request.method() === 'GET',
      );
      const section = await openSettings(page, spec);
      await requested;
      await captureWidths(page, section, 'loading', async () => {
        await spec.disable(section, true);
        await expect(section.getByRole('alert')).toHaveCount(0);
        await expect(toast(page)).toHaveCount(0);
      });
      releaseRead();
      const readError = section.getByRole('alert');
      await captureWidths(
        page,
        section,
        'unavailable',
        async () => {
          await spec.disable(section, false);
          await expect(readError).toHaveText(unavailable);
          await expect(toast(page)).toHaveCount(0);
        },
        readError,
      );
      await textEdgeStep(page, section, readError, 'unavailable');
      expect(writes).toEqual([]);
    } finally {
      releaseRead();
    }
  });

  test(`HS2-Z10CYV ${spec.name} toasts a rejected save and keeps its inline record`, async ({ page }) => {
    await installTerminalFixture(page);
    const refusal = 'The settings store rejected the change.';
    const failure = `Could not save ${spec.name === 'Standby' ? 'Standby' : 'terminal memory'} settings. ${refusal}`;
    let answer = spec.before;
    const writes: unknown[] = [];
    await page.route(`**/${spec.endpoint}`, async (route) => {
      if (route.request().method() === 'PUT') {
        writes.push(route.request().postDataJSON());
        if (writes.length === 1) return route.fulfill({ status: 409, json: { error: refusal } });
        answer = spec.after;
      }
      await route.fulfill({ json: answer });
    });
    const section = await openSettings(page, spec);
    await spec.stored(section, false);
    const recovered = page.waitForResponse(
      (response) => response.url().endsWith(`/${spec.endpoint}`) && response.request().method() === 'GET',
    );
    await spec.choose(section);
    await recovered;
    await spec.stored(section, false);
    const announced = toast(page).filter({ hasText: failure });
    await expect(announced).toHaveCount(1);
    await expect(announced).toBeVisible();
    const saveError = section.getByText(failure, { exact: true });
    await expect(saveError).toBeVisible();
    await section.scrollIntoViewIfNeeded();
    await page.screenshot({ path: test.info().outputPath('hs2-z10cyv-save-toast.png'), animations: 'disabled' });
    await expect(announced).toHaveCount(0);
    await captureWidths(
      page,
      section,
      'save-failed',
      async () => {
        await expect(saveError).toBeVisible();
        await spec.stored(section, false);
      },
      saveError,
    );
    await textEdgeStep(page, section, saveError, 'save-failed');

    await spec.choose(section);
    await expect(saveError).toHaveCount(0);
    await spec.stored(section, true);
    expect(writes).toEqual([spec.change, spec.change]);
    await captureWidths(page, section, 'saved', () => spec.stored(section, true));
  });
}
