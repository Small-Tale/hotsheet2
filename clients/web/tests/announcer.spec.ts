import { expect, test } from '@playwright/test';

import { openDemoProject } from './mobile-project-fixture';
import { expectProjectSidebarLayout } from './project-sidebar-layout';
import { activityEvent, type ServerActivity } from './server-event-fixtures';
import { waitForSettledMotion } from './settled-motion';

/** Choose `choice` in the announcer settings menu's `submenu` (HS2-PRCC6V), or a top-level item. */
async function chooseAnnouncerSetting(
  page: import('@playwright/test').Page,
  overlay: import('@playwright/test').Locator,
  submenu: string | undefined,
  choice: string,
) {
  await overlay.getByRole('button', { name: 'Announcer Settings' }).click();
  if (submenu) {
    await page.getByRole('menuitem', { name: submenu, exact: true }).click();
    await page.getByRole('menuitemcheckbox', { name: choice, exact: true }).click();
  } else await page.getByRole('menuitem', { name: choice, exact: true }).click();
  await expect(page.getByRole('menuitem', { name: 'Speed', exact: true })).toBeHidden();
}

test('HS2-6PZ35D keeps the phone announcer toggle in the sidebar rail', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await openDemoProject(page);
  await expect(page.locator('[data-project-dialog]')).not.toBeVisible();
  const launch = page.getByRole('button', { name: 'Announcer', exact: true });
  // A phone keeps the announcer in the overlay rail, leaving its one-row toolbar to search (HS2-RDFY4A).
  await expect(launch).toBeHidden();
  await expect(page.locator('[data-component="project-tab-bar"] [data-announcer-action="open"]')).toHaveCount(0);
  await page.getByRole('button', { name: 'Show Project Sidebar' }).click();
  await expect(launch).toBeVisible();
  expect(await launch.evaluate((node) => Boolean(node.closest('[data-region-id="app-left-rail"]')))).toBe(true);
  await expect(launch).toHaveAttribute('aria-pressed', 'false');
  if (process.env.ANNOUNCER_VISUAL_CAPTURE)
    await page.screenshot({
      path: `${process.env.ANNOUNCER_VISUAL_CAPTURE}/hs2-announcer-launch-narrow.png`,
      animations: 'disabled',
    });
  await launch.click();
  await expect(launch).toHaveAttribute('aria-pressed', 'true');
  await expect(page.locator('[data-component="announcer-overlay"]')).toContainText('No activity');
  await expect(page.locator('[data-component="announcer-overlay"] [aria-label="Close Announcer"]')).toHaveCount(0);
  await launch.click();
  await expect(launch).toHaveAttribute('aria-pressed', 'false');
  await expect(page.locator('[data-component="announcer-overlay"]')).toHaveCount(0);
});

test('HS2-BS0XFK docks the announcer under a resizable separator in the sidebar footer', async ({ page }) => {
  const captureDir = process.env.ANNOUNCER_VISUAL_CAPTURE;
  await page.setViewportSize({ width: 1280, height: 800 });
  await openDemoProject(page);
  await page.route('**/checkouts/demo-checkout/activity**', (route) =>
    route.fulfill({
      json: [
        {
          store_id: 'synthetic-store',
          event: {
            id: 'dock-1',
            ts: '2026-11-01T01:00:00Z',
            tool: 'codex',
            kind: 'decision',
            summary: 'codex decided: keep the synthetic sample short',
            importance: 'high',
          },
        },
      ],
    }),
  );
  const rail = page.locator('aside[data-region-id="app-left-rail"]');
  const launch = page.getByRole('button', { name: 'Announcer', exact: true });
  await launch.click();
  const overlay = page.locator('[data-component="announcer-overlay"]');
  await expect(overlay).toHaveAttribute('data-presentation', 'docked');
  await expect(overlay).toContainText('keep the synthetic sample short');
  const dock = rail.getByRole('region', { name: 'Announcer Dock' });
  const handle = page.getByRole('separator', { name: 'Resize Announcer Dock' });
  await expect(dock).toBeVisible();
  // The separator sits between the drive row and the section, and the section reaches the rail's bottom.
  const drive = await rail
    .getByRole('button', { name: /Drive with/ })
    .first()
    .boundingBox();
  const handleBox = await handle.boundingBox();
  const dockBox = await dock.boundingBox();
  const railBox = await rail.boundingBox();
  if (!drive || !handleBox || !dockBox || !railBox) throw new Error('Docked announcer must be measurable');
  // The separator's hit area straddles its line; the line (the handle's center) lies below the drive row.
  expect(handleBox.y + handleBox.height / 2).toBeGreaterThanOrEqual(drive.y + drive.height);
  expect(Math.abs(handleBox.y + handleBox.height / 2 - dockBox.y)).toBeLessThanOrEqual(2);
  expect(Math.round(dockBox.y + dockBox.height)).toBeLessThanOrEqual(Math.round(railBox.y + railBox.height));
  expect(dockBox.width).toBeGreaterThan(railBox.width - 24);
  const initial = Number(await handle.getAttribute('aria-valuenow'));
  expect(initial).toBe(232);
  if (captureDir) await page.screenshot({ path: `${captureDir}/hs2-bs0xfk-docked-wide.png` });
  // Keyboard resize grows the section upward, by step and to its bound.
  await handle.focus();
  await page.keyboard.press('ArrowUp');
  await expect(handle).toHaveAttribute('aria-valuenow', String(initial + 16));
  await page.keyboard.press('Shift+ArrowUp');
  await expect(handle).toHaveAttribute('aria-valuenow', String(initial + 80));
  await expect.poll(async () => Math.round((await dock.boundingBox())?.height ?? 0)).toBe(initial + 80);
  // Pointer drag on the separator: down shrinks.
  const grip = await handle.boundingBox();
  if (!grip) throw new Error('Separator must be measurable');
  await page.mouse.move(grip.x + grip.width / 2, grip.y + grip.height / 2);
  // The separator stays on top of the section it resizes (a press at its line reaches the handle).
  expect(
    await page.evaluate(
      ([x, y]) => document.elementFromPoint(x!, y!)?.getAttribute('aria-label'),
      [grip.x + grip.width / 2, grip.y + grip.height / 2],
    ),
  ).toBe('Resize Announcer Dock');
  await page.mouse.down();
  await page.mouse.move(grip.x + grip.width / 2, grip.y + grip.height / 2 + 60, { steps: 6 });
  await page.mouse.up();
  await expect(handle).toHaveAttribute('aria-valuenow', String(initial + 20));
  // The height is the device's: it survives closing, reopening, and a reload.
  await launch.click();
  await expect(overlay).toHaveCount(0);
  await launch.click();
  await expect(handle).toHaveAttribute('aria-valuenow', String(initial + 20));
  await page.reload();
  await page.getByRole('button', { name: 'Announcer', exact: true }).click();
  await expect(page.getByRole('separator', { name: 'Resize Announcer Dock' })).toHaveAttribute(
    'aria-valuenow',
    String(initial + 20),
  );
  // At a short window the sidebar's views stay reachable above the section.
  await page.setViewportSize({ width: 1280, height: 600 });
  const queue = rail.getByRole('navigation', { name: 'Ticket Views' }).getByText('Queue', { exact: true });
  await queue.scrollIntoViewIfNeeded();
  await expect(queue).toBeInViewport();
  const views = await queue.boundingBox();
  const shortDock = await dock.boundingBox();
  if (!views || !shortDock) throw new Error('Views and dock must be measurable');
  expect(views.y + views.height).toBeLessThanOrEqual(shortDock.y);
  if (captureDir) await page.screenshot({ path: `${captureDir}/hs2-bs0xfk-docked-short.png` });
  // The phone drawer docks it while open; closing the drawer leaves the corner card on screen.
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute('data-mobile', 'true');
  await expect(overlay).toHaveAttribute('data-presentation', 'corner');
  await expect
    .poll(() => overlay.evaluate((node) => node.getBoundingClientRect().right <= window.innerWidth))
    .toBe(true);
  if (captureDir) {
    // Captures wait for the Workbench's rail motion across the desktop/phone boundary to settle.
    await waitForSettledMotion(page);
    await page.screenshot({ path: `${captureDir}/hs2-bs0xfk-corner-narrow.png` });
  }
  await page.getByRole('button', { name: 'Show Project Sidebar' }).click();
  await expect(overlay).toHaveAttribute('data-presentation', 'docked');
  await expect(overlay).toHaveCount(1);
  if (captureDir) {
    await expectProjectSidebarLayout(page, true);
    await waitForSettledMotion(page);
    await page.screenshot({ path: `${captureDir}/hs2-bs0xfk-docked-narrow.png` });
  }
  await page.setViewportSize({ width: 1280, height: 800 });
  await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute('data-mobile', 'false');
  await expect(overlay).toHaveCount(1);
  if (captureDir) {
    await waitForSettledMotion(page);
    await page.screenshot({ path: `${captureDir}/hs2-bs0xfk-return-wide.png` });
  }
});

