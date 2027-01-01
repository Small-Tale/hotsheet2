import { expect, type Locator, type Page, test } from '@playwright/test';

import { defined } from '../src/test-defined';
import { isoDay, nextYear } from './future-dates';
import { openMockedProject } from './open-mocked-project';
import { resizeTo, syntheticTool } from './orchestration-real-fixtures';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { openTimeRange } from './schedule-time-range';

/**
 * HS2-KXKA7X: Triggers… through the real shell against a real server. The project orchestrates itself ("Self");
 * a template is checked in through the server, and a trigger is set up through the shipped Orchestration header,
 * saved as a dry run, given a manual delivery (the `fire` route), turned on through its review, paused and
 * resumed. A second manual delivery applies the template as the trigger, which waits for permission, so a third
 * is skipped as overlapping. Synthetic tickets only.
 */
// A click a toast or an overlay blocks fails fast instead of waiting out the test.
test.use({ actionTimeout: 15_000 });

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

async function checkInTemplate(server: Server) {
  await send(server, 'POST', `/checkouts/${server.checkoutId}/orchestration/templates/set`, {
    templates: [
      {
        name: 'Repair in Self',
        inputs: [
          { key: 'feature', label: 'Feature', kind: 'text', required: true },
          { key: 'project', label: 'Project', kind: 'target', default: TARGET },
        ],
        goal: { title: '{{feature}} in Self' },
        steps: [{ key: 'fix', target: '{{project}}', title: 'Repair {{feature}}' }],
      },
    ],
    actor: person,
  });
}

async function openProject(page: Page, server: Server) {
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  await page.routeWebSocket(/.*/, (route) => {
    void route.close();
  });
  // HS2-SEZK6F: the project's change sockets reach the real server; every other socket stays closed.
  await routeProjectChangeSocket(page, server, server.checkoutId);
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
}

// A waiting permission card keeps its own attention animation running; captures freeze animations instead of
// waiting them out.
const capture = async (page: Page, name: string) => {
  await page.screenshot({ path: test.info().outputPath(`triggers-impl-${name}.png`), animations: 'disabled' });
};

/**
 * Wide, medium, phone and wide again, light and dark. HS2-7PEADD: the return to 1440 after the phone width is
 * captured too (`<name>-1440-again-*`), once `wide` confirms the wide layout came back.
 */
async function captureSizes(
  page: Page,
  name: string,
  phone: () => Promise<void>,
  wide: () => Promise<void> = async () => {
    const dialog = dialogOf(page);
    // Back at full width the dialog shows its list beside the detail again, not the phone's drill-down.
    if (await dialog.isVisible()) await expect(dialog.getByRole('button', { name: 'New Trigger…' })).toBeVisible();
  },
) {
  for (const [width, height] of [
    [1440, 900],
    [1100, 800],
  ]) {
    await resizeTo(page, { width: defined(width), height: defined(height) });
    await capture(page, `${name}-${width}-light`);
    await page.emulateMedia({ colorScheme: 'dark' });
    await capture(page, `${name}-${width}-dark`);
    await page.emulateMedia({ colorScheme: 'light' });
  }
  await resizeTo(page, { width: 390, height: 844 });
  await phone();
  await capture(page, `${name}-390-light`);
  await page.emulateMedia({ colorScheme: 'dark' });
  await capture(page, `${name}-390-dark`);
  await page.emulateMedia({ colorScheme: 'light' });
  await resizeTo(page, { width: 1440, height: 900 });
  await wide();
  await capture(page, `${name}-1440-again-light`);
  await page.emulateMedia({ colorScheme: 'dark' });
  await capture(page, `${name}-1440-again-dark`);
  await page.emulateMedia({ colorScheme: 'light' });
}

/** A toast over the footer would take a click meant for Pause or Resume: wait until each one is gone. */
async function dismissToasts(page: Page) {
  await expect(page.locator('[data-app-toast]')).toHaveCount(0, { timeout: 30_000 });
}

