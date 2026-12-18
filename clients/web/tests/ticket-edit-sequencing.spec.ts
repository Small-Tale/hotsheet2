import { expect, test } from '@playwright/test';

import { appRequests } from './app-requests';
import { openMockedProject } from './open-mocked-project';
import { ticketChangeEvent } from './server-event-fixtures';

// HS2-K9SG2R: two rapid edits to the same field of the same ticket used to self-conflict — the second
// edit read the same pre-first concurrency token and got a false "ticket was modified". Per-ticket
// mutation sequencing now bases each edit off the previous edit's committed token (last-write-wins), so
// the user's own sequential edits never conflict, while a genuine external write still does.

// HS2-975G1J: until the selected ticket's detail loads, the inspector shows its row-backed preview
// (an inert `data-content-loading` body, HS2-15833W) or the aria-hidden placeholder. Both render a
// CSS-visible `inspector-priority`, so `toBeVisible()` passes there, but a change dispatched
// programmatically into that inert preview is not an edit. Wait for the loaded panel's control.
const loadedInspectorPriority =
  '[data-component="ticket-inspector-body"]:not([data-content-loading]) ' +
  '[data-component="ticket-info-panel"]:not([data-placeholder]) [name="inspector-priority"]';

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
const project = {
  id: 'demo',
  root: '/work/demo',
  name: 'Demo',
  stores: ['/work/demo.hs2'],
  apiPath: '/__hotsheet/project-api/demo',
  needsTicketSetup: false,
  needsHs1Migration: false,
  hs1ImportCompleted: false,
  hs1CleanupEligible: false,
};
const listRow = {
  connection_id: 'git-local',
  native_id: '01',
  qualified_id: 'git-local:01',
  id: '01',
  slug: 'HS2-EDIT',
  title: 'Rapid edit ticket',
  category: 'feature',
  priority: 'default',
  status: 'started',
  up_next: false,
  feedback_needed: false,
  tags: [],
  blocked_by: [],
  claim_count: 0,
  created_at: '2026-09-01T00:00:00Z',
  updated_at: '2026-09-14T00:00:00Z',
};

test('rapid same-field edits are sequenced without a false conflict (HS2-K9SG2R)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  let token = 'T0',
    tokenSeq = 0,
    priority = 'default',
    firstPatchDelayed = false,
    conflicts = 0;
  const full = () => ({
    store: 'git-local',
    ...listRow,
    priority,
    details: '',
    blocked_reason: null,
    notes: [],
    attachments: [],
    concurrency_token: token,
  });
  let releaseDetail!: () => void;
  const detailReleased = new Promise<void>((resolve) => {
    releaseDetail = resolve;
  });
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname.replace(/\/tickets\/git-local%3A(?=[^/]+)/i, '/tickets/'),
      method = request.method();
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) return route.fulfill({ status: 201, json: project });
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: '/work/demo' } });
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
    if (/\/tickets\/01$/.test(path) && method === 'PATCH') {
      const body = request.postDataJSON() as { priority?: string; expected_token?: string };
      // Token is checked/advanced on arrival (like the real server commit) so a stale concurrent write conflicts.
      if (body.expected_token && body.expected_token !== token) {
        conflicts += 1;
        return route.fulfill({
          status: 409,
          json: { error: "ticket 'HS2-STALE' changed since it was read", code: 'ticket_changed' },
        });
      }
      if (body.priority !== undefined) priority = body.priority;
      tokenSeq += 1;
      token = `T${tokenSeq}`;
      const snapshot = full();
      if (!firstPatchDelayed) {
        firstPatchDelayed = true;
        await new Promise((resolve) => setTimeout(resolve, 400));
      }
      return route.fulfill({ json: snapshot });
    }
    if (/\/tickets\/01$/.test(path) && method === 'GET') {
      // Hold the selection's detail read so the row-backed preview is always shown first, as it is
      // on a slow runner (HS2-975G1J); the test releases it once that preview is on screen.
      await detailReleased;
      return route.fulfill({ json: full() });
    }
    if (path.endsWith('/tickets') && method === 'GET')
      return route.fulfill({
        json: {
          items: [{ ...listRow, priority }],
          counts: {
            total: 1,
            queued: 1,
            backlog: 0,
            archive: 0,
            open: 1,
            up_next: 0,
            active: 1,
            started: 1,
            completed_today: 0,
            completion_trend: [0, 0, 0, 0, 0, 0, 0],
          },
        },
      });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (path.endsWith('/ws/poll')) {
      if (url.searchParams.get('since') === null)
        return route.fulfill({ json: { cursor: 1, events: [], overflow: false } });
      return;
    }
    if (
      path.endsWith('/terminals') ||
      path.endsWith('/connections') ||
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/views') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    return route.continue();
  });
  await page.goto('/');
  await openMockedProject(page);
  await page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-EDIT"]').click();
  // The inert preview renders a visible priority select before the detail arrives; it is not the
  // control an edit goes through (HS2-975G1J).
  await expect(
    page.locator('[data-component="ticket-inspector-body"][data-content-loading] [name="inspector-priority"]'),
  ).toBeVisible();
  const priority_ = page.locator(loadedInspectorPriority);

  // Two rapid same-field edits: the first PATCH response is delayed, so without sequencing the second
  // would fire with the stale token and get a false conflict. The edit is issued while the detail is
  // still held, so it must wait for the loaded inspector rather than land in the preview.
  const edited = priority_.evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'high';
    node.dispatchEvent(new Event('change', { bubbles: true }));
    node.value = 'low';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  releaseDetail();
  await edited;

  // Both writes are sequenced against advancing tokens (no conflict retry): first high, then low.
  await expect.poll(() => tokenSeq).toBe(2);
  // The second edit based off the first's committed token, so the server never saw a stale write —
  // no 409/conflict round-trip happened at all (before the fix this raised a spurious "ticket was modified").
  expect(conflicts).toBe(0);
  // No false conflict, and the last edit wins.
  await expect(page.locator('[data-component="ticket-field-conflict"]')).toHaveCount(0);
  await expect(priority_).toHaveJSProperty('value', 'low');
  await expect(page.locator('#app-right-rail')).not.toContainText('ticket was modified');
});

