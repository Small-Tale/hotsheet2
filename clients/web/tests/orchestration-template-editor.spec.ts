import { expect, type Locator, type Page, test } from '@playwright/test';

import { defined } from '../src/test-defined';
import { openMockedProject } from './open-mocked-project';
import { resizeTo } from './orchestration-real-fixtures';
import { proxyFetch, realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

/**
 * HS2-1XCW6N: the visual template editor of Settings › Orchestration › Templates through the real shell
 * against a real server. The project orchestrates itself ("Self"). A new template is built part by part,
 * its problems are shown in place, it is saved through `templates/set` with the list's revision, a save
 * over a template changed elsewhere is refused and reloaded, and Retire asks first. Synthetic data only.
 */
type Server = Awaited<ReturnType<typeof realTicketServer>>;
const TARGET = '01ARZ3NDEKTSV4RRFFQ69G5FJ8';
const person = { role: 'human', id: 'maintainer' };

async function send(server: Server, method: string, path: string, body?: unknown) {
  const response = await fetch(`${server.url}${path}`, {
    method,
    headers: { 'content-type': 'application/json', 'X-Hotsheet-Secret': server.secret },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await response.text();
  if (!response.ok) throw new Error(`${method} ${path}: ${response.status} ${text}`);
  return JSON.parse(text) as Record<string, unknown>;
}

/** An orchestration project that declares itself as its one target ("Self"), bound on this machine. */
async function orchestrateSelf(server: Server) {
  const base = `/checkouts/${server.checkoutId}/orchestration`;
  const added = await send(server, 'POST', `${base}/targets`, {
    target_id: TARGET,
    label: 'Self',
    expected_revision: null,
  });
  const candidate = await send(server, 'POST', `${base}/inspect`, {
    destination: { kind: 'local', checkout_id: server.checkoutId },
  });
  await send(server, 'PUT', `${base}/targets/${TARGET}/binding`, {
    target: { owner_checkout_id: server.checkoutId, target_id: TARGET },
    expected_manifest_revision: added.revision,
    expected_binding_revision: 0,
    previous_destination: null,
    destination: candidate.destination,
  });
  await send(server, 'PUT', `/checkouts/${server.checkoutId}/orchestration/project-type`, {
    project_type: 'orchestration',
    actor: { role: 'human' },
  });
}

type Listed = { revision?: string; templates: Array<Record<string, unknown>> };
const list = async (server: Server) =>
  (await send(server, 'POST', `/checkouts/${server.checkoutId}/orchestration/templates/list`, {
    actor: person,
  })) as unknown as Listed;

async function openProject(page: Page, server: Server) {
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  await page.routeWebSocket(/.*/, (route) => {
    void route.close();
  });
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({
      status: 201,
      json: { id: server.checkoutId, root: server.root, name: 'Launch', stores: [server.store], apiPath },
    }),
  );
  await page.route(`**${apiPath}/**`, async (route) => {
    const incoming = new URL(route.request().url());
    try {
      const response = await proxyFetch(route, {
        url: `${server.url}${incoming.pathname.slice(apiPath.length)}${incoming.search}`,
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
  await expect(
    page.getByRole('group', { name: 'View mode' }).getByRole('button', { name: 'Orchestration View' }),
  ).toBeVisible();
}

async function showTemplatesSettings(page: Page) {
  await page.getByLabel('Settings View').click();
  await page
    .getByRole('navigation', { name: 'Project Settings' })
    .getByRole('button', { name: 'Orchestration', exact: true })
    .click();
  const section = page.locator('[data-component="orchestration-template-settings"]');
  await expect(section).toBeVisible();
  return section;
}

const capture = async (page: Page, name: string, ticket = 'hs2-1xcw6n') => {
  await waitForSettledMotion(page);
  await page.screenshot({ path: test.info().outputPath(`${ticket}-${name}.png`) });
};

const editorOf = (page: Page) => page.locator('dialog[data-dialog-component="orchestration-template-editor"]');
const fieldOf = (editor: Locator, name: string) => editor.locator(`[data-template-field="${name}"]`);
const partOf = (editor: Locator, label: string | RegExp) =>
  editor.locator('[data-template-part]').filter({ hasText: label }).first();

/** Choose a Kerf Select's option by its label. */
async function choose(page: Page, select: Locator, option: string) {
  await select.getByRole('combobox').click();
  await page.getByRole('option', { name: option, exact: true }).click();
}

/** Type into a text field and leave it, which commits the value and checks the draft. */
async function fill(field: Locator, value: string) {
  const input = field.locator('input, textarea').first();
  await input.fill(value);
  await input.blur();
}

/**
 * HS2-324VN2: a select's problem is its own error: shown under it, `aria-invalid` on its combobox, and
 * read with it through `aria-describedby`.
 */
async function expectSelectError(editor: Locator, suffix: string, words: string) {
  const select = editor.locator(`[data-template-field$="${suffix}"]`);
  await expect(select).toContainText(words);
  const combobox = select.getByRole('combobox');
  await expect(combobox).toHaveAttribute('aria-invalid', 'true');
  await expect
    .poll(() =>
      combobox.evaluate((element) =>
        (element.getAttribute('aria-describedby') ?? '')
          .split(/\s+/)
          .filter(Boolean)
          .map((id) => document.getElementById(id)?.textContent ?? '')
          .join(' '),
      ),
    )
    .toContain(words);
}

const toast = (page: Page, text: string) => page.locator('[data-app-toast]').filter({ hasText: text });

test('HS2-QPY06D edits both milestone rules through Settings and keeps them after resize and save', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await orchestrateSelf(server);
    await send(server, 'POST', `/checkouts/${server.checkoutId}/orchestration/templates/set`, {
      actor: person,
      templates: [
        {
          name: 'Release checklist',
          inputs: [{ key: 'project', label: 'Release Project', kind: 'target', required: true, default: TARGET }],
          goal: { title: 'Release a feature' },
          steps: [{ key: 'check', target: '{{project}}', title: 'Check the release' }],
        },
      ],
    });
    await resizeTo(page, { width: 1440, height: 900 });
    await openProject(page, server);
    const section = await showTemplatesSettings(page);
    const row = section.locator('[data-orchestration-template]').filter({ hasText: 'Release checklist' });
    await row.dblclick();
    const editor = editorOf(page);
    await partOf(editor, '1 · Check the release').click();
    const first = editor.locator('[data-template-milestone="0"]');
    const second = editor.locator('[data-template-milestone="1"]');
    const add = editor.getByRole('button', { name: 'Wait for a Milestone' });
    await add.click();
    await expect(first).toContainText('Input: Release Project');
    await fill(first.locator('[data-template-field$=".milestone_id"]'), 'Review checkpoint');
    await choose(page, first.locator('[data-template-field$=".gates"]'), 'Review Approved');
    await add.click();
    await fill(second.locator('[data-template-field$=".milestone_id"]'), 'Launch readiness');
    await choose(page, second.locator('[data-template-field$=".rule"]'), 'Closed as Completed');
    await expect(second.getByText('Member Gates', { exact: true })).toHaveCount(0);
    const sizes = [
      [1440, 900, 'wide'],
      [1100, 900, 'medium'],
      [390, 844, 'narrow'],
      [1440, 900, 'wide-return'],
    ] as const;
    for (const [width, height, suffix] of sizes) {
      await resizeTo(page, { width, height });
      await editor.locator('[data-template-waits]').scrollIntoViewIfNeeded();
      await expect(first.getByRole('textbox')).toHaveValue('Review checkpoint');
      await expect(second.getByRole('textbox')).toHaveValue('Launch readiness');
      const bounds = await first.evaluate((element) => {
        const row = element.getBoundingClientRect();
        return row.left >= 0 && row.right <= window.innerWidth;
      });
      expect(bounds).toBe(true);
      await capture(page, `milestone-waits-${suffix}`, 'hs2-qpy06d');
    }

    await editor.getByRole('button', { name: 'Save Template' }).click();
    await expect(toast(page, 'Saved Release checklist.')).toBeVisible();
    await expect(editor).toBeHidden();
    await page
      .locator('[data-app-toast]')
      .filter({ hasText: 'Saved Release checklist.' })
      .getByRole('button', { name: 'Close', exact: true })
      .click();
    expect((await list(server)).templates[0]).toMatchObject({
      steps: [
        {
          milestones: [
            { target: '{{project}}', milestone_id: 'Review checkpoint', rule: 'members_finished', gates: 'review' },
            { target: '{{project}}', milestone_id: 'Launch readiness', rule: 'closed' },
          ],
        },
      ],
    });
    await row.dblclick();
    await partOf(editor, '1 · Check the release').click();
    await expect(first.getByRole('textbox')).toHaveValue('Review checkpoint');
    await expect(second.getByRole('textbox')).toHaveValue('Launch readiness');

    await editor.getByRole('button', { name: 'Cancel' }).click();
    await page.getByRole('group', { name: 'View mode' }).getByRole('button', { name: 'Orchestration View' }).click();
    await page.locator('[data-orchestration-toolbar="no_plan"]').getByRole('button', { name: 'Use Template…' }).click();
    const preview = page.locator('dialog[data-dialog-component="orchestration-template-dialog"]');
    const planned = preview.locator('[data-template-step="check"]');
    for (const [width, height, suffix] of sizes) {
      await resizeTo(page, { width, height });
      if (width === 390) await preview.getByRole('button', { name: /Release checklist/ }).click();
      await expect(planned).toContainText(
        'all members of milestone “Review checkpoint” in Self finish and pass CI and review',
      );
      await expect(planned).toContainText('“Launch readiness” in Self closes as completed');
      await planned.scrollIntoViewIfNeeded();
      await capture(page, `milestone-preview-${suffix}`, 'hs2-qpy06d');
    }
  } finally {
    await server.stop(page);
  }
});

test('HS2-1XCW6N builds a new template part by part, shows its problems in place and saves it', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await orchestrateSelf(server);
    await resizeTo(page, { width: 1440, height: 900 });
    await openProject(page, server);
    const section = await showTemplatesSettings(page);
    await expect(section).toContainText('No templates yet.');
    // HS2-0HST1D: the toolbar's New Template… pill adds a template.
    await page.getByRole('button', { name: 'New Template…', exact: true }).click();
    const editor = editorOf(page);
    await expect(editor.getByRole('heading', { name: 'Template', exact: true })).toBeVisible();
    // The first step starts in the one declared project.
    await expect(partOf(editor, '1 · step-1')).toContainText('Self');

    // Saving an empty template is refused with every problem in place.
    await editor.getByRole('button', { name: 'Save Template' }).click();
    await expect(toast(page, 'Fix 3 problems before saving.')).toBeVisible();
    await expect(editor).toContainText('Not Saved');
    await expect(fieldOf(editor, 'name')).toContainText('Name the template in one line');
    await expect(partOf(editor, 'Goal')).toContainText('1 problem');
    await expect(partOf(editor, '1 · step-1')).toContainText('1 problem');
    await capture(page, 'problems-1440-light');
    await fill(fieldOf(editor, 'name'), 'Rate limits');
    await expect(fieldOf(editor, 'name')).not.toContainText('Name the template');

    // A placeholder naming no input is a problem of the goal title until the input exists.
    await partOf(editor, 'Goal').click();
    await fill(fieldOf(editor, 'goal.title'), 'Rate limits: {{feature}}');
    await expect(fieldOf(editor, 'goal.title')).toContainText('names no input of this template');
    await editor.getByRole('button', { name: 'Add Input' }).click();
    await expect(editor.getByRole('heading', { name: 'input-1' })).toBeVisible();
    const label = editor.locator('[data-template-field$=".label"]');
    await fill(label, 'Feature');
    await fill(editor.locator('[data-template-field$=".key"]'), 'feature');
    await expect(partOf(editor, 'Goal')).not.toContainText('problem');
    await expect(partOf(editor, 'Feature')).toContainText('Text · required');

    // Step 1: its title and priority; then a second step that waits for it once it is finished.
    await partOf(editor, '1 · step-1').click();
    await fill(editor.locator('[data-template-field$=".title"]'), 'Add {{feature}} headers');
    await choose(page, editor.locator('[data-template-field$=".priority"]'), 'High');
    await expect(partOf(editor, '1 · Add {{feature}} headers')).not.toContainText('problem');
    await editor.getByRole('button', { name: 'Add Step' }).click();
    await expect(editor.getByRole('heading', { name: '2 · step-2' })).toBeVisible();
    await fill(editor.locator('[data-template-field$=".title"]'), 'Show {{feature}} errors');
    await expect(editor.locator('[data-template-after="0"]')).toContainText('1 · Add {{feature}} headers');
    await choose(page, editor.locator('[data-template-field$=".after.0.gates"]'), 'Finished');
    await editor.locator('[data-template-part-actions]').scrollIntoViewIfNeeded();
    await capture(page, 'step-1440-light');

    await editor.getByRole('button', { name: 'Save Template' }).click();
    await expect(toast(page, 'Saved Rate limits.')).toBeVisible();
    await expect(editor).toBeHidden();
    const row = section.locator('[data-orchestration-template]').filter({ hasText: 'Rate limits' });
    await expect(row).toContainText('1 input · 2 steps · version 1');
    const saved = (await list(server)).templates[0];
    expect(saved).toMatchObject({
      name: 'Rate limits',
      state: 'active',
      version: 1,
      inputs: [{ key: 'feature', label: 'Feature', kind: 'text', required: true }],
      goal: { title: 'Rate limits: {{feature}}' },
      steps: [
        { key: 'step-1', target: TARGET, title: 'Add {{feature}} headers', priority: 'high' },
        {
          key: 'step-2',
          target: TARGET,
          title: 'Show {{feature}} errors',
          after: [{ step: 'step-1', gates: 'none' }],
        },
      ],
    });
    // Use Template… offers it at once.
    await page.getByRole('group', { name: 'View mode' }).getByRole('button', { name: 'Orchestration View' }).click();
    await page.getByRole('button', { name: 'Use Template…' }).first().click();
    const use = page.locator('dialog[data-dialog-component="orchestration-template-dialog"]');
    await expect(use.getByRole('heading', { name: 'Rate limits' })).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(use).toBeHidden();
  } finally {
    await server.stop(page);
  }
});

test('HS2-1XCW6N edits a template with compare-and-set, reloads after a change elsewhere, and retires it', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await orchestrateSelf(server);
    const base = `/checkouts/${server.checkoutId}/orchestration/templates`;
    const definition = {
      name: 'Feature in Self',
      inputs: [
        { key: 'feature', label: 'Feature', kind: 'text', required: true },
        { key: 'docs', label: 'Write Docs', kind: 'boolean', default: true },
      ],
      goal: { title: '{{feature}} in Self' },
      steps: [
        { key: 'build', target: TARGET, title: 'Build {{feature}}' },
        { key: 'docs', target: TARGET, title: 'Document {{feature}}', when: '{{docs}}', after: [{ step: 'build' }] },
      ],
    };
    const set = await send(server, 'POST', `${base}/set`, { templates: [definition], actor: person });
    const templateId = defined((set.templates as Array<{ template_id: string }>)[0]).template_id;
    await resizeTo(page, { width: 1440, height: 900 });
    await openProject(page, server);
    const section = await showTemplatesSettings(page);
    const row = section.locator(`[data-orchestration-template="${templateId}"]`);
    await expect(row).toContainText('2 inputs · 2 steps · version 1');
    await row.dblclick();
    const editor = editorOf(page);
    await expect(fieldOf(editor, 'name').locator('input')).toHaveValue('Feature in Self');
    // Unchanged: nothing to save.
    await expect(editor.getByRole('button', { name: 'Save Template' })).toBeDisabled();
    await partOf(editor, '2 · Document {{feature}}').click();
    await expect(editor.locator('[data-template-field$=".when"]')).toContainText('When Write Docs Is On');
    await partOf(editor, 'Template').click();
    await fill(fieldOf(editor, 'name'), 'Feature in Self, renamed');

    // Meanwhile the template changes elsewhere: the save is refused rather than overwriting it.
    await send(server, 'POST', `${base}/set`, {
      templates: [{ ...definition, template_id: templateId, description: 'Changed by another session.' }],
      actor: person,
    });
    await editor.getByRole('button', { name: 'Save Template' }).click();
    await expect(editor).toContainText('Changed Elsewhere');
    await expect(toast(page, 'The templates changed meanwhile.')).toBeVisible();
    await capture(page, 'conflict-1440-light');
    await editor.getByRole('button', { name: 'Reload Templates' }).click();
    await expect(editor).not.toContainText('Changed Elsewhere');
    await expect(fieldOf(editor, 'name').locator('input')).toHaveValue('Feature in Self');
    await expect(fieldOf(editor, 'description').locator('textarea')).toHaveValue('Changed by another session.');
    // Edited again over the latest revision, it saves as the next version.
    await fill(fieldOf(editor, 'name'), 'Feature in Self, renamed');
    await editor.getByRole('button', { name: 'Save Template' }).click();
    await expect(toast(page, 'Saved Feature in Self, renamed.')).toBeVisible();
    await expect(row).toContainText('version 3');
    expect((await list(server)).templates[0]).toMatchObject({
      name: 'Feature in Self, renamed',
      description: 'Changed by another session.',
      version: 3,
    });

    // Cancel with changes asks first; Keep Editing keeps the draft, Discard Changes drops it.
    await row.dblclick();
    await fill(fieldOf(editor, 'name'), 'Not kept');
    await editor.getByRole('button', { name: 'Cancel' }).click();
    const confirm = page.getByRole('alertdialog');
    await expect(confirm).toContainText('Discard your changes?');
    await confirm.getByRole('button', { name: 'Discard Changes' }).click();
    await expect(editor).toBeHidden();
    expect((await list(server)).templates[0]?.name).toBe('Feature in Self, renamed');

    // Retire asks first, then the row says Retired and the template opens read-only.
    // HS2-0HST1D: the row's selection menu, opened by a right-click, carries Retire Template….
    await row.click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Retire Template…' }).click();
    await expect(confirm).toContainText('Retire Feature in Self, renamed?');
    await capture(page, 'retire-1440-light');
    await confirm.getByRole('button', { name: 'Retire Template' }).click();
    await expect(toast(page, 'Retired Feature in Self, renamed.')).toBeVisible();
    await expect(row).toContainText('Retired');
    expect((await list(server)).templates[0]?.state).toBe('retired');
    await row.dblclick();
    await expect(editor).toContainText('A retired template can no longer be applied');
    await expect(fieldOf(editor, 'name').locator('input')).toBeDisabled();
    await expect(editor.getByRole('button', { name: 'Save Template' })).toHaveCount(0);
    await editor.locator('[data-dialog-close]').filter({ hasText: 'Close' }).click();
    await expect(editor).toBeHidden();
  } finally {
    await server.stop(page);
  }
});

test('HS2-1XCW6N the Templates section and editor fit at wide, medium and phone widths in both schemes', async ({
  page,
}) => {
  test.setTimeout(180_000);
  const server = await realTicketServer();
  try {
    await orchestrateSelf(server);
    await send(server, 'POST', `/checkouts/${server.checkoutId}/orchestration/templates/set`, {
      templates: [
        {
          name: 'Feature in Self',
          description: 'Build the feature, then document it on top of its green CI.',
          inputs: [
            { key: 'feature', label: 'Feature', kind: 'text', required: true, hint: 'Such as Rate limits' },
            { key: 'docs', label: 'Write Docs', kind: 'boolean', default: true },
          ],
          goal: { title: '{{feature}} in Self' },
          steps: [
            { key: 'build', target: TARGET, title: 'Build {{feature}}', priority: 'high', validation: ['smoke'] },
            {
              key: 'docs',
              target: TARGET,
              title: 'Document {{feature}} for the release notes of this quarter',
              when: '{{docs}}',
              after: [{ step: 'build', gates: 'ci' }],
            },
          ],
        },
      ],
      actor: person,
    });
    await resizeTo(page, { width: 1440, height: 900 });
    await openProject(page, server);
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      const section = await showTemplatesSettings(page);
      for (const [index, size] of [
        { width: 1440, height: 900 },
        { width: 1100, height: 900 },
        { width: 390, height: 844 },
        { width: 1440, height: 900 },
      ].entries()) {
        await resizeTo(page, size);
        const suffix = `${String(size.width)}${index === 3 ? '-after-390' : ''}-${scheme}`;
        const row = section.locator('[data-orchestration-template]').first();
        await row.scrollIntoViewIfNeeded();
        await expect(row).toBeVisible();
        await capture(page, `settings-${suffix}`);
        await row.dblclick();
        const editor = editorOf(page);
        await expect(editor).toBeVisible();
        if (size.width === 390) {
          // The compact drill-down: the parts first, then one part over them.
          await partOf(editor, '2 · Document').click();
          await expect(editor.getByRole('button', { name: 'Back to Parts' })).toBeVisible();
        } else await partOf(editor, '2 · Document').click();
        await expect(editor.locator('[data-template-field$=".when"]')).toContainText('When Write Docs Is On');
        // Nothing spills past the viewport sideways.
        const fits = await editor.evaluate((dialog) => {
          const box = dialog.getBoundingClientRect();
          return box.left >= 0 && box.right <= window.innerWidth + 0.5 && dialog.scrollWidth <= dialog.clientWidth + 1;
        });
        expect(fits).toBe(true);
        await capture(page, `editor-step-${suffix}`);
        await editor.locator('[data-template-part-actions]').scrollIntoViewIfNeeded();
        const waits = await editor.locator('[data-template-after="0"]').evaluate((row) => {
          const box = row.getBoundingClientRect(),
            pane = row.closest('dialog')!.getBoundingClientRect();
          return box.left >= pane.left && box.right <= pane.right + 0.5;
        });
        expect(waits).toBe(true);
        await capture(page, `editor-waits-${suffix}`);
        await editor.locator('[data-dialog-close]').filter({ hasText: 'Cancel' }).click();
        await expect(editor).toBeHidden();
      }
    }
  } finally {
    await server.stop(page);
  }
});