/** On a phone, drill from the list into the trigger unless its detail is already pushed. */
async function drillIn(page: Page) {
  const row = dialogOf(page).locator('[data-trigger-id]');
  if (await row.isVisible()) await row.click();
}

const dialogOf = (page: Page) => page.locator('dialog[data-dialog-component="orchestration-trigger-dialog"]');

test('HS2-KXKA7X Triggers… sets up a dry run, records a delivery, turns it on, pauses, resumes and skips an overlap', async ({
  page,
}) => {
  test.setTimeout(360_000);
  const server = await realTicketServer({ seed: ({ env }) => syntheticTool(env.HOTSHEET_HOME!) });
  const base = `/checkouts/${server.checkoutId}/orchestration/triggers`;
  try {
    await orchestrateSelf(server);
    await checkInTemplate(server);
    await resizeTo(page, { width: 1440, height: 900 });
    await openProject(page, server);
    const toolbar = page.locator('[data-orchestration-toolbar="no_plan"]');
    await toolbar.getByRole('button', { name: 'Triggers…' }).click();
    const dialog = dialogOf(page);
    await expect(dialog).toBeVisible();
    await expect(dialog).toContainText('No Triggers Yet');

    // New Trigger…: nothing can be saved until it is named and runs something.
    await dialog.getByRole('button', { name: 'New Trigger…' }).click();
    await expect(dialog.getByRole('heading', { name: 'New Trigger' })).toBeVisible();
    const save = dialog.getByRole('button', { name: 'Save as Dry Run' });
    await expect(save).toBeDisabled();
    await dialog.getByLabel('Name', { exact: true }).fill('Nightly repair');
    await dialog.getByRole('combobox', { name: 'Template' }).click();
    await dialog.getByRole('option', { name: 'Repair in Self' }).click();
    await dialog.locator('[data-trigger-input="feature"]').getByLabel('Value').fill('Nightly');
    await expect(save).toBeEnabled();
    // The live review: what it changes and what asks.
    await expect(dialog.locator('[data-trigger-review]')).toContainText('Create Tickets in Self');
    await expect(dialog.locator('[data-trigger-review]')).toContainText('Asks through the permission prompt');
    await expect(dialog.locator('[data-trigger-review]')).toContainText('Launch (goal ticket) and Self tickets');
    await expect(dialog.locator('[data-trigger-review]')).toContainText('Push and Deploy');
    await captureSizes(page, 'setup', async () => {
      await expect(dialog.locator('[data-trigger-setup="new"]')).toBeVisible();
    });

    await save.click();
    await expect(dialog.getByRole('heading', { name: 'Nightly repair' })).toBeVisible();
    const row = dialog.locator('[data-trigger-id]');
    await expect(row.locator('[data-trigger-badge="dry_run"]')).toHaveText('Dry Run');
    await expect(dialog.locator('[data-trigger-banner="dry_run"]')).toContainText('0 events so far');
    const listed = await send(server, 'POST', `${base}/list`, { actor: person });
    const trigger = defined(
      (listed.triggers as Array<{ trigger_id: string; state: string; source: { kind: string } }>)[0],
    );
    expect(trigger).toMatchObject({ state: 'dry_run', source: { kind: 'schedule' } });

    // A manual delivery while it is a dry run records what would have run, and writes nothing.
    const fired = await send(server, 'POST', `${base}/fire`, {
      trigger_id: trigger.trigger_id,
      operation_id: 'manual-1',
      actor: person,
    });
    expect(fired.outcome).toBe('dry_run');
    const goalsBefore = (await server.request<Array<{ title: string }>>('/tickets')).length;
    await dialog.locator('[data-dialog-close]').first().click();
    await expect(dialog).toBeHidden();
    await toolbar.getByRole('button', { name: 'Triggers…' }).click();
    await expect(dialog.locator('[data-trigger-run="dry_run"]')).toContainText(
      'Run by hand · would open “Nightly in Self” with 1 step · would ask in Self',
    );
    await expect(dialog.locator('[data-trigger-banner="dry_run"]')).toContainText('1 event so far');
    await captureSizes(page, 'dry-run', async () => {
      await drillIn(page);
      await expect(dialog.getByRole('button', { name: 'Turn On…' })).toBeVisible();
    });

    // Turn On… asks for a confirmation, then records the review.
    await dismissToasts(page);
    await dialog.getByRole('button', { name: 'Turn On…' }).click();
    await page.getByRole('button', { name: 'Turn On', exact: true }).click();
    await expect(row.locator('[data-trigger-badge="on"]')).toHaveText('On');
    await expect(dialog.locator('[data-trigger-detail]')).toContainText('reviewed by you');
    await captureSizes(page, 'enabled', async () => {
      await drillIn(page);
      await expect(dialog.getByRole('button', { name: 'Pause' })).toBeVisible();
    });

    // Pause, then Resume back to On (its review still covers it).
    await dismissToasts(page);
    await dialog.getByRole('button', { name: 'Pause' }).click();
    await expect(row.locator('[data-trigger-badge="paused"]')).toHaveText('Paused');
    await dismissToasts(page);
    await dialog.getByRole('button', { name: 'Resume' }).click();
    await expect(row.locator('[data-trigger-badge="on"]')).toHaveText('On');
    const audit = await send(server, 'GET', `/checkouts/${server.checkoutId}/orchestration/audit`);
    const actions = (audit.entries as Array<{ action: string }>).map((entry) => entry.action);
    for (const action of ['trigger_set', 'trigger_on', 'trigger_pause', 'trigger_resume'])
      expect(actions).toContain(action);

    // On: a delivery applies the template as the trigger, which waits for a person's permission; the
    // next delivery while that run waits is skipped, not run twice.
    const applied = await send(server, 'POST', `${base}/fire`, {
      trigger_id: trigger.trigger_id,
      operation_id: 'manual-2',
      actor: person,
    });
    expect(applied).toMatchObject({ outcome: 'applied', reason: 'permission_required' });
    // A redelivery of the applied one is already handled.
    const again = await send(server, 'POST', `${base}/fire`, {
      trigger_id: trigger.trigger_id,
      operation_id: 'manual-2',
      actor: person,
    });
    expect(again.outcome).toBe('already_handled');
    const skipped = await send(server, 'POST', `${base}/fire`, {
      trigger_id: trigger.trigger_id,
      operation_id: 'manual-3',
      actor: person,
    });
    expect(skipped.outcome).toBe('skipped_overlap');
    expect((await server.request<Array<{ title: string }>>('/tickets')).length).toBe(goalsBefore);
    // The trigger's apply asks on the ordinary permission card; allowing it lets the server resume the apply
    // (HS2-AMJNER), which opens the goal the skipped delivery waits for.
    const card = page.locator('[data-component="permission-request-popup"]');
    await card.getByRole('button', { name: 'Allow Once' }).click();
    await expect(card).toBeHidden();
    await expect
      .poll(async () => (await server.request<Array<{ title: string }>>('/tickets')).length, { timeout: 30_000 })
      .toBe(goalsBefore + 1);
    // HS2-N2Z96Z: that goal starts the planner, which relabels Propose Plan and, once the planner waits in
    // its terminal, adds Show Planner, moving Triggers… left in the trailing group. How far the planner gets
    // differs by platform (the Linux runner never shows it waiting), so no planner state is a safe moment
    // to point at Triggers…: a pointer click can land on Use Template… as the toolbar shifts. Reopen it
    // from the keyboard, which activates the button itself wherever it sits.
    await dismissToasts(page);
    await dialog.locator('[data-dialog-close]').first().click();
    await expect(dialog).toBeHidden();
    await toolbar.getByRole('button', { name: 'Triggers…' }).press('Enter');
    await expect(dialog.locator('[data-trigger-run="skipped_overlap"]')).toBeVisible();
    await expect(dialog.locator('[data-trigger-overlap]')).toContainText(
      'Skipped 1 Run: The Last Run Is Still Working',
    );
    const goal = dialog.locator('[data-trigger-overlap]').getByRole('button', { name: /^Open / });
    await expect(goal).toBeVisible();
    await expect(dialog.locator('[data-trigger-run="already_handled"]')).toContainText('already handled');
    // The applied run shows the goal its resumed apply opened.
    await expect(dialog.locator('[data-trigger-run="applied"]')).toContainText('Ran · goal ');
    await captureSizes(page, 'overlap', async () => {
      await drillIn(page);
      await expect(dialog.locator('[data-trigger-run="skipped_overlap"]')).toBeVisible();
    });
    // Open <goal> opens the goal ticket of the run the skip waits for, and closes the dialog.
    await goal.click();
    await expect(dialog).toBeHidden();
  } finally {
    await server.stop(page);
  }
});