test('a genuine external same-field write still surfaces a conflict (HS2-K9SG2R)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  // The client loaded the ticket at T0/default; an external writer has since moved it to T1/urgent, but
  // no poll has surfaced that yet. The user's own priority edit must detect the real divergence.
  let presented = false;
  const remote = () => ({
    store: 'git-local',
    ...listRow,
    priority: 'urgent',
    details: '',
    blocked_reason: null,
    notes: [],
    attachments: [],
    concurrency_token: 'T1',
  });
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname.replace(/\/tickets\/git-local%3A(?=[^/]+)/i, '/tickets/'),
      method = request.method();
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) return route.fulfill({ status: 201, json: project });
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: '/work/demo' } });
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
    if (/\/tickets\/01$/.test(path) && method === 'PATCH') {
      const body = request.postDataJSON() as { expected_token?: string };
      if (body.expected_token !== 'T1')
        return route.fulfill({
          status: 409,
          json: { error: "ticket 'HS2-STALE' changed since it was read", code: 'ticket_changed' },
        });
      return route.fulfill({ json: remote() });
    }
    // First detail GET (selection) sees T0/default; later GETs (the conflict-path remote fetch) see T1/urgent.
    if (/\/tickets\/01$/.test(path) && method === 'GET') {
      if (!presented) {
        presented = true;
        return route.fulfill({
          json: {
            store: 'git-local',
            ...listRow,
            priority: 'default',
            details: '',
            blocked_reason: null,
            notes: [],
            attachments: [],
            concurrency_token: 'T0',
          },
        });
      }
      return route.fulfill({ json: remote() });
    }
    if (path.endsWith('/tickets') && method === 'GET')
      return route.fulfill({
        json: {
          items: [listRow],
          counts: {
            total: 1,
            queued: 1,
            backlog: 0,
            archive: 0,
            open: 1,
            up_next: 0,
            active: 1,
            started: 1,
            completed_today: 0,
            completion_trend: [0, 0, 0, 0, 0, 0, 0],
          },
        },
      });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (path.endsWith('/ws/poll')) {
      if (url.searchParams.get('since') === null)
        return route.fulfill({ json: { cursor: 1, events: [], overflow: false } });
      return;
    }
    if (
      path.endsWith('/terminals') ||
      path.endsWith('/connections') ||
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/views') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    return route.continue();
  });
  await page.goto('/');
  await openMockedProject(page);
  await page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-EDIT"]').click();
  const priority_ = page.locator(loadedInspectorPriority);
  await expect(priority_).toBeVisible();
  await priority_.evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'high';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  // The real external divergence (default → urgent, vs the user's high) must raise the field conflict.
  await expect(page.locator('[data-component="ticket-field-conflict"]')).toBeVisible();
});