test('HS2-1XCW6N the catalog demo runs the production editor and shows each editor state', async ({ page }) => {
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/ux-demo?component=orchestration-settings');
  const examples = page.getByRole('region', { name: 'OrchestrationSettings Examples' });
  const interactive = examples.getByRole('region', { name: 'Interactive' });
  const rows = interactive.locator('[data-orchestration-template]');
  await expect(rows).toHaveCount(2);
  await expect(rows.nth(1)).toContainText('Retired');
  // The New Template… pill opens the production editor (modal); a new template saves and is listed.
  await interactive.getByRole('button', { name: 'New Template…', exact: true }).click();
  const modal = page.locator(
    'dialog[data-dialog-component="orchestration-template-editor"][data-presentation="modal"]',
  );
  await expect(modal).toBeVisible();
  await fill(fieldOf(modal, 'name'), 'Demo template');
  await partOf(modal, 'Goal').click();
  await fill(fieldOf(modal, 'goal.title'), 'Demo goal');
  await partOf(modal, '1 · step-1').click();
  await fill(modal.locator('[data-template-field$=".title"]'), 'Demo step');
  await modal.getByRole('button', { name: 'Save Template' }).click();
  await expect(modal).toBeHidden();
  await expect(rows).toHaveCount(3);
  await expect(rows.filter({ hasText: 'Demo template' })).toContainText('0 inputs · 1 step · version 1');
  // Every in-place editor state renders.
  for (const label of [
    'Template Editor: Template',
    'Template Editor: Goal',
    'Template Editor: Input',
    'Template Editor: Step',
    'Template Editor: New Template With Problems',
    'Template Editor: Step Problems',
    'Template Editor: Changed Elsewhere',
    'Template Editor: Saving',
    'Template Editor: Retired',
    'Template Editor: Phone',
    'Templates: None Yet',
    'Templates: Loading',
    'Templates: Unreadable',
    'Templates: Retiring',
  ])
    await expect(examples.getByRole('region', { name: label, exact: true })).toBeVisible();
  await expect(examples.getByRole('region', { name: 'Template Editor: Step Problems' })).toContainText(
    'The steps wait for each other in a circle.',
  );
  expect(errors).toEqual([]);
});