test('HS2-EYW4H8 HS2-YF8P38 shows toggle states and keeps two spaced control groups', async ({ page }) => {
  const captureDir = process.env.ANNOUNCER_VISUAL_CAPTURE;
  await page.setViewportSize({ width: 1280, height: 800 });
  await openDemoProject(page);
  await page.route('**/checkouts/demo-checkout/activity**', (route) => route.fulfill({ json: [] }));
  await page.getByRole('button', { name: 'Announcer', exact: true }).click();
  const overlay = page.locator('[data-component="announcer-overlay"]');
  const controls = overlay.locator('[data-component="toolbar"][aria-label="Announcer Controls"]');
  const live = controls.getByRole('button', { name: 'Live', exact: true });
  const audio = controls.getByRole('button', { name: 'Audio', exact: true });
  const paint = (button: typeof live) =>
    button.evaluate((node) => {
      const style = getComputedStyle(node);
      return `${style.backgroundColor}|${style.boxShadow}`;
    });
  // Off and on differ in pressed state and painted chrome, and Audio's icon changes with it.
  await expect(live).toHaveAttribute('aria-pressed', 'false');
  await expect(audio).toHaveAttribute('aria-pressed', 'true');
  const liveOff = await paint(live);
  const audioOn = await paint(audio);
  expect(liveOff).not.toBe(audioOn);
  await expect(audio.locator('[data-lucide="volume-2"]')).toHaveCount(1);
  await live.click();
  await audio.click();
  await expect(live).toHaveAttribute('aria-pressed', 'true');
  await expect(audio).toHaveAttribute('aria-pressed', 'false');
  await expect(audio.locator('[data-lucide="volume-x"]')).toHaveCount(1);
  // Away from the pointer's hover surface, once the chrome transition settles, the states swap paint.
  await page.mouse.move(0, 0);
  await expect.poll(() => paint(live)).toBe(audioOn);
  await expect.poll(() => paint(audio)).toBe(liveOff);
  if (captureDir) await overlay.screenshot({ path: `${captureDir}/hs2-eyw4h8-toggles-on-off.png` });
  await live.click();
  await audio.click();
  await expect(live).toHaveAttribute('aria-pressed', 'false');
  await expect(audio).toHaveAttribute('aria-pressed', 'true');
  // Playback hugs the start and the toggles hug the end; widening only grows the gap between them.
  type Box = { x: number; y: number; width: number; height: number };
  type Boxes = { bar: Box; playback: Box; narration: Box; settings: Box };
  const measure = async () => {
    for (const region of [
      controls,
      controls.getByRole('group', { name: 'Playback' }),
      controls.getByRole('group', { name: 'Narration' }),
      controls.getByRole('group', { name: 'Announcer Settings' }),
    ])
      await expect(region).toBeVisible();
    // Right after Expand the toolbar briefly has no box (HS2-T184N6), and Pop Out and the corner
    // presentation remount the announcer, so one-off boundingBox() calls taken between a visibility
    // check and a remount could read a group without a box (HS2-KRQ5XM). Read all four in one frame
    // and retry until each has a box.
    let boxes: Partial<Boxes> = {};
    await expect
      .poll(
        async () => {
          boxes = await controls.evaluate((toolbar) => {
            const box = (node: Element | null) => {
              const rect = node?.getBoundingClientRect();
              return rect && rect.width > 0 && rect.height > 0
                ? { x: rect.x, y: rect.y, width: rect.width, height: rect.height }
                : undefined;
            };
            const group = (name: string) => box(toolbar.querySelector(`[role="group"][aria-label="${name}"]`));
            return {
              bar: box(toolbar),
              playback: group('Playback'),
              narration: group('Narration'),
              settings: group('Announcer Settings'),
            };
          });
          return Object.values(boxes).filter(Boolean).length;
        },
        { message: 'Announcer controls must be measurable' },
      )
      .toBe(4);
    const { bar, playback, narration, settings } = boxes as Boxes;
    // One row: the groups share a vertical center even in the narrow docked section.
    expect(Math.abs(playback.y + playback.height / 2 - (narration.y + narration.height / 2))).toBeLessThanOrEqual(1);
    return {
      start: playback.x - bar.x,
      // The settings menu (HS2-PRCC6V) joins the toggles' end of the toolbar.
      end: bar.x + bar.width - (settings.x + settings.width),
      gap: narration.x - (playback.x + playback.width),
      playback: Math.round(playback.width),
      narration: Math.round(narration.width),
    };
  };
  const docked = await measure();
  await page.getByRole('button', { name: 'Hide Project Sidebar' }).click();
  await expect(overlay).toHaveAttribute('data-presentation', 'corner');
  // The compact corner card also keeps one unclipped row of controls.
  const corner = await measure();
  const card = await overlay.locator('.announcer__panel').boundingBox();
  const bar = await controls.boundingBox();
  if (!card || !bar) throw new Error('Announcer card must be measurable');
  expect(bar.y + bar.height).toBeLessThanOrEqual(card.y + card.height + 0.5);
  expect(corner.playback).toBe(docked.playback);
  // Expand belongs to the detached surface (HS2-51X25Z): pop out, then expand.
  await expect(overlay.getByRole('button', { name: 'Expand Announcer' })).toHaveCount(0);
  await overlay.getByRole('button', { name: 'Pop Out Announcer' }).click();
  await page.locator('#announcer-floating').getByRole('button', { name: 'Expand Announcer' }).click();
  await expect(overlay).toHaveAttribute('data-expanded', 'true');
  const expanded = await measure();
  expect(expanded.gap).toBeGreaterThan(docked.gap + 200);
  expect(expanded.playback).toBe(docked.playback);
  expect(expanded.narration).toBe(docked.narration);
  for (const layout of [docked, expanded]) {
    expect(layout.start).toBeLessThanOrEqual(16);
    expect(layout.end).toBeLessThanOrEqual(16);
  }
  if (captureDir) await overlay.screenshot({ path: `${captureDir}/hs2-yf8p38-expanded-groups.png` });
  await page.locator('#announcer-floating').getByRole('button', { name: 'Reattach Announcer' }).click();
});