type Recurrence = Record<string, unknown>;
async function savedSchedule(server: Server) {
  const listed = await send(server, 'POST', `/checkouts/${server.checkoutId}/orchestration/triggers/list`, {
    actor: person,
  });
  const [trigger] = listed.triggers as Array<{
    trigger_id: string;
    source: { kind: string; schedule: { local_time: string; time_zone: string; recurrence: Recurrence } };
  }>;
  return defined(trigger).source.schedule;
}

/** Pick one option of a Kerf select (its listbox opens in the page's top layer); the select then shows it. */
async function pick(page: Page, select: Locator, option: string) {
  await select.click();
  await page.getByRole('option', { name: option, exact: true }).click();
  await expect(select).toContainText(option);
}

async function choose(page: Page, scope: Locator, label: string, option: string) {
  await pick(page, scope.getByRole('combobox', { name: label, exact: true }), option);
}

test('HS2-SEEMXR Triggers… schedules with every recurrence field the command schedule has, and Edit… reads them back', async ({
  page,
}) => {
  test.setTimeout(180_000);
  // HS2-Q8GEG2: dates in next year, so the real server never sees an end or a one-time date pass.
  const year = nextYear(),
    endsOn = isoDay(year, 3, 1),
    newYear = isoDay(year, 1, 1),
    onceOn = isoDay(year, 1, 15);
  const server = await realTicketServer({ seed: ({ env }) => syntheticTool(env.HOTSHEET_HOME!) });
  try {
    await orchestrateSelf(server);
    await resizeTo(page, { width: 1440, height: 900 });
    await openProject(page, server);
    const toolbar = page.locator('[data-orchestration-toolbar="no_plan"]');
    await toolbar.getByRole('button', { name: 'Triggers…' }).click();
    const dialog = dialogOf(page);
    await dialog.getByRole('button', { name: 'New Trigger…' }).click();
    await dialog.getByLabel('Name', { exact: true }).fill('Weekday start');
    await dialog.getByRole('radio', { name: 'Start orchestration' }).check();
    // Weekly on Monday, Wednesday and Friday, ending in March, skipping New Year's Day, at 06:30 UTC.
    await choose(page, dialog, 'Repeats', 'Weekly');
    // Weekday checkboxes: each toggles on its own, and every pick re-renders the setup with the whole set (HS2-22PBR7).
    const weekdays = dialog.getByRole('group', { name: 'Weekdays', exact: true });
    await weekdays.getByRole('checkbox', { name: 'Wednesday', exact: true }).click();
    await expect(weekdays.getByRole('checkbox', { name: 'Wednesday', exact: true })).toBeChecked();
    const friday = weekdays.getByRole('checkbox', { name: 'Friday', exact: true });
    await friday.focus();
    await page.keyboard.press('Space');
    await expect(friday).toBeChecked();
    await expect(friday).toBeFocused();
    await expect(weekdays.getByRole('checkbox', { name: 'Monday', exact: true })).toBeChecked();
    await openTimeRange(dialog);
    await dialog.getByLabel('Ends On', { exact: true }).fill(endsOn);
    await dialog.getByLabel('Exclude Dates', { exact: true }).fill(newYear);
    await dialog.getByLabel('Start Time', { exact: true }).fill('06:30');
    await choose(page, dialog, 'Time Zone', 'UTC');
    await captureSizes(page, 'schedule-setup', async () => {
      await expect(dialog.locator('[data-trigger-setup="new"]')).toBeVisible();
    });
    const save = dialog.getByRole('button', { name: 'Save as Dry Run' });
    await expect(save).toBeEnabled();
    await save.click();
    await expect(dialog.getByRole('heading', { name: 'Weekday start' })).toBeVisible();
    let schedule = await savedSchedule(server);
    expect(schedule).toMatchObject({ local_time: '06:30', time_zone: 'UTC' });
    expect(schedule.recurrence).toMatchObject({
      kind: 'weekly',
      every: 1,
      weekdays: [1, 3, 5],
      end_date: endsOn,
      exclude_dates: [newYear],
    });

    // Edit… reads every field back into the shared controls.
    await dialog.getByRole('button', { name: 'Edit…' }).click();
    await expect(dialog.getByRole('combobox', { name: 'Repeats', exact: true })).toContainText('Weekly');
    for (const [day, checked] of [
      ['Monday', true],
      ['Tuesday', false],
      ['Wednesday', true],
      ['Friday', true],
    ] as const)
      await expect(
        dialog.getByRole('group', { name: 'Weekdays', exact: true }).getByRole('checkbox', { name: day, exact: true }),
      ).toBeChecked({ checked });
    await openTimeRange(dialog);
    await expect(dialog.getByLabel('Ends On', { exact: true })).toHaveValue(endsOn);
    await expect(dialog.getByLabel('Exclude Dates', { exact: true })).toHaveValue(newYear);
    // One time, then saved: nothing of the weekly rule is carried over.
    await dialog.getByRole('radio', { name: 'One Time' }).check();
    await dialog.getByLabel('Date', { exact: true }).fill(onceOn);
    await dialog.getByRole('button', { name: 'Save Changes' }).click();
    await expect(dialog.getByRole('button', { name: 'Edit…' })).toBeVisible();
    schedule = await savedSchedule(server);
    expect(schedule.recurrence).toEqual({ kind: 'once', date: onceOn });

    // Edit again: monthly on the last day, which the command schedule offers too.
    await dialog.getByRole('button', { name: 'Edit…' }).click();
    await expect(dialog.getByRole('radio', { name: 'One Time' })).toBeChecked();
    await expect(dialog.getByLabel('Date', { exact: true })).toHaveValue(onceOn);
    await dialog.getByRole('radio', { name: 'Repeating' }).check();
    await choose(page, dialog, 'Repeats', 'Monthly');
    await choose(page, dialog, 'On', 'Last Day');
    await dialog.getByRole('button', { name: 'Save Changes' }).click();
    await expect(dialog.getByRole('button', { name: 'Edit…' })).toBeVisible();
    schedule = await savedSchedule(server);
    expect(schedule.recurrence).toMatchObject({ kind: 'monthly', on: { kind: 'last_day' } });
    await dialog.getByRole('button', { name: 'Edit…' }).click();
    await expect(dialog.getByRole('combobox', { name: 'On', exact: true })).toContainText('Last Day');
  } finally {
    await server.stop(page);
  }
});