test('HS2-4EBCNH an open select in a step stays open while a validation answer removes the problem banner above it', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await orchestrateSelf(server);
    await resizeTo(page, { width: 1440, height: 900 });
    await openProject(page, server);
    await showTemplatesSettings(page);
    // HS2-0HST1D: the toolbar's New Template… pill adds a template.
    await page.getByRole('button', { name: 'New Template…', exact: true }).click();
    const editor = editorOf(page);
    await partOf(editor, '1 · step-1').click();
    // Validation answers carry a problem for the step's project (shown in the part's banner) until `problem` is
    // cleared; the next answer is then held until the priority select is open, and removes the banner.
    let problem = true;
    let release: (() => void) | undefined;
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    await page.route('**/orchestration/templates/validate', async (route) => {
      if (!problem)
        await new Promise<void>((resolve) => {
          release = resolve;
        });
      const incoming = new URL(route.request().url());
      const response = await proxyFetch(route, {
        url: `${server.url}${incoming.pathname.slice(apiPath.length)}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      const body = (await response.json()) as { problems?: unknown[] };
      const added = problem
        ? [
            { code: 'target_unknown', at: 'steps[0].target' },
            { code: 'step_cycle', at: 'steps.step-1' },
          ]
        : [];
      await route.fulfill({ response, json: { ...body, problems: [...(body.problems ?? []), ...added] } });
    });
    const title = editor.locator('[data-template-field$=".title"]');
    await fill(title, 'Add headers');
    const banner = editor.locator('[data-template-part-problems]');
    await expect(banner).toBeVisible();
    // HS2-324VN2: the project's problem sits under its select; the banner keeps only the circular wait.
    await expectSelectError(editor, '.target', 'This project is not one this orchestration project includes.');
    await expect(banner).toContainText('The steps wait for each other in a circle.');
    await expect(banner).not.toContainText('This project is not one');
    problem = false;
    await fill(title, 'Add rate limit headers');
    await expect.poll(() => release !== undefined).toBe(true);
    const priority = editor.locator('[data-template-field$=".priority"]').getByRole('combobox');
    await priority.click();
    await expect(page.getByRole('option', { name: 'High', exact: true })).toBeVisible();
    release?.();
    await expect(banner).toHaveCount(0);
    await expect(editor.locator('[data-template-field$=".target"]').getByRole('combobox')).not.toHaveAttribute(
      'aria-invalid',
      'true',
    );
    await expect(priority).toHaveAttribute('aria-expanded', 'true');
    await page.getByRole('option', { name: 'High', exact: true }).click();
    await expect(priority).toContainText('High');
    await page.unroute('**/orchestration/templates/validate');
  } finally {
    await server.stop(page);
  }
});

test('HS2-324VN2 step and input select problems sit under their selects at every width in both schemes', async ({
  page,
}) => {
  test.setTimeout(180_000);
  const server = await realTicketServer();
  try {
    await orchestrateSelf(server);
    await send(server, 'POST', `/checkouts/${server.checkoutId}/orchestration/templates/set`, {
      templates: [
        {
          name: 'Feature in Self',
          inputs: [
            { key: 'feature', label: 'Feature', kind: 'text', required: true },
            { key: 'urgency', label: 'Urgency', kind: 'priority' },
          ],
          goal: { title: '{{feature}} in Self' },
          steps: [
            { key: 'build', target: TARGET, title: 'Build {{feature}}' },
            { key: 'docs', target: TARGET, title: 'Document {{feature}}', after: [{ step: 'build', gates: 'ci' }] },
          ],
        },
      ],
      actor: person,
    });
    await resizeTo(page, { width: 1440, height: 900 });
    await openProject(page, server);
    // Registered after the project's proxy, so it answers first.
    // Every validation answer adds select problems of the second step and the second input, and the
    // step's circular wait, which no control shows.
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    await page.route('**/orchestration/templates/validate', async (route) => {
      const incoming = new URL(route.request().url());
      const response = await proxyFetch(route, {
        url: `${server.url}${incoming.pathname.slice(apiPath.length)}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      const body = (await response.json()) as { problems?: unknown[] };
      await route.fulfill({
        response,
        json: {
          ...body,
          problems: [
            ...(body.problems ?? []),
            { code: 'target_unknown', at: 'steps[1].target' },
            { code: 'step_gates_invalid', at: 'steps[1].after[0].gates' },
            { code: 'step_cycle', at: 'steps.docs' },
            { code: 'input_default_invalid', at: 'inputs[1].default' },
          ],
        },
      });
    });
    let edits = 0;
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      const section = await showTemplatesSettings(page);
      for (const [index, size] of [
        { width: 1440, height: 900 },
        { width: 1100, height: 900 },
        { width: 390, height: 844 },
        { width: 1440, height: 900 },
      ].entries()) {
        await resizeTo(page, size);
        const suffix = `${String(size.width)}${index === 3 ? '-after-390' : ''}-${scheme}`;
        const row = section.locator('[data-orchestration-template]').first();
        await row.scrollIntoViewIfNeeded();
        await row.dblclick();
        const editor = editorOf(page);
        await expect(editor).toBeVisible();
        await partOf(editor, '2 · Document').click();
        edits += 1;
        await fill(editor.locator('[data-template-field$=".title"]'), `Document {{feature}} ${String(edits)}`);
        await expectSelectError(editor, '.target', 'This project is not one this orchestration project includes.');
        await expectSelectError(editor, '.after.0.gates', 'Choose what to wait for.');
        const banner = editor.locator('[data-template-part-problems]');
        await expect(banner).toContainText('1 Problem');
        await expect(banner).toContainText('The steps wait for each other in a circle.');
        await expect(banner).not.toContainText('This project is not one');
        await expect(banner).not.toContainText('Choose what to wait for.');
        const fits = await editor.evaluate((dialog) => {
          const box = dialog.getBoundingClientRect();
          return box.left >= 0 && box.right <= window.innerWidth + 0.5 && dialog.scrollWidth <= dialog.clientWidth + 1;
        });
        expect(fits).toBe(true);
        await capture(page, `select-errors-step-${suffix}`);
        await editor.locator('[data-template-after="0"]').scrollIntoViewIfNeeded();
        await capture(page, `select-errors-waits-${suffix}`);
        if (size.width === 390) await editor.getByRole('button', { name: 'Back to Parts' }).click();
        await partOf(editor, 'Urgency').click();
        await expectSelectError(editor, '.default', 'This default is not a value the input accepts.');
        await expect(editor.locator('[data-template-part-problems]')).toHaveCount(0);
        await capture(page, `select-errors-input-${suffix}`);
        await editor.locator('[data-dialog-close]').filter({ hasText: 'Cancel' }).click();
        // The edited title is discarded after asking.
        await page.getByRole('button', { name: 'Discard Changes', exact: true }).click();
        await expect(editor).toBeHidden();
      }
    }
    await page.unroute('**/orchestration/templates/validate');
  } finally {
    await server.stop(page);
  }
});