test('HS2-PRCC6V sets voice, speed, and clears history from the settings menu', async ({ page }) => {
  const captureDir = process.env.ANNOUNCER_VISUAL_CAPTURE;
  await page.addInitScript(() => {
    const spoken: { text: string; rate: number; voice?: string }[] = [];
    Object.defineProperty(window, '__announcerSpoken', { value: spoken });
    Object.defineProperty(window, 'SpeechSynthesisUtterance', {
      configurable: true,
      value: class {
        rate = 1;
        voice?: { name: string };
        onstart?: () => void;
        onend?: () => void;
        constructor(readonly text: string) {}
      },
    });
    const voices = [
      { name: 'Synthetic Alto', lang: 'en-US' },
      { name: 'Synthetic Bass', lang: 'en-GB' },
      { name: 'Synthetique', lang: 'fr-FR' },
    ];
    Object.defineProperty(window, 'speechSynthesis', {
      configurable: true,
      value: {
        cancel() {},
        getVoices: () => voices,
        addEventListener() {},
        removeEventListener() {},
        speak(utterance: { text: string; rate: number; voice?: { name: string }; onend?: () => void }) {
          spoken.push({ text: utterance.text, rate: utterance.rate, voice: utterance.voice?.name });
          queueMicrotask(() => utterance.onend?.());
        },
      },
    });
    Object.defineProperty(navigator, 'language', { configurable: true, get: () => 'en-US' });
  });
  await page.setViewportSize({ width: 1280, height: 800 });
  await openDemoProject(page);
  await page.route('**/tts/providers', (route) => route.fulfill({ json: [] }));
  await page.route('**/checkouts/demo-checkout/activity**', (route) =>
    route.fulfill({
      json: [
        {
          store_id: 'synthetic-store',
          event: {
            id: 'set-1',
            ts: '2026-11-01T01:00:00Z',
            tool: 'codex',
            kind: 'decision',
            summary: 'codex decided: keep the synthetic sample short',
            importance: 'high',
          },
        },
      ],
    }),
  );
  const launch = page.getByRole('button', { name: 'Announcer', exact: true });
  await launch.click();
  const overlay = page.locator('[data-component="announcer-overlay"]');
  await expect(overlay).toContainText('keep the synthetic sample short');
  // No permanent voice row: the settings button sits with the toggles at the toolbar's end.
  await expect(overlay.getByRole('combobox')).toHaveCount(0);
  const settings = overlay.getByRole('button', { name: 'Announcer Settings' });
  const audioBox = await overlay.getByRole('button', { name: 'Audio', exact: true }).boundingBox();
  const settingsBox = await settings.boundingBox();
  if (!audioBox || !settingsBox) throw new Error('Announcer controls must be measurable');
  expect(settingsBox.x).toBeGreaterThan(audioBox.x + audioBox.width - 1);
  expect(Math.abs(settingsBox.y + settingsBox.height / 2 - (audioBox.y + audioBox.height / 2))).toBeLessThanOrEqual(1);
  await settings.click();
  await page.getByRole('menuitem', { name: 'Voice', exact: true }).click();
  await expect(page.getByRole('menuitemcheckbox', { name: 'Browser voice', exact: true })).toHaveAttribute(
    'aria-checked',
    'true',
  );
  await expect(page.getByRole('menuitemcheckbox', { name: 'Synthetic Alto', exact: true })).toBeVisible();
  await expect(page.getByRole('menuitemcheckbox', { name: 'Synthetique', exact: true })).toHaveCount(0);
  if (captureDir) await page.screenshot({ path: `${captureDir}/hs2-prcc6v-voice-menu.png`, animations: 'disabled' });
  await page.keyboard.press('Escape');
  await page.keyboard.press('Escape');
  await chooseAnnouncerSetting(page, overlay, 'Voice', 'Synthetic Bass');
  await chooseAnnouncerSetting(page, overlay, 'Speed', '1.5×');
  await overlay.getByRole('button', { name: 'Play Narration' }).click();
  const spoken = () => page.evaluate(() => (window as unknown as { __announcerSpoken: unknown[] }).__announcerSpoken);
  await expect
    .poll(spoken)
    .toEqual([{ text: 'For demo, I decided: keep the synthetic sample short', rate: 1.5, voice: 'Synthetic Bass' }]);
  // Settings are the device's: they survive a reload.
  await page.reload();
  await page.getByRole('button', { name: 'Announcer', exact: true }).click();
  await overlay.getByRole('button', { name: 'Announcer Settings' }).click();
  await page.getByRole('menuitem', { name: 'Speed', exact: true }).click();
  await expect(page.getByRole('menuitemcheckbox', { name: '1.5×', exact: true })).toHaveAttribute(
    'aria-checked',
    'true',
  );
  if (captureDir) await page.screenshot({ path: `${captureDir}/hs2-prcc6v-speed-menu.png`, animations: 'disabled' });
  await page.keyboard.press('Escape');
  await page.keyboard.press('Escape');
  await overlay.getByRole('button', { name: 'Play Narration' }).click();
  await expect.poll(async () => JSON.stringify(await spoken())).toContain('"rate":1.5,"voice":"Synthetic Bass"');
  // Clear history empties the reel and keeps it cleared across closing and reopening.
  await chooseAnnouncerSetting(page, overlay, undefined, 'Clear history');
  await expect(overlay).toContainText('No activity');
  await launch.click();
  await launch.click();
  await expect(overlay).toContainText('No activity');
  await expect(overlay).not.toContainText('keep the synthetic sample short');
  await overlay.getByRole('button', { name: 'Announcer Settings' }).click();
  await expect(page.getByRole('menuitem', { name: 'Clear history', exact: true })).toBeDisabled();
  await page.keyboard.press('Escape');
  if (captureDir) await page.screenshot({ path: `${captureDir}/hs2-prcc6v-docked-wide.png` });
});

test('HS2-CEZVSE lists the server engine voices in the announcer settings menu', async ({ page }) => {
  const captureDir = process.env.ANNOUNCER_VISUAL_CAPTURE;
  await page.addInitScript(() => {
    Object.defineProperty(navigator, 'language', { configurable: true, get: () => 'en-US' });
    Object.defineProperty(URL, 'createObjectURL', { configurable: true, value: () => 'blob:synthetic-speech' });
    Object.defineProperty(URL, 'revokeObjectURL', { configurable: true, value: () => undefined });
    Object.defineProperty(window, 'Audio', {
      configurable: true,
      value: class {
        onended?: () => void;
        onerror?: () => void;
        constructor(readonly src: string) {}
        play() {
          return Promise.resolve();
        }
        pause() {}
      },
    });
  });
  await page.setViewportSize({ width: 1280, height: 800 });
  await openDemoProject(page);
  await page.route('**/tts/providers', (route) => route.fulfill({ json: ['macos-say'] }));
  const voiceReads: string[] = [];
  await page.route('**/tts/voices**', (route) => {
    voiceReads.push(new URL(route.request().url()).searchParams.get('provider') ?? '');
    return route.fulfill({
      json: [
        { name: 'Synthetic Server Alto', lang: 'en-US' },
        { name: 'Synthetic Server Bass (English (UK))', lang: 'en-GB' },
        { name: 'Synthetique Serveur', lang: 'fr-FR' },
      ],
    });
  });
  await page.route('**/tts/synthesize', (route) =>
    route.fulfill({ status: 200, contentType: 'audio/wav', body: Buffer.from('synthetic audio') }),
  );
  await page.route('**/checkouts/demo-checkout/activity**', (route) =>
    route.fulfill({
      json: [
        {
          store_id: 'synthetic-store',
          event: {
            id: 'voice-1',
            ts: '2026-11-01T01:00:00Z',
            tool: 'codex',
            kind: 'decision',
            summary: 'codex decided: keep the synthetic sample short',
            importance: 'high',
          },
        },
      ],
    }),
  );
  const launch = page.getByRole('button', { name: 'Announcer', exact: true });
  await launch.click();
  const overlay = page.locator('[data-component="announcer-overlay"]');
  await expect(overlay).toContainText('keep the synthetic sample short');
  // The browser engine reads no server voices.
  expect(voiceReads).toEqual([]);
  await chooseAnnouncerSetting(page, overlay, 'Voice', 'Mac voice on server');
  await expect.poll(() => voiceReads).toEqual(['macos-say']);

  const openVoiceMenu = async () => {
    await overlay.getByRole('button', { name: 'Announcer Settings' }).click();
    await page.getByRole('menuitem', { name: 'Voice', exact: true }).click();
  };
  const closeMenus = async () => {
    await page.keyboard.press('Escape');
    await page.keyboard.press('Escape');
    await expect(page.getByRole('menuitem', { name: 'Speed', exact: true })).toBeHidden();
  };
  await openVoiceMenu();
  await expect(page.getByRole('menuitemcheckbox', { name: 'Mac voice on server', exact: true })).toHaveAttribute(
    'aria-checked',
    'true',
  );
  await expect(page.getByRole('menuitemcheckbox', { name: 'Default voice', exact: true })).toHaveAttribute(
    'aria-checked',
    'true',
  );
  await expect(page.getByRole('menuitemcheckbox', { name: 'Synthetic Server Alto', exact: true })).toBeVisible();
  await expect(
    page.getByRole('menuitemcheckbox', { name: 'Synthetic Server Bass (English (UK))', exact: true }),
  ).toBeVisible();
  // Only voices for the page's language are offered.
  await expect(page.getByRole('menuitemcheckbox', { name: 'Synthetique Serveur', exact: true })).toHaveCount(0);
  if (captureDir)
    await page.screenshot({ path: `${captureDir}/hs2-cezvse-server-voices-wide.png`, animations: 'disabled' });
  await closeMenus();

  await chooseAnnouncerSetting(page, overlay, 'Voice', 'Synthetic Server Bass (English (UK))');
  const serverSpeech = page.waitForRequest('**/tts/synthesize');
  await overlay.getByRole('button', { name: 'Play Narration' }).click();
  expect((await serverSpeech).postDataJSON()).toMatchObject({
    provider: 'macos-say',
    voice: 'Synthetic Server Bass (English (UK))',
    text: 'For demo, I decided: keep the synthetic sample short',
  });

  // The chosen server voice survives a reload, and the menu reads the voices again.
  await page.reload();
  await page.getByRole('button', { name: 'Announcer', exact: true }).click();
  await expect.poll(() => voiceReads.length).toBe(2);
  await openVoiceMenu();
  await expect(
    page.getByRole('menuitemcheckbox', { name: 'Synthetic Server Bass (English (UK))', exact: true }),
  ).toHaveAttribute('aria-checked', 'true');
  await closeMenus();

  for (const [name, width, height] of [
    ['medium', 768, 900],
    ['narrow', 390, 844],
    ['wide-again', 1280, 800],
  ] as const) {
    await page.setViewportSize({ width, height });
    if (name === 'narrow' && !(await overlay.isVisible()))
      await page.getByRole('button', { name: 'Show Project Sidebar' }).click();
    await expect(overlay).toBeVisible();
    await openVoiceMenu();
    const choice = page.getByRole('menuitemcheckbox', { name: 'Synthetic Server Alto', exact: true });
    await expect(choice).toBeVisible();
    const box = await choice.boundingBox();
    if (!box) throw new Error('The server voice choice must be measurable');
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width).toBeLessThanOrEqual(width);
    if (captureDir)
      await page.screenshot({ path: `${captureDir}/hs2-cezvse-server-voices-${name}.png`, animations: 'disabled' });
    await closeMenus();
  }

  // Back on the browser engine, the server voices leave the menu.
  await chooseAnnouncerSetting(page, overlay, 'Voice', 'Browser voice');
  await openVoiceMenu();
  await expect(page.getByRole('menuitemcheckbox', { name: 'Synthetic Server Alto', exact: true })).toHaveCount(0);
  await closeMenus();
});

