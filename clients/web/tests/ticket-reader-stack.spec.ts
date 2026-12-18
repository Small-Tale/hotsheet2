import { expect, type Locator, type Page, test } from '@playwright/test';

import type { Attachment } from '../src/api';
import {
  deep,
  GALLERY_PNG,
  mockLayeredProjects,
  openProjects,
  projects,
  source,
  target,
} from './layered-projects-fixture';
import { projectTab } from './open-mocked-project';
import {
  expectPhoneLayoutSettled,
  phoneBack,
  phoneReaderViews,
  phoneTicketView,
  phoneTopReader,
  ticketReader,
} from './phone-stack';
import { attachmentRevealLabel } from './platform-labels';

for (const surface of ['workspace', 'linked'] as const)
  test(`HS2-XBWGP6 preserves early response focus when delayed initial focus runs in the ${surface} reader`, async ({
    page,
  }) => {
    const prompt = {
      id: 'EARLY-REPLY',
      kind: 'feedback_needed',
      created_at: '2026-10-29T00:00:00Z',
      edited_at: '2026-10-29T00:00:00Z',
      text: 'FEEDBACK NEEDED: choose a synthetic option.',
    };
    await mockLayeredProjects(page, [], false, {}, { source: [prompt], target: [prompt] });
    await openProjects(page);
    await page.clock.install({ time: new Date('2026-10-29T00:00:00Z') });
    await page.clock.pauseAt(new Date('2026-10-29T00:00:01Z'));
    if (surface === 'workspace')
      await page.locator('#app-right-rail').getByRole('button', { name: 'Open Ticket Reader' }).click();
    else await page.locator('#app-right-rail').getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
    const reader = page.locator('[data-reader-active="true"]'),
      response = reader.getByRole('textbox', { name: 'Feedback response' });
    await response.fill('Synthetic early reply');
    await expect(response).toBeFocused();
    await page.clock.runFor(200);
    await expect(response).toBeFocused();
    await expect(response).toHaveValue('Synthetic early reply');
    await response.pressSequentially(' continued');
    await expect(response).toHaveValue('Synthetic early reply continued');
    await response.evaluate((editor: HTMLTextAreaElement) => {
      editor.setSelectionRange(4, 9, 'backward');
    });
    await page.clock.resume();
    if (surface === 'workspace')
      for (const [label, width] of [
        ['wide', 1280],
        ['medium', 900],
        ['narrow', 390],
        ['wide-again', 1280],
      ] as const) {
        await page.setViewportSize({ width, height: 900 });
        await expect(response).toBeInViewport();
        await expect(response).toBeFocused();
        await expect(response).toHaveJSProperty('selectionStart', 4);
        await expect(response).toHaveJSProperty('selectionEnd', 9);
        await response.scrollIntoViewIfNeeded();
        await page.screenshot({ path: test.info().outputPath(`hs2-xbwgp6-${label}.png`), animations: 'disabled' });
      }
  });

test('uses native modality for focus, nested Escape, backdrop policy, and responsive containment', async ({ page }) => {
  await mockLayeredProjects(page);
  await page.setViewportSize({ width: 1200, height: 900 });
  await openProjects(page);
  const row = page.locator('[data-component="summary-row"][data-ticket-slug="KF-ROOT01"]');
  await row.dblclick();
  const reader = page.getByRole('dialog', { name: 'Read and edit KF-ROOT01 in Kerf' }),
    close = reader.getByRole('button', { name: 'Close Ticket Reader' });
  await expect(reader).toBeVisible();
  await expect(close).toBeFocused();
  expect(await reader.evaluate((host) => (host as HTMLDialogElement).matches(':modal'))).toBe(true);
  await page.getByRole('button', { name: 'Add Project' }).evaluate((node) => {
    (node as HTMLElement).focus();
  });
  expect(await reader.evaluate((host) => host.contains(document.activeElement))).toBe(true);
  // HS2-G94TFP: native modality never focuses page content outside the reader. Focus may leave
  // the document for the browser's own chrome, which WebKit on macOS does on Shift+Tab from the
  // heading because its default keyboard model skips buttons; the document then reports no focus.
  for (const key of ['Tab', 'Shift+Tab', 'Tab']) {
    await page.keyboard.press(key);
    expect(await reader.evaluate((host) => host.contains(document.activeElement) || !document.hasFocus()), key).toBe(
      true,
    );
  }
  expect(await reader.evaluate((host) => host.contains(document.activeElement))).toBe(true);
  // Kerf keeps the PopupMenu's open state on its badge-content trigger.
  const statusMenu = reader.locator('[data-inspector-status-menu] > button');
  await statusMenu.click();
  await expect(statusMenu).toHaveAttribute('aria-expanded', 'true');
  await page.keyboard.press('Escape');
  await expect(statusMenu).toHaveAttribute('aria-expanded', 'false');
  await page.waitForTimeout(200);
  await expect(reader).toBeVisible();
  await page.mouse.click(4, 4);
  await expect(reader).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-x1wgx5-reader-modal-wide.png', fullPage: true });
  // A phone shows the open reader as a pushed view of the navigation stack instead of the modal
  // (HS2-AZTESX); it stays inside the viewport and no modal remains.
  await page.setViewportSize({ width: 390, height: 844 });
  const pushed = phoneTicketView(page);
  await expect(pushed).toBeVisible();
  await expect(page.locator('dialog:modal')).toHaveCount(0);
  const expectPushedInViewport = () =>
    expect
      .poll(() =>
        pushed.evaluate((host) => {
          const { top, right, bottom, left } = host.getBoundingClientRect();
          return left >= 0 && top >= 0 && right <= innerWidth && bottom <= innerHeight;
        }),
      )
      .toBe(true);
  await expectPushedInViewport();
  await page.screenshot({ path: 'target/visual-captures/hs2-x1wgx5-reader-modal-narrow.png', fullPage: true });
  await page.setViewportSize({ width: 600, height: 450 });
  await expectPushedInViewport();
  await page.screenshot({ path: 'target/visual-captures/hs2-x1wgx5-reader-modal-200-percent.png', fullPage: true });
  // Escape steps back like Back, and focus returns to the row that opened the reader.
  await page.keyboard.press('Escape');
  await expect(phoneReaderViews(page)).toHaveCount(0);
  await expect(reader).toBeHidden();
  await expect(row).toBeFocused();
});

test('vetoes reader dismissal when an asynchronous draft flush fails', async ({ page }) => {
  await mockLayeredProjects(page, [], true);
  await openProjects(page);
  await page.locator('[data-component="summary-row"][data-ticket-slug="KF-ROOT01"]').dblclick();
  const reader = page.getByRole('dialog', { name: 'Read and edit KF-ROOT01 in Kerf' });
  await reader.locator('[data-action="edit-markdown"]').click({ position: { x: 4, y: 4 } });
  await reader.getByRole('textbox', { name: 'Ticket details' }).fill('Unsaved reader draft');
  await page.keyboard.press('Escape');
  await expect(page.locator('.app-error')).toContainText('Draft persistence failed');
  await expect(reader).toBeVisible();
  await expect(reader).toHaveAttribute('open', '');
  await page.setViewportSize({ width: 390, height: 844 });
  const pushed = phoneTicketView(page);
  await expect(pushed.getByRole('textbox', { name: 'Ticket details' })).toHaveValue('Unsaved reader draft');
  const rejected = page.waitForResponse(
    (response) => response.request().method() === 'PATCH' && response.status() === 500,
  );
  await page.keyboard.press('ControlOrMeta+k');
  await rejected;
  await expect(pushed).toBeVisible();
  await expect(pushed.getByRole('textbox', { name: 'Ticket details' })).toHaveValue('Unsaved reader draft');
});

test('layers exact cross-project ticket readers and unwinds focus without changing workspace selection', async ({
  page,
}) => {
  await mockLayeredProjects(page);
  await page.setViewportSize({ width: 1200, height: 900 });
  await openProjects(page);
  const workspaceInspector = page.locator('#app-right-rail');
  const inspectorLink = workspaceInspector.getByRole('link', { name: '@target-project/HS2-LINK01' });
  await inspectorLink.click();
  const first = page.getByRole('dialog', { name: 'Read and edit HS2-LINK01 in Hot Sheet 2' });
  await expect(first).toBeVisible();
  await expect(page.getByRole('tab', { name: 'Kerf' })).toHaveAttribute('aria-selected', 'true');
  await expect(workspaceInspector.locator('[data-component="ticket-inspector-header"]')).toHaveAttribute(
    'data-ticket-slug',
    'KF-ROOT01',
  );
  await first.getByRole('link', { name: '@third-project/HS2-LINK01' }).click();
  const third = ticketReader(page, 'Read and edit HS2-LINK01 in Deep Work');
  await expect(third).toBeVisible();
  await expect(third.getByText('Reader 2 of 2')).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-t5vnj8-layered-readers-wide.png', fullPage: true });
  // A phone pushes both linked readers onto the navigation stack, the deeper one on top (HS2-AZTESX).
  await page.setViewportSize({ width: 720, height: 760 });
  await expect(third).toBeVisible();
  await expect(third).toContainText('Same slug, different project');
  await expect(phoneReaderViews(page)).toHaveCount(2);
  await expect(phoneBack(page)).toHaveAccessibleName('Back to HS2-LINK01');
  await page.screenshot({ path: 'target/visual-captures/hs2-t5vnj8-layered-readers-narrow.png', fullPage: true });
  // Unwind at the wide layout, where the workspace inspector's opening link is reachable. Wait for the
  // readers to become modal dialogs again: a key pressed mid-switch can be spent on phone Back (HS2-T2FJBX).
  await page.setViewportSize({ width: 1200, height: 900 });
  await expect(phoneReaderViews(page)).toHaveCount(0);
  await expect(page.locator('dialog:modal')).toHaveCount(2);
  await page.keyboard.press('Escape');
  await expect(third).toHaveCount(0);
  await expect(first.getByRole('link', { name: '@third-project/HS2-LINK01' })).toBeFocused();
  await first.getByRole('button', { name: 'Close Ticket Reader' }).click();
  await expect(first).toHaveCount(0);
  await expect(inspectorLink).toBeFocused();
  await expect(page.getByRole('tab', { name: projects.source.name })).toHaveAttribute('aria-selected', 'true');
  await expect(workspaceInspector.locator('[data-component="ticket-inspector-header"]')).toHaveAttribute(
    'data-ticket-slug',
    'KF-ROOT01',
  );
});

