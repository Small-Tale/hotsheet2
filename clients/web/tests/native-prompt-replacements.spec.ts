import { expect, type Locator, type Page, test } from '@playwright/test';

import type { FullTicket } from '../src/api';
import { defined } from '../src/test-defined';
import { desktopApp } from './desktop-draft-files-fixture';
import { expectProjectSidebarLayout } from './project-sidebar-layout';

const tools = [
  {
    id: 'fixture',
    display_name: 'Fixture AI',
    models: [{ id: 'model-one', label: 'Model One', effort_levels: ['low', 'high'] }],
    default_model: 'model-one',
    default_effort: 'low',
  },
];

async function launchedApp(context: Parameters<typeof desktopApp>[0], baseURL: string) {
  const app = await desktopApp(context, baseURL);
  // Only external AI discovery is synthetic; all ticket, attachment and command storage is real.
  await context.route('**/ai-tools*', (route) => route.fulfill({ json: tools }));
  await context.route('**/ai-settings', (route) =>
    route.fulfill({ json: { tool: 'fixture', model: 'model-one', effort: 'low' } }),
  );
  const page = await app.launch();
  page.on('dialog', (dialog) => {
    throw new Error(`Unexpected native dialog: ${dialog.type()}`);
  });
  return { app, page };
}

async function clickOpenProject(page: Page) {
  // HS2-GDBK53: this click returns before the open finishes (HS2-ED4A0G holds discovery), so this open must not wait for the ticket list.
  await page.getByRole('button', { name: 'Open Project' }).click();
  await page.getByRole('button', { name: 'Local Project' }).click();
  await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();
}

async function openedApp(context: Parameters<typeof desktopApp>[0], baseURL: string) {
  const { app, page } = await launchedApp(context, baseURL);
  await clickOpenProject(page);
  // The click returns before the open does; a reload sooner restores no project (HS2-ED4A0G).
  await app.projectRemembered();
  return { app, page };
}

async function settledDialog(dialog: Locator) {
  await expect(dialog).toBeVisible();
  await expect(dialog).toHaveAttribute('open', '');
  await expect(dialog).not.toHaveAttribute('data-kui-dialog-motion', /.+/);
}