test('HS2-7YD7S9 grows the current item instead of listing history', async ({ page }) => {
  const captureDir = process.env.ANNOUNCER_VISUAL_CAPTURE;
  await page.setViewportSize({ width: 1280, height: 800 });
  await openDemoProject(page);
  const long = Array.from(
    { length: 14 },
    (_, at) => `Synthetic step ${at + 1} kept the sample deliberately short.`,
  ).join(' ');
  await page.route('**/checkouts/demo-checkout/activity**', (route) =>
    route.fulfill({
      json: ['one', 'two', 'three'].map((id, at) => ({
        store_id: 'synthetic-store',
        event: {
          id,
          ts: `2026-11-01T01:0${at}:00Z`,
          tool: 'codex',
          kind: 'decision',
          summary: at === 2 ? long : `codex decided: synthetic choice ${id}`,
          importance: 'high',
        },
      })),
    }),
  );
  const launch = page.getByRole('button', { name: 'Announcer', exact: true });
  await page.getByRole('button', { name: 'Hide Project Sidebar' }).click();
  await launch.click();
  const overlay = page.locator('[data-component="announcer-overlay"]');
  await expect(overlay).toContainText('synthetic choice one');
  const screen = overlay.locator('.announcer__screen');
  const compact = await screen.boundingBox();
  // Expand belongs to the detached surface (HS2-51X25Z): pop out, then expand.
  await overlay.getByRole('button', { name: 'Pop Out Announcer' }).click();
  await page.locator('#announcer-floating').getByRole('button', { name: 'Expand Announcer' }).click();
  await expect(overlay).toHaveAttribute('data-expanded', 'true');
  // HS2-F880FN: the moved manual popover reopens after the expanded render settles.
  await expect(page.locator('#announcer-floating:popover-open')).toBeVisible();
  await expect(overlay.getByRole('list')).toHaveCount(0);
  await expect(overlay.getByRole('button', { name: /synthetic choice/ })).toHaveCount(0);
  const panel = await overlay.locator('.announcer__panel').boundingBox();
  const grown = await screen.boundingBox();
  if (!compact || !grown || !panel) throw new Error('Announcer must be measurable');
  // The current item's area takes the expanded card's spare height.
  expect(grown.height).toBeGreaterThan(compact.height * 3);
  expect(grown.height).toBeGreaterThan(panel.height * 0.6);
  // Previous and next still reach every item without the list.
  await overlay.getByRole('button', { name: 'Next Activity' }).click();
  await overlay.getByRole('button', { name: 'Next Activity' }).click();
  await expect(overlay).toContainText('Synthetic step 14');
  await expect.poll(() => screen.evaluate((node) => node.scrollHeight <= node.clientHeight)).toBe(true);
  await overlay.getByRole('button', { name: 'Previous Activity' }).click();
  await expect(overlay).toContainText('synthetic choice two');
  if (captureDir) await overlay.screenshot({ path: `${captureDir}/hs2-7yd7s9-expanded.png` });
  // On a short window the card stays inside the viewport and the item area scrolls rather than the page.
  await page.setViewportSize({ width: 1280, height: 420 });
  await expect
    .poll(() => overlay.locator('.announcer__panel').evaluate((node) => node.getBoundingClientRect().bottom))
    .toBeLessThanOrEqual(420);
});

test('HS2-YJK0G9 shows announcer items as Markdown with monospaced commands', async ({ page }) => {
  const captureDir = process.env.ANNOUNCER_VISUAL_CAPTURE;
  await page.setViewportSize({ width: 1280, height: 800 });
  await openDemoProject(page);
  await page.route('**/checkouts/demo-checkout/activity**', (route) =>
    route.fulfill({
      json: [
        {
          store_id: 'synthetic-store',
          event: {
            id: 'md-1',
            ts: '2026-11-01T01:00:00Z',
            tool: 'claude',
            kind: 'command',
            summary:
              "claude ran `cat > /tmp/synthetic/sample.md <<'EOF' ## Result synthetic-package bumped in lockstep` and **pushed** it",
            importance: 'high',
          },
        },
      ],
    }),
  );
  await page.getByRole('button', { name: 'Announcer', exact: true }).click();
  const overlay = page.locator('[data-component="announcer-overlay"]');
  const code = overlay.locator('[data-component="markdown-preview"] code').first();
  await expect(code).toContainText("cat > /tmp/synthetic/sample.md <<'EOF' ## Result");
  await expect(overlay.locator('[data-component="markdown-preview"] strong')).toHaveText('pushed');
  await expect(overlay).not.toContainText('`cat');
  const fonts = await code.evaluate((node) => {
    const prose = node.closest('[data-component="markdown-preview"]');
    return { code: getComputedStyle(node).fontFamily, prose: prose ? getComputedStyle(prose).fontFamily : '' };
  });
  expect(fonts.code).not.toBe(fonts.prose);
  expect(fonts.code.toLowerCase()).toMatch(/mono|menlo|courier|consolas/);
  // A long command wraps inside the narrow docked section instead of widening it.
  await expect
    .poll(() => overlay.locator('.announcer__screen').evaluate((node) => node.scrollWidth <= node.clientWidth))
    .toBe(true);
  if (captureDir) await overlay.screenshot({ path: `${captureDir}/hs2-yjk0g9-markdown-docked.png` });
});

test('HS2-R5Q2GY speaks a summary instead of the literal command', async ({ page }) => {
  await page.addInitScript(() => {
    const spoken: string[] = [];
    Object.defineProperty(window, '__announcerSpoken', { value: spoken });
    Object.defineProperty(window, 'SpeechSynthesisUtterance', {
      configurable: true,
      value: class {
        onend?: () => void;
        constructor(readonly text: string) {}
      },
    });
    Object.defineProperty(window, 'speechSynthesis', {
      configurable: true,
      value: {
        cancel() {},
        speak(utterance: { text: string; onend?: () => void }) {
          spoken.push(utterance.text);
          queueMicrotask(() => utterance.onend?.());
        },
      },
    });
  });
  await page.setViewportSize({ width: 1280, height: 800 });
  await openDemoProject(page);
  const literal = "cat > /tmp/synthetic/ft.md <<'EOF' ## Result synthetic-package bumped";
  await page.route('**/checkouts/demo-checkout/activity**', (route) =>
    route.fulfill({
      json: [
        {
          store_id: 'synthetic-store',
          event: {
            id: 'cmd-1',
            ts: '2026-11-01T01:00:00Z',
            tool: 'claude',
            kind: 'command',
            summary: `claude ran \`${literal}\``,
            detail: { command: literal },
            importance: 'high',
          },
        },
      ],
    }),
  );
  await page.getByRole('button', { name: 'Announcer', exact: true }).click();
  const overlay = page.locator('[data-component="announcer-overlay"]');
  // The display keeps the precise command (HS2-YJK0G9); speech summarizes it.
  await expect(overlay.locator('[data-component="markdown-preview"] code')).toContainText(literal);
  await overlay.getByRole('button', { name: 'Play Narration' }).click();
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { __announcerSpoken: string[] }).__announcerSpoken))
    .toEqual(['For demo, I wrote ft.md.']);
});