test('keeps the app and both readers when Escape races the phone-to-wide switch (HS2-T2FJBX)', async ({ page }) => {
  await mockLayeredProjects(page);
  await page.setViewportSize({ width: 1200, height: 900 });
  await openProjects(page);
  const startUrl = page.url();
  await page.locator('#app-right-rail').getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
  const first = page.getByRole('dialog', { name: 'Read and edit HS2-LINK01 in Hot Sheet 2' });
  await first.getByRole('link', { name: '@third-project/HS2-LINK01' }).click();
  const third = ticketReader(page, 'Read and edit HS2-LINK01 in Deep Work');
  await expect(third).toBeVisible();
  await page.setViewportSize({ width: 720, height: 760 });
  await expect(phoneReaderViews(page)).toHaveCount(2);
  await expect(page.locator('dialog:modal')).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => history.state?.hotsheetPhoneNavigation)).toBe(2);
  const back = phoneBack(page);
  await back.focus();
  await expect(back).toBeFocused();

  // HS2-SXJ4D2: both readers survive only when the layout changes before phone Back lands.
  // Hold the browser traversal at that boundary, keeping the real keyboard event and popstate.
  const traversal = await page.evaluateHandle(() => {
    const original = Object.getOwnPropertyDescriptor(history, 'go');
    const nativeGo = history.go.bind(history);
    const requested: (number | undefined)[] = [];
    const landed: number[] = [];
    let held = true;
    const onPopState = (event: PopStateEvent) => {
      if (event.isTrusted) landed.push(event.state?.hotsheetPhoneNavigation ?? 0);
    };
    history.go = (delta) => {
      requested.push(delta);
      if (!held) nativeGo(delta);
    };
    window.addEventListener('popstate', onPopState);
    const snapshot = () => ({ requested: [...requested], landed: [...landed] });
    return {
      snapshot,
      release() {
        const before = snapshot();
        if (held && requested.length === 1 && requested[0] === -1 && landed.length === 0) {
          held = false;
          nativeGo(requested[0]);
        }
        return before;
      },
      restore() {
        window.removeEventListener('popstate', onPopState);
        if (original) Object.defineProperty(history, 'go', original);
        else Reflect.deleteProperty(history, 'go');
      },
    };
  });

  const modals = page.locator('dialog:modal');
  const expectBothReaders = async () => {
    await expect(modals).toHaveCount(2);
    // The lower native modal is intentionally aria-hidden and inert.
    expect(
      await modals.evaluateAll((elements) => elements.map((element) => element.getAttribute('aria-label')).sort()),
    ).toEqual(['Read and edit HS2-LINK01 in Deep Work', 'Read and edit HS2-LINK01 in Hot Sheet 2']);
  };
  try {
    await page.keyboard.press('Escape');
    await expect.poll(() => traversal.evaluate((gate) => gate.snapshot())).toEqual({ requested: [-1], landed: [] });
    await page.setViewportSize({ width: 1200, height: 900 });
    await expect(phoneReaderViews(page)).toHaveCount(0);
    await expectBothReaders();

    expect(await traversal.evaluate((gate) => gate.release())).toEqual({ requested: [-1], landed: [] });
    await expect
      .poll(() => traversal.evaluate((gate) => gate.snapshot()))
      .toEqual({ requested: [-1, -1], landed: [1, 0] });
    await expectBothReaders();
    expect(page.url()).toBe(startUrl);
    expect(await page.evaluate(() => history.state?.hotsheetPhoneNavigation)).toBeUndefined();
  } finally {
    try {
      await traversal.evaluate((gate) => {
        gate.restore();
      });
    } finally {
      await traversal.dispose();
    }
  }
  // The stack still unwinds one level at a time, with focus back on each opening link.
  await page.keyboard.press('Escape');
  await expect(third).toHaveCount(0);
  await expect(first.getByRole('link', { name: '@third-project/HS2-LINK01' })).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(first).toHaveCount(0);
  expect(page.url()).toBe(startUrl);
});

test('returns focus to the opening link after a slow linked open shows the loading reader (HS2-5P2WK0)', async ({
  page,
}) => {
  await mockLayeredProjects(page);
  await page.setViewportSize({ width: 1200, height: 900 });
  await openProjects(page);
  await page.locator('#app-right-rail').getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
  const first = page.getByRole('dialog', { name: 'Read and edit HS2-LINK01 in Hot Sheet 2' });
  const link = first.getByRole('link', { name: '@third-project/HS2-LINK01' });
  await expect(link).toBeVisible();
  // Hold qualified ticket reads past the loading reader's delay, as a slow host does.
  let release = () => {};
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route(
    (url) => /\/tickets\/[^/]+(?:%3A|:)/.test(url.pathname),
    async (route) => {
      await held;
      await route.fallback();
    },
  );
  await link.click();
  const loading = page.locator('dialog[data-reader-loading]');
  await expect(loading).toBeVisible();
  release();
  const third = ticketReader(page, 'Read and edit HS2-LINK01 in Deep Work');
  await expect(third).toBeVisible();
  await expect(loading).toHaveCount(0);
  await page.keyboard.press('Escape');
  await expect(third).toHaveCount(0);
  await expect(link).toBeFocused();
});

test('layers links above an existing reader and closes one level at a time', async ({ page }) => {
  await mockLayeredProjects(page);
  await openProjects(page);
  await page.locator('[data-component="summary-row"][data-ticket-slug="KF-ROOT01"]').dblclick();
  const baseReader = page.getByRole('dialog', { name: 'Read and edit KF-ROOT01 in Kerf' });
  await baseReader.getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
  const linked = page.getByRole('dialog', { name: 'Read and edit HS2-LINK01 in Hot Sheet 2' });
  await expect(linked.getByText('Reader 2 of 2')).toBeVisible();
  await expect(baseReader).not.toBeVisible();
  await linked.getByRole('button', { name: 'Close Ticket Reader' }).click();
  await expect(linked).toHaveCount(0);
  await expect(baseReader).toBeVisible();
  await expect(baseReader.getByRole('link', { name: '@target-project/HS2-LINK01' })).toBeFocused();
});

test('edits same-slug linked readers through their owning project and flushes before unwind', async ({ page }) => {
  const mutations: Array<{ projectId: string; ticketId: string; patch: Record<string, unknown> }> = [];
  await mockLayeredProjects(page, mutations);
  await page.setViewportSize({ width: 1200, height: 900 });
  await openProjects(page);
  await page.locator('#app-right-rail').getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
  const targetReader = page.getByRole('dialog', { name: 'Read and edit HS2-LINK01 in Hot Sheet 2' });
  await targetReader.getByRole('link', { name: '@third-project/HS2-LINK01' }).click();
  const deepReader = page.getByRole('dialog', { name: 'Read and edit HS2-LINK01 in Deep Work' });
  await deepReader.locator('[data-action="edit-markdown"]').click({ position: { x: 4, y: 4 } });
  const editor = ticketReader(page).getByRole('textbox', { name: 'Ticket details' });
  const deepDraft = 'Deep project draft stays with git-deep.';
  await editor.fill(deepDraft);
  await editor.evaluate((field: HTMLTextAreaElement) => {
    field.setSelectionRange(5, 12);
  });
  await page.screenshot({ path: 'target/visual-captures/hs2-1xqb2k-linked-edit-wide.png', fullPage: true });
  // On a phone the readers are pushed views and Back unwinds them, flushing each one's draft
  // (HS2-AZTESX). A layout move itself keeps the same editor open without a write (HS2-N2Q5VQ).
  for (const [state, width] of [
    ['medium', 1100],
    ['compact', 720],
    ['phone', 390],
    ['return-wide', 1200],
    ['return-compact', 720],
  ] as const) {
    await page.setViewportSize({ width, height: 760 });
    await expect(editor).toHaveValue(deepDraft);
    await expect(editor).toBeFocused();
    await expect(editor).toHaveJSProperty('selectionStart', 5);
    await expect(editor).toHaveJSProperty('selectionEnd', 12);
    expect(mutations).toEqual([]);
    await page.screenshot({ path: test.info().outputPath(`hs2-n2q5vq-details-${state}.png`) });
    if (state === 'phone') {
      await page.emulateMedia({ colorScheme: 'dark' });
      await expect(editor).toBeFocused();
      await page.screenshot({ path: test.info().outputPath('hs2-n2q5vq-details-phone-dark.png') });
      await page.emulateMedia({ colorScheme: 'light' });
    }
  }
  await page.screenshot({ path: 'target/visual-captures/hs2-1xqb2k-linked-edit-narrow.png', fullPage: true });
  await phoneBack(page).click();
  await expect(phoneReaderViews(page)).toHaveCount(1);
  const pushedTarget = ticketReader(page);
  await expect(pushedTarget).toContainText('First linked reader');
  await pushedTarget.locator('[data-action="edit-markdown"]').click({ position: { x: 4, y: 4 } });
  await pushedTarget
    .getByRole('textbox', { name: 'Ticket details' })
    .fill('Target project draft stays with git-target.');
  await phoneBack(page).click();
  await expect(phoneReaderViews(page)).toHaveCount(0);
  await expect
    .poll(() => mutations.map((item) => [item.projectId, item.ticketId, item.patch.details]))
    .toEqual([
      ['third-project', 'git-deep:deep', deepDraft],
      ['target-project', 'git-target:target', 'Target project draft stays with git-target.'],
    ]);
  await page.setViewportSize({ width: 1200, height: 900 });
  await expect(deepReader).toHaveCount(0);
  await expect(targetReader).toHaveCount(0);
  await expect(page.locator('#app-right-rail [data-component="ticket-inspector-header"]')).toHaveAttribute(
    'data-ticket-slug',
    'KF-ROOT01',
  );
});

test("shows each stacked linked reader's own Code Review tab (HS2-9Q4AFB)", async ({ page }) => {
  const codeReviewRequests: Array<{ projectId: string; ticketId: string; method: string }> = [];
  await mockLayeredProjects(page, [], false, {}, {}, codeReviewRequests);
  await page.setViewportSize({ width: 1280, height: 900 });
  await openProjects(page);
  await page.locator('#app-right-rail').getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
  const targetReader = page.getByRole('dialog', { name: 'Read and edit HS2-LINK01 in Hot Sheet 2' });
  // A failed load explains itself instead of leaving only the title.
  await targetReader.getByRole('tab', { name: 'Code Review' }).click();
  await expect(targetReader.getByText('Code review unavailable for this checkout')).toBeVisible();
  await targetReader.getByRole('tab', { name: 'Info' }).click();
  await targetReader.getByRole('link', { name: '@third-project/HS2-LINK01' }).click();
  const deepReader = ticketReader(page, 'Read and edit HS2-LINK01 in Deep Work');
  await expect(deepReader).toBeVisible();
  await deepReader.getByRole('tab', { name: 'Code Review' }).click();
  // The second reader loads its own ticket's commits from its own project, not the workspace selection.
  await expect(deepReader.getByText('deep: commit in third-project')).toBeVisible();
  expect(codeReviewRequests).toContainEqual({ projectId: 'third-project', ticketId: 'git-deep:deep', method: 'GET' });
  await page.screenshot({ path: 'target/visual-captures/hs2-9q4afb-stacked-code-review-wide.png' });
  await deepReader.getByRole('button', { name: /^Open Commit .* in Glassbox$/ }).click();
  await expect
    .poll(() => codeReviewRequests.filter((item) => item.method === 'POST'))
    .toEqual([{ projectId: 'third-project', ticketId: 'git-deep:deep', method: 'POST' }]);
  // On a phone the deeper reader is the top pushed view and keeps its own tab (HS2-AZTESX).
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(phoneReaderViews(page)).toHaveCount(2);
  await expect(deepReader.getByText('deep: commit in third-project')).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-9q4afb-stacked-code-review-narrow.png' });
});