// HS2-0HST1D: template rows select like any settings list (HS2-JK2XD0). No row has its own "…"; right-click,
// Shift+F10 and the workspace toolbar's "…" open one selection menu, several selected templates see its
// one-template verbs disabled, double-click opens the editor, and the toolbar pill adds.
test('HS2-0HST1D selects templates and acts from the selection menu and the toolbar @ci-webkit', async ({
  page,
  browserName,
}, testInfo) => {
  test.setTimeout(150_000);
  const server = await realTicketServer();
  try {
    await orchestrateSelf(server);
    const step = (title: string) => [{ key: 'build', target: TARGET, title }];
    await send(server, 'POST', `/checkouts/${server.checkoutId}/orchestration/templates/set`, {
      actor: person,
      templates: [
        { name: 'Feature in Self', goal: { title: 'Feature' }, steps: step('Build the feature') },
        { name: 'Release checklist', goal: { title: 'Release' }, steps: step('Check the release') },
      ],
    });
    await resizeTo(page, { width: 1280, height: 860 });
    await openProject(page, server);
    const section = await showTemplatesSettings(page);
    const rows = section.locator('[data-settings-page="orchestration"]');
    const row = (name: string) => section.getByRole('button', { name, exact: true });
    const more = page.getByRole('button', { name: 'More Actions for Selected Templates' });
    const editor = editorOf(page);
    const cancel = () => editor.locator('[data-dialog-close]').filter({ hasText: 'Cancel' }).click();
    const shot = (name: string) =>
      page.screenshot({ path: testInfo.outputPath(`hs2-0hst1d-${browserName}-${name}.png`) });
    await expect(rows).toHaveCount(2);
    await waitForSettledMotion(page);

    // No per-row menu and no in-page add; the toolbar pill adds, and "…" waits for a selection.
    await expect(section.getByRole('button', { name: /Actions for/u })).toHaveCount(0);
    await expect(section.getByRole('button', { name: /New Template/u })).toHaveCount(0);
    await expect(page.getByRole('button', { name: 'New Template…', exact: true })).toBeEnabled();
    // HS2-H9ZRQM: with nothing selected, "…" names both of the page's sections.
    await expect(page.getByRole('button', { name: 'More Actions for Selected Projects and Templates' })).toBeDisabled();

    // A click selects without opening the editor; Shift extends.
    await row('Feature in Self').click();
    await expect(row('Feature in Self')).toHaveAttribute('aria-pressed', 'true');
    await expect(editor).toBeHidden();
    await row('Release checklist').click({ modifiers: ['Shift'] });
    await expect(section.locator('[data-settings-page="orchestration"][aria-pressed="true"]')).toHaveCount(2);
    await expect(more).toBeEnabled();

    // The toolbar "…" opens the menu; both one-template verbs are disabled for two.
    await more.click();
    const several = page.getByRole('menu', { name: 'Actions for 2 Selected Templates' });
    await expect(several.getByRole('menuitem', { name: 'Edit Template…' })).toBeDisabled();
    await expect(several.getByRole('menuitem', { name: 'Retire Template…' })).toBeDisabled();
    await waitForSettledMotion(page);
    await shot('toolbar-menu-wide');
    await page.keyboard.press('Escape');
    await expect(several).toBeHidden();

    // One selected: Shift+F10 opens its menu, whose Edit Template… opens the editor.
    await row('Release checklist').click();
    await row('Release checklist').focus();
    await page.keyboard.press('Shift+F10');
    const release = page.getByRole('menu', { name: 'Actions for Release checklist' });
    await release.getByRole('menuitem', { name: 'Edit Template…' }).click();
    await expect(fieldOf(editor, 'name').locator('input')).toHaveValue('Release checklist');
    await cancel();
    await expect(editor).toBeHidden();

    // Double-click opens the editor too.
    await row('Feature in Self').dblclick();
    await expect(fieldOf(editor, 'name').locator('input')).toHaveValue('Feature in Self');
    await cancel();
    await expect(editor).toBeHidden();

    // The pill opens a blank template.
    await page.getByRole('button', { name: 'New Template…', exact: true }).click();
    await expect(editor.getByRole('heading', { name: 'Template', exact: true })).toBeVisible();
    await expect(fieldOf(editor, 'name').locator('input')).toHaveValue('');
    await cancel();
    await expect(editor).toBeHidden();

    // Wide to narrow to wide: the list fits; narrow widths reach the menu from the overflow entry.
    await row('Feature in Self').click();
    for (const width of [820, 390, 1280]) {
      await resizeTo(page, { width, height: 860 });
      await waitForSettledMotion(page);
      const fits = await section.evaluate((node) => node.scrollWidth <= node.clientWidth + 1);
      expect(fits, `templates fit at ${String(width)}px`).toBe(true);
      if (await more.isVisible()) await more.click();
      else {
        await page.getByRole('button', { name: 'More Workspace Controls' }).click();
        await page.getByRole('menuitem', { name: 'Show Selected Templates Actions…' }).click();
      }
      const feature = page.getByRole('menu', { name: 'Actions for Feature in Self' });
      await expect(feature.getByRole('menuitem', { name: 'Retire Template…' })).toBeEnabled();
      await waitForSettledMotion(page);
      await shot(`selected-${String(width)}`);
      await page.keyboard.press('Escape');
      await expect(feature).toBeHidden();
    }
  } finally {
    await server.stop(page);
  }
});