test('HS2-NKE7RB speaks what a tool call does, not its raw tool id', async ({ page }) => {
  await page.addInitScript(() => {
    const spoken: string[] = [];
    Object.defineProperty(window, '__announcerSpoken', { value: spoken });
    Object.defineProperty(window, 'SpeechSynthesisUtterance', {
      configurable: true,
      value: class {
        onend?: () => void;
        constructor(readonly text: string) {}
      },
    });
    Object.defineProperty(window, 'speechSynthesis', {
      configurable: true,
      value: {
        cancel() {},
        speak(utterance: { text: string; onend?: () => void }) {
          spoken.push(utterance.text);
          queueMicrotask(() => utterance.onend?.());
        },
      },
    });
  });
  await page.setViewportSize({ width: 1280, height: 800 });
  await openDemoProject(page);
  const literal = 'mcp__hotsheet__hotsheet_update';
  await page.route('**/checkouts/demo-checkout/activity**', (route) =>
    route.fulfill({
      json: [
        {
          store_id: 'synthetic-store',
          event: {
            id: 'cmd-1',
            ts: '2026-11-01T01:00:00Z',
            tool: 'claude',
            kind: 'tool_call',
            summary: `claude called ${literal}`,
            detail: { name: literal },
            importance: 'high',
          },
        },
      ],
    }),
  );
  await page.getByRole('button', { name: 'Announcer', exact: true }).click();
  const overlay = page.locator('[data-component="announcer-overlay"]');
  // The display keeps the precise tool id; speech says what it did.
  await expect(overlay.locator('[data-component="markdown-preview"]')).toContainText(literal);
  await overlay.getByRole('button', { name: 'Play Narration' }).click();
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { __announcerSpoken: string[] }).__announcerSpoken))
    .toEqual(['For demo, I updated a ticket.']);
});

test('HS2-3K5CDJ plays long server narration in order and cancels the remaining parts', async ({ page }) => {
  await page.addInitScript(() => {
    const audio: { end: () => void; paused: boolean }[] = [];
    const released: string[] = [];
    let urlCount = 0;
    Object.defineProperty(window, '__serverNarration', { value: { audio, released } });
    Object.defineProperty(URL, 'createObjectURL', {
      configurable: true,
      value: () => `blob:synthetic-speech-${++urlCount}`,
    });
    Object.defineProperty(URL, 'revokeObjectURL', {
      configurable: true,
      value: (url: string) => released.push(url),
    });
    Object.defineProperty(window, 'Audio', {
      configurable: true,
      value: class {
        onended?: () => void;
        readonly record = { end: () => {}, paused: false };
        play() {
          const ended = this.onended;
          this.record.end = () => ended?.();
          audio.push(this.record);
          return Promise.resolve();
        }
        pause() {
          this.record.paused = true;
        }
      },
    });
  });
  await page.setViewportSize({ width: 1280, height: 800 });
  await openDemoProject(page);
  const spoken = 'I checked the café sample. ' + 'The café sample still works. '.repeat(420).trimEnd();
  await page.route('**/checkouts/demo-checkout/activity**', (route) =>
    route.fulfill({
      json: [
        {
          store_id: 'synthetic-store',
          event: {
            id: 'long-server-voice',
            ts: '2026-11-01T01:00:00Z',
            tool: 'codex',
            kind: 'note',
            summary: 'Checked the synthetic café sample',
            detail: { milestone: 'initial_thoughts', spoken, speak: true },
            importance: 'high',
          },
        },
      ],
    }),
  );
  await page.route('**/tts/providers', (route) => route.fulfill({ json: ['fake'] }));
  await page.route('**/tts/voices**', (route) =>
    route.fulfill({ json: [{ name: 'Synthetic Server Alto', lang: 'en-US' }] }),
  );
  const requests: { text: string; provider: string; voice: string }[] = [];
  await page.route('**/tts/synthesize', (route) => {
    requests.push(route.request().postDataJSON());
    return route.fulfill({ contentType: 'audio/wav', body: Buffer.from('synthetic audio') });
  });

  type ServerNarration = {
    __serverNarration: { audio: { end: () => void; paused: boolean }[]; released: string[] };
  };
  const nativeAudio = () =>
    page.evaluate(() => {
      const { audio, released } = (window as unknown as ServerNarration).__serverNarration;
      return { paused: audio.map((entry) => entry.paused), released };
    });
  const finish = (index: number) =>
    page.evaluate((part) => (window as unknown as ServerNarration).__serverNarration.audio.at(part)?.end(), index);

  await page.getByRole('button', { name: 'Announcer', exact: true }).click();
  const overlay = page.locator('[data-component="announcer-overlay"]');
  await expect(overlay).toContainText('Checked the synthetic café sample');
  await chooseAnnouncerSetting(page, overlay, 'Voice', 'fake');
  await chooseAnnouncerSetting(page, overlay, 'Voice', 'Synthetic Server Alto');
  const play = overlay.getByRole('button', { name: 'Play Narration' });
  const stop = overlay.getByRole('button', { name: 'Stop Narration' });

  await play.click();
  await expect.poll(nativeAudio).toEqual({ paused: [false], released: [] });
  expect(requests).toHaveLength(1);
  await finish(0);
  await expect.poll(nativeAudio).toEqual({ paused: [false, false], released: ['blob:synthetic-speech-1'] });
  await expect(stop).toBeVisible();
  expect(requests).toHaveLength(2);
  expect(requests.map((request) => request.text).join('')).toBe(`For demo, ${spoken}`);
  for (const request of requests) {
    expect(request).toMatchObject({ provider: 'fake', voice: 'Synthetic Server Alto' });
    expect(Buffer.byteLength(request.text)).toBeLessThanOrEqual(10_000);
  }
  await finish(1);
  await expect(play).toBeVisible();

  await play.click();
  await expect.poll(async () => (await nativeAudio()).paused).toEqual([false, false, false]);
  await stop.click();
  await finish(2);
  await expect(play).toBeVisible();
  expect(await nativeAudio()).toEqual({
    paused: [false, false, true],
    released: ['blob:synthetic-speech-1', 'blob:synthetic-speech-2', 'blob:synthetic-speech-3'],
  });
  expect(requests).toHaveLength(3);
});

test('HS2-MR8GA4 names the project when the announcer starts talking about it', async ({ page }) => {
  await page.addInitScript(() => {
    const spoken: string[] = [];
    Object.defineProperty(window, '__announcerSpoken', { value: spoken });
    Object.defineProperty(window, 'SpeechSynthesisUtterance', {
      configurable: true,
      value: class {
        onend?: () => void;
        constructor(readonly text: string) {}
      },
    });
    Object.defineProperty(window, 'speechSynthesis', {
      configurable: true,
      value: {
        cancel() {},
        speak(utterance: { text: string; onend?: () => void }) {
          spoken.push(utterance.text);
          queueMicrotask(() => utterance.onend?.());
        },
      },
    });
  });
  await page.setViewportSize({ width: 1280, height: 800 });
  await openDemoProject(page);
  const event = (id: string, ts: string, script: string) => ({
    store_id: 'synthetic-store',
    event: {
      id,
      ts,
      tool: 'codex',
      kind: 'command',
      summary: `codex ran \`${script}\``,
      detail: { command: script },
      importance: 'high',
    },
  });
  await page.route('**/checkouts/demo-checkout/activity**', (route) =>
    route.fulfill({
      json: [
        event('mr-1', '2026-11-01T01:00:00Z', 'git commit -m synthetic'),
        event('mr-2', '2026-11-01T01:00:05Z', 'git push origin main'),
      ],
    }),
  );
  const launch = page.getByRole('button', { name: 'Announcer', exact: true });
  await launch.click();
  const overlay = page.locator('[data-component="announcer-overlay"]');
  const spoken = () => page.evaluate(() => (window as unknown as { __announcerSpoken: string[] }).__announcerSpoken);
  await overlay.getByRole('button', { name: 'Play Narration' }).click();
  await expect.poll(spoken).toEqual(['For demo, I committed changes.']);
  // The next utterance is about the same project, so it is said without the project.
  await overlay.getByRole('button', { name: 'Next Activity' }).click();
  await overlay.getByRole('button', { name: 'Play Narration' }).click();
  await expect.poll(spoken).toEqual(['For demo, I committed changes.', 'I pushed changes to main.']);
  // Reopened, the announcer names the project again before its first utterance.
  await launch.click();
  await launch.click();
  await overlay.getByRole('button', { name: 'Play Narration' }).click();
  await expect.poll(async () => (await spoken()).at(-1)).toMatch(/^For demo, I /);
});

