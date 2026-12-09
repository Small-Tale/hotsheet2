import { expect, type Page, test } from '@playwright/test';

import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';
import { installTerminalFixture } from './terminal-feedback-fixture';
import { printThenEcho } from './terminal-fixture-command';

// HS2-EQTXTJ profiling harness: per-keystroke Event Timing (input delay + handlers + next paint) while
// typing into each text field of a realistically sized project. Opt-in: HOTSHEET_TYPING_PROFILE=1.
// HS2-458QGG adds the new ticket dialog, tag editor, a settings field and the terminal, plus a
// sub-frame probe: each keystroke's synchronous task (keydown through its input handlers and any
// render they trigger) and its keydown-to-next-frame time, since Event Timing reports only >= 16 ms.
test.skip(!process.env.HOTSHEET_TYPING_PROFILE, 'opt-in typing latency profile');

interface KeyTiming {
  name: string;
  duration: number;
  inputDelay: number;
  processing: number;
  presentation: number;
}

async function startRecording(page: Page) {
  await page.evaluate(() => {
    const probe = window as typeof window & { __keyTasks?: number[]; __keyFrames?: number[]; __keyProbe?: boolean };
    probe.__keyTasks = [];
    probe.__keyFrames = [];
    if (!probe.__keyProbe) {
      probe.__keyProbe = true;
      // A capture listener on window runs first; the 0 ms timeout queued from it runs once the
      // keystroke's task (keydown, keypress, beforeinput, input and every handler) has finished.
      window.addEventListener(
        'keydown',
        () => {
          const start = performance.now();
          setTimeout(() => {
            probe.__keyTasks?.push(performance.now() - start);
          }, 0);
          requestAnimationFrame(() => {
            setTimeout(() => {
              probe.__keyFrames?.push(performance.now() - start);
            }, 0);
          });
        },
        true,
      );
    }
    const state = window as typeof window & { __keyTimings?: KeyTiming[]; __keyObserver?: PerformanceObserver };
    state.__keyTimings = [];
    state.__keyObserver?.disconnect();
    state.__keyObserver = new PerformanceObserver((list) => {
      for (const entry of list.getEntries() as PerformanceEventTiming[]) {
        if (!['keydown', 'keypress', 'keyup', 'input', 'beforeinput'].includes(entry.name)) continue;
        state.__keyTimings!.push({
          name: entry.name,
          duration: entry.duration,
          inputDelay: entry.processingStart - entry.startTime,
          processing: entry.processingEnd - entry.processingStart,
          presentation: entry.startTime + entry.duration - entry.processingEnd,
        });
      }
    });
    state.__keyObserver.observe({ type: 'event', durationThreshold: 16, buffered: false } as PerformanceObserverInit);
  });
}

interface Recording {
  timings: KeyTiming[];
  tasks: number[];
  frames: number[];
  /** Per-keystroke main-thread split from Chromium's Performance metrics (script vs style vs layout). */
  /** Main-thread time after the last key: the deferred draft publish and whatever it renders. */
  settle?: number;
  split?: { task: number; script: number; style: number; styleCount: number; layout: number; layoutCount: number };
}

type Metrics = Record<string, number>;

/**
 * Chromium's cumulative renderer metrics (HS2-458QGG). The difference across a typing run, divided by
 * the keystrokes, separates app script work from style recalculation and layout, such as the
 * Workbench custom-property churn that HS2-T6KRJV traced to Kerf KF-DS79PK.
 */
const metricSessions = new WeakMap<Page, Promise<import('@playwright/test').CDPSession>>();
async function rendererMetrics(page: Page): Promise<Metrics> {
  let pending = metricSessions.get(page);
  if (!pending) {
    pending = page
      .context()
      .newCDPSession(page)
      .then(async (session) => {
        await session.send('Performance.enable');
        return session;
      });
    metricSessions.set(page, pending);
  }
  const { metrics } = await (await pending).send('Performance.getMetrics');
  return Object.fromEntries(metrics.map((metric) => [metric.name, metric.value]));
}