// HS2-RE1PS6: appending to the same line again while an earlier details autosave is still in flight must
// base the next save on the committed text, never treat the user's own saved words as a concurrent edit.
test('typing never writes to the server and one blur saves the whole edit without a merge prompt (HS2-RE1PS6)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  let token = 'T0',
    tokenSeq = 0,
    details = 'Intro',
    firstPatchDelayed = false,
    conflicts = 0;
  const patches: string[] = [];
  const full = () => ({
    store: 'git-local',
    ...listRow,
    details,
    blocked_reason: null,
    notes: [],
    attachments: [],
    concurrency_token: token,
  });
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname.replace(/\/tickets\/git-local%3A(?=[^/]+)/i, '/tickets/'),
      method = request.method();
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) return route.fulfill({ status: 201, json: project });
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: '/work/demo' } });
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
    if (/\/tickets\/01$/.test(path) && method === 'PATCH') {
      const body = request.postDataJSON() as { details?: string; expected_token?: string };
      if (body.expected_token && body.expected_token !== token) {
        conflicts += 1;
        return route.fulfill({
          status: 409,
          json: { error: "ticket 'HS2-STALE' changed since it was read", code: 'ticket_changed' },
        });
      }
      if (body.details !== undefined) {
        details = body.details;
        patches.push(body.details);
      }
      tokenSeq += 1;
      token = `T${tokenSeq}`;
      const snapshot = full();
      if (!firstPatchDelayed) {
        firstPatchDelayed = true;
        await new Promise((resolve) => setTimeout(resolve, 600));
      }
      return route.fulfill({ json: snapshot });
    }
    if (/\/tickets\/01$/.test(path) && method === 'GET') return route.fulfill({ json: full() });
    if (path.endsWith('/tickets') && method === 'GET')
      return route.fulfill({
        json: {
          items: [listRow],
          counts: {
            total: 1,
            queued: 1,
            backlog: 0,
            archive: 0,
            open: 1,
            up_next: 0,
            active: 1,
            started: 1,
            completed_today: 0,
            completion_trend: [0, 0, 0, 0, 0, 0, 0],
          },
        },
      });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (path.endsWith('/ws/poll')) {
      if (url.searchParams.get('since') === null)
        return route.fulfill({ json: { cursor: 1, events: [], overflow: false } });
      return;
    }
    if (
      path.endsWith('/terminals') ||
      path.endsWith('/connections') ||
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/views') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    return route.continue();
  });
  await page.goto('/');
  await openMockedProject(page);
  await page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-EDIT"]').click();
  const inspector = page.locator('#app-right-rail');
  await inspector.getByRole('button', { name: 'Edit Ticket details' }).dblclick();
  const editor = inspector.getByRole('textbox', { name: 'Ticket details' });

  // The user keeps appending at the same spot with pauses longer than the old autosave debounce:
  // nothing reaches the server, but the local recovery copy follows the draft on its edit-start base.
  const storedDraft = () =>
    page.evaluate(() => {
      const entry = Object.entries(localStorage).find(([key]) => key.startsWith('hotsheet.ticket-draft:'));
      return entry ? (JSON.parse(entry[1]) as { base: string; draft: string }) : undefined;
    });
  await editor.fill('Intro\n- the sign in');
  await page.waitForTimeout(400);
  await editor.fill('Intro\n- the sign in flow is');
  await page.waitForTimeout(400);
  await editor.fill('Intro\n- the sign in flow is quite awkward');
  await expect.poll(storedDraft).toMatchObject({ base: 'Intro', draft: 'Intro\n- the sign in flow is quite awkward' });
  expect(tokenSeq).toBe(0);
  expect(patches).toEqual([]);
  await expect(page.locator('[data-component="ticket-field-conflict"]')).toHaveCount(0);

  // Focus leaves the editor: exactly one write carries the whole edit, and the recovery copy is cleared.
  await editor.blur();
  await expect.poll(() => details).toBe('Intro\n- the sign in flow is quite awkward');
  expect(patches).toEqual(['Intro\n- the sign in flow is quite awkward']);
  expect(conflicts).toBe(0);
  await expect(page.locator('[data-component="ticket-field-conflict"]')).toHaveCount(0);
  await expect.poll(storedDraft).toBeUndefined();

  // Continuing after the save bases the next write off the committed token; still no prompt. The
  // editor closes only once the delayed save answers, so this step always runs after it; the
  // during-the-save order is pinned in ticket-editor-autosave-transitions.spec.ts (HS2-7D3MPP).
  await expect(editor).toBeHidden();
  await inspector.getByRole('button', { name: 'Edit Ticket details' }).dblclick();
  await editor.fill('Intro\n- the sign in flow is quite awkward\n- and the sign out too');
  await page.waitForTimeout(400);
  expect(tokenSeq).toBe(1);
  await editor.blur();
  await expect.poll(() => details).toBe('Intro\n- the sign in flow is quite awkward\n- and the sign out too');
  expect(conflicts).toBe(0);
  expect(tokenSeq).toBe(2);
  await expect(page.locator('[data-component="ticket-field-conflict"]')).toHaveCount(0);
});

