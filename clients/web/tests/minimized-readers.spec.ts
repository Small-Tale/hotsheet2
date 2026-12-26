import { mkdir } from 'node:fs/promises';

import { expect, type Locator, type Page, test } from '@playwright/test';

import { defined } from '../src/test-defined';
import { appRequests } from './app-requests';
import { routeAllFeaturesOn } from './feature-areas-route';
import { openMockedProject, projectTab } from './open-mocked-project';
import { phoneBack, phoneTopReader } from './phone-stack';
import { mockProjectChannels } from './project-channels-fixture';
import { waitForSettledMotion } from './settled-motion';
import { ticketsJson } from './ticket-page-fixture';

/**
 * HS2-Q8WF64: minimizing ticket readers without closing them, through the shipped application.
 * Every ticket and note here is synthetic.
 */

const projects = {
  alpha: {
    id: 'alpha-project',
    root: '/work/alpha',
    name: 'Alpha Work',
    stores: ['/work/alpha.hs2'],
    apiPath: '/__hotsheet/project-api/alpha-project',
  },
  beta: {
    id: 'beta-project',
    root: '/work/beta',
    name: 'Beta Work',
    stores: ['/work/beta.hs2'],
    apiPath: '/__hotsheet/project-api/beta-project',
  },
} as const;
const base = {
  priority: 'high',
  status: 'started',
  up_next: false,
  feedback_needed: false,
  tags: ['client'],
  blocked_by: [],
  claim_count: 0,
  created_at: '2026-11-01T00:00:00Z',
  updated_at: '2026-11-01T00:01:00Z',
};
const ticket = (projectId: string, id: string, slug: string, title: string, category: string) => ({
  ...base,
  connection_id: `git-${projectId}`,
  native_id: id,
  qualified_id: `git-${projectId}:${id}`,
  id,
  slug,
  title,
  category,
  details: `Synthetic details for ${slug}.`,
});
const rows: Record<string, ReturnType<typeof ticket>[]> = {
  'alpha-project': [
    ticket('alpha-project', 'demo', 'HS2-DEMO01', 'Keep reader drafts when switching projects', 'feature'),
    ticket('alpha-project', 'start', 'HS2-START02', 'Retry a failed attachment upload', 'bug'),
    ticket('alpha-project', 'next', 'HS2-NEXT01', 'Show CI run duration in the ticket timeline', 'task'),
  ],
  'beta-project': [ticket('beta-project', 'other', 'HS2-OTHER1', 'Another project ticket', 'task')],
};
const request = {
  id: 'REQUEST-1',
  kind: 'feedback_needed',
  created_at: '2026-11-01T00:00:00Z',
  edited_at: '2026-11-01T00:00:00Z',
  text: 'FEEDBACK NEEDED: which synthetic option?',
};
const longReaderNotes = Array.from({ length: 32 }, (_, index) => ({
  id: `N-${index}`,
  kind: 'regular',
  created_at: '2026-11-01T00:00:00Z',
  edited_at: '2026-11-01T00:00:00Z',
  text: `Synthetic note ${index + 1} with enough content to scroll the reader body.`,
}));
const projectByRoot = new Map<string, (typeof projects)[keyof typeof projects]>(
  Object.values(projects).map((project) => [project.root, project]),
);

async function mockProjects(page: Page, mutations: Record<string, unknown>[] = [], longNotes = false) {
  const chooser = ['/work/beta'];
  await page.route(appRequests, async (route) => {
    const call = route.request(),
      url = new URL(call.url()),
      path = decodeURIComponent(url.pathname);
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) {
      const root = (call.postDataJSON() as { root: string }).root;
      return route.fulfill({ status: 201, json: projectByRoot.get(root) ?? projects.alpha });
    }
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: chooser.shift() } });
    const projectId = path.match(/project-api\/([^/]+)/)?.[1],
      project = Object.values(projects).find((item) => item.id === projectId),
      tickets = projectId ? (rows[projectId] ?? []) : [];
    if (path.endsWith('/providers'))
      return route.fulfill({
        json: [
          {
            connection_id: `git-${projectId ?? 'alpha-project'}`,
            provider: 'git',
            display_name: `${project?.name ?? 'Project'} git`,
            locator: project?.stores[0] ?? '',
            default: true,
            capabilities: {
              create: true,
              update: true,
              close: true,
              notes: true,
              note_edit: true,
              note_delete: true,
              attachments: true,
              attachment_edit: true,
              up_next: true,
              close_reasons: true,
              claims: true,
              history: true,
              watch: true,
              query_fields: [],
            },
          },
        ],
      });
    if (
      path.endsWith('/provider-connections') ||
      path.endsWith('/corrupt-tickets') ||
      path.endsWith('/commands') ||
      path.endsWith('/terminals') ||
      path.endsWith('/permissions') ||
      path.endsWith('/connections') ||
      path.endsWith('/drive/sessions')
    )
      return route.fulfill({ json: [] });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (path.endsWith('/terminal-settings')) return route.fulfill({ json: { inherit_global_shell_history: false } });
    if (path.endsWith('/tickets') && call.method() === 'GET')
      return route.fulfill({ json: ticketsJson(call, tickets) });
    if (path.endsWith('/tickets') && call.method() === 'POST' && projectId) {
      // Creating from a restored composer (HS2-3JR0ZH): the new ticket joins the project's rows.
      const body = call.postDataJSON() as { title: string; details?: string; category: string };
      mutations.push({ create: body });
      const created = ticket(
        projectId,
        `created-${tickets.length}`,
        `HS2-NEW${tickets.length}`,
        body.title,
        body.category,
      );
      rows[projectId] = [...tickets, { ...created, details: body.details ?? '' }];
      return route.fulfill({
        status: 201,
        json: {
          store: created.connection_id,
          ...created,
          details: body.details ?? '',
          blocked_reason: null,
          concurrency_token: 'token-created',
          notes: [],
          attachments: [],
        },
      });
    }
    const ticketId = path.match(/\/tickets\/([^/]+)$/)?.[1],
      found = tickets.find((item) => [item.id, item.native_id, item.qualified_id].includes(ticketId ?? ''));
    if (ticketId && call.method() === 'PATCH') {
      mutations.push(call.postDataJSON() as Record<string, unknown>);
      if (!found) return route.fulfill({ status: 404, json: { error: `No ${ticketId}` } });
      return route.fulfill({
        json: {
          store: found.connection_id,
          ...found,
          blocked_reason: null,
          concurrency_token: `token-${found.id}-${mutations.length}`,
          notes: found.id === 'start' ? [request] : found.id === 'demo' && longNotes ? longReaderNotes : [],
          attachments: [],
        },
      });
    }
    if (ticketId && call.method() === 'GET')
      return found
        ? route.fulfill({
            json: {
              store: found.connection_id,
              ...found,
              blocked_reason: null,
              concurrency_token: `token-${found.id}`,
              notes: found.id === 'start' ? [request] : found.id === 'demo' && longNotes ? longReaderNotes : [],
              attachments: [],
            },
          })
        : route.fulfill({ status: 404, json: { error: `No ${ticketId}` } });
    if (!path.startsWith('/__hotsheet/')) return route.continue();
    return route.fulfill({ status: 404, json: { error: `Unhandled ${call.method()} ${path}` } });
  });
  // HS2-SEZK6F: the project's change events arrive on its mocked channels.
  await mockProjectChannels(page, { project: 'alpha-project' });
  await mockProjectChannels(page, { project: 'beta-project' });
}