test('keeps every key typed into a linked reader through an immediate close (HS2-WV0VPE)', async ({ page }) => {
  const mutations: Array<{ projectId: string; ticketId: string; patch: Record<string, unknown> }> = [];
  await mockLayeredProjects(page, mutations);
  await page.setViewportSize({ width: 1200, height: 900 });
  await openProjects(page);
  await page.locator('#app-right-rail').getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
  const reader = page.getByRole('dialog', { name: 'Read and edit HS2-LINK01 in Hot Sheet 2' });
  await reader.locator('[data-action="edit-markdown"]').click({ position: { x: 4, y: 4 } });
  const details = reader.getByRole('textbox', { name: 'Ticket details' });
  await details.fill('');
  // Keystrokes reach the frame at typing pauses; the textarea keeps the live text meanwhile.
  await details.pressSequentially('Typed key by key', { delay: 15 });
  await expect(details).toHaveValue('Typed key by key');
  // Closing within the typing pause still lands (and saves) the last keys.
  await reader.getByRole('button', { name: 'Close Ticket Reader' }).click();
  await expect(reader).toHaveCount(0);
  await expect
    .poll(() => mutations.map((item) => [item.projectId, item.ticketId, item.patch.details]))
    .toEqual([['target-project', 'git-target:target', 'Typed key by key']]);
});

test('edits a link-opened reader title and up-next like any other reader (HS2-KRVWKF)', async ({ page }) => {
  const mutations: Array<{ projectId: string; ticketId: string; patch: Record<string, unknown> }> = [];
  await mockLayeredProjects(page, mutations);
  await page.setViewportSize({ width: 1200, height: 900 });
  await openProjects(page);
  await page.locator('#app-right-rail').getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
  const reader = ticketReader(page, 'Read and edit HS2-LINK01 in Hot Sheet 2');
  await expect(reader).toBeVisible();
  const heading = reader.locator('[data-action="edit-ticket-title"]');
  await expect(heading).toHaveAttribute('data-editable', 'true');
  await heading.dblclick();
  const title = reader.getByRole('textbox', { name: 'Ticket Title' });
  await expect(title).toHaveValue('First linked reader');
  await title.fill('Renamed from a link');
  // Typing alone never writes; the single save happens when focus leaves the title.
  await page.waitForTimeout(300);
  expect(mutations).toEqual([]);
  await title.blur();
  await expect
    .poll(() => mutations.map((item) => [item.projectId, item.ticketId, item.patch.title]))
    .toEqual([['target-project', 'git-target:target', 'Renamed from a link']]);
  await expect(heading).toContainText('Renamed from a link');
  await page.screenshot({ path: 'target/visual-captures/hs2-krvwkf-linked-title-wide.png', fullPage: true });
  await reader.locator('[data-action="toggle-inspector-up-next"]').click();
  await expect.poll(() => mutations.at(-1)?.patch).toMatchObject({ up_next: true });
  // On a phone the linked reader is a pushed view showing the saved title (HS2-AZTESX).
  await page.setViewportSize({ width: 720, height: 760 });
  await expect(phoneReaderViews(page)).toHaveCount(1);
  await expect(reader.locator('[data-action="edit-ticket-title"]')).toContainText('Renamed from a link');
  await page.screenshot({ path: 'target/visual-captures/hs2-krvwkf-linked-title-narrow.png', fullPage: true });
  await page.setViewportSize({ width: 1200, height: 900 });
  await reader.getByRole('button', { name: 'Close Ticket Reader' }).click();
  await expect(reader).toHaveCount(0);
  expect(mutations.every((item) => item.projectId === 'target-project')).toBe(true);
  // The workspace selection was never edited and shows no leaked title editor.
  const inspector = page.locator('#app-right-rail');
  await expect(inspector.locator('[data-component="ticket-inspector-header"]')).toHaveAttribute(
    'data-ticket-slug',
    'KF-ROOT01',
  );
  await expect(inspector.getByRole('textbox', { name: 'Ticket Title' })).toHaveCount(0);
});

/** A stateful attachment server for the linked target ticket (HS2-W8VEMP). */
async function statefulTargetAttachments(page: Page, initial: Attachment[]) {
  let attachments = [...initial];
  const writes: Array<{ method: string; path: string; body?: unknown; filename?: string | null }> = [];
  const ticketJson = () => ({
    store: target.connection_id,
    ...target,
    blocked_reason: null,
    concurrency_token: `token-target-${writes.length}`,
    notes: [],
    attachments,
  });
  await page.route('**/project-api/target-project/**/tickets/git-target%3Atarget**', async (route) => {
    const request = route.request(),
      method = request.method(),
      path = decodeURIComponent(new URL(request.url()).pathname);
    if (method === 'GET' && /\/tickets\/[^/]+$/.test(path)) return route.fulfill({ json: ticketJson() });
    if (!path.includes('/attachments') || method === 'GET') return route.fallback();
    const id = path.match(/\/attachments\/([^/]+)$/)?.[1];
    if (method === 'POST' && path.endsWith('/attachments')) {
      const filename = decodeURIComponent(request.headers()['x-hotsheet-filename'] ?? 'upload.png');
      writes.push({ method, path, filename });
      attachments = [
        ...attachments,
        {
          id: `UP${attachments.length + 1}`,
          filename,
          created_at: '2026-09-11T00:04:00Z',
          batch_id: decodeURIComponent(request.headers()['x-hotsheet-attachment-batch'] ?? 'upload-batch'),
        },
      ];
      return route.fulfill({ json: ticketJson() });
    }
    const body = request.postDataJSON() as Record<string, unknown> | null;
    writes.push({ method, path, body });
    if (method === 'POST' && path.endsWith('/action'))
      return route.fulfill({ json: { path: `/work/target/attachments/${path.split('/').at(-2)}` } });
    if (method === 'PATCH' && path.endsWith('/attachments')) {
      const ids = body?.attachment_ids as string[];
      attachments = attachments.map((item) =>
        ids.includes(item.id)
          ? {
              ...item,
              batch_id: body?.batch_id as string,
              batch_label: body?.batch_label as string | undefined,
              purpose: body?.purpose as Attachment['purpose'],
            }
          : item,
      );
    } else if (method === 'PUT') {
      // Annotations alone save to the attachment; markup with a crop saves to its `/markup`.
      const markupId = path.match(/\/attachments\/([^/]+)(?:\/markup)?$/)?.[1];
      attachments = attachments.map((item) =>
        item.id === markupId ? { ...item, annotations: body?.annotations as Attachment['annotations'] } : item,
      );
    } else if (method === 'PATCH' && id)
      attachments = attachments.map((item) =>
        item.id === id ? { ...item, filename: body?.filename as string } : item,
      );
    else if (method === 'DELETE' && id) attachments = attachments.filter((item) => item.id !== id);
    return route.fulfill({ json: ticketJson() });
  });
  return writes;
}

test('manages attachments in a link-opened reader through its owning project (HS2-W8VEMP)', async ({ page }) => {
  const sourceWrites: string[] = [];
  page.on('request', (request) => {
    if (request.method() !== 'GET' && request.url().includes('/project-api/source-project/'))
      sourceWrites.push(`${request.method()} ${request.url()}`);
  });
  await mockLayeredProjects(page, [], false, {
    source: [
      {
        id: 'SOURCE',
        filename: 'source.png',
        created_at: '2026-09-11T00:02:00Z',
        batch_id: 'source-batch',
        batch_label: 'Workspace evidence',
        purpose: 'reference',
      },
    ],
  });
  const writes = await statefulTargetAttachments(page, [
    {
      id: 'LINKED',
      filename: 'linked.png',
      created_at: '2026-09-11T00:02:00Z',
      batch_id: 'linked-batch',
      batch_label: 'Linked evidence',
      purpose: 'problem_evidence',
    },
  ]);
  await page.setViewportSize({ width: 1280, height: 900 });
  await openProjects(page);
  await page.locator('[data-component="summary-row"][data-ticket-slug="KF-ROOT01"]').dblclick();
  const workspaceReader = page.getByRole('dialog', { name: 'Read and edit KF-ROOT01 in Kerf' });
  await workspaceReader.getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
  const linked = ticketReader(page, 'Read and edit HS2-LINK01 in Hot Sheet 2');
  await linked.getByRole('tab', { name: /Attachments/ }).click();
  const batch = linked.locator('[data-attachment-batch="linked-batch"]');
  // Relabel the batch: the label saves once, on blur, against the frame's own ticket.
  await linked.getByRole('button', { name: 'Edit Batch Label Linked evidence' }).dblclick();
  const label = batch.getByRole('textbox', { name: /^Batch Label for/ });
  await expect(label).toBeFocused();
  await label.fill('Relabelled from a link');
  await label.blur();
  await expect
    .poll(() => writes.map((item) => [item.method, (item.body as { batch_label?: string } | undefined)?.batch_label]))
    .toEqual([['PATCH', 'Relabelled from a link']]);
  const relabelled = linked.locator('[data-attachment-batch="linked-batch"]');
  await expect(relabelled.getByRole('button', { name: 'Edit Batch Label Relabelled from a link' })).toBeVisible();
  // Change the batch purpose.
  // The purpose pill is a Kerf Select (HS2-K9HSXZ).
  const purpose = relabelled.locator('kui-select[name="attachment-batch-purpose"]');
  await purpose.click();
  await purpose.locator('.kui-select__option[data-value="correctness_evidence"]').click();
  await expect
    .poll(() => (writes.at(-1)?.body as { purpose?: string } | undefined)?.purpose)
    .toBe('correctness_evidence');
  // Upload a file through the frame's own file input.
  await linked
    .locator('input[type="file"][name="ticket-attachments"]')
    .first()
    .setInputFiles({ name: 'added-from-link.png', mimeType: 'image/png', buffer: GALLERY_PNG });
  await expect.poll(() => writes.at(-1)).toMatchObject({ method: 'POST', filename: 'added-from-link.png' });
  await expect(linked.getByText('added-from-link.png').first()).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-w8vemp-linked-attachments-wide.png' });
  // Rename and remove through the attachment menu, against the frame's ticket.
  await linked
    .locator('[data-component="ticket-attachment-item"][data-attachment-name="linked.png"]')
    .click({ button: 'right' });
  await linked.locator('[data-context-menu="attachment"] [data-item-id="rename"]').click();
  // HS2-QRP14P: filename rename is inline (HS2-WMZ6Z5); finish it to exercise the owning-project PATCH.
  const filename = linked.getByRole('textbox', { name: 'Filename for linked.png', exact: true });
  await expect(filename).toBeFocused();
  await filename.fill('renamed-from-link.png');
  await filename.blur();
  await expect
    .poll(() => writes.at(-1))
    .toMatchObject({ method: 'PATCH', body: { filename: 'renamed-from-link.png' } });
  await expect(linked.getByText('renamed-from-link.png').first()).toBeVisible();
  await linked
    .locator('[data-component="ticket-attachment-item"][data-attachment-name="renamed-from-link.png"]')
    .click({ button: 'right' });
  await linked.locator('[data-context-menu="attachment"] [data-item-id="remove"]').click();
  await expect.poll(() => writes.at(-1)?.method).toBe('DELETE');
  await expect(linked.getByText('renamed-from-link.png')).toHaveCount(0);
  // On a phone both readers are pushed views, the linked one on top (HS2-AZTESX).
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(phoneReaderViews(page)).toHaveCount(2);
  await expect(linked.getByText('added-from-link.png').first()).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-w8vemp-linked-attachments-narrow.png' });
  await page.setViewportSize({ width: 1280, height: 900 });
  expect(
    writes.every(
      (item) => item.path.includes('/project-api/target-project/') && item.path.includes('git-target:target'),
    ),
  ).toBe(true);
  await linked.getByRole('button', { name: 'Close Ticket Reader' }).click();
  await workspaceReader.getByRole('tab', { name: /Attachments/ }).click();
  await expect(workspaceReader.getByRole('button', { name: 'Edit Batch Label Workspace evidence' })).toBeVisible();
  expect(sourceWrites).toEqual([]);
});