test('HS2-5PSQJQ plays a retained cross-project digest in the real shell across sizes', async ({ page }) => {
  const captureDir = process.env.ANNOUNCER_VISUAL_CAPTURE;
  const settleViewport = async (mobile: boolean) => {
    await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute('data-mobile', String(mobile));
    if (mobile)
      await expect
        .poll(() =>
          page
            .locator('[data-component="project-tab-bar"]')
            .evaluate((node) => Math.round(node.getBoundingClientRect().left)),
        )
        .toBe(0);
    else
      await expect
        .poll(() =>
          page
            .locator('[data-workbench-rail="left"]')
            .evaluate((node) => Math.round(node.getBoundingClientRect().left)),
        )
        .toBe(0);
    await page.evaluate(() => {
      if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
      window.scrollTo(0, 0);
    });
    await expect.poll(() => page.evaluate(() => window.scrollX)).toBe(0);
    // Workbench slides the left rail across the desktop/mobile boundary; capture after the motion ends.
    await waitForSettledMotion(page);
  };
  await page.addInitScript(() => {
    const spoken: string[] = [];
    Object.defineProperty(window, '__announcerSpoken', { value: spoken });
    Object.defineProperty(window, 'SpeechSynthesisUtterance', {
      configurable: true,
      value: class {
        onstart?: () => void;
        onend?: () => void;
        onerror?: () => void;
        constructor(readonly text: string) {}
      },
    });
    Object.defineProperty(window, 'speechSynthesis', {
      configurable: true,
      value: {
        cancel() {},
        speak(utterance: { text: string; onstart?: () => void; onend?: () => void }) {
          spoken.push(utterance.text);
          utterance.onstart?.();
          queueMicrotask(() => utterance.onend?.());
        },
      },
    });
    Object.defineProperty(URL, 'createObjectURL', { configurable: true, value: () => 'blob:synthetic-speech' });
    Object.defineProperty(URL, 'revokeObjectURL', { configurable: true, value: () => {} });
    Object.defineProperty(window, 'Audio', {
      configurable: true,
      value: class {
        onended?: () => void;
        onerror?: () => void;
        constructor(readonly src: string) {}
        play() {
          spoken.push(`server:${this.src}`);
          return Promise.resolve();
        }
        pause() {}
      },
    });
  });
  await openDemoProject(page);
  await page.route('**/tts/providers', (route) => route.fulfill({ json: ['fake'] }));
  await page.route('**/tts/synthesize', (route) =>
    route.fulfill({ status: 200, contentType: 'audio/wav', body: Buffer.from('synthetic audio') }),
  );
  await page.route('**/checkouts/demo-checkout/activity**', (route) =>
    route.fulfill({
      json: [
        {
          store_id: 'synthetic-store',
          event: {
            id: 'A',
            ts: '2026-11-01T01:00:00Z',
            tool: 'codex',
            kind: 'edit',
            summary: 'Updated the synthetic sample file',
            detail: { path: 'src/sample.ts', operation: 'fileChange', before: 'const n = 1;', after: 'const n = 2;' },
            importance: 'normal',
          },
        },
      ],
    }),
  );
  let diffReads = 0;
  await page.route('**/checkouts/demo-checkout/activity/current-diff', (route) => {
    diffReads += 1;
    return route.fulfill({
      json: { diff: 'diff --git a/src/sample.ts b/src/sample.ts\n+const n = 2;', truncated: false },
    });
  });

  const launch = page.getByRole('button', { name: 'Announcer', exact: true });
  await expect(launch).toBeVisible();
  expect(await launch.evaluate((node) => Boolean(node.closest('[data-region-id="app-left-rail"]')))).toBe(true);
  await launch.click();
  await expect(launch).toHaveAttribute('aria-pressed', 'true');
  const overlay = page.locator('[data-component="announcer-overlay"]');
  await expect(overlay).toContainText('Updated the synthetic sample file');
  await expect(overlay).toContainText('src/sample.ts');
  await expect(overlay).not.toContainText('const n = 1;');
  await expect(overlay).not.toContainText('const n = 2;');
  expect(diffReads).toBe(0);
  const currentDiffRequest = page.waitForRequest('**/checkouts/demo-checkout/activity/current-diff');
  await overlay.getByRole('button', { name: 'View current diff' }).click();
  expect((await currentDiffRequest).postDataJSON()).toEqual({ path: 'src/sample.ts' });
  expect(diffReads).toBe(1);
  await expect(overlay.getByLabel('Current working-tree diff')).toContainText('const n = 2;');
  await expect(overlay).toContainText('may differ from this edit');
  await overlay.getByRole('button', { name: 'Play Narration' }).click();
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { __announcerSpoken: string[] }).__announcerSpoken))
    .toEqual(['For demo, updated the synthetic sample file']);
  // Shown beside an open sidebar, the announcer docks in its footer without an expand control (HS2-BS0XFK).
  expect(await overlay.evaluate((node) => Boolean(node.closest('[data-region-id="app-left-rail"]')))).toBe(true);
  await expect(overlay.getByRole('button', { name: 'Expand Announcer' })).toHaveCount(0);
  // Hiding the sidebar keeps the announcer visible as its corner card; popped out, it expands (HS2-51X25Z).
  await page.getByRole('button', { name: 'Hide Project Sidebar' }).click();
  await expect(overlay).toHaveCount(1);
  expect(await overlay.evaluate((node) => Boolean(node.closest('[data-region-id="app-left-rail"]')))).toBe(false);
  await expect(overlay).toHaveAttribute('data-presentation', 'corner');
  await expect(overlay.getByRole('button', { name: 'Expand Announcer' })).toHaveCount(0);
  await overlay.getByRole('button', { name: 'Pop Out Announcer' }).click();
  const floating = page.locator('#announcer-floating');
  await floating.getByRole('button', { name: 'Expand Announcer' }).click();
  // The expanded card has no voice rows; the engine is chosen in the settings menu (HS2-PRCC6V).
  await expect(overlay.getByRole('combobox')).toHaveCount(0);
  await expect(overlay.getByRole('textbox')).toHaveCount(0);
  await chooseAnnouncerSetting(page, overlay, 'Voice', 'fake');
  const serverSpeech = page.waitForRequest('**/tts/synthesize');
  await overlay.getByRole('button', { name: 'Play Narration' }).click();
  const serverRequest = (await serverSpeech).postDataJSON() as Record<string, unknown>;
  expect(serverRequest).toMatchObject({ provider: 'fake', text: 'Updated the synthetic sample file' });
  expect(serverRequest.voice).toBeUndefined();
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { __announcerSpoken: string[] }).__announcerSpoken))
    .toContain('server:blob:synthetic-speech');
  // HS2-7YD7S9: no history list; the expanded card gives its height to the current item.
  await expect(overlay.getByRole('list')).toHaveCount(0);
  await floating.getByRole('button', { name: 'Shrink Announcer' }).click();
  await floating.getByRole('button', { name: 'Reattach Announcer' }).click();
  await page.getByRole('button', { name: 'Show Project Sidebar' }).click();
  await expect(overlay).toHaveAttribute('data-presentation', 'docked');
  await settleViewport(false);
  if (captureDir) {
    await page.screenshot({ path: `${captureDir}/hs2-announcer-wide.png` });
    await overlay.screenshot({ path: `${captureDir}/hs2-announcer-panel-wide.png` });
  }

  await page.setViewportSize({ width: 768, height: 900 });
  await settleViewport(true);
  await expect
    .poll(() => overlay.evaluate((node) => node.getBoundingClientRect().right <= window.innerWidth))
    .toBe(true);
  if (captureDir) {
    await page.screenshot({ path: `${captureDir}/hs2-announcer-medium.png` });
    await overlay.screenshot({ path: `${captureDir}/hs2-announcer-panel-medium.png` });
  }

  await page.setViewportSize({ width: 390, height: 844 });
  await settleViewport(true);
  // The phone's closed overlay rail holds the toggle, off the one-row toolbar (HS2-RDFY4A).
  await expect(launch).toBeHidden();
  await expect
    .poll(() => overlay.evaluate((node) => node.getBoundingClientRect().right <= window.innerWidth))
    .toBe(true);
  if (captureDir) {
    await page.screenshot({ path: `${captureDir}/hs2-announcer-narrow.png` });
    await overlay.screenshot({ path: `${captureDir}/hs2-announcer-panel-narrow.png` });
  }
  await page.setViewportSize({ width: 1280, height: 800 });
  await settleViewport(false);
  if (captureDir) await page.screenshot({ path: `${captureDir}/hs2-announcer-return.png` });
  await expect(overlay.getByRole('button', { name: 'Close Announcer' })).toHaveCount(0);
  await launch.click();
  await expect(launch).toHaveAttribute('aria-pressed', 'false');
  await expect(overlay).toHaveCount(0);
  await launch.click();
  await expect(launch).toHaveAttribute('aria-pressed', 'true');
  await expect(overlay).toContainText('src/sample.ts');
  await expect(overlay).not.toContainText('const n = 2;');
  expect(diffReads).toBe(1);
  await page.getByRole('button', { name: 'Hide Project Sidebar' }).click();
  await expect(launch).toBeVisible();
  expect(await launch.evaluate((node) => Boolean(node.closest('[data-region-id="app-left-rail"]')))).toBe(false);
  await launch.click();
  await expect(launch).toHaveAttribute('aria-pressed', 'false');
  await expect(overlay).toHaveCount(0);
  await launch.click();
  await expect(overlay).toContainText('src/sample.ts');
  await page.getByRole('button', { name: 'Show Project Sidebar' }).click();
  await expect(launch).toBeVisible();
  expect(await launch.evaluate((node) => Boolean(node.closest('[data-region-id="app-left-rail"]')))).toBe(true);
});