async function openComposer(page: Page) {
  await page.getByRole('button', { name: 'New ticket…', exact: true }).first().click();
  const composer = page.getByRole('dialog', { name: 'Create ticket' });
  await expect(composer.getByRole('textbox', { name: 'Ticket Title' })).toBeVisible();
  return composer;
}

async function openProjects(page: Page) {
  await page.goto('/');
  await openMockedProject(page);
  await expect(projectTab(page, 'Alpha Work')).toHaveAttribute('aria-selected', 'true');
}

async function openReader(page: Page, slug: string) {
  await page.locator(`[data-component="summary-row"][data-ticket-slug="${slug}"]`).dblclick();
  const dialog = page.getByRole('dialog', { name: new RegExp(`^Read and edit ${slug} in `) });
  await expect(dialog).toBeVisible();
  return dialog;
}

async function writeNote(dialog: ReturnType<Page['getByRole']>, text: string) {
  await dialog.locator('[data-action="add-ticket-note"]').first().click();
  const composer = dialog.getByRole('textbox', { name: 'New note' });
  await expect(composer).toBeFocused();
  await composer.pressSequentially(text);
  return composer;
}

const minimizedControl = (page: Page) => page.locator('[data-minimized-tickets-control]');
const anyModal = (page: Page) => page.evaluate(() => Boolean(document.querySelector('dialog:modal')));

async function readerFrame(dialog: Locator) {
  return dialog.evaluate((node) => {
    const frame = node.getBoundingClientRect();
    const header = node
      .querySelector<HTMLElement>('[data-component="ticket-inspector-header"]')!
      .getBoundingClientRect();
    const close = node.querySelector<HTMLElement>('[data-action="close-ticket-reader"]')!.getBoundingClientRect();
    const inspector = node.querySelector<HTMLElement>('[data-component="ticket-inspector"]')!;
    const pane = inspector.querySelector<HTMLElement>(':scope > .kui-pane')!;
    const content = node.querySelector<HTMLElement>('.kui-pane__content')!;
    return {
      dialogTop: frame.top,
      dialogBottom: frame.bottom,
      headerTop: header.top,
      closeTop: close.top,
      inspectorBottom: inspector.getBoundingClientRect().bottom,
      inspectorScrollTop: inspector.scrollTop,
      paneBottom: pane.getBoundingClientRect().bottom,
      dialogScrollTop: node.scrollTop,
      dialogScrollHeight: node.scrollHeight,
      dialogClientHeight: node.clientHeight,
      contentScrollTop: content.scrollTop,
    };
  });
}