test('keeps linked reader attachment batches read-only for a provider without attachment edits (HS2-QZFZA8)', async ({
  page,
}) => {
  const attachmentWrites: string[] = [];
  page.on('request', (request) => {
    if (request.url().includes('/attachments') && request.method() !== 'GET') attachmentWrites.push(request.url());
  });
  // The linked ticket's provider adds attachments but cannot edit existing ones (append-only).
  await mockLayeredProjects(
    page,
    [],
    false,
    {
      target: [
        {
          id: 'LINKED',
          filename: 'linked.png',
          created_at: '2026-09-11T00:02:00Z',
          batch_id: 'linked-batch',
          batch_label: 'Linked evidence',
          purpose: 'problem_evidence',
        },
      ],
    },
    {},
    [],
    { 'target-project': { attachment_edit: false } },
  );
  await page.setViewportSize({ width: 1200, height: 900 });
  await openProjects(page);
  await page.locator('[data-component="summary-row"][data-ticket-slug="KF-ROOT01"]').dblclick();
  const workspaceReader = page.getByRole('dialog', { name: 'Read and edit KF-ROOT01 in Kerf' });
  await workspaceReader.getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
  const linked = page.getByRole('dialog', { name: 'Read and edit HS2-LINK01 in Hot Sheet 2' });
  await linked.getByRole('tab', { name: /Attachments/ }).click();
  const batch = linked.locator('[data-attachment-batch="linked-batch"]');
  await expect(batch.getByRole('heading', { name: 'Linked evidence' })).toBeVisible();
  await expect(batch.locator('input[name="attachment-batch-label"]')).toHaveJSProperty('disabled', true);
  await expect(batch.locator('kui-select[name="attachment-batch-purpose"] > .kui-select__trigger')).toBeDisabled();
  await expect(linked.locator('[data-action="edit-attachment-batch-label"]')).toHaveCount(0);
  await expect(
    linked.locator(
      '[data-attachment-group-drop-target], [data-attachment-new-group-drop-target], [data-drag-attachment-id]',
    ),
  ).toHaveCount(0);
  await batch.getByRole('heading', { name: 'Linked evidence' }).dblclick();
  await expect(batch.locator('input[name="attachment-batch-label"]')).not.toBeVisible();
  await linked.getByRole('button', { name: 'Close Ticket Reader' }).click();
  expect(attachmentWrites).toEqual([]);
  expect(
    await page.evaluate(() => Object.keys(localStorage).filter((key) => key.includes('attachment_label'))),
  ).toEqual([]);
});

test('opens media from a stacked linked reader in the gallery for that reader ticket (HS2-97E0QR)', async ({
  page,
}) => {
  await mockLayeredProjects(page, [], false, {
    target: [{ id: 'LINKED-IMG', filename: 'linked-proof.png', created_at: '2026-09-11T00:02:00Z' }],
  });
  await openProjects(page);
  await page.locator('[data-component="summary-row"][data-ticket-slug="KF-ROOT01"]').dblclick();
  const baseReader = page.getByRole('dialog', { name: 'Read and edit KF-ROOT01 in Kerf' });
  await baseReader.getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
  const linked = page.getByRole('dialog', { name: 'Read and edit HS2-LINK01 in Hot Sheet 2' });
  await expect(linked.getByText('Reader 2 of 2')).toBeVisible();
  await linked.getByRole('tab', { name: /Attachments/ }).click();
  const opener = linked.locator('[data-action="open-attachment-gallery"]').first();
  await expect(opener).toBeVisible();
  await opener.click();
  // The gallery shows the linked reader's own media (from its project), above both readers.
  const gallery = page.locator('[data-component="attachment-gallery"]');
  await expect(gallery).toBeVisible();
  await expect(gallery).toContainText('linked-proof.png');
  await expect(gallery.locator('img').first()).toHaveAttribute(
    'src',
    // Same checkout-scoped URL the linked reader itself uses: its owning checkout and ticket.
    /\/checkouts\/target-project\/tickets\/git-target%3Atarget\/attachments\/LINKED-IMG$/,
  );
  const galleryOnTop = await gallery.evaluate((node) => {
    const box = node.getBoundingClientRect(),
      hit = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
    return Boolean(hit && node.contains(hit));
  });
  expect(galleryOnTop).toBe(true);
  // The linked reader's provider edits attachments, so its gallery offers markup (HS2-W8VEMP).
  await expect(gallery.getByRole('button', { name: 'Annotate media' })).toBeEnabled();
  await page.screenshot({ path: test.info().outputPath('hs2-97e0qr-linked-reader-gallery.png') });
  // Closing the gallery returns to the linked reader, still stacked above the base reader.
  await page.keyboard.press('Escape');
  await expect(gallery).toHaveCount(0);
  await expect(linked).toBeVisible();
  await expect(linked.getByText('Reader 2 of 2')).toBeVisible();
});

test('saves gallery markup and runs gallery-menu actions from a linked reader against its own project (HS2-KKB9VF)', async ({
  page,
}) => {
  const sourceWrites: string[] = [];
  page.on('request', (request) => {
    if (request.method() !== 'GET' && request.url().includes('/project-api/source-project/'))
      sourceWrites.push(`${request.method()} ${request.url()}`);
  });
  const media: Attachment[] = [
    { id: 'LINKED-IMG', filename: 'linked-proof.png', created_at: '2026-09-11T00:02:00Z' },
    { id: 'LINKED-IMG2', filename: 'linked-second.png', created_at: '2026-09-11T00:03:00Z' },
  ];
  await mockLayeredProjects(page, [], false, { target: media });
  const writes = await statefulTargetAttachments(page, media);
  await page.setViewportSize({ width: 1280, height: 900 });
  await openProjects(page);
  await page.locator('[data-component="summary-row"][data-ticket-slug="KF-ROOT01"]').dblclick();
  const workspaceReader = page.getByRole('dialog', { name: 'Read and edit KF-ROOT01 in Kerf' });
  await workspaceReader.getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
  const linked = page.getByRole('dialog', { name: 'Read and edit HS2-LINK01 in Hot Sheet 2' });
  await linked.getByRole('tab', { name: /Attachments/ }).click();
  const gallery = page.locator('[data-component="attachment-gallery"]');
  const openInGallery = async (filename: string) => {
    await linked.getByRole('button', { name: `Open ${filename} in media gallery` }).click();
    await expect(gallery).toBeVisible();
    await expect(gallery).toContainText(filename);
  };

  // Draw a rectangle and finish markup: one PUT to the frame's project and qualified ticket id.
  await openInGallery('linked-proof.png');
  await gallery.getByRole('button', { name: 'Annotate media' }).click();
  await gallery.getByRole('button', { name: 'Add rectangle' }).click();
  const surface = gallery.locator('[data-gallery-annotation-surface="true"]'),
    box = (await surface.boundingBox())!;
  await page.mouse.move(box.x + box.width * 0.2, box.y + box.height * 0.2);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width * 0.6, box.y + box.height * 0.6, { steps: 4 });
  await page.mouse.up();
  await gallery.getByRole('textbox', { name: 'Annotation note' }).fill('Check this edge');
  await gallery.getByRole('button', { name: 'Finish markup' }).click();
  await expect.poll(() => writes.filter((item) => item.method === 'PUT').length).toBe(1);
  const markup = writes.find((item) => item.method === 'PUT')!;
  expect(markup.path).toContain('/project-api/target-project/');
  expect(markup.path).toMatch(/\/tickets\/git-target:target\/attachments\/LINKED-IMG$/);
  expect((markup.body as { annotations: Array<{ text?: string }> }).annotations).toEqual([
    expect.objectContaining({ text: 'Check this edge', shape: { type: 'rect' } }),
  ]);
  await expect(gallery.locator('.attachment-gallery__annotation')).toHaveCount(1);
  await page.screenshot({ path: 'target/visual-captures/hs2-kkb9vf-linked-gallery-markup-1280.png' });
  await page.keyboard.press('Escape');
  await expect(gallery).toHaveCount(0);
  await expect(linked).toBeVisible();

  // Show the file location from the gallery's own attachment menu: a host action on the frame's ticket.
  await openInGallery('linked-second.png');
  await gallery.getByRole('button', { name: 'More image actions' }).click();
  const menu = page.locator('[data-context-menu="attachment"]');
  await page.screenshot({ path: 'target/visual-captures/hs2-kkb9vf-linked-gallery-menu-1280.png' });
  await menu.getByRole('menuitem', { name: attachmentRevealLabel }).click();
  await expect.poll(() => writes.at(-1)).toMatchObject({ method: 'POST', body: { action: 'reveal' } });
  expect(writes.at(-1)!.path).toMatch(
    /\/project-api\/target-project\/.*\/tickets\/git-target:target\/attachments\/LINKED-IMG2\/action$/,
  );

  // Remove from the gallery menu: DELETE against the frame's ticket; the linked reader drops it.
  if (!(await gallery.isVisible())) await openInGallery('linked-second.png');
  await gallery.getByRole('button', { name: 'More image actions' }).click();
  await menu.getByRole('menuitem', { name: 'Remove' }).click();
  await expect.poll(() => writes.at(-1)?.method).toBe('DELETE');
  expect(writes.at(-1)!.path).toMatch(
    /\/project-api\/target-project\/.*\/tickets\/git-target:target\/attachments\/LINKED-IMG2$/,
  );
  await expect(linked.getByText('linked-second.png')).toHaveCount(0);
  if (await gallery.isVisible()) await page.keyboard.press('Escape');
  await expect(gallery).toHaveCount(0);

  // The workspace selection was never touched.
  expect(sourceWrites).toEqual([]);
  await linked.getByRole('button', { name: 'Close Ticket Reader' }).click();
  await expect(workspaceReader).toBeVisible();
  await expect(page.locator('#app-right-rail [data-component="ticket-inspector-header"]')).toHaveAttribute(
    'data-ticket-slug',
    'KF-ROOT01',
  );
});