test('HS2-5PSQJQ narrates a new live activity once after a replayable stream event', async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(window, 'WebSocket', { configurable: true, value: undefined });
    const spoken: string[] = [];
    Object.defineProperty(window, '__announcerSpoken', { value: spoken });
    Object.defineProperty(window, 'SpeechSynthesisUtterance', {
      configurable: true,
      value: class {
        onstart?: () => void;
        onend?: () => void;
        constructor(readonly text: string) {}
      },
    });
    Object.defineProperty(window, 'speechSynthesis', {
      configurable: true,
      value: {
        cancel() {},
        speak(utterance: { text: string; onstart?: () => void }) {
          spoken.push(utterance.text);
          utterance.onstart?.();
        },
      },
    });
  });
  await openDemoProject(page);
  await page.route('**/checkouts/demo-checkout/activity**', (route) => route.fulfill({ json: [] }));
  await page.route('**/checkouts/demo-checkout/activity/current-diff', (route) =>
    route.fulfill({ json: { diff: '+const live = false;', truncated: false } }),
  );
  let send = false;
  await page.route('**/ws/poll**', (route) => {
    if (!send) return route.fulfill({ json: { cursor: 0, events: [], overflow: false } });
    send = false;
    return route.fulfill({
      json: {
        cursor: 1,
        overflow: false,
        events: [
          {
            cursor: 1,
            ...activityEvent('synthetic-store', {
              id: 'live-1',
              ts: '2026-11-01T01:01:00Z',
              tool: 'codex',
              kind: 'edit',
              summary: 'Changed the synthetic live file',
              detail: { path: 'src/live.ts', diff: '+const live = true;' },
              importance: 'high',
            }),
          },
        ],
      },
    });
  });
  await page.getByRole('button', { name: 'Announcer' }).click();
  const overlay = page.locator('[data-component="announcer-overlay"]');
  await overlay.getByRole('button', { name: 'Live' }).click();
  send = true;
  await expect(overlay).toContainText('Changed the synthetic live file');
  await expect(overlay).not.toContainText('+const live = true;');
  await overlay.getByRole('button', { name: 'View current diff' }).click();
  await expect(overlay.getByLabel('Current working-tree diff')).toContainText('+const live = false;');
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { __announcerSpoken: string[] }).__announcerSpoken))
    .toEqual(['For demo, changed the synthetic live file']);
});

test('HS2-RKYCTP edits a live burst into an intent summary and speaks the headline', async ({ page }) => {
  await page.clock.install();
  await page.addInitScript(() => {
    Object.defineProperty(window, 'WebSocket', { configurable: true, value: undefined });
    const spoken: string[] = [];
    Object.defineProperty(window, '__announcerSpoken', { value: spoken });
    Object.defineProperty(window, 'SpeechSynthesisUtterance', {
      configurable: true,
      value: class {
        onstart?: () => void;
        onend?: () => void;
        constructor(readonly text: string) {}
      },
    });
    Object.defineProperty(window, 'speechSynthesis', {
      configurable: true,
      value: {
        cancel() {},
        speak(utterance: { text: string; onstart?: () => void; onend?: () => void }) {
          spoken.push(utterance.text);
          utterance.onstart?.();
          queueMicrotask(() => utterance.onend?.());
        },
      },
    });
  });
  await openDemoProject(page);
  await page.route('**/checkouts/demo-checkout/activity**', (route) => route.fulfill({ json: [] }));
  // Codex's real command shape: every command runs inside `zsh -lc`.
  const command = (id: string, script: string, detail: Record<string, unknown> = {}): ServerActivity => ({
    id,
    ts: '2026-11-01T01:01:00Z',
    tool: 'codex',
    kind: 'command',
    summary: `codex ran \`/bin/zsh -lc ${script}\``,
    detail: { command: `/bin/zsh -lc '${script}'`, ...detail },
    importance: 'normal',
  });
  const batches = [
    [
      command('b-1', 'cd /work && rg -n overlay src'),
      command('b-2', 'sed -n 1,80p src/reel.ts'),
      command('b-3', 'ls src'),
      command('b-4', 'git status --short'),
      command('b-5', 'cd clients/web && npx vitest run', { exit_code: 1 }),
    ],
    [command('b-6', 'rg -n failing src'), command('b-7', 'sed -n 1,40p src/speech.ts')],
  ];
  let cursor = 0;
  let release = 0;
  await page.route('**/ws/poll**', (route) => {
    const batch = release > 0 ? batches.shift() : undefined;
    if (!batch) return route.fulfill({ json: { cursor, events: [], overflow: false } });
    release -= 1;
    const events = batch.map((activity) => ({ cursor: ++cursor, ...activityEvent('synthetic-store', activity) }));
    return route.fulfill({ json: { cursor, overflow: false, events } });
  });
  const spoken = () => page.evaluate(() => (window as unknown as { __announcerSpoken: string[] }).__announcerSpoken);
  await page.getByRole('button', { name: 'Announcer' }).click();
  const overlay = page.locator('[data-component="announcer-overlay"]');
  await overlay.getByRole('button', { name: 'Live' }).click();
  release = 1;
  // Five events become two entries: the footwork summarized on screen but not said (HS2-G3HJZH), then
  // the failing test run said at once, by the agent in the first person.
  await expect.poll(spoken).toEqual(['For demo, I ran the unit tests, and they failed.']);
  await expect(overlay.locator('.announcer__count')).toHaveText('2 / 2');
  await overlay.getByRole('button', { name: 'Previous Activity' }).click();
  // The summary still lists every step it folded, with its precise command on screen.
  await expect(overlay.locator('[data-component="markdown-preview"] li')).toHaveCount(4);
  await expect(overlay).toContainText('rg -n overlay src');
  // The shown summary keeps the tool's name.
  await expect(overlay).toContainText('codex looked through the code for overlay.');
  const captureDir = process.env.ANNOUNCER_VISUAL_CAPTURE;
  if (captureDir) {
    for (const [name, width, height] of [
      ['wide', 1280, 800],
      ['medium', 768, 900],
      ['narrow', 390, 844],
      ['return', 1280, 800],
    ] as const) {
      await page.setViewportSize({ width, height });
      await expect(overlay.locator('[data-component="markdown-preview"] li')).toHaveCount(4);
      await page.screenshot({ path: `${captureDir}/hs2-rkyctp-group-${name}.png` });
    }
  }
  await overlay.getByRole('button', { name: 'Next Activity' }).click();
  // Routine steps alone wait for their window; once settled, live mode shows them without saying them.
  release = 1;
  await expect(overlay.locator('.announcer__count')).toHaveText('2 / 3');
  await page.clock.fastForward(46_000);
  await expect(overlay.locator('.announcer__count')).toHaveText('3 / 3');
  await expect(overlay).toContainText('codex looked through the code for failing.');
  expect(await spoken()).toEqual(['For demo, I ran the unit tests, and they failed.']);
  // Play still says a routine entry on request.
  await overlay.getByRole('button', { name: 'Play Narration' }).click();
  await expect.poll(async () => (await spoken()).at(-1)).toBe('I looked through the code for failing.');
  for (const text of await spoken()) expect(text).not.toMatch(/zsh|\/|-l?c\b/);
});