test('HS2-BF02AC opens and restores a long ticket reader with its header and bottom visible', async ({
  page,
}, testInfo) => {
  await mockProjects(page, [], true);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.setViewportSize({ width: 2048, height: 1152 });
  await openProjects(page);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
  let dialog = await openReader(page, 'HS2-DEMO01');
  // HS2-7G2YV1: minimizing the workspace reader rekeys it to a new frame.
  await expect(dialog.locator('[data-component="note-card"]')).toHaveCount(10);
  await dialog.getByRole('button', { name: 'Show 22 earlier notes' }).click();
  await expect(dialog.locator('[data-component="note-card"]')).toHaveCount(32);
  const assertFrame = async (state: string, width: number) => {
    const frame = await readerFrame(dialog);
    expect(frame.headerTop, JSON.stringify(frame)).toBeGreaterThanOrEqual(frame.dialogTop - 2);
    expect(frame.closeTop, JSON.stringify(frame)).toBeGreaterThanOrEqual(frame.dialogTop - 2);
    expect(Math.abs(frame.dialogBottom - frame.inspectorBottom), JSON.stringify(frame)).toBeLessThanOrEqual(2);
    expect(Math.abs(frame.dialogBottom - frame.paneBottom), JSON.stringify(frame)).toBeLessThanOrEqual(2);
    expect(frame.inspectorScrollTop, JSON.stringify(frame)).toBe(0);
    expect(frame.dialogScrollTop, JSON.stringify(frame)).toBe(0);
    expect(frame.dialogScrollHeight - frame.dialogClientHeight, JSON.stringify(frame)).toBeLessThanOrEqual(1);
    await page.screenshot({ path: testInfo.outputPath(`hs2-bf02ac-${state}-${width}.png`), animations: 'disabled' });
  };
  await assertFrame('open', 2048);
  for (const [width, height] of [
    [1280, 900],
    [760, 800],
    [390, 844],
    [2048, 1152],
  ]) {
    await page.setViewportSize({ width: defined(width), height: defined(height) });
    if (defined(width) < 1024) {
      const phone = phoneTopReader(page);
      await expect(dialog).toHaveCount(0);
      await expect(phone).toBeInViewport({ ratio: 1 });
      await expect(phone.getByRole('heading', { name: 'Keep reader drafts when switching projects' })).toBeInViewport();
      await expect(phoneBack(page)).toBeInViewport();
      await page.screenshot({ path: testInfo.outputPath(`hs2-bf02ac-phone-${width}.png`), animations: 'disabled' });
    } else {
      await expect(dialog).toBeVisible();
      await assertFrame('resized', defined(width));
    }
  }
  await dialog.locator('.kui-pane__content').hover();
  await page.mouse.wheel(0, 700);
  await expect.poll(() => readerFrame(dialog).then((frame) => frame.contentScrollTop)).toBeGreaterThan(0);
  await writeNote(dialog, 'Unsent synthetic note at the bottom of the reader');
  await dialog.getByRole('button', { name: 'Minimize Ticket Reader' }).click();
  await page.getByRole('button', { name: /Restore HS2-DEMO01/ }).click();
  dialog = page.getByRole('dialog', { name: /^Read and edit HS2-DEMO01 in / });
  await expect(dialog).toBeVisible();
  await expect(dialog.locator('[data-component="note-card"]')).toHaveCount(32);
  await expect(dialog.getByRole('textbox', { name: 'New note' })).toHaveValue(
    'Unsent synthetic note at the bottom of the reader',
  );
  await assertFrame('restored', 2048);
  await page.emulateMedia({ colorScheme: 'dark' });
  await assertFrame('restored-dark', 2048);
  await dialog.locator('[data-action="edit-ticket-title"]').dblclick();
  await expect(dialog.getByRole('textbox', { name: 'Ticket Title' })).toBeFocused();
  await assertFrame('restored-title-focus', 2048);
});

test('HS2-Q8WF64 minimizes the workspace reader with its reply in progress and restores it modal again', async ({
  page,
}) => {
  const mutations: Record<string, unknown>[] = [];
  await mockProjects(page, mutations);
  await page.setViewportSize({ width: 1440, height: 900 });
  await openProjects(page);
  const dialog = await openReader(page, 'HS2-START02');
  const response = dialog.getByRole('textbox', { name: 'Feedback response' });
  await response.fill('Half-written synthetic reply');
  await dialog.getByRole('button', { name: 'Minimize Ticket Reader' }).click();
  await expect(page.locator('dialog[data-reader-dialog][open]')).toHaveCount(0);
  expect(await anyModal(page)).toBe(false);
  const restore = page.getByRole('button', {
    name: 'Restore HS2-START02 Retry a failed attachment upload (Reply in progress)',
  });
  await expect(restore).toBeVisible();
  // The control sits in the terminal drawer's restore corner, before the drawer button.
  const corner = page.getByRole('toolbar', { name: 'Terminal Drawer Controls' });
  await expect(corner.locator('[data-minimized-tickets-control="single"]')).toBeVisible();
  // The workspace is usable: another ticket can be selected while the reader waits.
  await page.locator('[data-component="summary-row"][data-ticket-slug="HS2-NEXT01"]').click();
  await expect(page.locator('#app-right-rail [data-component="ticket-inspector-header"]')).toHaveAttribute(
    'data-ticket-slug',
    'HS2-NEXT01',
  );
  // Neither typing nor minimizing wrote the reply to the server (HS2-RE1PS6).
  expect(mutations).toEqual([]);
  await restore.click();
  const restored = page.getByRole('dialog', { name: /^Read and edit HS2-START02 in / });
  await expect(restored).toBeVisible();
  expect(await anyModal(page)).toBe(true);
  await expect(restored.getByRole('textbox', { name: 'Feedback response' })).toHaveValue(
    'Half-written synthetic reply',
  );
  await expect(minimizedControl(page)).toHaveCount(0);
  // The workspace selection stayed where the person left it.
  await expect(page.locator('#app-right-rail [data-component="ticket-inspector-header"]')).toHaveAttribute(
    'data-ticket-slug',
    'HS2-NEXT01',
  );
  expect(mutations).toEqual([]);
});