test('merges a concurrent remote edit into a linked reader draft instead of discarding it (HS2-A4XCXE)', async ({
  page,
}) => {
  await mockLayeredProjects(page);
  let details = 'First line\nSecond line',
    token = 'token-target';
  const patches: Array<Record<string, unknown>> = [];
  const ticketJson = () => ({
    store: target.connection_id,
    ...target,
    details,
    blocked_reason: null,
    concurrency_token: token,
    notes: [],
    attachments: [],
  });
  await page.route('**/project-api/target-project/**/tickets/git-target%3Atarget', async (route) => {
    const request = route.request();
    if (request.method() === 'GET') return route.fulfill({ json: ticketJson() });
    if (request.method() !== 'PATCH') return route.fallback();
    const patch = request.postDataJSON() as Record<string, unknown>;
    patches.push(patch);
    if (patch.expected_token !== token)
      return route.fulfill({
        status: 409,
        json: { error: "ticket 'HS2-STALE' changed since it was read", code: 'ticket_changed' },
      });
    if (typeof patch.details === 'string') details = patch.details;
    token = `committed-${patches.length}`;
    return route.fulfill({ json: ticketJson() });
  });
  await page.setViewportSize({ width: 1200, height: 900 });
  await openProjects(page);
  await page.locator('#app-right-rail').getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
  const reader = page.getByRole('dialog', { name: 'Read and edit HS2-LINK01 in Hot Sheet 2' });
  await reader.locator('[data-action="edit-markdown"]').click({ position: { x: 4, y: 4 } });
  const editor = reader.getByRole('textbox', { name: 'Ticket details' });
  await expect(editor).toHaveValue('First line\nSecond line');
  // Another writer appends a line the reader has not seen.
  details = 'First line\nSecond line\nAppended elsewhere';
  token = 'remote-append';
  await editor.fill('First line, edited in the reader\nSecond line');
  // Text edits save when focus leaves the editor, never while typing (HS2-RE1PS6).
  await editor.blur();
  await expect.poll(() => details).toBe('First line, edited in the reader\nSecond line\nAppended elsewhere');
  // Leaving the editor closes it; the rendered details show the merged text.
  const rendered = reader.locator('[data-action="edit-markdown"]');
  await expect(rendered).toContainText('First line, edited in the reader');
  await expect(rendered).toContainText('Appended elsewhere');
  await expect(page.locator('.app-error')).toHaveCount(0);
  await rendered.click({ position: { x: 4, y: 4 } });
  await expect(editor).toHaveValue('First line, edited in the reader\nSecond line\nAppended elsewhere');
  // A genuine overlap keeps the draft and asks with the conflict card instead of silently replacing it (HS2-JT2AFG).
  details = 'First line, rewritten elsewhere\nSecond line\nAppended elsewhere';
  token = 'remote-overlap';
  await editor.fill('First line, rewritten here\nSecond line\nAppended elsewhere');
  await editor.blur();
  await expect(reader.getByRole('region', { name: 'Resolve details Conflict' })).toBeVisible();
  await expect(page.locator('.app-error')).toHaveCount(0);
  await expect(editor).toHaveValue('First line, rewritten here\nSecond line\nAppended elsewhere');
});

for (const { overlap, compactWidth } of [
  { overlap: true },
  { overlap: false },
  { overlap: true, compactWidth: 900 },
  { overlap: true, compactWidth: 390 },
]) {
  const title = compactWidth
    ? `HS2-TDXW0B leaves both linked reader conflict actions available during the attachment toast at ${compactWidth}px`
    : `HS2-X7TXDG saves a linked draft after an attachment refresh with ${overlap ? 'overlapping' : 'disjoint'} edits`;
  test(title, async ({ page }) => {
    await mockLayeredProjects(page);
    const original = 'First line\nSecond line',
      mine = 'First line, edited here\nSecond line',
      theirs = overlap ? 'First line, edited remotely\nSecond line' : 'First line\nSecond line, edited remotely';
    let details = original,
      token = 'before-edit',
      attached = false;
    const patches: Record<string, unknown>[] = [];
    const ticketJson = () => ({
      store: target.connection_id,
      ...target,
      details,
      blocked_reason: null,
      concurrency_token: token,
      notes: [],
      attachments: attached ? [{ id: 'proof', filename: 'proof.txt', created_at: '2026-09-11T00:03:00Z' }] : [],
    });
    const path = '**/project-api/target-project/**/tickets/git-target%3Atarget';
    await page.route(path, async (route) => {
      const request = route.request();
      if (request.method() === 'GET') return route.fulfill({ json: ticketJson() });
      if (request.method() !== 'PATCH') return route.fallback();
      const patch = request.postDataJSON() as Record<string, unknown>;
      patches.push(patch);
      if (patch.expected_token !== token)
        return route.fulfill({ status: 409, json: { error: 'The ticket changed', code: 'ticket_changed' } });
      if (typeof patch.details === 'string') details = patch.details;
      token = 'after-save';
      return route.fulfill({ json: ticketJson() });
    });
    await page.route(`${path}/attachments`, (route) => {
      attached = true;
      token = 'after-attachment';
      return route.fulfill({ status: 201, json: ticketJson() });
    });

    await page.setViewportSize({ width: 1280, height: 900 });
    await openProjects(page);
    await page.locator('#app-right-rail').getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
    const dialog = page.getByRole('dialog', { name: 'Read and edit HS2-LINK01 in Hot Sheet 2' });
    await expect(dialog).toBeVisible();
    if (compactWidth) {
      await page.setViewportSize({ width: compactWidth, height: 900 });
      await expectPhoneLayoutSettled(page);
    }
    const reader = compactWidth ? phoneTopReader(page) : dialog;
    await reader.locator('[data-action="edit-markdown"]').click({ position: { x: 4, y: 4 } });
    const editor = reader.getByRole('textbox', { name: 'Ticket details' });
    await expect(editor).toHaveValue(original);
    await editor.fill(mine);

    details = theirs;
    token = 'remote-edit';
    await editor.evaluate((node) => {
      const transfer = new DataTransfer();
      transfer.items.add(new File(['proof'], 'proof.txt', { type: 'text/plain' }));
      node.dispatchEvent(new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: transfer }));
    });
    const attachmentNotice = page.locator('[data-app-toast]', { hasText: '1 attachment added.' });
    await expect(attachmentNotice).toBeVisible();
    await expect(editor).toBeFocused();
    await expect(editor).toHaveValue(mine);
    expect(patches).toEqual([]);
    await editor.blur();

    const conflict = page.getByRole('region', { name: 'Resolve details Conflict' });
    if (overlap) {
      await expect(conflict).toBeVisible();
      await expect(editor).toHaveValue(mine);
      expect(patches).toEqual([]);
      expect(details).toBe(theirs);
      if (compactWidth) {
        await conflict.scrollIntoViewIfNeeded();
        const useTheirs = conflict.getByRole('button', { name: 'Use Theirs' });
        const applyMerged = conflict.getByRole('button', { name: 'Apply Merged Value' });
        await useTheirs.click({ trial: true });
        await applyMerged.click({ trial: true });
        await expect(attachmentNotice).toBeVisible();
        await page.screenshot({
          path: test.info().outputPath(`hs2-tdxw0b-${compactWidth}.png`),
          animations: 'disabled',
        });
        await useTheirs.click();
        await expect(conflict).toHaveCount(0);
        expect(patches).toEqual([]);
        await page.setViewportSize({ width: 1280, height: 900 });
        await expect(dialog).toBeVisible();
        await expect(dialog.getByRole('region', { name: 'Resolve details Conflict' })).toHaveCount(0);
        return;
      }
      await expect(attachmentNotice).toBeHidden();
      for (const [label, width] of [
        ['wide', 1280],
        ['medium', 900],
        ['narrow', 390],
        ['wide-again', 1280],
      ] as const) {
        await page.setViewportSize({ width, height: 900 });
        const compact = label === 'medium' || label === 'narrow';
        if (compact) await expectPhoneLayoutSettled(page);
        else await expect(reader).toBeVisible();
        const card = (compact ? phoneTopReader(page) : reader).getByRole('region', {
          name: 'Resolve details Conflict',
        });
        await expect(card).toBeVisible();
        await card.scrollIntoViewIfNeeded();
        await expect(card.getByRole('button', { name: 'Apply Merged Value' })).toBeInViewport();
        await page.screenshot({ path: test.info().outputPath(`hs2-x7txdg-${label}.png`), animations: 'disabled' });
        if (label === 'narrow') {
          await page.emulateMedia({ colorScheme: 'dark' });
          await page.screenshot({
            path: test.info().outputPath('hs2-x7txdg-narrow-dark.png'),
            animations: 'disabled',
          });
          await page.emulateMedia({ colorScheme: 'light' });
        }
      }
      await conflict.getByRole('button', { name: 'Use Theirs' }).click();
      await expect(conflict).toHaveCount(0);
      expect(patches).toEqual([]);
    } else {
      const merged = 'First line, edited here\nSecond line, edited remotely';
      await expect.poll(() => details).toBe(merged);
      expect(patches).toEqual([{ actor: { role: 'human' }, details: merged, expected_token: 'after-attachment' }]);
      await expect(conflict).toHaveCount(0);
    }
  });
}

test('retries a failed linked reader Details save on the next focus loss, never over an overlap (HS2-Y0VRXR)', async ({
  page,
}) => {
  await mockLayeredProjects(page);
  let details = 'First line\nSecond line',
    token = 'token-target',
    failing = true;
  const patches: Array<Record<string, unknown>> = [];
  const ticketJson = () => ({
    store: target.connection_id,
    ...target,
    details,
    blocked_reason: null,
    concurrency_token: token,
    notes: [],
    attachments: [],
  });
  await page.route('**/project-api/target-project/**/tickets/git-target%3Atarget', async (route) => {
    const request = route.request();
    if (request.method() === 'GET') return route.fulfill({ json: ticketJson() });
    if (request.method() !== 'PATCH') return route.fallback();
    const patch = request.postDataJSON() as Record<string, unknown>;
    patches.push(patch);
    if (failing)
      return route.fulfill({ status: 503, json: { error: 'The ticket store is unavailable.', code: 'unavailable' } });
    if (patch.expected_token !== token)
      return route.fulfill({
        status: 409,
        json: { error: "ticket 'HS2-STALE' changed since it was read", code: 'ticket_changed' },
      });
    if (typeof patch.details === 'string') details = patch.details;
    token = `committed-${patches.length}`;
    return route.fulfill({ json: ticketJson() });
  });
  await page.setViewportSize({ width: 1200, height: 900 });
  await openProjects(page);
  await page.locator('#app-right-rail').getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
  const reader = page.getByRole('dialog', { name: 'Read and edit HS2-LINK01 in Hot Sheet 2' });
  const rendered = reader.locator('[data-action="edit-markdown"]');
  await rendered.click({ position: { x: 4, y: 4 } });
  const editor = reader.getByRole('textbox', { name: 'Ticket details' });
  await editor.fill('First line, edited in the reader\nSecond line');
  await editor.blur();
  await expect(page.locator('.app-error')).toContainText('The ticket store is unavailable.');
  await expect(editor).toHaveValue('First line, edited in the reader\nSecond line');
  expect(patches).toHaveLength(1);

  // No new typing: the focus loss resends the edit, and the editor stays open while it fails.
  await editor.focus();
  await editor.blur();
  await expect.poll(() => patches.length).toBe(2);
  expect(patches[1]?.details).toBe('First line, edited in the reader\nSecond line');
  await expect(editor).toBeVisible();
  await expect(editor).toHaveValue('First line, edited in the reader\nSecond line');

  // Once the store answers, the next focus loss saves it and closes the editor.
  failing = false;
  await editor.focus();
  await editor.blur();
  await expect.poll(() => details).toBe('First line, edited in the reader\nSecond line');
  await expect(editor).toBeHidden();
  await expect(rendered).toContainText('First line, edited in the reader');
  expect(patches).toHaveLength(3);

  // An overlapping remote edit hands the draft to the frame's conflict card; leaving again without typing
  // must not send the draft over the other edit (HS2-JT2AFG).
  await rendered.click({ position: { x: 4, y: 4 } });
  details = 'First line, rewritten elsewhere\nSecond line';
  token = 'remote-overlap';
  await editor.fill('First line, rewritten here\nSecond line');
  await editor.blur();
  const card = reader.getByRole('region', { name: 'Resolve details Conflict' });
  await expect(card).toBeVisible();
  const sent = patches.length;
  await editor.focus();
  await editor.blur();
  await page.waitForTimeout(300);
  expect(patches).toHaveLength(sent);
  expect(details).toBe('First line, rewritten elsewhere\nSecond line');
  // The card still owns the user's text after that focus loss.
  await expect(card).toBeVisible();
  await expect(card.getByRole('textbox', { name: 'Merged details' })).toHaveValue(
    'First line, rewritten here\nSecond line',
  );
});