// HS2-F880FN: moving an open popover's node, even within the DOM, closes it. A re-render that reorders
// the shell's slots keeps the floating announcer's node, so the controller reopens it on that mutation.
test('HS2-F880FN reopens the floating announcer after its node moves', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await openDemoProject(page);
  await page.route('**/checkouts/demo-checkout/activity**', (route) => route.fulfill({ json: [] }));
  const overlay = page.locator('[data-component="announcer-overlay"]');
  const surface = page.locator('#announcer-floating');
  await page.locator('[data-announcer-action="open"]').click();
  await overlay.getByRole('button', { name: 'Pop Out Announcer' }).click();
  await expect.poll(() => surface.evaluate((node) => node.matches(':popover-open'))).toBe(true);
  const moved = await surface.evaluate((node) => {
    const before = node.isConnected;
    // The same node, removed and inserted at its place, as a reordering render does.
    node.parentElement!.insertBefore(node, node.nextSibling);
    return before && node.isConnected;
  });
  expect(moved).toBe(true);
  await expect.poll(() => surface.evaluate((node) => node.matches(':popover-open'))).toBe(true);
  await expect(surface.getByRole('button', { name: 'Expand Announcer' })).toBeVisible();
  await surface.getByRole('button', { name: 'Expand Announcer' }).click();
  await expect(overlay).toHaveAttribute('data-expanded', 'true');
  await expect(overlay.locator('.announcer__panel')).toBeVisible();
});

// HS2-51X25Z: attached, the former expand control pops the announcer out into a persistent, movable,
// resizable Kerf floating surface; detached, it shows Expand and a Reattach control and no Pin or
// Close. The detached state, position, and size survive reloads on this device.
test('HS2-51X25Z pops the announcer out to a floating dialog and reattaches it to the sidebar', async ({ page }) => {
  const captureDir = 'target/visual-captures';
  await page.setViewportSize({ width: 1440, height: 900 });
  await openDemoProject(page);
  await page.route('**/checkouts/demo-checkout/activity**', (route) =>
    route.fulfill({
      json: ['one', 'two'].map((id, at) => ({
        store_id: 'synthetic-store',
        event: {
          id,
          ts: `2026-11-01T01:0${at}:00Z`,
          tool: 'codex',
          kind: 'decision',
          summary: `codex decided: synthetic choice ${id}`,
          importance: 'high',
        },
      })),
    }),
  );
  const launch = page.locator('[data-announcer-action="open"]');
  const overlay = page.locator('[data-component="announcer-overlay"]');
  const surface = page.locator('#announcer-floating');
  await launch.click();
  await expect(overlay).toHaveAttribute('data-presentation', 'docked');
  // Attached: a pop-out control, no expand, no close.
  await expect(overlay.getByRole('button', { name: 'Expand Announcer' })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Close Announcer' })).toHaveCount(0);
  await overlay.getByRole('button', { name: 'Pop Out Announcer' }).click();

  await expect(overlay).toHaveAttribute('data-presentation', 'floating');
  await expect(surface).toHaveJSProperty('popover', 'manual');
  await expect.poll(() => surface.evaluate((node) => node.matches(':popover-open'))).toBe(true);
  await expect(page.getByRole('region', { name: 'Announcer Dock' })).toHaveCount(0);
  const windowActions = surface.getByRole('group', { name: 'Announcer Window Actions' });
  await expect(windowActions.locator(':scope > button[type="button"]')).toHaveCount(2);
  await expect(windowActions.getByRole('button', { name: 'Reattach Announcer' })).toBeVisible();
  await expect(windowActions.getByRole('button', { name: 'Expand Announcer' })).toBeVisible();
  await expect(windowActions.getByText('1 / 2')).toHaveCount(0);
  await expect(surface.getByRole('button', { name: 'Pop Out Announcer' })).toHaveCount(0);
  await expect(surface.getByRole('button', { name: /^(Pin|Close)$/ })).toHaveCount(0);
  await expect(surface).toContainText('synthetic choice one');
  await expect(surface).toContainText('1 / 2');
  // The reel's controls still work in the floating surface.
  await surface.getByRole('button', { name: 'Next Activity' }).click();
  await expect(surface).toContainText('synthetic choice two');

  // Move it by its title; the position is stored for this device.
  const before = await surface.boundingBox();
  const title = surface.getByRole('button', { name: 'Announcer', exact: true });
  const handle = await title.boundingBox();
  if (!before || !handle) throw new Error('Floating announcer must be measurable');
  await page.mouse.move(handle.x + handle.width / 2, handle.y + handle.height / 2);
  await page.mouse.down();
  await page.mouse.move(handle.x + handle.width / 2 - 200, handle.y + handle.height / 2 + 120, { steps: 8 });
  await page.mouse.up();
  await expect.poll(async () => Math.round((await surface.boundingBox())?.x ?? 0)).toBe(Math.round(before.x - 200));
  const moved = await surface.boundingBox();
  if (!moved) throw new Error('Moved announcer must be measurable');
  expect(Math.round(moved.y)).toBe(Math.round(before.y + 120));
  await expect
    .poll(() => page.evaluate(() => localStorage.getItem('hotsheet.layout.announcer-floating.placement')))
    .toContain(`"x":${Math.round(moved.x)}`);
  // Keyboard moves on the focused title also move it.
  await title.focus();
  await page.keyboard.press('ArrowRight');
  await expect.poll(async () => Math.round((await surface.boundingBox())?.x ?? 0)).toBe(Math.round(moved.x + 8));
  await page.screenshot({ path: `${captureDir}/hs2-51x25z-floating-1440.png` });
  await page.emulateMedia({ colorScheme: 'dark' });
  await waitForSettledMotion(page);
  await page.screenshot({ path: `${captureDir}/hs2-51x25z-floating-dark-1440.png` });
  await page.emulateMedia({ colorScheme: 'light' });

  // The toolbar toggle hides and shows it, still detached and where it was.
  await launch.click();
  await expect(surface).toHaveCount(0);
  await launch.click();
  await expect(overlay).toHaveAttribute('data-presentation', 'floating');
  await expect.poll(async () => Math.round((await surface.boundingBox())?.x ?? 0)).toBe(Math.round(moved.x + 8));

  // Expand and shrink apply only here, and keep the position.
  const compact = await surface.boundingBox();
  await windowActions.getByRole('button', { name: 'Expand Announcer' }).press('Enter');
  await expect(overlay).toHaveAttribute('data-expanded', 'true');
  await expect.poll(async () => (await surface.boundingBox())?.width ?? 0).toBeGreaterThan((compact?.width ?? 0) + 200);
  // The larger preset stays inside the window from where the person put it.
  await expect
    .poll(() =>
      surface.evaluate((node) => {
        const box = node.getBoundingClientRect();
        return box.bottom <= window.innerHeight + 0.5 && box.right <= window.innerWidth + 0.5;
      }),
    )
    .toBe(true);
  await page.screenshot({ path: `${captureDir}/hs2-51x25z-floating-expanded-1440.png` });
  await windowActions.getByRole('button', { name: 'Shrink Announcer' }).click();
  await expect(overlay).toHaveAttribute('data-expanded', 'false');
  await expect
    .poll(async () => Math.round((await surface.boundingBox())?.width ?? 0))
    .toBe(Math.round(compact?.width ?? 0));

  // Detached state and position survive a reload.
  await page.reload();
  await launch.click();
  await expect(overlay).toHaveAttribute('data-presentation', 'floating');
  await expect.poll(async () => Math.round((await surface.boundingBox())?.x ?? 0)).toBe(Math.round(moved.x + 8));

  // It stays inside a narrower window, and returns when the window widens again.
  for (const [width, height] of [
    [1024, 768],
    [390, 844],
    [1440, 900],
  ] as const) {
    await page.setViewportSize({ width, height });
    await expect
      .poll(() =>
        surface.evaluate((node) => {
          const box = node.getBoundingClientRect();
          return box.right <= window.innerWidth + 0.5 && box.bottom <= window.innerHeight + 0.5;
        }),
      )
      .toBe(true);
    // Captures wait for the Workbench's rail motion across the desktop/phone boundary to settle.
    await waitForSettledMotion(page);
    await expect(windowActions.getByRole('button')).toHaveCount(2);
    await page.screenshot({ path: `${captureDir}/hs2-51x25z-floating-after-${width}.png` });
    const visualCapture = process.env.ANNOUNCER_VISUAL_CAPTURE;
    if (visualCapture) {
      await page.emulateMedia({ colorScheme: 'dark' });
      await waitForSettledMotion(page);
      await page.screenshot({ path: `${visualCapture}/hs2-bp6ent-floating-dark-${width}.png` });
      await page.emulateMedia({ colorScheme: 'light' });
    }
  }

  // Reattach returns it to the sidebar footer, and that also survives a reload.
  await windowActions.getByRole('button', { name: 'Reattach Announcer' }).click();
  await expect(overlay).toHaveAttribute('data-presentation', 'docked');
  await expect(surface).toHaveCount(0);
  await expect(page.getByRole('region', { name: 'Announcer Dock' })).toBeVisible();
  await page.screenshot({ path: `${captureDir}/hs2-51x25z-reattached-1440.png` });
  await page.reload();
  await launch.click();
  await expect(overlay).toHaveAttribute('data-presentation', 'docked');
});