test('HS2-40GPZK Triggers… gives fixed template inputs Use Template…’s typed controls, and Edit… reads them back', async ({
  page,
}) => {
  test.setTimeout(180_000);
  const server = await realTicketServer({ seed: ({ env }) => syntheticTool(env.HOTSHEET_HOME!) });
  try {
    await orchestrateSelf(server);
    await send(server, 'POST', `/checkouts/${server.checkoutId}/orchestration/templates/set`, {
      templates: [
        {
          name: 'Typed repair',
          inputs: [
            { key: 'feature', label: 'Feature', kind: 'text', required: true },
            { key: 'project', label: 'Project', kind: 'target', default: TARGET },
            { key: 'urgent', label: 'Urgent', kind: 'boolean' },
            { key: 'size', label: 'Size', kind: 'choice', choices: ['small', 'large'] },
            { key: 'attempts', label: 'Attempts', kind: 'number' },
          ],
          goal: { title: '{{feature}} in Self' },
          steps: [{ key: 'fix', target: '{{project}}', title: 'Repair {{feature}}' }],
        },
      ],
      actor: person,
    });
    await resizeTo(page, { width: 1440, height: 900 });
    await openProject(page, server);
    const toolbar = page.locator('[data-orchestration-toolbar="no_plan"]');
    await toolbar.getByRole('button', { name: 'Triggers…' }).click();
    const dialog = dialogOf(page);
    await dialog.getByRole('button', { name: 'New Trigger…' }).click();
    await dialog.getByLabel('Name', { exact: true }).fill('Typed repair');
    // HS2-CJYD5A: hold the reviews until a select is open. The last answered review (nothing runs yet) shows a
    // problem banner above the setup once a template is chosen; the held answer removes it, and the open list must
    // stay open while that lands.
    let release!: () => void;
    const held = new Promise<void>((resolve) => {
      release = resolve;
    });
    await page.route('**/orchestration/triggers/review', async (route) => {
      await held;
      await route.fallback();
    });
    await choose(page, dialog, 'Template', 'Typed repair');
    const input = (key: string) => dialog.locator(`[data-trigger-input="${key}"]`);
    // A project input offers the declared projects, after its template default.
    const project = input('project').getByRole('combobox', { name: 'Value' });
    // Open it (WebKit may take a click on the select just rendered by the template choice before it is ready).
    const firstChoice = page.getByRole('option', { name: 'Default: Self', exact: true });
    await expect(async () => {
      if (!(await firstChoice.isVisible())) await project.click();
      await expect(firstChoice).toBeVisible({ timeout: 2_000 });
    }).toPass({ timeout: 20_000 });
    const banner = dialog.locator('[data-trigger-setup] > :not(.kui-grid):not([hidden])');
    await expect(banner).toContainText(/Keeps? Save Disabled/);
    release();
    await expect(banner).toHaveCount(0);
    await expect(project).toHaveAttribute('aria-expanded', 'true');
    await page.getByRole('option', { name: 'Self', exact: true }).click();
    await expect(project).toContainText('Self');
    await page.unroute('**/orchestration/triggers/review');
    await input('feature').getByLabel('Value').fill('Nightly');
    // A boolean is a checkbox, a choice its choices, a number a number field.
    await input('urgent').getByRole('checkbox', { name: 'Value' }).check();
    await pick(page, input('size').getByRole('combobox', { name: 'Value' }), 'large');
    await input('attempts').getByLabel('Value').fill('3');
    await expect(input('attempts').getByLabel('Value')).toHaveAttribute('type', 'number');
    // Each capture shows the typed controls, wherever the setup scrolled to.
    const typed = async () => {
      await input('urgent').scrollIntoViewIfNeeded();
      await expect(input('urgent')).toBeInViewport();
    };
    await typed();
    await captureSizes(page, 'typed-inputs', typed, typed);
    await dialog.getByRole('button', { name: 'Save as Dry Run' }).click();
    await expect(dialog.getByRole('heading', { name: 'Typed repair' })).toBeVisible();
    const inputs = async () => {
      const listed = await send(server, 'POST', `/checkouts/${server.checkoutId}/orchestration/triggers/list`, {
        actor: person,
      });
      const [trigger] = listed.triggers as Array<{ action: { template?: { inputs?: Record<string, unknown> } } }>;
      return defined(trigger).action.template?.inputs;
    };
    expect(await inputs()).toEqual({ feature: 'Nightly', project: TARGET, urgent: true, size: 'large', attempts: 3 });

    // Edit… reads each typed value back into its control; back to the default and unchecked, then saved.
    await dialog.getByRole('button', { name: 'Edit…' }).click();
    await expect(input('urgent').getByRole('checkbox', { name: 'Value' })).toBeChecked();
    await expect(input('size').getByRole('combobox', { name: 'Value' })).toContainText('large');
    await expect(input('project').getByRole('combobox', { name: 'Value' })).toContainText('Self');
    await expect(input('attempts').getByLabel('Value')).toHaveValue('3');
    await pick(page, input('project').getByRole('combobox', { name: 'Value' }), 'Default: Self');
    await input('urgent').getByRole('checkbox', { name: 'Value' }).uncheck();
    await input('attempts').getByLabel('Value').fill('');
    await dialog.getByRole('button', { name: 'Save Changes' }).click();
    await expect(dialog.getByRole('button', { name: 'Edit…' })).toBeVisible();
    expect(await inputs()).toEqual({ feature: 'Nightly', urgent: false, size: 'large' });
  } finally {
    await server.stop(page);
  }
});