test('keeps a linked reader overlap recoverable in the conflict card beneath its field (HS2-JT2AFG)', async ({
  page,
}) => {
  await mockLayeredProjects(page);
  let details = 'First line\nSecond line',
    noteText = 'Original note',
    token = 'token-target';
  const patches: Array<Record<string, unknown>> = [];
  const ticketJson = () => ({
    store: target.connection_id,
    ...target,
    details,
    blocked_reason: null,
    concurrency_token: token,
    notes: [
      {
        id: 'N1',
        kind: 'regular',
        created_at: '2026-09-11T00:02:00Z',
        edited_at: '2026-09-11T00:02:00Z',
        text: noteText,
      },
    ],
    attachments: [],
  });
  await page.route('**/project-api/target-project/**/tickets/git-target%3Atarget', async (route) => {
    const request = route.request();
    if (request.method() === 'GET') return route.fulfill({ json: ticketJson() });
    if (request.method() !== 'PATCH') return route.fallback();
    const patch = request.postDataJSON() as Record<string, unknown>;
    patches.push(patch);
    if (patch.expected_token !== token)
      return route.fulfill({
        status: 409,
        json: { error: "ticket 'HS2-STALE' changed since it was read", code: 'ticket_changed' },
      });
    if (typeof patch.details === 'string') details = patch.details;
    if (typeof patch.note === 'string') noteText = patch.note;
    token = `committed-${patches.length}`;
    return route.fulfill({ json: ticketJson() });
  });
  await page.setViewportSize({ width: 1200, height: 900 });
  await openProjects(page);
  await page.locator('#app-right-rail').getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
  const reader = page.getByRole('dialog', { name: 'Read and edit HS2-LINK01 in Hot Sheet 2' });
  const rendered = reader.locator('[data-action="edit-markdown"]');
  const editor = reader.getByRole('textbox', { name: 'Ticket details' });
  const card = reader.getByRole('region', { name: 'Resolve details Conflict' });
  const merged = card.getByRole('textbox', { name: 'Merged details' });

  // 1. An overlap shows the inspector's card beneath Details, keeping the user's text.
  await rendered.click({ position: { x: 4, y: 4 } });
  details = 'First line, rewritten elsewhere\nSecond line';
  token = 'remote-1';
  await editor.fill('First line, rewritten here\nSecond line');
  await editor.blur();
  await expect(card).toBeVisible();
  expect(patches).toHaveLength(1);
  await expect(page.locator('.app-error')).toHaveCount(0);
  await expect(card).toContainText('First line, rewritten elsewhere');
  await expect(card).toContainText('First line, rewritten here');
  await expect(merged).toHaveValue('First line, rewritten here\nSecond line');
  // The card sits beneath the Details section, never above it (HS2-3TSEAX).
  const detailsBox = await reader.locator('[data-component="markdown-editor"]').first().boundingBox(),
    cardBox = await card.boundingBox();
  expect(cardBox!.y).toBeGreaterThan(detailsBox!.y);
  // A focus loss with no typing sends nothing and leaves the card owning the user's text.
  await editor.focus();
  await editor.blur();
  await page.waitForTimeout(300);
  expect(patches).toHaveLength(1);
  await expect(card).toBeVisible();

  // 2. Use Theirs keeps the remote text without a write.
  await card.getByRole('button', { name: 'Use Theirs' }).click();
  await expect(card).toHaveCount(0);
  await expect(rendered).toContainText('First line, rewritten elsewhere');
  expect(patches).toHaveLength(1);
  if (await editor.isVisible()) await editor.blur();
  await page.waitForTimeout(300);
  expect(patches).toHaveLength(1);

  // 3. A second overlap: typing in the merge field never writes; Apply Merged Value saves once.
  await rendered.click({ position: { x: 4, y: 4 } });
  await expect(editor).toHaveValue('First line, rewritten elsewhere\nSecond line');
  details = 'First line, rewritten a third way\nSecond line';
  token = 'remote-2';
  await editor.fill('First line, mine again\nSecond line');
  await editor.blur();
  await expect(card).toBeVisible();
  expect(patches).toHaveLength(2);
  await merged.fill('First line, both of ours\nSecond line');
  await page.waitForTimeout(300);
  expect(patches).toHaveLength(2);
  await card.getByRole('button', { name: 'Apply Merged Value' }).click();
  await expect.poll(() => details).toBe('First line, both of ours\nSecond line');
  expect(patches.at(-1)).toMatchObject({
    details: 'First line, both of ours\nSecond line',
    expected_token: 'remote-2',
  });
  await expect(card).toHaveCount(0);
  // Focus moved from the editor into its card, so the editor stayed open (HS2-3TSEAX); it now holds the
  // saved merge, and leaving it closes on that text without another write.
  await expect(editor).toHaveValue('First line, both of ours\nSecond line');
  await editor.focus();
  await editor.blur();
  await expect(rendered).toContainText('First line, both of ours');
  await page.waitForTimeout(300);
  expect(patches).toHaveLength(3);

  // 4. A note overlap shows its card beneath that note; Apply saves to the frame's own ticket.
  await reader
    .locator('[data-note-id="N1"] .note-card__body p')
    .first()
    .click({ position: { x: 4, y: 4 } });
  const noteEditor = reader.getByRole('textbox', { name: 'Note body' });
  await expect(noteEditor).toBeVisible();
  noteText = 'Note rewritten elsewhere';
  token = 'remote-3';
  await noteEditor.fill('Note rewritten here');
  await noteEditor.blur();
  const noteConflict = reader.getByRole('region', { name: 'Resolve note Conflict' });
  await expect(noteConflict).toBeVisible();
  await expect(noteConflict.getByRole('textbox', { name: 'Merged note' })).toHaveValue('Note rewritten here');
  await noteConflict.getByRole('button', { name: 'Apply Merged Value' }).click();
  await expect.poll(() => noteText).toBe('Note rewritten here');
  expect(patches.at(-1)).toMatchObject({ note_id: 'N1', note: 'Note rewritten here', expected_token: 'remote-3' });
  await expect(noteConflict).toHaveCount(0);
});

for (const action of ['Respond', 'No Response Needed'] as const) {
  test(`answers a linked reader frame feedback prompt with ${action} on the frame ticket (HS2-04XTV5)`, async ({
    page,
  }) => {
    const mutations: Array<{ projectId: string; ticketId: string; patch: Record<string, unknown> }> = [];
    const prompt = {
      id: 'FB1',
      kind: 'feedback_needed',
      created_at: '2026-09-11T00:02:00Z',
      edited_at: '2026-09-11T00:02:00Z',
      text: 'Should the linked frame keep its draft?',
    };
    await mockLayeredProjects(page, mutations, false, {}, { target: [prompt] });
    await page.setViewportSize({ width: 1200, height: 900 });
    await openProjects(page);
    await page.locator('#app-right-rail').getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
    const reader = page.getByRole('dialog', { name: 'Read and edit HS2-LINK01 in Hot Sheet 2' }),
      card = reader.locator('article[data-note-id="FB1"]'),
      response = card.getByRole('textbox', { name: 'Feedback response' });
    await expect(response).toBeVisible();
    await response.fill('Keep it, please.');
    // A frame reply stays a local draft until an explicit action (HS2-MB2Q10).
    await response.blur();
    await page.waitForTimeout(300);
    expect(mutations).toEqual([]);
    await card.getByRole('button', { name: action, exact: true }).click();
    await expect
      .poll(() => mutations.map((item) => [item.projectId, item.ticketId, item.patch.note, item.patch.note_kind]))
      .toEqual([
        [
          'target-project',
          'git-target:target',
          action === 'Respond' ? 'Keep it, please.' : 'No response needed',
          'regular',
        ],
      ]);
    expect(mutations.some((item) => item.patch.note_id === 'FB1')).toBe(false);
    // The workspace selection is untouched by a frame answer.
    await expect(page.locator('#app-right-rail [data-component="ticket-inspector-header"]')).toHaveAttribute(
      'data-ticket-slug',
      'KF-ROOT01',
    );
  });
}

test('resolves a stale linked-frame No Response Needed without resending it (HS2-VBFSZJ)', async ({ page }) => {
  await mockLayeredProjects(page);
  const state = {
    token: 1,
    notes: [
      {
        id: 'FB1',
        kind: 'feedback_needed',
        created_at: '2026-09-11T00:02:00Z',
        edited_at: '2026-09-11T00:02:00Z',
        text: 'FEEDBACK NEEDED: should the synthetic frame keep its draft?',
      } as Record<string, unknown>,
    ],
  };
  const writes: Array<{ status: number; body: Record<string, unknown> }> = [];
  const ticketJson = () => ({
    store: target.connection_id,
    ...target,
    blocked_reason: null,
    concurrency_token: `token-target-${state.token}`,
    notes: state.notes,
    attachments: [],
  });
  await page.route('**/project-api/target-project/**/tickets/git-target%3Atarget**', async (route) => {
    const request = route.request(),
      path = decodeURIComponent(new URL(request.url()).pathname);
    if (path.endsWith('/code-review') || path.includes('/attachments')) return route.fallback();
    if (request.method() === 'GET') return route.fulfill({ json: ticketJson() });
    if (request.method() !== 'PATCH') return route.fallback();
    const body = request.postDataJSON() as Record<string, unknown>;
    // The real server's typed stale-token refusal and response_to authority.
    if (body.expected_token !== undefined && body.expected_token !== `token-target-${state.token}`) {
      writes.push({ status: 409, body });
      return route.fulfill({
        status: 409,
        json: { error: 'ticket changed since it was read', code: 'ticket_changed' },
      });
    }
    if (!state.notes.some((note) => note.id === body.response_to && note.kind === 'feedback_needed')) {
      writes.push({ status: 400, body });
      return route.fulfill({
        status: 400,
        json: { error: 'response_to must name a feedback request on this ticket', code: 'invalid_response_target' },
      });
    }
    writes.push({ status: 200, body });
    return route.fulfill({ json: ticketJson() });
  });
  await page.setViewportSize({ width: 1200, height: 900 });
  await openProjects(page);
  await page.locator('#app-right-rail').getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
  const reader = page.getByRole('dialog', { name: 'Read and edit HS2-LINK01 in Hot Sheet 2' }),
    card = reader.locator('article[data-note-id="FB1"]'),
    dismiss = card.getByRole('button', { name: 'No Response Needed', exact: true });
  await expect(dismiss).toBeVisible();
  await card.getByRole('textbox', { name: 'Feedback response', exact: true }).fill('A local reply to discard');
  // Another writer corrects the request to an explicit regular note while the frame editor stays open.
  state.notes = [{ ...state.notes[0], kind: 'regular', kind_explicit: true }];
  state.token += 1;
  await dismiss.click();
  await expect(
    page.getByText('This feedback request was already resolved, so no response was sent.').first(),
  ).toBeVisible();
  await expect(dismiss).toHaveCount(0);
  await expect(card.getByRole('textbox', { name: 'Feedback response', exact: true })).toHaveCount(0);
  await expect(card.getByRole('textbox', { name: 'Note body', exact: true })).toHaveCount(0);
  await expect(page.locator('.app-error')).toHaveCount(0);
  expect(writes.map((write) => [write.status, write.body.response_to])).toEqual([[409, 'FB1']]);
  // The workspace selection is untouched by the frame's outcome.
  await expect(page.locator('#app-right-rail [data-component="ticket-inspector-header"]')).toHaveAttribute(
    'data-ticket-slug',
    'KF-ROOT01',
  );
});