test('HS2-Q8WF64 lists several minimized tickets with draft indicators, restores all, and closes all after asking', async ({
  page,
}) => {
  const mutations: Record<string, unknown>[] = [];
  await mockProjects(page, mutations);
  await page.setViewportSize({ width: 1440, height: 900 });
  await openProjects(page);
  const first = await openReader(page, 'HS2-DEMO01');
  await writeNote(first, 'Unsent synthetic note');
  // Pressing Minimize keeps the unsent note as a draft instead of submitting it.
  await first.getByRole('button', { name: 'Minimize Ticket Reader' }).click();
  await expect(minimizedControl(page)).toHaveAttribute('data-minimized-tickets-control', 'single');
  const second = await openReader(page, 'HS2-START02');
  await second.getByRole('textbox', { name: 'Feedback response' }).fill('Synthetic reply in progress');
  await second.getByRole('button', { name: 'Minimize Ticket Reader' }).click();
  const third = await openReader(page, 'HS2-NEXT01');
  await third.getByRole('button', { name: 'Minimize Ticket Reader' }).click();
  await expect(page.locator('dialog[data-reader-dialog][open]')).toHaveCount(0);

  const trigger = page.getByRole('button', { name: '3 Minimized' });
  await expect(trigger).toBeVisible();
  await expect(trigger.locator('[data-placement="corner"]')).toHaveText('3');
  await trigger.click();
  const menu = page.getByRole('menu', { name: '3 Minimized' });
  await expect(menu).toBeVisible();
  // HS2-E7AR4S: the slug names each reader row, its title is the second line, and focus announces
  // the title with the draft badge as the accessible description.
  const demo = menu.getByRole('menuitem', { name: 'HS2-DEMO01', exact: true });
  await expect(demo).toContainText('Unsent note');
  await expect(demo).toHaveAccessibleDescription('Keep reader drafts when switching projects, Unsent note');
  const start = menu.getByRole('menuitem', { name: 'HS2-START02', exact: true });
  await expect(start).toContainText('Reply in progress');
  await expect(start).toHaveAccessibleDescription('Retry a failed attachment upload, Reply in progress');
  const next = menu.getByRole('menuitem', { name: 'HS2-NEXT01', exact: true });
  await expect(next).not.toContainText('Unsent');
  await expect(next).toHaveAccessibleDescription('Show CI run duration in the ticket timeline');
  await expect(menu.getByRole('menuitem', { name: 'Close All…' })).toBeVisible();

  // Restore one from the list; the other two stay minimized.
  await demo.click();
  const restored = page.getByRole('dialog', { name: /^Read and edit HS2-DEMO01 in / });
  await expect(restored).toBeVisible();
  await expect(restored.getByRole('textbox', { name: 'New note' })).toHaveValue('Unsent synthetic note');
  await restored.getByRole('button', { name: 'Minimize Ticket Reader' }).click();
  await expect(page.getByRole('button', { name: '3 Minimized' })).toBeVisible();

  // Restore All stacks every reader, the newest on top.
  await page.getByRole('button', { name: '3 Minimized' }).click();
  await page.getByRole('menuitem', { name: 'Restore All' }).click();
  await expect(page.locator('dialog[data-reader-dialog][open]')).toHaveCount(3);
  await expect(page.locator('dialog[data-reader-dialog][data-reader-active="true"]')).toContainText('HS2-DEMO01');
  await expect(minimizedControl(page)).toHaveCount(0);
  for (let remaining = 3; remaining > 0; remaining -= 1)
    await page
      .locator('dialog[data-reader-dialog][data-reader-active="true"]')
      .getByRole('button', { name: 'Minimize Ticket Reader' })
      .click();
  await expect(page.getByRole('button', { name: '3 Minimized' })).toBeVisible();

  // Close All asks because drafts would be lost; Cancel keeps everything.
  await page.getByRole('button', { name: '3 Minimized' }).click();
  await page.getByRole('menuitem', { name: 'Close All…' }).click();
  const confirmation = page.getByRole('alertdialog', { name: 'Close 3 minimized tickets?' });
  await expect(confirmation).toBeVisible();
  await expect(confirmation).toContainText('2 of them have unsent text that will be discarded.');
  await confirmation.getByRole('button', { name: 'Cancel' }).click();
  await expect(page.getByRole('button', { name: '3 Minimized' })).toBeVisible();
  await page.getByRole('button', { name: '3 Minimized' }).click();
  await page.getByRole('menuitem', { name: 'Close All…' }).click();
  await page
    .getByRole('alertdialog', { name: 'Close 3 minimized tickets?' })
    .getByRole('button', { name: 'Close All' })
    .click();
  await expect(minimizedControl(page)).toHaveCount(0);
  // No unsent note or reply was ever submitted (HS2-RE1PS6).
  expect(mutations).toEqual([]);
});

test('HS2-Q8WF64 closes all at once when no draft would be lost', async ({ page }) => {
  await mockProjects(page);
  await page.setViewportSize({ width: 1100, height: 900 });
  await openProjects(page);
  for (const slug of ['HS2-DEMO01', 'HS2-NEXT01']) {
    const dialog = await openReader(page, slug);
    await dialog.getByRole('button', { name: 'Minimize Ticket Reader' }).click();
  }
  await page.getByRole('button', { name: '2 Minimized' }).click();
  await page.getByRole('menuitem', { name: 'Close All', exact: true }).click();
  await expect(minimizedControl(page)).toHaveCount(0);
  await expect(page.getByRole('alertdialog', { name: /minimized tickets\?/ })).toHaveCount(0);
});