function metricSplit(before: Metrics, after: Metrics, keys: number): NonNullable<Recording['split']> {
  const delta = (name: string) => (after[name] ?? 0) - (before[name] ?? 0);
  return {
    task: (delta('TaskDuration') * 1000) / keys,
    script: (delta('ScriptDuration') * 1000) / keys,
    style: (delta('RecalcStyleDuration') * 1000) / keys,
    styleCount: delta('RecalcStyleCount') / keys,
    layout: (delta('LayoutDuration') * 1000) / keys,
    layoutCount: delta('LayoutCount') / keys,
  };
}

async function stopRecording(page: Page): Promise<Recording> {
  await page.waitForTimeout(500);
  return page.evaluate(() => {
    const state = window as typeof window & {
      __keyTimings?: KeyTiming[];
      __keyObserver?: PerformanceObserver;
      __keyTasks?: number[];
      __keyFrames?: number[];
    };
    state.__keyObserver?.disconnect();
    return { timings: state.__keyTimings ?? [], tasks: state.__keyTasks ?? [], frames: state.__keyFrames ?? [] };
  });
}

/**
 * With HOTSHEET_TYPING_CPU naming a label, record a CPU profile around that run and print the
 * functions with the most self time, to show what each keystroke triggers (HS2-458QGG).
 */
async function cpuProfile<T>(page: Page, label: string, run: () => Promise<T>): Promise<T> {
  const wanted = process.env.HOTSHEET_TYPING_CPU;
  if (!wanted || !label.includes(wanted)) return run();
  const session = await page.context().newCDPSession(page);
  await session.send('Profiler.enable');
  await session.send('Profiler.setSamplingInterval', { interval: 100 });
  await session.send('Profiler.start');
  const result = await run();
  const { profile } = await session.send('Profiler.stop');
  await session.detach();
  const self = new Map<string, number>(),
    deltas = profile.timeDeltas ?? [],
    byId = new Map(profile.nodes.map((node) => [node.id, node]));
  const parents = new Map<number, number>();
  for (const node of profile.nodes) for (const child of node.children ?? []) parents.set(child, node.id);
  const name = (id: number | undefined) => {
    const frame = id === undefined ? undefined : byId.get(id)?.callFrame;
    return frame
      ? `${frame.functionName || '(anonymous)'} ${frame.url.split('/').slice(-2).join('/')}:${frame.lineNumber + 1}`
      : '?';
  };
  (profile.samples ?? []).forEach((id, index) => {
    if (!byId.get(id)?.callFrame) return;
    // Native leaves (layout reads, DOM queries) are named with their script caller chain.
    let key = name(id);
    if (key.endsWith(' :0') || key.includes(' :1'))
      key = `${key} <- ${name(parents.get(id))} <- ${name(parents.get(parents.get(id) ?? -1))}`;
    self.set(key, (self.get(key) ?? 0) + (deltas[index] ?? 0) / 1000);
  });
  const top = [...self.entries()]
    .filter(([key]) => !key.startsWith('(idle)') && !key.startsWith('(program)'))
    .sort((left, right) => right[1] - left[1])
    .slice(0, 20);
  console.log(`${label} CPU self time (ms):\n${top.map(([key, ms]) => `  ${ms.toFixed(1)} ${key}`).join('\n')}`);
  return result;
}

const percentile = (values: number[], fraction: number) => {
  const sorted = [...values].sort((left, right) => left - right);
  return sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * fraction))] ?? 0;
};