/** A stateful target-ticket server: note adds, deletes, and started phases persist (HS2-ANRXAE). */
async function statefulTargetTicket(page: Page, initialNotes: Array<Record<string, unknown>> = []) {
  const state = {
    notes: [...initialNotes],
    status: target.status,
    started_phase: null as string | null,
    token: 1,
  };
  const requests: Array<{ method: string; path: string; body?: Record<string, unknown> }> = [];
  const ticketJson = () => ({
    store: target.connection_id,
    ...target,
    status: state.status,
    started_phase: state.started_phase,
    blocked_reason: null,
    concurrency_token: `token-target-${state.token}`,
    notes: state.notes,
    attachments: [],
  });
  await page.route('**/project-api/target-project/**/tickets/git-target%3Atarget**', async (route) => {
    const request = route.request(),
      path = decodeURIComponent(new URL(request.url()).pathname),
      method = request.method();
    if (path.endsWith('/code-review') || path.includes('/attachments')) return route.fallback();
    const noteId = path.match(/\/notes\/([^/]+)$/)?.[1];
    if (noteId && method === 'DELETE') {
      requests.push({ method, path });
      state.notes = state.notes.filter((note) => note.id !== noteId);
      state.token += 1;
      return route.fulfill({ json: ticketJson() });
    }
    if (method === 'GET') return route.fulfill({ json: ticketJson() });
    if (method !== 'PATCH') return route.fallback();
    const body = request.postDataJSON() as Record<string, unknown>;
    requests.push({ method, path, body });
    if (typeof body.note === 'string' && typeof body.note_id !== 'string')
      state.notes = [
        ...state.notes,
        {
          id: `ADDED${state.notes.length + 1}`,
          kind: body.note_kind ?? 'regular',
          created_at: '2026-09-11T00:03:00Z',
          edited_at: '2026-09-11T00:03:00Z',
          text: body.note,
        },
      ];
    if (typeof body.status === 'string') state.status = body.status;
    if (Object.hasOwn(body, 'started_phase')) state.started_phase = (body.started_phase as string | null) ?? null;
    state.token += 1;
    return route.fulfill({ json: ticketJson() });
  });
  return requests;
}

test('adds and deletes notes and records the started phase in a link-opened reader (HS2-ANRXAE)', async ({ page }) => {
  const workspaceWrites: string[] = [];
  page.on('request', (request) => {
    if (request.method() !== 'GET' && request.url().includes('/project-api/source-project/'))
      workspaceWrites.push(`${request.method()} ${request.url()}`);
  });
  await mockLayeredProjects(page);
  const requests = await statefulTargetTicket(page);
  await page.setViewportSize({ width: 1280, height: 900 });
  await openProjects(page);
  await page.locator('#app-right-rail').getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
  const reader = ticketReader(page, 'Read and edit HS2-LINK01 in Hot Sheet 2');
  await expect(reader).toBeVisible();
  // The frame owns its composer: opening it never opens the workspace inspector's composer.
  await reader.locator('[data-action="add-ticket-note"]').first().click();
  const composer = reader.getByRole('textbox', { name: 'New note' });
  await expect(composer).toBeFocused();
  await expect(page.locator('#app-right-rail [name="new-note-body"]')).toHaveCount(0);
  await composer.pressSequentially('Noted from a linked reader', { delay: 10 });
  // Typing still leaves time to revise the draft before the quiet-period save.
  await page.waitForTimeout(300);
  expect(requests).toEqual([]);
  await page.screenshot({ path: 'target/visual-captures/hs2-anrxae-linked-composer-wide.png' });
  await composer.blur();
  await expect
    .poll(() => requests.map((item) => [item.method, item.body?.note, item.body?.note_kind]))
    .toEqual([['PATCH', 'Noted from a linked reader', 'regular']]);
  const added = reader.locator('article[data-note-id="ADDED1"]');
  await expect(added).toContainText('Noted from a linked reader');
  await expect(reader.locator('[name="new-note-body"]')).toHaveCount(0);
  // Clearing a regular note on blur deletes through the frame's own checkout and identity.
  await added.locator('.note-card__body').click({ position: { x: 4, y: 4 } });
  const noteEditor = reader.getByRole('textbox', { name: 'Note body' });
  await noteEditor.fill('   ');
  await noteEditor.blur();
  await expect(added).toHaveCount(0);
  expect(requests.at(-1)).toMatchObject({
    method: 'DELETE',
    path: expect.stringMatching(/checkouts\/target-project\/tickets\/git-target:target\/notes\/ADDED1$/),
  });
  // Record a started phase from the reader's status menu, routed to the owning project.
  const status = reader.locator('.ticket-status-menu');
  await status.locator('[data-inspector-status-menu] > button').click();
  await status.locator('[data-ticket-status="started"]').hover();
  const working = status.locator('[data-started-phase="working"]');
  await expect(working).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-anrxae-linked-phase-menu-wide.png' });
  await working.click();
  await expect.poll(() => requests.at(-1)?.body).toMatchObject({ started_phase: 'working' });
  await expect(status.locator('[data-component="status-badge"]')).toHaveText('Working');
  // On a phone the linked reader is a pushed view with its own composer (HS2-AZTESX).
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(phoneReaderViews(page)).toHaveCount(1);
  await reader.locator('[data-action="add-ticket-note"]').first().click();
  await expect(reader.getByRole('textbox', { name: 'New note' })).toBeVisible();
  await page.screenshot({ path: 'target/visual-captures/hs2-anrxae-linked-composer-narrow.png' });
  // Cancelling drops only this frame's draft.
  await reader.getByRole('button', { name: 'Cancel' }).click();
  await expect(reader.locator('[name="new-note-body"]')).toHaveCount(0);
  await page.setViewportSize({ width: 1280, height: 900 });
  await reader.getByRole('button', { name: 'Close Ticket Reader' }).click();
  await expect(reader).toHaveCount(0);
  expect(requests.every((item) => item.path.includes('/checkouts/target-project/'))).toBe(true);
  expect(workspaceWrites).toEqual([]);
  await expect(page.locator('#app-right-rail [data-component="ticket-inspector-header"]')).toHaveAttribute(
    'data-ticket-slug',
    'KF-ROOT01',
  );
});

for (const surface of ['workspace', 'linked'] as const) {
  test(`keeps an unsent note focused across the phone breakpoint in the ${surface} reader (HS2-D10DF6)`, async ({
    page,
  }) => {
    const mutations: Array<{ projectId: string; ticketId: string; patch: Record<string, unknown> }> = [];
    await mockLayeredProjects(page, mutations);
    await page.setViewportSize({ width: 1280, height: 900 });
    await openProjects(page);
    const inspector = page.locator('#app-right-rail');
    if (surface === 'workspace') await inspector.getByRole('button', { name: 'Open Ticket Reader' }).click();
    else await inspector.getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
    const reader = ticketReader(
        page,
        surface === 'workspace' ? 'Read and edit KF-ROOT01 in Kerf' : 'Read and edit HS2-LINK01 in Hot Sheet 2',
      ),
      composer = reader.getByRole('textbox', { name: 'New note' }),
      composerForm = reader.locator('[data-component="note-composer"]'),
      draft = 'A synthetic note with an unfinished second line.\nThe last words are still in progress.';
    await reader.locator('[data-action="add-ticket-note"]').first().click();
    await expect(composer).toBeFocused();
    await composer.fill(draft);
    await composerForm.scrollIntoViewIfNeeded();
    await page.screenshot({ path: test.info().outputPath('composer-wide.png'), animations: 'disabled' });
    await page.setViewportSize({ width: 1100, height: 900 });
    await expect(composer).toBeFocused();
    await composerForm.scrollIntoViewIfNeeded();
    await page.screenshot({ path: test.info().outputPath('composer-medium.png'), animations: 'disabled' });

    // Draft input is coalesced. The breakpoint must move even text typed immediately before it.
    await composer.evaluate((field: HTMLTextAreaElement) => {
      field.setSelectionRange(field.value.length, field.value.length);
    });
    await composer.pressSequentially(' Draft continues.');
    const continuedDraft = `${draft} Draft continues.`;
    await composer.evaluate((field: HTMLTextAreaElement) => {
      field.setSelectionRange(8, 17, 'backward');
    });
    for (const [label, width, height] of [
      ['phone', 390, 844],
      ['wide-again', 1280, 900],
    ] as const) {
      await page.setViewportSize({ width, height });
      await expect(phoneReaderViews(page)).toHaveCount(label === 'phone' ? 1 : 0);
      await expect(composer).toHaveValue(continuedDraft);
      await expect(composer).toBeFocused();
      // KF-VV96WK tracks Kerf's selection direction across renders.
      await expect(composer).toHaveJSProperty('selectionStart', 8);
      await expect(composer).toHaveJSProperty('selectionEnd', 17);
      expect(mutations).toEqual([]);
      await composerForm.scrollIntoViewIfNeeded();
      await page.screenshot({ path: test.info().outputPath(`composer-${label}.png`), animations: 'disabled' });
      if (label === 'phone') {
        await page.emulateMedia({ colorScheme: 'dark' });
        await expect(composer).toBeFocused();
        await page.screenshot({ path: test.info().outputPath('composer-phone-dark.png'), animations: 'disabled' });
        await page.emulateMedia({ colorScheme: 'light' });
      }
    }
    if (surface === 'workspace') await composer.blur();
    else await reader.getByRole('button', { name: 'Add Note', exact: true }).click();
    await expect(composer).toHaveCount(0);
    await expect
      .poll(() => mutations.map(({ projectId, patch }) => [projectId, patch.note]))
      .toEqual([[surface === 'workspace' ? 'source-project' : 'target-project', continuedDraft]]);
  });
}

test('records the started phase from the workspace reader through the selected ticket (HS2-ANRXAE)', async ({
  page,
}) => {
  const patches: Array<Record<string, unknown>> = [];
  await mockLayeredProjects(page);
  await page.route('**/project-api/source-project/**/tickets/git-source%3Asource', async (route) => {
    if (route.request().method() !== 'PATCH') return route.fallback();
    const patch = route.request().postDataJSON() as Record<string, unknown>;
    patches.push(patch);
    return route.fulfill({
      json: { store: source.connection_id, ...source, ...patch, blocked_reason: null, notes: [], attachments: [] },
    });
  });
  await openProjects(page);
  await page.locator('[data-component="summary-row"][data-ticket-slug="KF-ROOT01"]').dblclick();
  const reader = page.getByRole('dialog', { name: 'Read and edit KF-ROOT01 in Kerf' }),
    status = reader.locator('.ticket-status-menu');
  await status.locator('[data-inspector-status-menu] > button').click();
  await status.locator('[data-ticket-status="started"]').hover();
  await status.locator('[data-started-phase="planning"]').click();
  await expect.poll(() => patches.at(-1)).toMatchObject({ started_phase: 'planning' });
  await expect(status.locator('[data-component="status-badge"]')).toHaveText('Planning');
});