test('HS2-Q8WF64 keeps minimized tickets per project tab and across a reload', async ({ page }) => {
  await mockProjects(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await openProjects(page);
  const dialog = await openReader(page, 'HS2-DEMO01');
  await writeNote(dialog, 'Survives a reload');
  await page.keyboard.press('ControlOrMeta+Alt+Shift+KeyM');
  await expect(minimizedControl(page)).toBeVisible();

  await page.getByRole('button', { name: 'Add Project' }).click();
  await page.getByRole('button', { name: 'Local Project' }).click();
  await expect(projectTab(page, 'Beta Work')).toHaveAttribute('aria-selected', 'true');
  await expect(minimizedControl(page)).toHaveCount(0);
  await projectTab(page, 'Alpha Work').click();
  await expect(minimizedControl(page)).toBeVisible();

  await page.reload();
  await expect(projectTab(page, 'Alpha Work')).toBeVisible();
  await projectTab(page, 'Alpha Work').click();
  const restore = page.getByRole('button', { name: /^Restore HS2-DEMO01 .*\(Unsent note\)$/ });
  await expect(restore).toBeVisible();
  await restore.click();
  const restored = page.getByRole('dialog', { name: /^Read and edit HS2-DEMO01 in / });
  await expect(restored).toBeVisible();
  await expect(restored.getByRole('textbox', { name: 'New note' })).toHaveValue('Survives a reload');
});

test('HS2-Q8WF64 minimizes and restores from the keyboard', async ({ page }) => {
  await mockProjects(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await openProjects(page);
  await openReader(page, 'HS2-DEMO01');
  await page.keyboard.press('ControlOrMeta+Alt+Shift+KeyM');
  await expect(page.locator('dialog[data-reader-dialog][open]')).toHaveCount(0);
  await expect(minimizedControl(page)).toBeVisible();
  await page.keyboard.press('ControlOrMeta+Alt+Shift+KeyM');
  await expect(page.getByRole('dialog', { name: /^Read and edit HS2-DEMO01 in / })).toBeVisible();
  await expect(minimizedControl(page)).toHaveCount(0);
});

test('HS2-E7AR4S restores a described reader row chosen from the keyboard, also after a reload', async ({ page }) => {
  await mockProjects(page);
  await page.setViewportSize({ width: 1024, height: 768 });
  await openProjects(page);
  const first = await openReader(page, 'HS2-DEMO01');
  await writeNote(first, 'Unsent synthetic note');
  await page.keyboard.press('ControlOrMeta+Alt+Shift+KeyM');
  await expect(page.locator('dialog[data-reader-dialog][open]')).toHaveCount(0);
  await openReader(page, 'HS2-NEXT01');
  await page.keyboard.press('ControlOrMeta+Alt+Shift+KeyM');
  await expect(page.locator('dialog[data-reader-dialog][open]')).toHaveCount(0);

  await page.reload();
  await expect(projectTab(page, 'Alpha Work')).toBeVisible();
  await projectTab(page, 'Alpha Work').click();
  const trigger = page.getByRole('button', { name: '2 Minimized' });
  await trigger.focus();
  await page.keyboard.press('Enter');
  const menu = page.getByRole('menu', { name: '2 Minimized' });
  const demo = menu.getByRole('menuitem', { name: 'HS2-DEMO01', exact: true });
  // The reloaded reader keeps its described row: focus lands on it with title and draft announced.
  await expect(demo).toBeFocused();
  await expect(demo).toHaveAccessibleDescription('Keep reader drafts when switching projects, Unsent note');
  await expect(demo).toContainText('Keep reader drafts when switching projects');
  await page.keyboard.press('ArrowDown');
  const next = menu.getByRole('menuitem', { name: 'HS2-NEXT01', exact: true });
  await expect(next).toBeFocused();
  await expect(next).toHaveAccessibleDescription('Show CI run duration in the ticket timeline');
  await page.keyboard.press('ArrowUp');
  await expect(demo).toBeFocused();
  await page.keyboard.press('Enter');
  const restored = page.getByRole('dialog', { name: /^Read and edit HS2-DEMO01 in / });
  await expect(restored).toBeVisible();
  await expect(restored.getByRole('textbox', { name: 'New note' })).toHaveValue('Unsent synthetic note');
  // The other reader stays minimized as the single control, named by its number and title.
  await expect(
    page.getByRole('button', { name: 'Restore HS2-NEXT01 Show CI run duration in the ticket timeline', exact: true }),
  ).toBeVisible();
});

test('HS2-E7AR4S shows reader titles as second lines beside an unchanged composer row at every width', async ({
  page,
}, testInfo) => {
  await mockProjects(page);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.setViewportSize({ width: 1440, height: 900 });
  await openProjects(page);
  const first = await openReader(page, 'HS2-DEMO01');
  await writeNote(first, 'Unsent synthetic note');
  await first.getByRole('button', { name: 'Minimize Ticket Reader' }).click();
  const second = await openReader(page, 'HS2-START02');
  await second.getByRole('textbox', { name: 'Feedback response' }).fill('Synthetic reply in progress');
  await second.getByRole('button', { name: 'Minimize Ticket Reader' }).click();
  const third = await openReader(page, 'HS2-NEXT01');
  await third.getByRole('button', { name: 'Minimize Ticket Reader' }).click();
  const composer = await openComposer(page);
  await composer.getByRole('textbox', { name: 'Ticket Title' }).fill('Synthetic composer draft');
  await composer.getByRole('button', { name: 'Minimize New Ticket' }).click();
  await expect(page.getByRole('dialog')).toHaveCount(0);

  const titles: Record<string, string> = {
    'HS2-DEMO01': 'Keep reader drafts when switching projects',
    'HS2-START02': 'Retry a failed attachment upload',
    'HS2-NEXT01': 'Show CI run duration in the ticket timeline',
  };
  for (const scheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    // Wide to narrow and back to wide, reopening the menu at each width.
    for (const [step, [width, height]] of (
      [
        [1440, 900],
        [1024, 768],
        [390, 844],
        [1440, 900],
      ] as const
    ).entries()) {
      await page.setViewportSize({ width, height });
      const trigger = page.getByRole('button', { name: '4 Minimized' });
      await expect(trigger).toBeInViewport({ ratio: 1 });
      await trigger.click();
      const menu = page.getByRole('menu', { name: '4 Minimized' });
      await expect(menu).toBeInViewport({ ratio: 1 });
      for (const [slug, title] of Object.entries(titles)) {
        const row = menu.getByRole('menuitem', { name: slug, exact: true });
        const label = await row.getByText(slug, { exact: true }).boundingBox();
        const second = await row.getByText(title, { exact: true }).boundingBox();
        // The title is its own line under the number, inside the row.
        expect(second!.y, `${slug} at ${width}`).toBeGreaterThanOrEqual(label!.y + label!.height - 1);
        expect(Math.abs(second!.x - label!.x), `${slug} at ${width}`).toBeLessThanOrEqual(1);
        await expect(row).toBeInViewport({ ratio: 1 });
      }
      // The composer row is unchanged: one line named with its title and its draft badge.
      const composerRow = menu.getByRole('menuitem', { name: /^New ticket: Synthetic composer draft/ });
      await expect(composerRow).toContainText('Unsaved ticket');
      await expect(composerRow).not.toHaveAttribute('aria-description');
      expect(await menu.evaluate((node) => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(0);
      await page.screenshot({
        path: testInfo.outputPath(`hs2-e7ar4s-${scheme}-${step + 1}-${width}.png`),
        animations: 'disabled',
      });
      await page.keyboard.press('Escape');
      await expect(menu).toBeHidden();
    }
  }
});

test('HS2-Q8WF64 minimize and restore animate a stand-in, and cross-fade under reduced motion', async ({ page }) => {
  await mockProjects(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await openProjects(page);
  await page.evaluate(() => {
    const seen: { kind: string; transforms: boolean }[] = [];
    (window as unknown as { motion: typeof seen }).motion = seen;
    new MutationObserver((records) => {
      for (const record of records)
        for (const node of record.addedNodes)
          if (node instanceof HTMLElement && node.dataset.readerMotionGhost) {
            const frames = node
              .getAnimations()
              .flatMap((animation) => (animation.effect as KeyframeEffect | null)?.getKeyframes() ?? []);
            seen.push({
              kind: node.dataset.readerMotionGhost,
              transforms: frames.some((frame) => typeof frame.transform === 'string' && frame.transform !== 'none'),
            });
          }
    }).observe(document.body, { childList: true });
  });
  const dialog = await openReader(page, 'HS2-DEMO01');
  await dialog.getByRole('button', { name: 'Minimize Ticket Reader' }).click();
  await expect(minimizedControl(page)).toBeVisible();
  await minimizedControl(page).click();
  await expect(page.getByRole('dialog', { name: /^Read and edit HS2-DEMO01 in / })).toBeVisible();
  await expect(page.locator('[data-reader-motion-ghost]')).toHaveCount(0);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page
    .getByRole('dialog', { name: /^Read and edit HS2-DEMO01 in / })
    .getByRole('button', { name: 'Minimize Ticket Reader' })
    .click();
  await expect(minimizedControl(page)).toBeVisible();
  await expect(page.locator('[data-reader-motion-ghost]')).toHaveCount(0);
  expect(await page.evaluate(() => (window as unknown as { motion: unknown[] }).motion)).toEqual([
    { kind: 'minimize', transforms: true },
    { kind: 'restore', transforms: true },
    { kind: 'minimize', transforms: false },
  ]);
});

test('HS2-3JR0ZH minimizes the new-ticket composer beside readers, keeps it across views and tabs, and creates from it', async ({
  page,
}) => {
  const mutations: Record<string, unknown>[] = [];
  await mockProjects(page, mutations);
  await page.setViewportSize({ width: 1440, height: 900 });
  await openProjects(page);
  let composer = await openComposer(page);
  await composer.getByRole('textbox', { name: 'Ticket Title' }).fill('Synthetic minimized draft');
  await composer.locator('textarea[name="new-ticket-details"]').fill('Synthetic details kept while minimized');
  await composer.getByRole('button', { name: 'Minimize New Ticket' }).click();
  await expect(page.getByRole('dialog', { name: 'Create ticket' })).toHaveCount(0);
  expect(await anyModal(page)).toBe(false);
  await expect(
    page.getByRole('button', { name: 'Restore New ticket: Synthetic minimized draft (Unsaved ticket)' }),
  ).toBeVisible();

  // The workspace is usable while it waits: change views, then minimize a reader beside it.
  const views = page.getByRole('navigation', { name: 'Ticket Views' });
  await views.getByRole('button', { name: /^Backlog/ }).click();
  await views.getByRole('button', { name: /^Queue/ }).click();
  const reader = await openReader(page, 'HS2-DEMO01');
  await reader.getByRole('button', { name: 'Minimize Ticket Reader' }).click();
  await expect(page.getByRole('button', { name: '2 Minimized' })).toBeVisible();

  // Another project tab lists neither; coming back lists both.
  await page.getByRole('button', { name: 'Add Project' }).click();
  await page.getByRole('button', { name: 'Local Project' }).click();
  await expect(projectTab(page, 'Beta Work')).toHaveAttribute('aria-selected', 'true');
  await expect(minimizedControl(page)).toHaveCount(0);
  await projectTab(page, 'Alpha Work').click();
  await page.getByRole('button', { name: '2 Minimized' }).click();
  const items = page.locator('[data-minimized-item-id]');
  await expect(items).toHaveCount(2);
  await expect(page.getByRole('menuitem', { name: /New ticket: Synthetic minimized draft/ })).toHaveAttribute(
    'data-minimized-kind',
    'new-ticket',
  );
  await page.getByRole('menuitem', { name: /New ticket: Synthetic minimized draft/ }).click();

  composer = page.getByRole('dialog', { name: 'Create ticket' });
  await expect(composer.getByRole('textbox', { name: 'Ticket Title' })).toHaveValue('Synthetic minimized draft');
  await expect(composer.locator('textarea[name="new-ticket-details"]')).toHaveValue(
    'Synthetic details kept while minimized',
  );
  // Only the reader is still minimized.
  await expect(page.getByRole('button', { name: /^Restore HS2-DEMO01 / })).toHaveCount(1);
  expect(mutations).toEqual([]);
  await composer.getByRole('button', { name: 'Create ticket', exact: true }).click();
  await expect(page.getByRole('dialog', { name: 'Create ticket' })).toHaveCount(0);
  expect(mutations).toEqual([
    {
      create: expect.objectContaining({
        title: 'Synthetic minimized draft',
        details: 'Synthetic details kept while minimized',
      }) as unknown,
    },
  ]);
  await expect(page.getByRole('button', { name: /^Restore HS2-DEMO01 / })).toBeVisible();
  // The created draft is gone: New ticket… opens empty.
  composer = await openComposer(page);
  await expect(composer.getByRole('textbox', { name: 'Ticket Title' })).toHaveValue('');
});

test('HS2-3JR0ZH keeps a minimized composer and its draft across a reload', async ({ page }) => {
  await mockProjects(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await openProjects(page);
  const composer = await openComposer(page);
  await composer.getByRole('textbox', { name: 'Ticket Title' }).fill('Survives a reload');
  await composer.locator('textarea[name="new-ticket-details"]').fill('Reloaded synthetic details');
  // The keyboard command minimizes the composer as it does a reader.
  await page.keyboard.press('ControlOrMeta+Alt+Shift+KeyM');
  await expect(page.getByRole('dialog', { name: 'Create ticket' })).toHaveCount(0);
  await expect(minimizedControl(page)).toBeVisible();

  await page.reload();
  await expect(projectTab(page, 'Alpha Work')).toBeVisible();
  const restore = page.getByRole('button', { name: 'Restore New ticket: Survives a reload (Unsaved ticket)' });
  await expect(restore).toBeVisible();
  await restore.click();
  const restored = page.getByRole('dialog', { name: 'Create ticket' });
  await expect(restored.getByRole('textbox', { name: 'Ticket Title' })).toHaveValue('Survives a reload');
  await expect(restored.locator('textarea[name="new-ticket-details"]')).toHaveValue('Reloaded synthetic details');
  await expect(minimizedControl(page)).toHaveCount(0);
  // The keyboard command restores it too.
  await page.keyboard.press('ControlOrMeta+Alt+Shift+KeyM');
  await expect(page.getByRole('dialog', { name: 'Create ticket' })).toHaveCount(0);
  await page.keyboard.press('ControlOrMeta+Alt+Shift+KeyM');
  await expect(
    page.getByRole('dialog', { name: 'Create ticket' }).getByRole('textbox', { name: 'Ticket Title' }),
  ).toHaveValue('Survives a reload');
});

test('HS2-3JR0ZH Close All asks before discarding a minimized composer draft', async ({ page }) => {
  await mockProjects(page);
  await page.setViewportSize({ width: 1100, height: 900 });
  await openProjects(page);
  const composer = await openComposer(page);
  await composer.getByRole('textbox', { name: 'Ticket Title' }).fill('Discard me');
  await composer.getByRole('button', { name: 'Minimize New Ticket' }).click();
  const reader = await openReader(page, 'HS2-NEXT01');
  await reader.getByRole('button', { name: 'Minimize Ticket Reader' }).click();
  await page.getByRole('button', { name: '2 Minimized' }).click();
  await page.getByRole('menuitem', { name: 'Close All…' }).click();
  const confirmation = page.getByRole('alertdialog', { name: 'Close 2 minimized tickets?' });
  await expect(confirmation).toContainText('One of them has unsent text that will be discarded.');
  await confirmation.getByRole('button', { name: 'Close All' }).click();
  await expect(minimizedControl(page)).toHaveCount(0);
  const reopened = await openComposer(page);
  await expect(reopened.getByRole('textbox', { name: 'Ticket Title' })).toHaveValue('');
});

/** A Global Dashboards button in the project strip: Workspace Grid, Systems, or Cross-Project Stats. */
const dashboard = (page: Page, name: 'Workspace Grid' | 'Systems' | 'Cross-Project Stats') =>
  page.getByRole('button', { name, exact: true });

test('HS2-G5AD9Z lists every project’s minimized items on cross-project pages and restores each in its project', async ({
  page,
  browserName,
}) => {
  await mockProjects(page);
  // Cross-Project Stats is an optional feature area (HS2-3GJZGG).
  await routeAllFeaturesOn(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await openProjects(page);
  // None minimized: no cross-project page shows the control.
  for (const name of ['Workspace Grid', 'Systems', 'Cross-Project Stats'] as const) {
    await dashboard(page, name).click();
    await expect(dashboard(page, name)).toHaveAttribute('aria-pressed', 'true');
    await expect(minimizedControl(page)).toHaveCount(0);
  }

  await projectTab(page, 'Alpha Work').click();
  const reader = await openReader(page, 'HS2-DEMO01');
  await reader.getByRole('button', { name: 'Minimize Ticket Reader' }).click();
  const composer = await openComposer(page);
  await composer.getByRole('textbox', { name: 'Ticket Title' }).fill('Cross-project draft');
  await composer.getByRole('button', { name: 'Minimize New Ticket' }).click();
  await page.getByRole('button', { name: 'Add Project' }).click();
  await page.getByRole('button', { name: 'Local Project' }).click();
  await expect(projectTab(page, 'Beta Work')).toHaveAttribute('aria-selected', 'true');
  const other = await openReader(page, 'HS2-OTHER1');
  await other.getByRole('button', { name: 'Minimize Ticket Reader' }).click();
  // The project page lists only its own tab's item.
  await expect(minimizedControl(page)).toHaveAttribute('data-minimized-tickets-control', 'single');

  // Every cross-project page lists all three, grouped under each project's heading.
  for (const name of ['Workspace Grid', 'Cross-Project Stats', 'Systems'] as const) {
    await dashboard(page, name).click();
    // The grid's own floating controls hold it, as the drawer's restore corner does on project pages;
    // elsewhere it floats alone in the same corner.
    const toolbar = page.getByRole('toolbar', {
      name: name === 'Workspace Grid' ? 'Workspace Grid Controls' : 'Minimized',
      exact: true,
    });
    await expect(toolbar.getByRole('button', { name: '3 Minimized' })).toBeVisible();
    await expect(page.getByRole('button', { name: '3 Minimized' })).toHaveCount(1);
  }
  await page.getByRole('button', { name: '3 Minimized' }).click();
  const menu = page.getByRole('menu', { name: '3 Minimized' });
  await expect(menu).toBeVisible();
  const alpha = menu.getByRole('group', { name: 'Alpha Work' }),
    beta = menu.getByRole('group', { name: 'Beta Work' });
  await expect(alpha.getByRole('menuitem')).toHaveCount(2);
  await expect(alpha.getByRole('menuitem', { name: 'HS2-DEMO01', exact: true })).toBeVisible();
  await expect(alpha.getByRole('menuitem', { name: /^New ticket: Cross-project draft/ })).toBeVisible();
  await expect(beta.getByRole('menuitem')).toHaveCount(1);
  await expect(beta.getByRole('menuitem', { name: 'HS2-OTHER1', exact: true })).toBeVisible();
  // One page cannot show several projects' dialogs: no Restore All or Close All here.
  await expect(menu.getByRole('menuitem', { name: 'Restore All' })).toHaveCount(0);
  await expect(menu.getByRole('menuitem', { name: /^Close All/ })).toHaveCount(0);

  // The control stays in the work area's bottom-end corner at every width, and through the
  // wide-to-narrow-to-wide transition, with its grouped menu inside the viewport.
  await page.keyboard.press('Escape');
  await dashboard(page, 'Workspace Grid').click();
  const captureDir = process.env.HS2_G5AD9Z_CAPTURE_DIR;
  for (const [name, width] of [
    ['wide', 1440],
    ['medium', 1100],
    ['narrow', 390],
    ['returned-wide', 1440],
  ] as const) {
    await page.setViewportSize({ width, height: 900 });
    const trigger = page.getByRole('button', { name: '3 Minimized' });
    await expect(trigger).toBeInViewport({ ratio: 1 });
    await trigger.click();
    await expect(menu).toBeInViewport({ ratio: 1 });
    for (const scheme of captureDir ? (['light', 'dark'] as const) : []) {
      await page.emulateMedia({ colorScheme: scheme });
      await waitForSettledMotion(page);
      await mkdir(defined(captureDir), { recursive: true });
      await page.screenshot({ path: `${captureDir}/hs2-g5ad9z-${name}-${scheme}-${browserName}.png` });
    }
    await page.emulateMedia({ colorScheme: 'light' });
    await page.keyboard.press('Escape');
  }
  await page.getByRole('button', { name: '3 Minimized' }).click();

  // Restoring the composer opens Alpha Work's page and its draft there.
  await alpha.getByRole('menuitem', { name: /^New ticket: Cross-project draft/ }).click();
  await expect(projectTab(page, 'Alpha Work')).toHaveAttribute('aria-selected', 'true');
  await expect(dashboard(page, 'Systems')).toHaveAttribute('aria-pressed', 'false');
  const restoredComposer = page.getByRole('dialog', { name: 'Create ticket' });
  await expect(restoredComposer.getByRole('textbox', { name: 'Ticket Title' })).toHaveValue('Cross-project draft');
  await restoredComposer.getByRole('button', { name: 'Minimize New Ticket' }).click();

  // From Stats, Beta Work's reader restores on Beta Work's page.
  await dashboard(page, 'Cross-Project Stats').click();
  await page.getByRole('button', { name: '3 Minimized' }).click();
  await page
    .getByRole('menu', { name: '3 Minimized' })
    .getByRole('menuitem', { name: 'HS2-OTHER1', exact: true })
    .click();
  await expect(projectTab(page, 'Beta Work')).toHaveAttribute('aria-selected', 'true');
  const restored = page.getByRole('dialog', { name: /^Read and edit HS2-OTHER1 in / });
  await expect(restored).toBeVisible();
  await restored.locator('[data-action="close-ticket-reader"]').click();
  await expect(restored).toHaveCount(0);

  // Only Alpha Work's two remain; closing that project removes them from every page.
  await dashboard(page, 'Systems').click();
  await page.getByRole('button', { name: '2 Minimized' }).click();
  const remaining = page.getByRole('menu', { name: '2 Minimized' });
  await expect(remaining.getByRole('group', { name: 'Alpha Work' }).getByRole('menuitem')).toHaveCount(2);
  await expect(remaining.getByRole('group', { name: 'Beta Work' })).toHaveCount(0);
  await page.keyboard.press('Escape');
  await projectTab(page, 'Alpha Work').hover();
  await page.getByRole('button', { name: 'Close Alpha Work', exact: true }).click();
  await page
    .locator('[data-dialog-component="project-close-dialog"]')
    .getByRole('button', { name: 'Close Project', exact: true })
    .click();
  await expect(projectTab(page, 'Alpha Work')).toHaveCount(0);
  await dashboard(page, 'Systems').click();
  await expect(minimizedControl(page)).toHaveCount(0);
});

test('HS2-G5AD9Z restores a lone minimized reader from the Workspace Grid on its project page', async ({ page }) => {
  await mockProjects(page);
  // Cross-Project Stats is an optional feature area (HS2-3GJZGG).
  await routeAllFeaturesOn(page);
  await page.setViewportSize({ width: 1440, height: 900 });
  await openProjects(page);
  const reader = await openReader(page, 'HS2-DEMO01');
  await writeNote(reader, 'Kept across pages');
  await reader.getByRole('button', { name: 'Minimize Ticket Reader' }).click();

  await dashboard(page, 'Workspace Grid').click();
  const restore = page.getByRole('button', {
    name: 'Restore HS2-DEMO01 Keep reader drafts when switching projects in Alpha Work (Unsent note)',
  });
  await expect(restore).toBeVisible();
  await expect(restore).toHaveAttribute('title', 'Restore HS2-DEMO01 in Alpha Work');
  await restore.click();
  await expect(dashboard(page, 'Workspace Grid')).toHaveAttribute('aria-pressed', 'false');
  await expect(projectTab(page, 'Alpha Work')).toHaveAttribute('aria-selected', 'true');
  const restored = page.getByRole('dialog', { name: /^Read and edit HS2-DEMO01 in / });
  await expect(restored.getByRole('textbox', { name: 'New note' })).toHaveValue('Kept across pages');
  await expect(minimizedControl(page)).toHaveCount(0);
});