function summarize(label: string, { timings, tasks, frames, split, settle }: Recording, keystrokes: number) {
  if (settle !== undefined) console.log(`${label} settle after the last key: ${settle.toFixed(1)} ms main-thread`);
  if (split)
    console.log(
      `${label} while typing, per key: main-thread tasks ${split.task.toFixed(2)} ms, script ${split.script.toFixed(2)} ms, style ${split.style.toFixed(2)} ms (${split.styleCount.toFixed(1)} recalcs), layout ${split.layout.toFixed(2)} ms (${split.layoutCount.toFixed(1)} layouts)`,
    );
  console.log(
    `${label} probe: task p50 ${percentile(tasks, 0.5).toFixed(1)} p90 ${percentile(tasks, 0.9).toFixed(1)} max ${percentile(tasks, 1).toFixed(1)} ms; next frame p50 ${percentile(frames, 0.5).toFixed(1)} p90 ${percentile(frames, 0.9).toFixed(1)} ms (${tasks.length} keys)`,
  );
  const keydowns = timings.filter((entry) => entry.name === 'keydown'),
    sorted = [...keydowns].sort((left, right) => left.duration - right.duration),
    pick = (fraction: number) =>
      sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * fraction))]?.duration ?? 0,
    average = (key: keyof KeyTiming) =>
      keydowns.length ? keydowns.reduce((sum, entry) => sum + (entry[key] as number), 0) / keydowns.length : 0;
  const inputs = timings.filter((entry) => entry.name === 'input'),
    inputAverage = (key: keyof KeyTiming) =>
      inputs.length ? inputs.reduce((sum, entry) => sum + (entry[key] as number), 0) / inputs.length : 0;
  console.log(
    `${label} input: ${inputs.length} over 16ms; avg duration ${inputAverage('duration').toFixed(1)} handlers ${inputAverage('processing').toFixed(1)} paint ${inputAverage('presentation').toFixed(1)}`,
  );
  console.log(
    `${label}: ${keydowns.length}/${keystrokes} keydowns over 16ms; p50 ${pick(0.5).toFixed(0)} p90 ${pick(0.9).toFixed(0)} max ${pick(1).toFixed(0)} ms; avg delay ${average('inputDelay').toFixed(1)} handlers ${average('processing').toFixed(1)} paint ${average('presentation').toFixed(1)}`,
  );
}

/**
 * A 400-ticket project on a real server, opened in the real app (HS2-EQTXTJ). Returns the created
 * tickets and a `type` that profiles typing one sentence into a field.
 */