test('restores an unsaved edit from its local recovery copy after a reload (HS2-RE1PS6)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  let details = 'Intro',
    token = 'T0';
  const patches: Array<{ details?: string; expected_token?: string }> = [];
  const full = () => ({
    store: 'git-local',
    ...listRow,
    details,
    blocked_reason: null,
    notes: [],
    attachments: [],
    concurrency_token: token,
  });
  await page.route(appRequests, (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname.replace(/\/tickets\/git-local%3A(?=[^/]+)/i, '/tickets/'),
      method = request.method();
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) return route.fulfill({ status: 201, json: project });
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: '/work/demo' } });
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
    if (/\/tickets\/01$/.test(path) && method === 'PATCH') {
      const body = request.postDataJSON() as { details?: string; expected_token?: string };
      patches.push(body);
      if (body.details !== undefined) details = body.details;
      token = 'T1';
      return route.fulfill({ json: full() });
    }
    if (/\/tickets\/01$/.test(path) && method === 'GET') return route.fulfill({ json: full() });
    if (path.endsWith('/tickets') && method === 'GET')
      return route.fulfill({
        json: {
          items: [listRow],
          counts: {
            total: 1,
            queued: 1,
            backlog: 0,
            archive: 0,
            open: 1,
            up_next: 0,
            active: 1,
            started: 1,
            completed_today: 0,
            completion_trend: [0, 0, 0, 0, 0, 0, 0],
          },
        },
      });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (path.endsWith('/ws/poll')) {
      if (url.searchParams.get('since') === null)
        return route.fulfill({ json: { cursor: 1, events: [], overflow: false } });
      return;
    }
    if (
      path.endsWith('/terminals') ||
      path.endsWith('/connections') ||
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/views') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    return route.continue();
  });
  let openedOnce = false;
  const open = async () => {
    await page.goto('/');
    const row = page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-EDIT"]');
    if (!openedOnce) {
      await openMockedProject(page);
      openedOnce = true;
    }
    // After reload, the remembered project must restore the row without another open.
    await expect(row).toBeVisible();
    await row.click();
    const inspector = page.locator('#app-right-rail');
    await inspector.getByRole('button', { name: 'Edit Ticket details' }).dblclick();
    return inspector.getByRole('textbox', { name: 'Ticket details' });
  };
  let editor = await open();
  await editor.fill('Intro\n- typed before the crash');
  await expect
    .poll(() => page.evaluate(() => Object.keys(localStorage).some((key) => key.startsWith('hotsheet.ticket-draft:'))))
    .toBe(true);
  expect(patches).toEqual([]);
  // The page goes away without the editor ever losing focus (a crash, a closed tab).
  editor = await open();
  await expect(editor).toHaveValue('Intro\n- typed before the crash');
  await expect(page.locator('[data-app-toast]')).toContainText('Restored an unsaved edit.');
  await editor.fill('Intro\n- typed before the crash\n- and after it');
  await editor.blur();
  await expect.poll(() => details).toBe('Intro\n- typed before the crash\n- and after it');
  expect(patches).toHaveLength(1);
  expect(patches[0]?.expected_token).toBe('T0');
  await expect(page.locator('[data-component="ticket-field-conflict"]')).toHaveCount(0);
  await expect
    .poll(() => page.evaluate(() => Object.keys(localStorage).some((key) => key.startsWith('hotsheet.ticket-draft:'))))
    .toBe(false);
});