test('HS2-X3FZJE the overview inspector’s Triggers row counts triggers, names the next run and opens Triggers…', async ({
  page,
}) => {
  test.setTimeout(180_000);
  const server = await realTicketServer({ seed: ({ env }) => syntheticTool(env.HOTSHEET_HOME!) });
  try {
    await orchestrateSelf(server);
    await resizeTo(page, { width: 1440, height: 900 });
    await openProject(page, server);
    const overview = page.locator('[data-orchestration-overview]');
    // The Scheduler section's Triggers row (a term and its value).
    const row = overview.locator('[data-orchestration-section="Scheduler"]');
    await expect(row.getByRole('term').filter({ hasText: /^Triggers$/ })).toBeVisible();
    await expect(row).toContainText('None yet');
    // The row's Triggers… opens the dialog; a schedule saved there shows in the row once the dialog closes.
    await row.getByRole('button', { name: 'Triggers…' }).click();
    const dialog = dialogOf(page);
    await expect(dialog).toBeVisible();
    await dialog.getByRole('button', { name: 'New Trigger…' }).click();
    await dialog.getByLabel('Name', { exact: true }).fill('Morning start');
    await dialog.getByRole('radio', { name: 'Start orchestration' }).check();
    await dialog.getByRole('button', { name: 'Save as Dry Run' }).click();
    await expect(dialog.getByRole('heading', { name: 'Morning start' })).toBeVisible();
    await dialog.locator('[data-dialog-close]').first().click();
    await expect(dialog).toBeHidden();
    await expect(row).toContainText(/1 dry run · next .+, Morning start/);
    await dismissToasts(page);
    await row.scrollIntoViewIfNeeded();
    await captureSizes(
      page,
      'overview-row',
      async () => {
        // On a phone the inspector is not beside the view; the capture shows the view as a person sees it.
        await expect(page.locator('body')).toBeVisible();
      },
      async () => {
        await row.scrollIntoViewIfNeeded();
        await expect(row).toBeInViewport();
      },
    );
    // Paused: counted, with no next run.
    await row.getByRole('button', { name: 'Triggers…' }).click();
    await dismissToasts(page);
    await dialog.getByRole('button', { name: 'Pause' }).click();
    await expect(dialog.locator('[data-trigger-badge="paused"]')).toBeVisible();
    await dialog.locator('[data-dialog-close]').first().click();
    await expect(row).toContainText('1 paused');
    await expect(row).not.toContainText(' · next ');
  } finally {
    await server.stop(page);
  }
});