async function openProfileProject(page: Page, server: Awaited<ReturnType<typeof realTicketServer>>) {
  const created: Array<{ id: string; slug: string }> = [];
  for (let start = 0; start < 400; start += 25)
    created.push(
      ...(await Promise.all(
        Array.from({ length: 25 }, (_, offset) =>
          server.request<{ id: string; slug: string }>('/tickets', 'POST', {
            title: `Profile ticket ${start + offset} with a realistic, moderately long title`,
            details: `Details for ticket ${start + offset}.\n\n- one\n- two\n\nSome **markdown** text.`,
            tags: ['profile', `group-${(start + offset) % 7}`],
          }),
        ),
      )),
    );
  // Each note links another ticket, so the profile can type into a stacked linked reader (HS2-WV0VPE).
  for (const ticket of created.slice(0, 40))
    await server.request(`/tickets/${ticket.id}`, 'PATCH', {
      note: `An existing note with some text. See ${created[(created.indexOf(ticket) + 1) % created.length].slug}.`,
    });
  const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  await page.routeWebSocket(/.*/, (route) => {
    void route.close();
  });
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({
      status: 201,
      json: { id: server.checkoutId, root: server.root, name: 'profile', stores: [server.store], apiPath },
    }),
  );
  await page.route(`**${apiPath}/**`, async (route) => {
    const incoming = new URL(route.request().url()),
      path = incoming.pathname.slice(apiPath.length);
    try {
      const response = await proxyFetch(route, {
        url: `${server.url}${path}${incoming.search}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      await route.fulfill({ response });
    } catch {
      await route.abort().catch(() => undefined);
    }
  });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/');
  await openMockedProject(page);
  const rows = page.locator('[data-action="select-ticket-row"]');
  await expect(rows.first()).toBeVisible({ timeout: 30_000 });
  await page.waitForTimeout(1500);
  const text = 'the quick brown fox jumps over the lazy dog';
  const type = async (label: string, field: ReturnType<Page['locator']>) => {
    await field.click();
    await page.waitForTimeout(300);
    await startRecording(page);
    const before = await rendererMetrics(page);
    await cpuProfile(page, label, () => page.keyboard.type(text, { delay: 60 }));
    // While typing only; the deferred sync after the last key is reported as the settle cost.
    const typed = await rendererMetrics(page);
    const recording = await stopRecording(page);
    recording.split = metricSplit(before, typed, text.length);
    recording.settle = metricSplit(typed, await rendererMetrics(page), 1).task;
    summarize(label, recording, text.length);
  };
  return { created, rows, type };
}

test('profiles per-keystroke latency in every editor of a 400-ticket project', async ({ page }) => {
  test.setTimeout(300_000);
  const server = await realTicketServer();
  try {
    const { rows, type } = await openProfileProject(page, server);

    // Search field.
    const toolbar = page.locator('[data-component="toolbar"][aria-label="Workspace Toolbar"]');
    await toolbar.getByRole('button', { name: 'Search tickets' }).click();
    await type('search', toolbar.getByRole('searchbox', { name: 'Search tickets' }));
    await page.keyboard.press('Escape');
    await toolbar
      .getByRole('button', { name: 'Clear search' })
      .click()
      .catch(() => undefined);
    await page.waitForTimeout(800);

    // The new ticket dialog's title and details (HS2-458QGG); Escape dismisses the draft.
    await page.locator('[data-component="quick-ticket-composer-launcher"]:visible').first().click();
    const composer = page.locator('[data-dialog-component="quick-ticket-composer"]');
    await type('new ticket title', composer.locator('input[name="new-ticket-title"]'));
    await type('new ticket details', composer.locator('textarea[name="new-ticket-details"]'));
    await page.keyboard.press('Escape');
    await expect(composer.locator('input[name="new-ticket-title"]')).toBeHidden();
    await page.waitForTimeout(800);

    // Select a ticket with notes and type into its title, details, and a new note.
    await rows.first().click();
    // The inspector's tag editor (HS2-458QGG).
    const tagTrigger = page.locator('#app-right-rail').getByRole('button', { name: 'Add tag' }),
      tagInput = page.getByRole('combobox', { name: 'Tag Name' });
    await page.waitForTimeout(800);
    await tagTrigger.first().click();
    if (
      await tagInput
        .waitFor({ state: 'visible', timeout: 5_000 })
        .then(() => true)
        .catch(() => false)
    )
      await type('tag', tagInput);
    else console.log('tag: the Add tag popover did not open; not measured');
    await page.keyboard.press('Escape');
    await page.waitForTimeout(800);
    const inspector = page.locator('#app-right-rail');
    await inspector.locator('[data-action="edit-ticket-title"]').first().dblclick();
    await expect(inspector.locator('[name="ticket-title"]').first()).toBeVisible();
    await type('title', inspector.locator('[name="ticket-title"]').first());
    await page.keyboard.press('Tab');
    await page.waitForTimeout(500);
    const details = inspector.locator('[data-action="edit-markdown"]').first();
    await details.click();
    const source = inspector.locator('[name="markdown-source"]').first();
    await expect(source).toBeVisible();
    await type('details', source);
    await source.evaluate((field) => {
      (field as HTMLTextAreaElement).blur();
    });
    await page.waitForTimeout(800);
    await inspector.getByRole('button', { name: 'Add Note', exact: true }).last().click();
    await type('new note', inspector.locator('[name="new-note-body"]').first());
    await page.keyboard.press('Escape');
    await page.waitForTimeout(800);

    // A stacked linked reader's details editor.
    await inspector.locator('[data-action="open-linked-ticket"]').first().click();
    const linked = page.getByRole('dialog', { name: /^Read and edit / }).last();
    await expect(linked).toBeVisible();
    await page.waitForTimeout(800);
    await linked
      .locator('[data-action="edit-markdown"]')
      .first()
      .click({ position: { x: 4, y: 4 } });
    const linkedSource = linked.locator('[name="markdown-source"]').first();
    await expect(linkedSource).toBeVisible();
    await type('linked details', linkedSource);
    await page.keyboard.press('Escape');
    await page.keyboard.press('Escape');
    await page.waitForTimeout(800);

    // A settings text field (HS2-458QGG): Notifications' Link Origin.
    await page.getByLabel('Settings View').click();
    await page
      .getByRole('navigation', { name: 'App Settings' })
      .getByRole('button', { name: 'Notifications', exact: true })
      .click();
    const linkOrigin = page.locator('[data-component="notification-settings"] input[name]').first();
    await expect(linkOrigin).toBeVisible();
    await type('settings field', linkOrigin);
  } finally {
    await server.stop(page);
  }
});

// HS2-VX4PW6: the remaining text fields whose input handler writes app state. A field whose dialog
// fails to open is reported as not measured rather than failing the opt-in profile.
test('profiles per-keystroke latency in the remaining dialog and settings fields', async ({ page }) => {
  test.setTimeout(300_000);
  const server = await realTicketServer();
  try {
    // A live terminal offers Prepare Terminal Text…
    await server.request('/terminals', 'POST', {
      id: 'profile',
      ...printThenEcho('PROFILE READY\\r\\n'),
      cwd: server.root,
    });
    const { created, rows, type } = await openProfileProject(page, server);
    // A completed ticket offers Not Working…; a status change gives a ticket an activity note.
    const completed = created[2];
    await server.request(`/tickets/${completed.id}`, 'PATCH', { status: 'completed' });
    await server.request(`/tickets/${created[0].id}`, 'PATCH', { status: 'started' });
    await page.waitForTimeout(1500);
    const measure = async (label: string, open: () => Promise<ReturnType<Page['locator']>>) => {
      try {
        const field = await open();
        await expect(field).toBeVisible({ timeout: 10_000 });
        await type(label, field);
      } catch (error) {
        console.log(`${label}: not measured (${String(error).split('\n')[0]})`);
      }
      await page.keyboard.press('Escape');
      await page.keyboard.press('Escape');
      await page.waitForTimeout(800);
    };
    const contextMenu = page.locator('[data-context-menu="ticket"]');
    const rowOf = (slug: string) => page.locator(`[data-action="select-ticket-row"][data-ticket-slug="${slug}"]`);

    await measure('group name', async () => {
      await rows.nth(5).click({ button: 'right' });
      await contextMenu.getByRole('menuitem', { name: 'Add to Group' }).hover();
      await contextMenu.getByRole('menuitem', { name: 'New Group…' }).click();
      return page.locator('[data-dialog-component="ticket-group-dialog"]').getByLabel('Group Name');
    });
    await measure('not working note', async () => {
      const row = (await rowOf(completed.slug).count()) ? rowOf(completed.slug) : rows.nth(2);
      await row.first().click({ button: 'right' });
      await contextMenu.getByRole('menuitem', { name: 'Not Working…' }).click();
      return page.locator('textarea[name="not-working-note"]').first();
    });
    await measure('saved view name', async () => {
      await page.locator('[data-action="add-view"]').first().click();
      return page.locator('[name="saved-view-name"]').first();
    });
    await measure('blocker search', async () => {
      await rows.first().click();
      await page.locator('#app-right-rail [data-action="open-blocker-dialog"]').first().click();
      return page.locator('[name="blocker-target-search"]').first();
    });
    await measure('note metadata summary', async () => {
      await rows.first().click();
      // The status change's activity note, the last note, has a timeline summary.
      // Sub-budget action cap (HS2-4DCFMG): a profile step whose control never appears is reported as not measured.
      await page
        .locator('#app-right-rail')
        .getByRole('button', { name: 'Note Actions' })
        .last()
        .click({ timeout: 5_000 });
      // Sub-budget action cap (HS2-4DCFMG): the menu item must follow its menu's open.
      await page.getByRole('menuitem', { name: 'Edit Timeline Summary' }).last().click({ timeout: 5_000 });
      return page.locator('[name="note-metadata-summary"]').first();
    });
    // The Prepare Terminal Text dialog over the ticket list; Discard closes it.
    await measure('terminal prepare text', async () => {
      const show = page.getByRole('button', { name: 'Show Terminal Drawer' });
      if (await show.isVisible()) await show.click();
      const drawer = page.locator('[data-component="terminal-drawer"]');
      // Sub-budget action cap (HS2-4DCFMG): a profile step whose control never appears is reported as not measured.
      await drawer.locator('[data-tab-kind="terminal"][data-terminal-id="profile"]').click({ timeout: 10_000 });
      await drawer.getByRole('button', { name: 'Prepare Terminal Text…' }).click({ timeout: 10_000 });
      return page.getByRole('dialog', { name: 'Prepare Terminal Text' }).getByRole('textbox');
    });
    // Sub-budget action cap (HS2-4DCFMG): a profile step whose control never appears is reported as not measured.
    await page
      .getByRole('dialog', { name: 'Prepare Terminal Text' })
      .getByRole('button', { name: 'Discard' })
      .click({ timeout: 5_000 })
      .catch(() => undefined);
    await measure('guidance repository', async () => {
      const hide = page.getByRole('button', { name: 'Hide Terminal Drawer' });
      if (await hide.isVisible()) await hide.click();
      // Sub-budget action cap (HS2-4DCFMG): a profile step whose control never appears is reported as not measured.
      await page.getByLabel('Settings View').click({ timeout: 10_000 });
      await page.getByRole('button', { name: 'Project guidance' }).click({ timeout: 10_000 });
      return page.locator('input[name="guidance-repository"]').first();
    });
  } finally {
    await server.stop(page);
  }
});

// HS2-458QGG: a keystroke in the terminal drawer should send input and paint, not render the app.
test('profiles per-keystroke latency in the terminal drawer', async ({ page }) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  await installTerminalFixture(page);
  await page.goto('/');
  await openMockedProject(page);
  await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
  // The drawer opens on its terminal tile; opening the tile gives an interactive, focused terminal.
  const tile = page.locator('[data-component="terminal-drawer"] .terminal-tile__preview').first();
  await expect(tile).toBeVisible({ timeout: 30_000 });
  await tile.click();
  const input = page.locator('[data-display-mode="interactive"]:not([inert]) .xterm-helper-textarea');
  await expect(input.first()).toBeAttached({ timeout: 30_000 });
  await input.first().focus();
  await expect(input.first()).toBeFocused();
  await page.waitForTimeout(800);
  const text = 'the quick brown fox jumps over the lazy dog';
  await startRecording(page);
  const mutations = await page.evaluate(() => {
    const app = document.getElementById('app') ?? document.body;
    const state = window as typeof window & {
      __appMutations?: number;
      __appMutationKinds?: Record<string, number>;
      __appMutationObserver?: MutationObserver;
    };
    state.__appMutations = 0;
    state.__appMutationKinds = {};
    state.__appMutationObserver = new MutationObserver((records) => {
      for (const record of records) {
        const element = record.target instanceof Element ? record.target : record.target.parentElement;
        if (element?.closest('.xterm')) continue;
        state.__appMutations! += 1;
        const kind = `${element?.getAttribute('data-component') ?? element?.tagName.toLowerCase() ?? '?'} ${record.type} ${record.attributeName ?? ''}`;
        state.__appMutationKinds![kind] = (state.__appMutationKinds![kind] ?? 0) + 1;
      }
    });
    state.__appMutationObserver.observe(app, { subtree: true, childList: true, attributes: true, characterData: true });
    return 0;
  });
  const before = await rendererMetrics(page);
  await cpuProfile(page, 'terminal', () => page.keyboard.type(text, { delay: 60 }));
  // While typing only; the deferred sync after the last key is reported as the settle cost.
  const typed = await rendererMetrics(page);
  const recording = await stopRecording(page);
  recording.split = metricSplit(before, typed, text.length);
  recording.settle = metricSplit(typed, await rendererMetrics(page), 1).task;
  summarize('terminal', recording, text.length);
  const outside = await page.evaluate(() => {
    const state = window as typeof window & {
      __appMutations?: number;
      __appMutationKinds?: Record<string, number>;
      __appMutationObserver?: MutationObserver;
    };
    state.__appMutationObserver?.disconnect();
    return { count: state.__appMutations ?? 0, kinds: state.__appMutationKinds ?? {} };
  });
  console.log(
    `terminal: ${outside.count - mutations} app mutations outside xterm while typing ${text.length} keys: ${JSON.stringify(outside.kinds)}`,
  );
});

// HS2-XQ3FZW: the workspace search's first keystroke (empty to non-empty) used to publish the query
// at once and render the whole app mid-typing. Each round clears the search, types a query that
// matches one ticket, and reports the first key apart from the rest, plus the time from the last key
// until the single matching row is drawn, so moving that render must not make results feel late.
test('profiles the workspace search first keystroke and result latency', async ({ page }) => {
  test.setTimeout(300_000);
  const server = await realTicketServer();
  try {
    const { rows } = await openProfileProject(page, server);
    const toolbar = page.locator('[data-component="toolbar"][aria-label="Workspace Toolbar"]');
    await toolbar.getByRole('button', { name: 'Search tickets' }).click();
    const field = toolbar.getByRole('searchbox', { name: 'Search tickets' });
    const query = 'realistic title 237';
    const first: number[] = [],
      firstFrame: number[] = [],
      rest: number[] = [],
      results: number[] = [];
    for (let round = 0; round < 6; round += 1) {
      await field.click();
      await page.keyboard.press('ControlOrMeta+A');
      await page.keyboard.press('Backspace');
      await expect(rows.nth(1)).toBeVisible({ timeout: 30_000 });
      await page.waitForTimeout(800);
      await startRecording(page);
      await page.evaluate(() => {
        const probe = window as typeof window & { __lastKeyAt?: number; __lastKeyProbe?: boolean };
        if (probe.__lastKeyProbe) return;
        probe.__lastKeyProbe = true;
        window.addEventListener(
          'keydown',
          () => {
            probe.__lastKeyAt = performance.now();
          },
          true,
        );
      });
      // HOTSHEET_TYPING_CPU=search-first profiles what the first key alone runs.
      await cpuProfile(page, `search-first round ${round}`, () => page.keyboard.type(query[0]));
      await page.waitForTimeout(60);
      await page.keyboard.type(query.slice(1), { delay: 60 });
      const settled = await page.waitForFunction(
        () => {
          const drawn = document.querySelectorAll('[data-action="select-ticket-row"]');
          if (drawn.length !== 1 || !drawn[0].textContent.includes('237')) return false;
          return performance.now() - ((window as typeof window & { __lastKeyAt?: number }).__lastKeyAt ?? 0);
        },
        undefined,
        { polling: 'raf', timeout: 30_000 },
      );
      const recording = await stopRecording(page);
      // The first round warms the search path; report the rest.
      if (round === 0) continue;
      first.push(recording.tasks[0] ?? 0);
      firstFrame.push(recording.frames[0] ?? 0);
      rest.push(...recording.tasks.slice(1));
      results.push(Number(await settled.jsonValue()));
    }
    const median = (values: number[]) => percentile(values, 0.5).toFixed(1);
    console.log(
      `search first key: task median ${median(first)} max ${percentile(first, 1).toFixed(1)} ms; next frame median ${median(firstFrame)} max ${percentile(firstFrame, 1).toFixed(1)} ms (${first.length} rounds)`,
    );
    console.log(
      `search later keys: task p50 ${median(rest)} p90 ${percentile(rest, 0.9).toFixed(1)} max ${percentile(rest, 1).toFixed(1)} ms (${rest.length} keys)`,
    );
    console.log(
      `search results drawn after the last key: median ${median(results)} max ${percentile(results, 1).toFixed(1)} ms`,
    );
  } finally {
    await server.stop(page);
  }
});