// HS2-RE1PS6: adding an attachment refreshes the project outside the local-mutation barrier. That refresh's
// ticket read could be answered with the pre-save details and land after the details autosave committed, so
// the user's own older text looked like a remote edit ("Their latest version") and raised a merge prompt —
// or, when the user had stopped typing, silently replaced the draft with the older text.
for (const keepTyping of [true, false])
  test(`an attachment refresh racing a details autosave never ${keepTyping ? 'conflicts' : 'reverts'} the draft (HS2-RE1PS6)`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 800 });
    let token = 'T0',
      tokenSeq = 0,
      details = 'Intro',
      attachments: Array<{ id: string; filename: string; created_at: string }> = [];
    const patches: string[] = [],
      gets: Array<() => void> = [];
    let releasePatch: (() => void) | undefined,
      holdReads = false;
    const full = () => ({
      store: 'git-local',
      ...listRow,
      details,
      blocked_reason: null,
      notes: [],
      attachments,
      concurrency_token: token,
    });
    await page.route(appRequests, async (route) => {
      const request = route.request(),
        url = new URL(request.url()),
        path = url.pathname.replace(/\/tickets\/git-local%3A(?=[^/]+)/i, '/tickets/'),
        method = request.method();
      if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path))
        return route.fulfill({ status: 201, json: project });
      if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: '/work/demo' } });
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
      if (/\/tickets\/01\/attachments$/.test(path) && method === 'POST') {
        attachments = [...attachments, { id: 'A1', filename: 'proof.txt', created_at: '2026-09-14T00:00:00Z' }];
        return route.fulfill({ status: 201, json: full() });
      }
      if (/\/tickets\/01$/.test(path) && method === 'PATCH') {
        const body = request.postDataJSON() as { details?: string; expected_token?: string };
        // The first save is held open so the attachment refresh can read the ticket before it commits.
        if (patches.length === 0) await new Promise<void>((resolve) => (releasePatch = resolve));
        if (body.expected_token && body.expected_token !== token)
          return route.fulfill({
            status: 409,
            json: { error: "ticket 'HS2-STALE' changed since it was read", code: 'ticket_changed' },
          });
        if (body.details !== undefined) {
          details = body.details;
          patches.push(body.details);
        }
        tokenSeq += 1;
        token = `T${tokenSeq}`;
        return route.fulfill({ json: full() });
      }
      if (/\/tickets\/01$/.test(path) && method === 'GET') {
        // During the race window, snapshot on arrival and answer only when the test releases it.
        const snapshot = full();
        if (!holdReads) return route.fulfill({ json: snapshot });
        await new Promise<void>((resolve) => gets.push(resolve));
        return route.fulfill({ json: snapshot });
      }
      if (path.endsWith('/tickets') && method === 'GET')
        return route.fulfill({
          json: {
            items: [listRow],
            counts: {
              total: 1,
              queued: 1,
              backlog: 0,
              archive: 0,
              open: 1,
              up_next: 0,
              active: 1,
              started: 1,
              completed_today: 0,
              completion_trend: [0, 0, 0, 0, 0, 0, 0],
            },
          },
        });
      if (path.endsWith('/repository/status'))
        return route.fulfill({
          json: {
            branch: 'main',
            ahead: 0,
            behind: 0,
            staged: 0,
            unstaged: 0,
            untracked: 0,
            conflicted: 0,
            clean: true,
          },
        });
      if (path.endsWith('/ws/poll')) {
        if (url.searchParams.get('since') === null)
          return route.fulfill({ json: { cursor: 1, events: [], overflow: false } });
        return;
      }
      if (
        path.endsWith('/terminals') ||
        path.endsWith('/connections') ||
        path.endsWith('/commands') ||
        path.endsWith('/command-runs') ||
        path.endsWith('/views') ||
        path.endsWith('/corrupt-tickets')
      )
        return route.fulfill({ json: [] });
      return route.continue();
    });
    await page.goto('/');
    await openMockedProject(page);
    await page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-EDIT"]').click();
    const inspector = page.locator('#app-right-rail');
    await inspector.getByRole('button', { name: 'Edit Ticket details' }).dblclick();
    const editor = inspector.getByRole('textbox', { name: 'Ticket details' });

    await editor.fill('Intro\n- the sign in');
    // The save starts when focus leaves the editor (HS2-RE1PS6).
    await editor.blur();
    await expect.poll(() => Boolean(releasePatch)).toBe(true);
    // While that save is still open, drop an attachment onto the ticket; its refresh reads the ticket.
    holdReads = true;
    await inspector.evaluate((node) => {
      const transfer = new DataTransfer();
      transfer.items.add(new File(['proof'], 'proof.txt', { type: 'text/plain' }));
      node.dispatchEvent(new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: transfer }));
    });
    // Give the refresh time to reach the ticket read (it may wait for the save before reading).
    await page.waitForTimeout(400);
    releasePatch?.();
    await expect.poll(() => patches.length).toBe(1);
    const finalText = keepTyping ? 'Intro\n- the sign in flow is quite awkward' : 'Intro\n- the sign in';
    if (keepTyping) {
      // The released save settles the editor into preview; the user reopens it and keeps typing.
      await expect(editor).toBeHidden();
      await inspector.getByRole('button', { name: 'Edit Ticket details' }).dblclick();
      await editor.fill(finalText);
      await editor.blur();
      await expect.poll(() => details).toBe(finalText);
    }
    await page.waitForTimeout(300);
    // Now answer every held read; a stale one must not be mistaken for someone else's edit.
    holdReads = false;
    while (gets.length) gets.shift()?.();
    await page.waitForTimeout(500);
    while (gets.length) gets.shift()?.();
    await page.waitForTimeout(300);
    await expect(page.locator('[data-component="ticket-field-conflict"]')).toHaveCount(0);
    expect(details).toBe(finalText);
    // Reopening shows the saved text; typing on after the stale read lands must still save cleanly on blur.
    if (!(await editor.isVisible())) await inspector.getByRole('button', { name: 'Edit Ticket details' }).dblclick();
    await expect(editor).toHaveValue(finalText);
    const later = `${finalText}\n- one more thought`;
    await editor.fill(later);
    await page.waitForTimeout(300);
    expect(details).toBe(finalText);
    await editor.blur();
    await expect.poll(() => details).toBe(later);
    await page.waitForTimeout(300);
    await expect(page.locator('[data-component="ticket-field-conflict"]')).toHaveCount(0);
    await inspector.getByRole('button', { name: 'Edit Ticket details' }).dblclick();
    await expect(editor).toHaveValue(later);
    await page.screenshot({
      path: `target/visual-captures/hs2-re1ps6-no-merge-prompt-${keepTyping ? 'typing' : 'idle'}.png`,
    });
  });