async function captureWidths(page: Page, surface: Locator, name: string, check?: () => Promise<void>) {
  for (const scheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    for (const [state, width] of [
      ['wide', 1440],
      ['medium', 1100],
      ['narrow', 390],
      ['wide-return', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      await expectProjectSidebarLayout(page, width >= 1024);
      await expect(surface).toBeVisible();
      await expect
        .poll(async () => {
          const box = await surface.boundingBox();
          return Boolean(box && box.x >= 0 && box.x + box.width <= width && box.width > 0);
        })
        .toBe(true);
      // Layout readiness alone does not settle media-query color transitions. Read the actual
      // controls to flush styles, then await finite motion rather than delaying or forcing state.
      await surface.evaluate(async (owner) => {
        for (const control of owner.querySelectorAll('button, input'))
          getComputedStyle(control).getPropertyValue('color');
        const motion = owner
          .getAnimations({ subtree: true })
          .filter((animation) => Number.isFinite(animation.effect?.getComputedTiming().endTime));
        await Promise.all(motion.map((animation) => animation.finished.catch(() => undefined)));
      });
      await check?.();
      await page.screenshot({ path: test.info().outputPath(`hs2-wmz6z5-${name}-${scheme}-${state}.png`) });
    }
  }
  await page.emulateMedia({ colorScheme: 'light' });
}

/** HS2-NRDDPY: a free-text error detail wraps inside its StateBanner instead of ending in an ellipsis. */
async function expectWrappedBannerDetail(page: Page, banner: Locator, text: string, name: string) {
  const detail = banner.locator('.kui-state-banner__detail');
  const initial = page.viewportSize();
  for (const scheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    for (const [state, width] of [
      ['wide', 1280],
      ['medium', 768],
      ['narrow', 390],
      ['wide-return', 1280],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      await expectProjectSidebarLayout(page, width >= 1024);
      await expect(detail).toHaveText(text);
      const clip = await detail.evaluate((node) => {
        const owner = node.closest('.kui-state-banner')?.getBoundingClientRect(),
          box = node.getBoundingClientRect(),
          inner = node.firstElementChild ?? node;
        return {
          hidden: inner.scrollWidth - inner.clientWidth,
          right: (owner?.right ?? 0) - box.right,
          left: box.left - (owner?.left ?? 0),
        };
      });
      expect(clip.hidden).toBeLessThanOrEqual(1);
      expect(clip.right).toBeGreaterThanOrEqual(0);
      expect(clip.left).toBeGreaterThanOrEqual(0);
      await page.screenshot({ path: `target/visual-captures/hs2-nrddpy-${name}-${scheme}-${state}.png` });
    }
  }
  await page.emulateMedia({ colorScheme: 'light' });
  if (initial) await page.setViewportSize(initial);
}

test('a reload restores the project once its open is remembered and lists a ticket created meanwhile (HS2-ED4A0G)', async ({
  context,
  baseURL,
}) => {
  const { app, page } = await launchedApp(context, baseURL!);
  try {
    // Hold the open's provider discovery, as the slow macOS runner effectively did.
    const held = app.pauseApi((method, path) => method === 'GET' && path.endsWith('/providers'));
    await clickOpenProject(page);
    await held.started;
    expect(await app.rememberedProjects()).not.toContain(app.server.root);
    held.release();
    await app.projectRemembered();
    const ticket = await app.server.request<FullTicket>(`/checkouts/${app.server.checkoutId}/tickets`, 'POST', {
      title: 'Synthetic reload proof',
      category: 'task',
    });
    await page.reload();
    await expect(page.locator(`[data-ticket-slug="${ticket.slug}"]`).first()).toBeVisible();
  } finally {
    await page.close();
    await app.stop();
  }
});

test.describe('production prompt replacements (HS2-WMZ6Z5)', () => {
  test.setTimeout(120_000);

  test('renames inline in the real ticket reader with cancel, blank, failed-save retry and later edit @ci-smoke @ci-webkit', async ({
    context,
    baseURL,
  }) => {
    const { app, page } = await openedApp(context, baseURL!);
    try {
      const ticket = await app.server.request<FullTicket>(`/checkouts/${app.server.checkoutId}/tickets`, 'POST', {
        title:
          'Synthetic attachment rename while the ticket reader switches between desktop and phone and keeps the current filename selection throughout the resize',
        category: 'task',
      });
      await page.reload();
      await page.locator(`[data-ticket-slug="${ticket.slug}"]`).first().dblclick();
      const reader = page.locator('[data-component="ticket-reader"][data-reader-active="true"]');
      await expect(reader).toBeVisible();
      await reader.getByRole('tab', { name: 'Attachments', exact: true }).click();
      await reader
        .getByLabel('Browse and add attachments', { exact: true })
        .setInputFiles({ name: 'original.txt', mimeType: 'text/plain', buffer: Buffer.from('Synthetic proof') });
      const row = reader.locator('[data-component="ticket-attachment-item"]').first();
      await expect(row).toContainText('original.txt');
      const rename = async () => {
        await row.getByRole('button', { name: /^More Actions/ }).click();
        await reader.getByRole('menuitem', { name: 'Rename', exact: true }).click();
        const field = row.getByRole('textbox', { name: /^Filename/ });
        await expect(field).toBeVisible();
        await expect(field).toBeFocused();
        return field;
      };
      let field = await rename();
      await expect(field).toHaveValue('original.txt');
      await field.fill('discard.txt');
      await field.press('Escape');
      await expect(field).toBeHidden();
      await expect(row.getByRole('button', { name: /^More Actions/ })).toBeFocused();
      await expect(row).toContainText('original.txt');
      field = await rename();
      await field.fill('   ');
      await field.press('Enter');
      await expect(field).toBeHidden();
      await expect(row).toContainText('original.txt');
      app.failApiWhen((method, path) => method === 'PATCH' && path.includes('/attachments/'));
      field = await rename();
      await field.fill('renamed-proof.txt');
      await field.press('Enter');
      await expect(row).toContainText('Synthetic operation rejected.');
      await expect(field).toHaveValue('renamed-proof.txt');
      app.failApiWhen(() => false);
      await field.focus();
      await field.press('Enter');
      await expect(field).toBeHidden();
      await expect(row).toContainText('renamed-proof.txt');
      field = await rename();
      await expect(field).toHaveValue('renamed-proof.txt');
      await field.fill('later-edit.txt');
      await field.press('Tab');
      await expect(row).toContainText('later-edit.txt');
      await expect(page.getByText('Attachment renamed.', { exact: true })).toHaveCount(0);
      field = await rename();
      await field.fill('wide-and-narrow-draft.txt');
      await field.evaluate((input: HTMLInputElement) => {
        input.setSelectionRange(5, 9);
      });
      await captureWidths(page, reader, 'filename', async () => {
        await expect(field).toHaveValue('wide-and-narrow-draft.txt');
        await expect(field).toBeFocused();
        expect(await field.evaluate((input: HTMLInputElement) => [input.selectionStart, input.selectionEnd])).toEqual([
          5, 9,
        ]);
      });
      const storedFilename = async () =>
        defined(
          (
            await app.server.request<FullTicket>(
              `/checkouts/${app.server.checkoutId}/tickets/${encodeURIComponent(ticket.qualified_id)}`,
            )
          ).attachments[0],
        ).filename;
      expect(await storedFilename()).toBe('later-edit.txt');
      await field.press('Escape');
      await expect(field).toBeHidden();
      expect(await storedFilename()).toBe('later-edit.txt');
      // The same editor also ships through the sidebar inspector, outside the reader's modality.
      await reader.getByRole('button', { name: 'Close Ticket Reader', exact: true }).click();
      await expect(reader).toHaveCount(0);
      const inspector = page.locator('#app-right-rail');
      await inspector.getByRole('tab', { name: 'Attachments', exact: true }).click();
      const inspectorRow = inspector.locator('[data-component="ticket-attachment-item"]').first();
      await inspectorRow.getByRole('button', { name: /^More Actions/ }).click();
      await page.getByRole('menuitem', { name: 'Rename', exact: true }).click();
      const inspectorField = inspectorRow.getByRole('textbox', { name: /^Filename/ });
      await expect(inspectorField).toBeFocused();
      await expect(inspectorField).toHaveValue('later-edit.txt');
      await inspectorField.fill('inspector-edit.txt');
      await inspectorField.press('Enter');
      await expect(inspectorField).toBeHidden();
      await expect(inspectorRow).toContainText('inspector-edit.txt');
    } finally {
      await page.close();
      await app.stop();
    }
  });

  test('creates groups through real command settings, retains validation, resets on cancel and recovers failed writes @ci-smoke @ci-webkit', async ({
    context,
    baseURL,
  }) => {
    const { app, page } = await openedApp(context, baseURL!);
    try {
      await page.getByLabel('Settings View').click();
      await page.getByRole('button', { name: 'Commands', exact: true }).click();
      const open = () => page.getByRole('button', { name: 'Add group…', exact: true }).click();
      const dialog = page.getByRole('dialog', { name: 'New Command Group' });
      const name = dialog.getByRole('textbox', { name: 'Group Name' });
      await open();
      await settledDialog(dialog);
      await expect(name).toBeFocused();
      await name.press('Enter');
      await expect(dialog).toContainText('Enter a group name.');
      await name.fill('Discarded');
      await dialog.getByRole('button', { name: 'Cancel', exact: true }).click();
      await expect(dialog).toHaveCount(0);
      await expect(page.getByRole('button', { name: 'Add group…', exact: true })).toBeFocused();
      await open();
      await expect(name).toHaveValue('');
      await name.fill('Ideas');
      await name.press('Enter');
      const groups = () => app.server.request<string[]>(`/checkouts/${app.server.checkoutId}/command-groups`);
      await expect.poll(groups).toEqual(['Ideas']);
      await open();
      await name.fill('Ideas');
      await name.press('Enter');
      await expect(dialog).toContainText('already exists');
      await name.fill('New Group');
      await settledDialog(dialog);
      await expect(dialog.getByRole('button', { name: 'Create Group', exact: true })).toBeEnabled();
      await captureWidths(page, dialog, 'command-group');
      await name.press('Escape');
      await expect(dialog).toHaveCount(0);
      app.failApiWhen((method, path) => method === 'PUT' && path.endsWith('/command-groups'));
      await open();
      await name.fill('Pending');
      await name.press('Enter');
      await expect(page.locator('[data-component="command-settings-editor"]')).toContainText(
        'Synthetic operation rejected.',
      );
      // HS2-M4P3QM: the refused save is also announced through the toast, beside its inline record.
      await expect(
        page
          .locator('[data-app-toast]')
          .filter({ hasText: 'Could not save command settings. Synthetic operation rejected.' }),
      ).toHaveCount(1);
      app.failApiWhen(() => false);
      await open();
      await name.fill('Later');
      await name.press('Enter');
      await expect.poll(groups).toEqual(['Ideas', 'Pending', 'Later']);
      await expect(page.locator('[data-component="command-settings-editor"]')).not.toContainText(
        'Synthetic operation rejected.',
      );
    } finally {
      await page.close();
      await app.stop();
    }
  });

  test('wraps a long duplicate-name error in the New Command Group dialog at every width (HS2-NRDDPY)', async ({
    context,
    baseURL,
  }) => {
    const { app, page } = await openedApp(context, baseURL!);
    try {
      await page.getByLabel('Settings View').click();
      await page.getByRole('button', { name: 'Commands', exact: true }).click();
      const addGroup = page.getByRole('button', { name: 'Add group…', exact: true });
      const dialog = page.getByRole('dialog', { name: 'New Command Group' });
      const name = dialog.getByRole('textbox', { name: 'Group Name' });
      const longName = 'Release candidate verification and staging checks';
      const groups = () => app.server.request<string[]>(`/checkouts/${app.server.checkoutId}/command-groups`);
      await addGroup.click();
      await settledDialog(dialog);
      await name.fill(longName);
      await name.press('Enter');
      await expect.poll(groups).toEqual([longName]);
      await addGroup.click();
      await settledDialog(dialog);
      await name.fill(longName);
      await name.press('Enter');
      await expectWrappedBannerDetail(
        page,
        dialog.locator('.kui-state-banner'),
        `A group named "${longName}" already exists.`,
        'command-group-error',
      );
      await name.press('Escape');
      await expect(dialog).toHaveCount(0);
      await expect.poll(groups).toEqual([longName]);
    } finally {
      await page.close();
      await app.stop();
    }
  });

  test('holds command setting writes until the project has loaded its command revisions (HS2-A6K8D5)', async ({
    context,
    baseURL,
  }) => {
    const { app, page } = await launchedApp(context, baseURL!);
    // A slow runner delivered the open's command-groups read after the test had already created a
    // group. That write named no revision, the server rejected it as a conflict, and only a reload
    // cleared it. Hold the read (after the real server answered it) to reproduce that order.
    const held = app.pauseApi((method, path) => method === 'GET' && path.endsWith('/command-groups'));
    try {
      await clickOpenProject(page);
      await app.projectRemembered();
      await held.started;
      await page.getByLabel('Settings View').click();
      await page.getByRole('button', { name: 'Commands', exact: true }).click();
      const addGroup = page.getByRole('button', { name: 'Add group…', exact: true });
      const addCommand = page.getByRole('button', { name: 'Add command…', exact: true });
      await expect(addGroup).toBeDisabled();
      await expect(addCommand).toBeDisabled();
      await page.screenshot({ path: 'target/visual-captures/hs2-a6k8d5-commands-loading-wide.png' });
      held.release();
      await expect(addGroup).toBeEnabled();
      await expect(addCommand).toBeEnabled();
      await page.screenshot({ path: 'target/visual-captures/hs2-a6k8d5-commands-ready-wide.png' });
      const dialog = page.getByRole('dialog', { name: 'New Command Group' });
      const name = dialog.getByRole('textbox', { name: 'Group Name' });
      const groups = () => app.server.request<string[]>(`/checkouts/${app.server.checkoutId}/command-groups`);
      for (const [group, expected] of [
        ['Ideas', ['Ideas']],
        ['Second', ['Ideas', 'Second']],
      ] as const) {
        await addGroup.click();
        await settledDialog(dialog);
        await name.fill(group);
        await name.press('Enter');
        await expect(dialog).toHaveCount(0);
        await expect.poll(groups).toEqual(expected);
      }
      await expect(page.locator('[data-component="command-settings-editor"]')).not.toContainText('changed elsewhere');
    } finally {
      held.release();
      await page.close();
      await app.stop();
    }
  });

  test('shows loading, then a failed first command settings read with Retry, never an empty state (HS2-BZKTDC)', async ({
    context,
    baseURL,
  }) => {
    const { app, page } = await launchedApp(context, baseURL!);
    const commandGroupsRead = (method: string, path: string) => method === 'GET' && path.endsWith('/command-groups');
    // Hold the open's real command-groups read, and fail it, so the editor's first load is observable.
    let fails = true;
    let held = app.pauseApi(commandGroupsRead);
    app.failApiWhen((method, path) => fails && commandGroupsRead(method, path));
    try {
      await clickOpenProject(page);
      await app.projectRemembered();
      await held.started;
      await page.getByLabel('Settings View').click();
      await page.getByRole('button', { name: 'Commands', exact: true }).click();
      const editor = page.locator('[data-component="command-settings-editor"]');
      const addGroup = page.getByRole('button', { name: 'Add group…', exact: true });
      const addCommand = page.getByRole('button', { name: 'Add command…', exact: true });
      const loading = editor.locator('[data-component="empty-state"][aria-busy="true"]');
      const failure = editor.getByRole('alert').filter({ hasText: 'Commands could not be loaded.' });
      const retry = failure.getByRole('button', { name: 'Retry', exact: true });
      // Loading: a busy state, never the empty state, while the read is outstanding.
      await expect(editor).toHaveAttribute('data-load-state', 'loading');
      await expect(loading).toContainText('Loading Commands');
      await expect(editor).not.toContainText('No custom commands yet.');
      await expect(addGroup).toBeDisabled();
      await expect(addCommand).toBeDisabled();
      await captureWidths(page, editor, 'hs2-bzktdc-commands-loading');
      // The first read fails: a danger banner with Retry replaces the loading state.
      held.release();
      await expect(editor).toHaveAttribute('data-load-state', 'failed');
      await expect(failure).toBeVisible();
      await expect(failure).toContainText('Synthetic operation rejected.');
      await expect(loading).toHaveCount(0);
      await expect(editor).not.toContainText('No custom commands yet.');
      await expect(addGroup).toBeDisabled();
      await expect(addCommand).toBeDisabled();
      await captureWidths(page, editor, 'hs2-bzktdc-commands-failed');
      await page.setViewportSize({ width: 1280, height: 900 });
      // Retry: the editor shows loading again while the new read is held, then the loaded empty state.
      fails = false;
      held = app.pauseApi(commandGroupsRead);
      await retry.click();
      await held.started;
      await expect(editor).toHaveAttribute('data-load-state', 'loading');
      await expect(loading).toBeVisible();
      await expect(failure).toHaveCount(0);
      held.release();
      await expect(editor).toHaveAttribute('data-load-state', 'ready');
      await expect(editor).toContainText('No custom commands yet.');
      await expect(loading).toHaveCount(0);
      await expect(addGroup).toBeEnabled();
      await expect(addCommand).toBeEnabled();
    } finally {
      fails = false;
      held.release();
      await page.close();
      await app.stop();
    }
  });

  test('customizes a real drawer launch with whole-dialog cancel, defaults, validation and a subsequent launch @ci-smoke @ci-webkit', async ({
    context,
    baseURL,
  }) => {
    const { app, page } = await openedApp(context, baseURL!);
    const created: unknown[] = [];
    try {
      // Never launch a real AI tool: the real drawer reaches its existing terminal API boundary.
      await context.route('**/terminals', async (route) => {
        if (route.request().method() !== 'POST') return route.fallback();
        created.push(route.request().postDataJSON());
        await route.fulfill({ status: 500, json: { error: 'Synthetic launch refused.' } });
      });
      await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
      await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
      const drawer = page.locator('[data-component="terminal-drawer"]');
      const open = async () => {
        await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
        await drawer
          .locator('[data-action="create-terminal-drawer-item"][data-item-id="ai-shell"]')
          .click({ modifiers: ['Alt'] });
      };
      const dialog = page.getByRole('dialog', { name: 'New AI Terminal' });
      const provider = dialog.getByRole('textbox', { name: 'AI Provider' });
      const model = dialog.getByRole('textbox', { name: 'Model', exact: true });
      await open();
      await settledDialog(dialog);
      await expect(provider).toBeFocused();
      await expect(model).toHaveValue('model-one');
      const effort = dialog.locator('[name="launch-effort"]');
      await expect(effort).toHaveJSProperty('value', 'low');
      await model.fill('discarded');
      await expect(dialog.getByRole('combobox', { name: 'Effort Level' })).toBeDisabled();
      await dialog.getByRole('button', { name: 'Cancel', exact: true }).click();
      expect(created).toHaveLength(0);
      await expect(drawer.getByRole('button', { name: 'New Drawer Item' })).toBeFocused();
      await open();
      await expect(model).toHaveValue('model-one');
      await provider.fill('unknown');
      await dialog.getByRole('button', { name: 'Create Terminal', exact: true }).click();
      await expect(dialog).toContainText('Unknown AI provider: unknown');
      expect(created).toHaveLength(0);
      const longProvider = 'synthetic-provider-with-a-deliberately-long-name-for-phone-widths';
      await provider.fill(longProvider);
      await dialog.getByRole('button', { name: 'Create Terminal', exact: true }).click();
      await expectWrappedBannerDetail(
        page,
        dialog.locator('.kui-state-banner'),
        `Unknown AI provider: ${longProvider}`,
        'ai-launch-error',
      );
      expect(created).toHaveLength(0);
      await provider.fill('Fixture AI');
      await expect(effort).toHaveJSProperty('value', 'low');
      await model.fill('custom-temporary');
      await expect(effort).toHaveJSProperty('value', '__provider-default__');
      await expect(dialog.getByRole('combobox', { name: 'Effort Level' })).toBeDisabled();
      await model.fill('model-one');
      await expect(dialog.getByRole('combobox', { name: 'Effort Level' })).toBeEnabled();
      await dialog.getByRole('combobox', { name: 'Effort Level' }).click();
      await page.getByRole('option', { name: 'high', exact: true }).click();
      await expect(effort).toHaveJSProperty('value', 'high');
      await model.fill('');
      await dialog.getByRole('combobox', { name: 'Effort Level' }).click();
      await page.getByRole('option', { name: 'Provider Default', exact: true }).click();
      await expect(effort).toHaveJSProperty('value', '__provider-default__');
      await settledDialog(dialog);
      await captureWidths(page, dialog, 'ai-launch');
      await dialog.getByRole('button', { name: 'Create Terminal', exact: true }).click();
      await expect.poll(() => created).toHaveLength(1);
      expect(created[0]).toMatchObject({ connect: 'fixture', model: 'model-one', effort: 'low' });
      await expect(drawer).toContainText('Synthetic launch refused.');
      await open();
      await model.fill('custom-exact-id');
      await dialog.getByRole('button', { name: 'Create Terminal', exact: true }).click();
      await expect.poll(() => created).toHaveLength(2);
      expect(created[1]).toMatchObject({ connect: 'fixture', model: 'custom-exact-id' });
      expect(created[1]).not.toHaveProperty('effort');
    } finally {
      await page.close();
      await app.stop();
    }
  });
});