test('keeps inline feedback replies and choices per linked reader frame (HS2-ANRXAE)', async ({ page }) => {
  const prompt = {
      id: 'FB1',
      kind: 'feedback_needed',
      created_at: '2026-09-11T00:02:00Z',
      edited_at: '2026-09-11T00:02:00Z',
      text: 'FEEDBACK NEEDED\n\nTwo questions\n\n1. Something\n2. Another thing',
    },
    choices = {
      id: 'FB2',
      kind: 'feedback_needed',
      created_at: '2026-09-11T00:02:30Z',
      edited_at: '2026-09-11T00:02:30Z',
      text: 'Which direction?\n\nCHOICE:\n- Keep it\n- Change it',
    };
  // The workspace ticket shows prompts with the same note ids, so shared state would leak between readers.
  await mockLayeredProjects(page, [], false, {}, { source: [prompt, choices] });
  const requests = await statefulTargetTicket(page, [prompt, choices]);
  await page.setViewportSize({ width: 1280, height: 900 });
  await openProjects(page);
  await page.locator('[data-component="summary-row"][data-ticket-slug="KF-ROOT01"]').dblclick();
  const workspaceReader = page.getByRole('dialog', { name: 'Read and edit KF-ROOT01 in Kerf' });
  const clickAfter = async (scope: typeof workspaceReader, text: string) => {
    const block = scope.locator('article[data-note-id="FB1"] .note-card__feedback-block').filter({ hasText: text });
    await block.scrollIntoViewIfNeeded();
    const point = await block.evaluate((element, needle) => {
      const walker = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
      let node: Node | null;
      while ((node = walker.nextNode())) {
        const index = node.textContent?.indexOf(needle) ?? -1;
        if (index < 0) continue;
        const range = document.createRange();
        range.setStart(node, index + needle.length - 1);
        range.setEnd(node, index + needle.length);
        const rect = range.getBoundingClientRect();
        return { x: rect.right - 0.5, y: rect.y + rect.height / 2 };
      }
      throw new Error(`Text not found: ${needle}`);
    }, text);
    await page.mouse.click(point.x, point.y);
  };
  const choiceItems = (scope: typeof workspaceReader) =>
    scope
      .locator('article[data-note-id="FB2"]')
      .getByRole('grid', { name: 'Feedback Choices' })
      .locator('[data-component="content-item"]');
  await clickAfter(workspaceReader, 'Something');
  await workspaceReader.getByRole('textbox', { name: /Response at character/ }).fill('Workspace inline reply');
  await choiceItems(workspaceReader).nth(0).click();
  await expect(choiceItems(workspaceReader).nth(0)).toHaveAttribute('aria-selected', 'true');
  await workspaceReader.getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
  const linked = ticketReader(page, 'Read and edit HS2-LINK01 in Hot Sheet 2');
  await expect(linked.getByText('Reader 2 of 2')).toBeVisible();
  // The linked frame starts with none of the workspace reader's reply state for the same note id.
  await expect(linked.getByRole('textbox', { name: /Response at character/ })).toHaveCount(0);
  await clickAfter(linked, 'Another thing');
  const inline = linked.getByRole('textbox', { name: /Response at character/ });
  await expect(inline).toBeFocused();
  await inline.pressSequentially('Linked inline reply', { delay: 10 });
  await expect(choiceItems(linked).nth(0)).toHaveAttribute('aria-selected', 'false');
  await choiceItems(linked).nth(1).click();
  await expect(choiceItems(linked).nth(1)).toHaveAttribute('aria-selected', 'true');
  await page.screenshot({ path: 'target/visual-captures/hs2-anrxae-linked-feedback-wide.png' });
  // On a phone the linked reader is the top pushed view and keeps its inline reply (HS2-AZTESX).
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(phoneReaderViews(page)).toHaveCount(2);
  await expect(inline).toBeVisible();
  await expect(inline).toHaveValue('Linked inline reply');
  await page.screenshot({ path: 'target/visual-captures/hs2-anrxae-linked-feedback-narrow.png' });
  await page.setViewportSize({ width: 1280, height: 900 });
  // Respond while the last keys may still be coalescing: the frame's own inline reply is answered.
  // HS2-RT4WW7: the return to wide re-renders the frame and can replace this button after a locator
  // resolves it, so find and click it in one synchronous step; a detached button reaches no handler.
  const linkedFrameId = await linked.locator('[data-reader-frame-id]').first().getAttribute('data-reader-frame-id');
  expect(
    await page.evaluate((frameId) => {
      const button = [
        ...document.querySelectorAll<HTMLButtonElement>(
          `[data-reader-frame-id="${frameId}"] article[data-note-id="FB1"] button[data-note-response="true"]`,
        ),
      ].find((candidate) => candidate.textContent.trim() === 'Respond');
      button?.click();
      return Boolean(button?.isConnected);
    }, linkedFrameId),
  ).toBe(true);
  await expect
    .poll(() => requests.find((item) => item.body?.note_kind === 'regular')?.body?.note)
    .toBe('> FEEDBACK NEEDED\n>\n> Two questions\n>\n> 1. Something\n> 2. Another thing\n\nLinked inline reply');
  await linked.getByRole('button', { name: 'Close Ticket Reader' }).click();
  await expect(linked).toHaveCount(0);
  // The workspace reader's own inline draft survived the linked frame's answer.
  await expect(workspaceReader.getByRole('textbox', { name: /Response at character/ })).toHaveValue(
    'Workspace inline reply',
  );
  await expect(choiceItems(workspaceReader).nth(0)).toHaveAttribute('aria-selected', 'true');
  await expect(choiceItems(workspaceReader).nth(1)).toHaveAttribute('aria-selected', 'false');
});

test('recovers stacked linked reader text after an ordinary browser crash and reopen (HS2-R6QW4C)', async ({
  page,
}) => {
  const original = deep.details;
  let details = original,
    noteText = 'Synthetic deep note',
    token = 'token-deep',
    crashed = false;
  const patches: Array<Record<string, unknown>> = [];
  const ticketJson = () => ({
    store: deep.connection_id,
    ...deep,
    details,
    blocked_reason: null,
    concurrency_token: token,
    notes: [
      {
        id: 'N1',
        kind: 'regular',
        created_at: '2026-09-11T00:02:00Z',
        edited_at: '2026-09-11T00:02:00Z',
        text: noteText,
      },
    ],
    attachments: [],
  });
  // The stack's top frame: the same slug as the frame beneath it, in a different project.
  const routeDeep = () =>
    page.route('**/project-api/third-project/**/tickets/git-deep%3Adeep', async (route) => {
      const request = route.request();
      if (request.method() === 'GET') return route.fulfill({ json: ticketJson() });
      if (request.method() !== 'PATCH') return route.fallback();
      // A crashed browser's writes never reach the server.
      if (crashed) return route.abort();
      const patch = request.postDataJSON() as Record<string, unknown>;
      patches.push(patch);
      if (typeof patch.details === 'string') details = patch.details;
      if (typeof patch.note === 'string') noteText = patch.note;
      token = `committed-${patches.length}`;
      return route.fulfill({ json: ticketJson() });
    });
  const drafts = () =>
    page.evaluate(() =>
      Object.fromEntries(
        Object.entries(localStorage)
          .filter(([key]) => key.startsWith('hotsheet.ticket-draft:'))
          .map(([key, value]) => {
            const { base, draft } = JSON.parse(value) as { base: string; draft: string };
            return [key, { base, draft }];
          }),
      ),
    );
  const detailsKey = 'hotsheet.ticket-draft:third-project:git-deep:deep:details',
    noteKey = 'hotsheet.ticket-draft:third-project:git-deep:deep:note:N1';
  const openStack = async (reopen = false) => {
    // A reload keeps the open project tabs; reopening only selects the workspace ticket again.
    if (reopen) {
      await projectTab(page, 'Kerf').click();
      await page.locator('[data-component="summary-row"][data-ticket-slug="KF-ROOT01"]').click();
    } else {
      await mockLayeredProjects(page);
      await routeDeep();
      await page.setViewportSize({ width: 1200, height: 900 });
      await openProjects(page);
    }
    await page.locator('#app-right-rail').getByRole('link', { name: '@target-project/HS2-LINK01' }).click();
    await page
      .getByRole('dialog', { name: 'Read and edit HS2-LINK01 in Hot Sheet 2' })
      .getByRole('link', { name: '@third-project/HS2-LINK01' })
      .click();
    const reader = page.getByRole('dialog', { name: 'Read and edit HS2-LINK01 in Deep Work' });
    await expect(reader).toContainText('Same slug, different project');
    return reader;
  };
  const crashAndReopen = async () => {
    crashed = true;
    await page.reload();
    crashed = false;
    return openStack(true);
  };
  const editNote = async (frame: Locator) => {
    await frame
      .locator('[data-note-id="N1"] .note-card__body p')
      .first()
      .click({ position: { x: 4, y: 4 } });
    return frame.getByRole('textbox', { name: 'Note body' });
  };

  // 1. Typing in the top linked reader keeps a local copy keyed by its own project, ticket and field,
  //    with the text the edit started from, and never writes while typing (HS2-RE1PS6).
  let reader = await openStack();
  await reader.locator('[data-action="edit-markdown"]').click({ position: { x: 4, y: 4 } });
  let editor = reader.getByRole('textbox', { name: 'Ticket details' });
  await editor.fill('Deep draft survives a crash.');
  await expect.poll(drafts).toEqual({ [detailsKey]: { base: original, draft: 'Deep draft survives a crash.' } });
  expect(patches).toEqual([]);

  // 2. The browser goes away before any focus loss; reopening the same frame restores the text.
  reader = await crashAndReopen();
  expect(patches).toEqual([]);
  expect(Object.keys(await drafts())).toEqual([detailsKey]);
  await reader.locator('[data-action="edit-markdown"]').click({ position: { x: 4, y: 4 } });
  editor = reader.getByRole('textbox', { name: 'Ticket details' });
  await expect(editor).toHaveValue('Deep draft survives a crash.');
  await expect(page.locator('[data-app-toast]')).toContainText('Restored an unsaved edit.');
  expect(patches).toEqual([]);

  // 3. The next focus loss saves it once to the frame's own ticket and clears the copy.
  await editor.blur();
  await expect.poll(() => patches.map((patch) => patch.details)).toEqual(['Deep draft survives a crash.']);
  expect(patches[0]).toMatchObject({ expected_token: 'token-deep' });
  await expect.poll(drafts).toEqual({});

  // 4. A note edit crashes too, and someone else rewrites that note before the reopen: the frame's own
  //    conflict card keeps both versions, and Use Theirs settles the copy.
  await (await editNote(reader)).fill('Synthetic note typed before a crash');
  await expect
    .poll(drafts)
    .toEqual({ [noteKey]: { base: 'Synthetic deep note', draft: 'Synthetic note typed before a crash' } });
  noteText = 'Synthetic note rewritten elsewhere';
  token = 'remote-note';
  reader = await crashAndReopen();
  await editNote(reader);
  const card = reader.getByRole('region', { name: 'Resolve note Conflict' });
  await expect(card).toBeVisible();
  await expect(card).toContainText('Synthetic note rewritten elsewhere');
  await expect(card.getByRole('textbox', { name: 'Merged note' })).toHaveValue('Synthetic note typed before a crash');
  expect(patches).toHaveLength(1);
  await card.getByRole('button', { name: 'Use Theirs' }).click();
  await expect(card).toHaveCount(0);
  await expect.poll(drafts).toEqual({});
  expect(patches).toHaveLength(1);
});