// HS2-H9ZRQM: Settings › Orchestration's Projects and Templates share one toolbar "…". The chosen project row
// and the Templates selection exclude each other, so "…" acts on and names whichever holds the selection:
// the chosen project opens that row's own actions. Add Project… is a toolbar pill whose add menu opens below it.
test('HS2-H9ZRQM shares the toolbar "…" between projects and templates and adds projects from the toolbar @ci-webkit', async ({
  page,
  browserName,
}, testInfo) => {
  test.setTimeout(150_000);
  const server = await realTicketServer();
  try {
    await orchestrateSelf(server);
    await send(server, 'POST', `/checkouts/${server.checkoutId}/orchestration/templates/set`, {
      actor: person,
      templates: [
        { name: 'Feature in Self', goal: { title: 'Feature' }, steps: [{ key: 'b', target: TARGET, title: 'B' }] },
      ],
    });
    await resizeTo(page, { width: 1280, height: 860 });
    await openProject(page, server);
    const section = await showTemplatesSettings(page);
    const settings = page.locator('[data-component="orchestration-settings"]');
    const projects = settings.locator('[data-orchestration-projects]');
    const self = projects.getByRole('treeitem').filter({ hasText: 'Self' });
    const template = section.getByRole('button', { name: 'Feature in Self', exact: true });
    const more = page.getByRole('button', { name: /^More Actions for Selected / });
    const detail = page.locator('[data-component="orchestration-project-detail"]');
    const pill = page.getByRole('button', { name: 'Add Project…', exact: true });
    const shot = (name: string) =>
      page.screenshot({ path: testInfo.outputPath(`hs2-h9zrqm-${browserName}-${name}.png`) });
    await expect(self).toBeVisible();
    await waitForSettledMotion(page);

    // The add moved to the toolbar: no in-page Add Project; the pill sits beside New Template….
    await expect(projects.getByRole('button', { name: /Add Project/u })).toHaveCount(0);
    await expect(pill).toBeEnabled();
    await expect(page.getByRole('button', { name: 'New Template…', exact: true })).toBeEnabled();
    await expect(more).toHaveAccessibleName('More Actions for Selected Projects and Templates');
    await expect(more).toBeDisabled();

    // The pill opens the add menu below itself, the same choices as before.
    await pill.click();
    const add = page.getByRole('menu', { name: 'Add Project' });
    await expect(add.getByRole('menuitem', { name: 'Open Another Project…' })).toBeVisible();
    const [pillBox, addBox] = [await pill.boundingBox(), await add.boundingBox()];
    expect(addBox!.y).toBeGreaterThanOrEqual(pillBox!.y + pillBox!.height - 1);
    await waitForSettledMotion(page);
    await shot('add-menu-1280');
    await page.keyboard.press('Escape');
    await expect(add).toBeHidden();

    // Choosing the project row makes "…" act on it and open that row's own actions.
    await self.click();
    await expect(self).toHaveAttribute('aria-selected', 'true');
    await expect(detail.first()).toBeVisible();
    await expect(more).toHaveAccessibleName('More Actions for Selected Project');
    await more.click();
    const selfMenu = page.getByRole('menu', { name: 'Actions for Self' });
    await expect(selfMenu.getByRole('menuitem', { name: 'Stop Orchestrating…' })).toBeVisible();
    await waitForSettledMotion(page);
    await shot('project-menu-1280');
    await page.keyboard.press('Escape');
    await expect(selfMenu).toBeHidden();

    // Selecting a template closes the chosen project; "…" then acts on the template.
    await template.click();
    await expect(template).toHaveAttribute('aria-pressed', 'true');
    await expect(self).not.toHaveAttribute('aria-selected', 'true');
    await expect(more).toHaveAccessibleName('More Actions for Selected Templates');
    await more.click();
    const templateMenu = page.getByRole('menu', { name: 'Actions for Feature in Self' });
    await expect(templateMenu.getByRole('menuitem', { name: 'Edit Template…' })).toBeEnabled();
    await page.keyboard.press('Escape');
    await expect(templateMenu).toBeHidden();

    // Choosing the project again clears the Templates selection; repeated switches keep one selection.
    for (let round = 0; round < 2; round += 1) {
      await self.click();
      await expect(template).toHaveAttribute('aria-pressed', 'false');
      await expect(more).toHaveAccessibleName('More Actions for Selected Project');
      await template.click();
      await expect(self).not.toHaveAttribute('aria-selected', 'true');
      await expect(more).toHaveAccessibleName('More Actions for Selected Templates');
    }

    // The row's right-click menu still opens the same actions.
    await self.click();
    await self.click({ button: 'right' });
    await expect(selfMenu.getByRole('menuitem', { name: 'Stop Orchestrating…' })).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(selfMenu).toBeHidden();

    // Wide to narrow to wide: the pills fit, and narrow widths reach the project's menu from the overflow entry.
    for (const width of [820, 390, 1280]) {
      await resizeTo(page, { width, height: 860 });
      await waitForSettledMotion(page);
      const fits = await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth);
      expect(fits, `page fits at ${String(width)}px`).toBe(true);
      await expect(page.locator('[data-action="show-orchestration-add-project-menu"]')).toBeVisible();
      if (await more.isVisible()) await more.click();
      else {
        await page.getByRole('button', { name: 'More Workspace Controls' }).click();
        await page.getByRole('menuitem', { name: 'Show Selected Project Actions…' }).click();
      }
      await expect(selfMenu.getByRole('menuitem', { name: 'Stop Orchestrating…' })).toBeVisible();
      await waitForSettledMotion(page);
      await shot(`project-menu-${String(width)}`);
      await page.keyboard.press('Escape');
      await expect(selfMenu).toBeHidden();
    }
  } finally {
    await server.stop(page);
  }
});