// HS2-QW3PGE: another worker completes the ticket being edited, so the change event's refresh drops it
// from the open view. The open details edit must still reach that ticket on the server, exactly once,
// instead of being lost when the refresh deselected it before the blur save ran.
test('an open details edit survives a refresh that drops its ticket from the list (HS2-QW3PGE)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  let token = 'T0',
    tokenSeq = 0,
    details = 'Intro',
    completedElsewhere = false;
  const patches: Array<{ id: string; details?: string }> = [];
  const polls: import('@playwright/test').Route[] = [];
  const otherRow = { ...listRow, native_id: '02', qualified_id: 'git-local:02', id: '02', slug: 'HS2-OTHER' };
  const full = () => ({
    store: 'git-local',
    ...listRow,
    status: completedElsewhere ? 'completed' : 'started',
    details,
    blocked_reason: null,
    notes: [],
    attachments: [],
    concurrency_token: token,
  });
  const counts = (open: number) => ({
    total: open,
    queued: open,
    backlog: 0,
    archive: 0,
    open,
    up_next: 0,
    active: open,
    started: open,
    completed_today: completedElsewhere ? 1 : 0,
    completion_trend: [0, 0, 0, 0, 0, 0, 0],
  });
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname.replace(/\/tickets\/git-local%3A(?=[^/]+)/i, '/tickets/'),
      method = request.method();
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) return route.fulfill({ status: 201, json: project });
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: '/work/demo' } });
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
    const ticketId = /\/tickets\/(0[12])$/.exec(path)?.[1];
    if (ticketId && method === 'PATCH') {
      const body = request.postDataJSON() as { details?: string };
      patches.push({ id: ticketId, details: body.details });
      if (ticketId === '01' && body.details !== undefined) details = body.details;
      tokenSeq += 1;
      token = `T${tokenSeq}`;
      return route.fulfill({ json: full() });
    }
    if (ticketId === '01' && method === 'GET') return route.fulfill({ json: full() });
    if (ticketId === '02' && method === 'GET')
      return route.fulfill({
        json: { store: 'git-local', ...otherRow, details: '', blocked_reason: null, notes: [], attachments: [] },
      });
    if (path.endsWith('/tickets') && method === 'GET') {
      const items = completedElsewhere ? [otherRow] : [listRow, otherRow];
      return route.fulfill({ json: { items, counts: counts(items.length) } });
    }
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (path.endsWith('/ws/poll')) {
      if (url.searchParams.get('since') === null)
        return route.fulfill({ json: { cursor: 1, events: [], overflow: false } });
      polls.push(route);
      return;
    }
    if (
      path.endsWith('/terminals') ||
      path.endsWith('/connections') ||
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/views') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    return route.continue();
  });
  await page.goto('/');
  await openMockedProject(page);
  const editedRow = page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-EDIT"]');
  await editedRow.click();
  const inspector = page.locator('#app-right-rail');
  await inspector.getByRole('button', { name: 'Edit Ticket details' }).dblclick();
  const editor = inspector.getByRole('textbox', { name: 'Ticket details' });
  const edit = 'Intro\n- written before the ticket left the list';
  await editor.fill(edit);
  await page.waitForTimeout(300);
  // Typing alone never writes (HS2-RE1PS6).
  expect(patches).toEqual([]);

  // Another worker completes HS2-EDIT; its change event refreshes the open view, which no longer lists it.
  completedElsewhere = true;
  await expect.poll(() => polls.length).toBeGreaterThan(0);
  await polls.shift()!.fulfill({
    json: {
      cursor: 2,
      events: [ticketChangeEvent('changed', { connection_id: 'git-local', native_id: '01', slug: 'HS2-EDIT' })],
      overflow: false,
    },
  });
  await expect(editedRow).toHaveCount(0);
  // Focus leaves wherever the editor was; the server holds the edit, written once to the edited ticket.
  if ((await editor.count()) > 0) await editor.blur();
  await expect.poll(() => details).toBe(edit);
  expect(patches).toEqual([{ id: '01', details: edit }]);
  await expect(page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-OTHER"]')).toBeVisible();
  // The committed save cleared the local recovery copy, so nothing stale restores later.
  await expect
    .poll(() =>
      page.evaluate(() => Object.keys(localStorage).filter((key) => key.startsWith('hotsheet.ticket-draft:')).length),
    )
    .toBe(0);
  await page.screenshot({ path: 'target/visual-captures/hs2-qw3pge-edit-survives-prune.png' });
});

// HS2-41KEQD: a bulk Archive, chosen from the keyboard, is in flight while the user reopens Details and
// types. When its response moves the ticket out of the open view, the selection prune must save that
// edit to the archived ticket, exactly once, instead of cancelling it with the deselect.
test('an open details edit survives a bulk change that moves its ticket out of view (HS2-41KEQD)', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  let token = 'T0',
    tokenSeq = 0,
    details = 'Intro',
    status = 'started',
    releaseBatch!: () => void;
  const batchHeld = new Promise<void>((resolve) => {
    releaseBatch = resolve;
  });
  const patches: Array<{ id: string; details?: string; status?: string }> = [];
  const batches: Array<Array<{ id: string; status?: string }>> = [];
  const otherRow = { ...listRow, native_id: '02', qualified_id: 'git-local:02', id: '02', slug: 'HS2-OTHER' };
  const full = () => ({
    store: 'git-local',
    ...listRow,
    status,
    details,
    blocked_reason: null,
    notes: [],
    attachments: [],
    concurrency_token: token,
  });
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname.replace(/\/tickets\/git-local%3A(?=[^/]+)/i, '/tickets/'),
      method = request.method();
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) return route.fulfill({ status: 201, json: project });
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: '/work/demo' } });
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
    if (path.endsWith('/batch') && method === 'POST') {
      const updates = (request.postDataJSON() as { updates: Array<{ id: string; status?: string }> }).updates;
      batches.push(updates);
      await batchHeld;
      if (updates[0]?.status) status = updates[0].status;
      tokenSeq += 1;
      token = `T${tokenSeq}`;
      return route.fulfill({ json: [full()] });
    }
    const ticketId = /\/tickets\/(0[12])$/.exec(path)?.[1];
    if (ticketId && method === 'PATCH') {
      const body = request.postDataJSON() as { details?: string; status?: string };
      patches.push({ id: ticketId, details: body.details, status: body.status });
      if (ticketId === '01' && body.details !== undefined) details = body.details;
      tokenSeq += 1;
      token = `T${tokenSeq}`;
      return route.fulfill({ json: full() });
    }
    if (ticketId === '01' && method === 'GET') return route.fulfill({ json: full() });
    if (ticketId === '02' && method === 'GET')
      return route.fulfill({
        json: { store: 'git-local', ...otherRow, details: '', blocked_reason: null, notes: [], attachments: [] },
      });
    if (path.endsWith('/tickets') && method === 'GET') {
      const items = status === 'archive' ? [otherRow] : [{ ...listRow, status }, otherRow];
      return route.fulfill({
        json: {
          items,
          counts: {
            total: items.length,
            queued: items.length,
            backlog: 0,
            archive: status === 'archive' ? 1 : 0,
            open: items.length,
            up_next: 0,
            active: items.length,
            started: items.length,
            completed_today: 0,
            completion_trend: [0, 0, 0, 0, 0, 0, 0],
          },
        },
      });
    }
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    // Live updates stay held after the first read: no change event reaches this test.
    if (path.endsWith('/ws/poll')) {
      if (url.searchParams.get('since') === null)
        return route.fulfill({ json: { cursor: 1, events: [], overflow: false } });
      return;
    }
    if (
      path.endsWith('/terminals') ||
      path.endsWith('/connections') ||
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/views') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    return route.continue();
  });
  await page.goto('/');
  await openMockedProject(page);
  const editedRow = page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-EDIT"]');
  await editedRow.click();
  const inspector = page.locator('#app-right-rail');
  await expect(inspector.getByRole('button', { name: 'Edit Ticket details' })).toBeVisible();

  // Archive the selected ticket from the keyboard: the toolbar's More menu, then its Archive item.
  await page.getByRole('button', { name: 'More Actions for Selected Tickets' }).focus();
  await page.keyboard.press('Enter');
  const archive = page.locator('[data-context-menu="ticket"] [data-context-action="Archive ticket"]');
  await expect(archive).toBeVisible();
  await archive.focus();
  await page.keyboard.press('Enter');
  await expect.poll(() => batches.length).toBe(1);
  expect(batches[0]).toEqual([expect.objectContaining({ id: 'git-local:01', status: 'archive' })]);

  // While the archive is in flight the ticket stays open; the user reopens Details and types.
  await inspector.getByRole('button', { name: 'Edit Ticket details' }).dblclick();
  const editor = inspector.getByRole('textbox', { name: 'Ticket details' });
  const edit = 'Intro\n- typed while the archive was in flight';
  await editor.fill(edit);
  await expect(editor).toBeFocused();
  await page.waitForTimeout(300);
  // Typing alone never writes (HS2-RE1PS6).
  expect(patches).toEqual([]);

  // The archive response moves HS2-EDIT out of the open view; the prune saves the edit before deselecting.
  releaseBatch();
  await expect.poll(() => details).toBe(edit);
  await expect(editedRow).toHaveCount(0);
  await expect(editor).toHaveCount(0);
  expect(patches).toEqual([{ id: '01', details: edit, status: undefined }]);
  expect(status).toBe('archive');
  await expect(page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-OTHER"]')).toBeVisible();
  // The committed save cleared the local recovery copy, so nothing stale restores later.
  await expect
    .poll(() =>
      page.evaluate(() => Object.keys(localStorage).filter((key) => key.startsWith('hotsheet.ticket-draft:')).length),
    )
    .toBe(0);
  await page.screenshot({ path: 'target/visual-captures/hs2-41keqd-edit-survives-bulk-prune.png' });
});

// HS2-1YA4BP: a newer edit to the same ticket must never make an older one silently disappear. The
// first PATCH is held while the second edit is made, so the older edit settles while the newer one is
// already on screen.
type PatchAnswer = 'ok' | 'fail';
async function heldEditServer(
  page: import('@playwright/test').Page,
  answers: PatchAnswer[],
  { externalWrite = false, sameField = false } = {},
) {
  const server = { priority: 'default', category: 'feature', token: externalWrite ? 'T1' : 'T0', seq: 1 };
  let presented = false,
    patches = 0,
    release!: () => void;
  const released = new Promise<void>((resolve) => {
    release = resolve;
  });
  const full = (token = server.token) => ({
    store: 'git-local',
    ...listRow,
    priority: server.priority,
    category: server.category,
    details: externalWrite && token !== 'T0' ? 'external' : '',
    blocked_reason: null,
    notes: [],
    attachments: [],
    concurrency_token: token,
  });
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname.replace(/\/tickets\/git-local%3A(?=[^/]+)/i, '/tickets/'),
      method = request.method();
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
    if (/\/tickets\/01$/.test(path) && method === 'PATCH') {
      const index = patches++;
      if (index === 0) await released;
      const body = request.postDataJSON() as { priority?: string; category?: string; expected_token?: string };
      if (body.expected_token && body.expected_token !== server.token)
        return route.fulfill({
          status: 409,
          json: { error: "ticket 'HS2-EDIT' changed since it was read", code: 'ticket_changed' },
        });
      if ((answers.shift() ?? 'ok') === 'fail')
        return route.fulfill({ status: 500, json: { error: `Synthetic save failure ${String(index + 1)}` } });
      if (body.priority !== undefined) server.priority = body.priority;
      if (body.category !== undefined) server.category = body.category;
      server.seq += 1;
      server.token = `T${String(server.seq)}`;
      return route.fulfill({ json: full() });
    }
    if (/\/tickets\/01$/.test(path) && method === 'GET') {
      // The selection reads the ticket as it was before an external write moved its token.
      if (!presented) {
        presented = true;
        return route.fulfill({ json: full('T0') });
      }
      return route.fulfill({ json: full() });
    }
    if (path.endsWith('/tickets') && method === 'GET')
      return route.fulfill({
        json: {
          items: [{ ...listRow, priority: server.priority, category: server.category }],
          counts: {
            total: 1,
            queued: 1,
            backlog: 0,
            archive: 0,
            open: 1,
            up_next: 0,
            active: 1,
            started: 1,
            completed_today: 0,
            completion_trend: [0, 0, 0, 0, 0, 0, 0],
          },
        },
      });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (path.endsWith('/ws/poll')) {
      if (url.searchParams.get('since') === null)
        return route.fulfill({ json: { cursor: 1, events: [], overflow: false } });
      return;
    }
    if (
      path.endsWith('/terminals') ||
      path.endsWith('/connections') ||
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/views') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    return route.continue();
  });
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/');
  await openMockedProject(page);
  // A click that lands while the list is still settling can select nothing (HS2-F9CZTP), so retry it
  // until the row reports its selection.
  const row = page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-EDIT"]');
  await expect(async () => {
    await row.click();
    await expect(row).toHaveAttribute('aria-selected', 'true', { timeout: 2_000 });
  }).toPass();
  const priority = page.locator(loadedInspectorPriority),
    category = page.locator(loadedInspectorPriority.replace('inspector-priority', 'inspector-category'));
  await expect(priority).toBeVisible();
  // Edit A (priority) goes out and is held; edit B (category, or priority again) is made while A is pending.
  await priority.evaluate((node: HTMLElement & { value: string }) => {
    node.value = 'high';
    node.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect.poll(() => patches).toBe(1);
  await (sameField ? priority : category).evaluate(
    (node: HTMLElement & { value: string }, value) => {
      node.value = value;
      node.dispatchEvent(new Event('change', { bubbles: true }));
    },
    sameField ? 'low' : 'bug',
  );
  await expect(priority).toHaveJSProperty('value', sameField ? 'low' : 'high');
  await expect(category).toHaveJSProperty('value', sameField ? 'feature' : 'bug');
  release();
  return { server, priority, category, appError: page.locator('[data-component="app-error"]') };
}

test('HS2-1YA4BP a superseded edit that meets a 409 still saves its own field', async ({ page }) => {
  const { server, priority, category } = await heldEditServer(page, [], { externalWrite: true });
  await expect.poll(() => [server.priority, server.category]).toEqual(['high', 'bug']);
  await expect(priority).toHaveJSProperty('value', 'high');
  await expect(category).toHaveJSProperty('value', 'bug');
});

test('HS2-1YA4BP two failed edits restore the saved values and report the failure', async ({ page }) => {
  const { server, priority, category, appError } = await heldEditServer(page, ['fail', 'fail']);
  await expect(appError).toContainText('Synthetic save failure');
  await expect(priority).toHaveJSProperty('value', 'default');
  await expect(category).toHaveJSProperty('value', 'feature');
  expect([server.priority, server.category]).toEqual(['default', 'feature']);
});

test('HS2-1YA4BP an older failed edit stays reported when the newer edit saves', async ({ page }) => {
  const { server, priority, category, appError } = await heldEditServer(page, ['fail', 'ok']);
  await expect.poll(() => server.category).toBe('bug');
  await expect(category).toHaveJSProperty('value', 'bug');
  await expect(priority).toHaveJSProperty('value', 'default');
  await expect(appError).toContainText('Synthetic save failure 1');
});

test('HS2-SSGSR9 undo after a failed edit and a saved same-field edit restores the saved value', async ({ page }) => {
  const { server, priority, appError } = await heldEditServer(page, ['fail', 'ok'], { sameField: true });
  await expect.poll(() => server.priority).toBe('low');
  await expect(appError).toContainText('Synthetic save failure 1');
  await expect(priority).toHaveJSProperty('value', 'low');
  // Undo B returns to what B replaced, the saved 'default', never A's unsaved 'high'.
  await page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-EDIT"]').focus();
  await page.keyboard.press('ControlOrMeta+z');
  await expect.poll(() => server.priority).toBe('default');
  await expect(priority).toHaveJSProperty('value', 'default');
});
