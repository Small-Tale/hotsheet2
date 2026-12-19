import { expect, type Page, type Route, test } from '@playwright/test';

import { defined } from '../src/test-defined';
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
async function openProfileProject(
  page: Page,
  server: Awaited<ReturnType<typeof realTicketServer>>,
  intercept?: (route: Route, path: string, url: URL) => Promise<boolean>,
) {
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
      note: `An existing note with some text. See ${defined(created[(created.indexOf(ticket) + 1) % created.length]).slug}.`,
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
    if (intercept && (await intercept(route, path, incoming))) return;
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

async function seedProfileAttachments(
  server: Awaited<ReturnType<typeof realTicketServer>>,
  ticketId: string,
  count: number,
) {
  const pixel = Uint8Array.from(
    Buffer.from(
      'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
      'base64',
    ),
  );
  for (let index = 0; index < count; index += 1) {
    const batch = Math.floor(index / 10) + 1;
    const image = index % 5 === 0;
    const response = await fetch(`${server.url}/tickets/${ticketId}/attachments`, {
      method: 'POST',
      headers: {
        'X-Hotsheet-Secret': server.secret,
        'X-Hotsheet-Filename': `profile-attachment-${index + 1}.${image ? 'png' : 'txt'}`,
        'X-Hotsheet-Attachment-Batch': `profile-batch-${batch}`,
        'X-Hotsheet-Attachment-Batch-Label': `Profile batch ${batch}`,
        'Content-Type': image ? 'image/png' : 'text/plain',
      },
      body: image ? pixel : 'Synthetic attachment for the Chromium typing profile.',
      signal: AbortSignal.timeout(30_000),
    });
    expect(response.status, `upload attachment ${index + 1}`).toBe(201);
    await response.arrayBuffer();
  }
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
    const completed = defined(created[2]);
    await server.request(`/tickets/${completed.id}`, 'PATCH', { status: 'completed' });
    await server.request(`/tickets/${defined(created[0]).id}`, 'PATCH', { status: 'started' });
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

/**
 * A scripted Codex drive connection for the conversation composer profile (HS2-Q46GS8). `hs-fake-agent`
 * emulates terminal PTY output, not a drive provider, so this layers the drive routes and turn
 * events of `providers.spec.ts`'s mock project over the real 400-ticket server: the AI catalog and
 * settings, connection create and turns, and the `/ws/poll` long poll that carries `drive_updated`
 * and `turn_event` (the page's WebSockets are closed). Every other request still reaches the real
 * server, so the ticket list and inspector that the composer's renders include are real.
 */
function conversationDriveFixture(store: string) {
  type Connection = {
    id: string;
    tool: 'codex';
    project: string;
    role: 'main';
    busy: boolean;
    actions: Array<'send_turn' | 'interrupt'>;
    model: string;
    effort: string;
    session_id?: string;
    turn_id?: string;
    turn_started_at_ms?: number;
    last_event_at_ms?: number;
  };
  type DriveEvent = { cursor: number; kind: string; id: string; slug: string; turn?: Record<string, unknown> };
  let connections: Connection[] = [],
    cursor = 0,
    turns = 0,
    chunks = 0,
    streamKind: 'text' | 'activity' | 'tools' = 'text',
    streaming: { connection: Connection; turnId?: string } | undefined;
  const events: DriveEvent[] = [],
    waiters = new Set<() => void>();
  const push = (event: Omit<DriveEvent, 'cursor'>) => {
    cursor += 1;
    events.push({ cursor, ...event });
    for (const wake of [...waiters]) wake();
  };
  const updated = (connection: Connection) => {
    push({ kind: 'drive_updated', id: connection.id, slug: connection.tool });
  };
  const turn = (
    connection: Connection,
    event: Record<string, unknown>,
    turnId?: string,
    stamp: Record<string, unknown> = {},
  ) => {
    push({
      kind: 'turn_event',
      id: connection.id,
      slug: connection.tool,
      turn: { connection_id: connection.id, ...(turnId ? { turn_id: turnId } : {}), ...stamp, event },
    });
  };
  const replace = (connection: Connection) => {
    connections = connections.map((item) => (item.id === connection.id ? connection : item));
    return connection;
  };
  // A realistic reply: paragraphs, a list and a code block, so the transcript renders Markdown.
  const reply = (index: number) =>
    `Turn ${index}: I read the ticket list boundary and the event stream remains authoritative.\n\n` +
    'The composer keeps its own text while the app renders, and the draft catches up at a typing pause.\n\n' +
    '- the list renders 400 rows\n- the inspector shows the selected ticket\n- the drawer hosts this chat\n\n' +
    '```ts\nconst pending = new Set<CoalescedInput<unknown>>();\nflushDraftInputs();\n```\n\n' +
    'Next I would measure the per-key cost again and compare it with the frame budget.';
  const fulfill = (route: Route, json: unknown, status = 200) => route.fulfill({ status, json }).then(() => true);
  const finishStream = () => {
    if (!streaming) return;
    const idle = replace({ ...streaming.connection, busy: false });
    turn(idle, { type: 'done', reason: 'completed' }, streaming.turnId);
    updated(idle);
    streaming = undefined;
  };
  return {
    /**
     * HS2-ZJERE6: `activity` streams a tool-using turn, rotating output text, a native activity
     * (a changed progress line) and a usage update, as a provider reports while it works.
     */
    setStreamKind(kind: 'text' | 'activity' | 'tools') {
      streamKind = kind;
    },
    /** Stream one more chunk into the running turn, as a provider does while it answers. */
    streamChunk() {
      if (!streaming) return;
      chunks += 1;
      if (streamKind === 'tools') {
        // HS2-BWXC69: a server-stamped tool-using turn without usage, which a provider reports once
        // per turn: output and tool steps alternate, each naming the tool in flight.
        const now = Date.now();
        turn(
          streaming.connection,
          chunks % 2
            ? { type: 'native_activity', source: 'codex', payload: { summary: `Running tool step ${chunks}` } }
            : { type: 'output', content: ' and another streamed phrase', truncated: false },
          streaming.turnId,
          { at_ms: now, in_flight_tool: { name: ['Read', 'Bash', 'Grep'][chunks % 3], started_at_ms: now, count: 1 } },
        );
        return;
      }
      const step = streamKind === 'activity' ? chunks % 3 : 0;
      turn(
        streaming.connection,
        step === 1
          ? { type: 'native_activity', source: 'codex', payload: { summary: `Running tool step ${chunks}` } }
          : step === 2
            ? { type: 'usage', model: 'gpt-6-astra', tokens_in: 120, tokens_out: 40 }
            : { type: 'output', content: ' and another streamed phrase', truncated: false },
        streaming.turnId,
      );
    },
    finishStream,
    async handle(route: Route, path: string, url: URL): Promise<boolean> {
      const method = route.request().method();
      if (path === '/ai-tools' && method === 'GET')
        return fulfill(route, [
          {
            id: 'codex',
            display_name: 'Codex',
            models: [{ id: 'gpt-6-astra', label: 'GPT-6 Astra', effort_levels: ['low', 'medium', 'high'] }],
            default_model: 'gpt-6-astra',
            default_effort: 'medium',
            actions: ['change_model', 'change_effort'],
          },
        ]);
      if (path === '/ai-settings') return fulfill(route, { tool: 'codex', model: 'gpt-6-astra', effort: 'medium' });
      if (path === '/connections' && method === 'GET') return fulfill(route, connections);
      if ((path === '/drive/sessions' || path === '/permissions') && method === 'GET') return fulfill(route, []);
      if (path === '/drive/connections' && method === 'POST') {
        const body = route.request().postDataJSON() as { connection_id?: string };
        const created: Connection = {
          id: body.connection_id ?? `profile-chat-${connections.length + 1}`,
          tool: 'codex',
          project: store,
          role: 'main',
          busy: false,
          actions: ['send_turn', 'interrupt'],
          model: 'gpt-6-astra',
          effort: 'medium',
        };
        connections = [...connections.filter((item) => item.id !== created.id), created];
        updated(created);
        return fulfill(route, created, 201);
      }
      const turnPath = /^\/drive\/connections\/([^/]+)\/turns$/u.exec(path);
      if (turnPath && method === 'POST') {
        const id = decodeURIComponent(defined(turnPath[1])),
          body = route.request().postDataJSON() as { content?: string; turn_id?: string },
          current = connections.find((item) => item.id === id);
        if (!current) return fulfill(route, { error: `no connection ${id}` }, 404);
        const running = replace({ ...current, busy: true });
        updated(running);
        if (body.content?.startsWith('Stall')) {
          // HS2-2F5K7F: a turn already silent past the stuck bound, so the chat shows its stuck banner at
          // once. Left running without output; the test finishes it like a stream.
          const silentSince = Date.now() - 200_000,
            stalled = replace({
              ...running,
              turn_id: body.turn_id,
              turn_started_at_ms: silentSince,
              last_event_at_ms: silentSince,
            });
          updated(stalled);
          streaming = { connection: stalled, turnId: body.turn_id };
          return fulfill(route, stalled, 202);
        }
        if (body.content?.startsWith('Stream')) {
          // Left running: the test streams chunks while it types, then finishes the turn.
          streaming = { connection: running, turnId: body.turn_id };
          turn(running, { type: 'output', content: 'Streaming the answer', truncated: false }, body.turn_id);
          return fulfill(route, running, 202);
        }
        turns += 1;
        turn(running, { type: 'output', content: reply(turns), truncated: false }, body.turn_id);
        const idle = replace({ ...running, busy: false, session_id: `profile-thread-${id}` });
        turn(idle, { type: 'done', reason: 'completed' }, body.turn_id);
        updated(idle);
        return fulfill(route, idle, 202);
      }
      if (/^\/drive\/connections\/[^/]+\/interrupt$/u.test(path) && method === 'POST') {
        await route.fulfill({ status: 202, json: streaming?.connection ?? {} });
        finishStream();
        return true;
      }
      if (path === '/ws/poll' && method === 'GET') {
        const rawSince = url.searchParams.get('since');
        if (rawSince === null) return fulfill(route, { cursor, events: [], overflow: false });
        const since = Number(rawSince),
          respond = () => {
            const ready = events.filter((event) => event.cursor > since);
            return { cursor: ready.length ? cursor : since, events: ready, overflow: false };
          };
        const timeoutMs = Math.min(Number(url.searchParams.get('timeout_ms') ?? 25_000), 25_000);
        if (respond().events.length || !(timeoutMs > 0)) return fulfill(route, respond());
        // Held until an event arrives or the client's timeout runs out, like the server (HS2-6H4M85).
        await new Promise<void>((resolve) => {
          const wake = () => {
            clearTimeout(timer);
            waiters.delete(wake);
            resolve();
          };
          const timer = setTimeout(wake, timeoutMs);
          waiters.add(wake);
        });
        await route.fulfill({ json: respond() }).catch(() => undefined);
        return true;
      }
      return false;
    },
    /** Release held polls so the page can close. */
    close() {
      for (const wake of [...waiters]) wake();
    },
  };
}

// HS2-Q46GS8: the AI conversation composer, in the drawer chat and the sidebar dialog chat, each over a
// transcript of 20 answered turns. A chat's composer is disabled while its own turn runs, so the
// streaming case types into the dialog chat while the drawer chat, still mounted behind it
// (HS2-YNCQ36), streams an answer chunk by chunk.
test('profiles per-keystroke latency in the AI conversation composer', async ({ page }) => {
  test.setTimeout(420_000);
  const server = await realTicketServer(),
    drive = conversationDriveFixture(server.store);
  let streamTimer: ReturnType<typeof setInterval> | undefined;
  try {
    const { type } = await openProfileProject(page, server, (route, path, url) => drive.handle(route, path, url));
    const seed = async (conversation: ReturnType<Page['locator']>, composer: ReturnType<Page['locator']>) => {
      const messages = conversation.locator('[data-message-id]');
      for (let index = 1; index <= 20; index += 1) {
        await composer.fill(`Question ${index}: how does the composer keep up with the transcript?`);
        await composer.press('Enter');
        await expect(messages).toHaveCount(index * 2, { timeout: 15_000 });
      }
      await page.waitForTimeout(800);
    };

    // The drawer chat: New Drawer Item › AI Chat.
    await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
    await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
    const drawer = page.locator('[data-component="terminal-drawer"]');
    await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
    await drawer.locator('[data-terminal-drawer-create]').getByText('AI Chat').click();
    const embedded = drawer.locator('[data-component="ai-conversation"][data-presentation="embedded"]'),
      embeddedComposer = embedded.getByRole('textbox', { name: 'Message Codex' });
    await expect(embeddedComposer).toBeVisible({ timeout: 15_000 });
    await seed(embedded, embeddedComposer);
    await type('drawer chat composer', embeddedComposer);
    await embeddedComposer.fill('');

    // The dialog chat: the project sidebar's Open Codex Conversation.
    const openDialog = page.getByRole('button', { name: /^Open Codex Conversation/u }).first();
    await openDialog.click();
    const dialog = page.locator('[data-dialog-component="ai-conversation"]'),
      dialogComposer = dialog.getByRole('textbox', { name: 'Message Codex' });
    await expect(dialogComposer).toBeVisible({ timeout: 15_000 });
    await seed(dialog, dialogComposer);
    await type('dialog chat composer', dialogComposer);
    await dialogComposer.fill('');
    await page.keyboard.press('Escape');
    await expect(dialogComposer).toBeHidden();

    // Start the drawer chat's long answer, then type in the dialog chat while it streams.
    await embeddedComposer.fill('Stream a long answer');
    await embeddedComposer.press('Enter');
    await expect(embedded.getByText('Streaming the answer')).toBeVisible();
    await openDialog.click();
    await expect(dialogComposer).toBeVisible({ timeout: 15_000 });
    await page.waitForTimeout(800);
    await type('dialog chat composer, drawer chat turn running', dialogComposer);
    await dialogComposer.fill('');
    await page.waitForTimeout(500);
    // A chunk every 100 ms into the drawer chat while the sentence is typed; `finally` clears it.
    streamTimer = setInterval(() => {
      drive.streamChunk();
    }, 100);
    await type('dialog chat composer, drawer chat streaming', dialogComposer);
    clearInterval(streamTimer);
    streamTimer = undefined;
    drive.finishStream();

    // HS2-2F5K7F: type in the dialog chat while the drawer chat's turn may be stuck. Its banner's text
    // is whole-unit, so the turn clock does not render the app each second.
    await expect(dialog.locator('.ai-conversation__turn-progress')).toHaveCount(0);
    await page.keyboard.press('Escape');
    await expect(dialogComposer).toBeHidden();
    await expect(embeddedComposer).toBeEnabled({ timeout: 15_000 });
    await embeddedComposer.fill('Stall without output');
    await embeddedComposer.press('Enter');
    await expect(embedded.locator('.ai-conversation__turn-progress')).toHaveAttribute('data-state', 'stuck', {
      timeout: 15_000,
    });
    await openDialog.click();
    await expect(dialogComposer).toBeVisible({ timeout: 15_000 });
    await page.waitForTimeout(800);
    await type('dialog chat composer, drawer chat turn stuck', dialogComposer);
    await dialogComposer.fill('');
    drive.finishStream();
  } finally {
    if (streamTimer) clearInterval(streamTimer);
    drive.close();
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
      await cpuProfile(page, `search-first round ${round}`, () => page.keyboard.type(defined(query[0])));
      await page.waitForTimeout(60);
      await page.keyboard.type(query.slice(1), { delay: 60 });
      const settled = await page.waitForFunction(
        () => {
          const drawn = document.querySelectorAll('[data-action="select-ticket-row"]');
          if (drawn.length !== 1 || !drawn[0]!.textContent.includes('237')) return false;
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

/**
 * HS2-ZJERE6: the owner of each sampled CPU millisecond. A leaf frame in Kerf is named by the Kerf
 * phase on its stack (morph, `each()` reconcile, mount render, signals); a leaf in app source is app
 * work; a native leaf (DOM write, layout read) belongs to its nearest script caller.
 */
interface ProfileNode {
  id: number;
  callFrame: { functionName: string; url: string };
  children?: number[];
}
/**
 * Vite's prebundled dependency chunks mix packages; esbuild marks each module with a
 * `// node_modules/<package>/...` comment, so a frame's line names its package.
 */
async function chunkPackages(page: Page, profile: { nodes: ProfileNode[] }) {
  const owners = new Map<string, string[]>();
  for (const url of new Set(profile.nodes.map((node) => node.callFrame.url)))
    if (url.includes('/.vite/deps/') || url.includes('/deps/chunk-')) {
      const source = await page.request
        .get(url)
        .then((response) => response.text())
        .catch(() => '');
      let current = '';
      owners.set(
        url,
        source.split('\n').map((line) => {
          const marker = /^\/\/ node_modules\/((?:@[^/]+\/)?[^/]+)/u.exec(line);
          if (marker?.[1]) current = marker[1];
          return current;
        }),
      );
    }
  return (url: string, line: number) => owners.get(url)?.[line] ?? '';
}

function attributeProfile(
  profile: {
    nodes: Array<ProfileNode & { callFrame: { lineNumber?: number } }>;
    samples?: number[];
    timeDeltas?: number[];
  },
  packageAt: (url: string, line: number) => string = () => '',
) {
  const byId = new Map(profile.nodes.map((node) => [node.id, node]));
  const parents = new Map<number, number>();
  for (const node of profile.nodes) for (const child of node.children ?? []) parents.set(child, node.id);
  const lineOf = new Map<string, number>();
  for (const node of profile.nodes)
    lineOf.set(`${node.callFrame.url}#${node.callFrame.functionName}`, node.callFrame.lineNumber ?? 0);
  const owner = (url: string, functionName = '') => {
    if (/kerfjs|@kerfjs/u.test(url)) return 'kerf';
    if (/\/src\//u.test(url)) return 'app';
    if (!url) return '';
    return /kerfjs/u.test(packageAt(url, lineOf.get(`${url}#${functionName}`) ?? 0)) ? 'kerf' : 'library';
  };
  const kerfPhase = (stack: Array<{ functionName: string; url: string }>) => {
    const names = stack
      .filter((frame) => owner(frame.url, frame.functionName) === 'kerf')
      .map((frame) => frame.functionName);
    if (names.some((name) => name.startsWith('morph'))) return 'kerf morph';
    if (names.some((name) => /reconcile|^each|renderRow|deriveListRenderState/u.test(name)))
      return 'kerf each() reconcile';
    if (names.some((name) => /runSubsequentRender|runFirstRender|^mount|renderStaticPhase/u.test(name)))
      return 'kerf mount render (own code)';
    return 'kerf signals/other';
  };
  const buckets = new Map<string, number>(),
    appFunctions = new Map<string, number>(),
    inclusive = new Map<string, number>();
  const deltas = profile.timeDeltas ?? [];
  (profile.samples ?? []).forEach((id, index) => {
    const ms = (deltas[index] ?? 0) / 1000;
    const leaf = byId.get(id)?.callFrame;
    if (!leaf || leaf.functionName === '(idle)' || leaf.functionName === '(program)') return;
    if (leaf.functionName === '(garbage collector)') {
      buckets.set('garbage collection', (buckets.get('garbage collection') ?? 0) + ms);
      return;
    }
    const stack: Array<{ functionName: string; url: string }> = [];
    for (let cursor: number | undefined = id; cursor !== undefined; cursor = parents.get(cursor)) {
      const frame = byId.get(cursor)?.callFrame;
      if (frame) stack.push({ functionName: frame.functionName, url: frame.url });
    }
    const scripted = stack.find((frame) => frame.url);
    const who = scripted ? owner(scripted.url, scripted.functionName) : '';
    // Under a Kerf render, an app view function is template work that the render asked for.
    const underRender = stack.some(
      (frame) =>
        owner(frame.url, frame.functionName) === 'kerf' &&
        /runSubsequentRender|runFirstRender/u.test(frame.functionName),
    );
    const bucket =
      who === 'kerf'
        ? kerfPhase(stack)
        : who === 'app'
          ? underRender
            ? 'app view functions (inside kerf render)'
            : 'app handlers/state'
          : who === 'library'
            ? 'other libraries'
            : 'native/unattributed';
    buckets.set(bucket, (buckets.get(bucket) ?? 0) + ms);
    if (who === 'app' && scripted) {
      const key = `${scripted.functionName || '(anonymous)'} ${scripted.url.split('/src/')[1] ?? scripted.url}`;
      appFunctions.set(key, (appFunctions.get(key) ?? 0) + ms);
    }
    const seen = new Set<string>();
    for (const frame of stack) {
      if (!frame.url) continue;
      const key = `${frame.functionName || '(anonymous)'} ${frame.url.split('/src/')[1] ?? frame.url.split('/').slice(-1).join('')}`;
      if (seen.has(key)) continue;
      seen.add(key);
      inclusive.set(key, (inclusive.get(key) ?? 0) + ms);
    }
  });
  const top = (map: Map<string, number>, count: number) =>
    [...map.entries()].sort((left, right) => right[1] - left[1]).slice(0, count);
  const notes = [...inclusive].find(([key]) => key.startsWith('LoadedTicketNotes components/ticket-notes.tsx'));
  const attachments = [...inclusive].find(([key]) =>
    key.startsWith('TicketAttachments components/ticket-attachments.tsx'),
  );
  return {
    buckets: top(buckets, 20),
    appFunctions: top(appFunctions, 15),
    inclusive: top(inclusive, 30),
    attachmentsMs: attachments?.[1] ?? 0,
    notesMs: notes?.[1] ?? 0,
  };
}

interface LongFrame {
  duration: number;
  blocking: number;
  styleAndLayout: number;
  scripts: Array<{ invoker: string; source: string; duration: number; forced: number }>;
}

// HS2-ZJERE6: type into the ticket details editor and the search field while the drawer chat's turn
// streams a chunk every HOTSHEET_TYPING_CHUNK_MS (default 50 ms), with Event Timing, Long Animation
// Frames and an attributed CPU profile. HOTSHEET_TYPING_TRACE_DIR names a directory for Chromium
// Performance traces of the synthetic project; HOTSHEET_TYPING_ONLY picks runs by label;
// HOTSHEET_TYPING_EXCHANGES (default 10) sets how many exchanges the transcript holds first.
// HOTSHEET_TYPING_ATTACHMENTS selects the attachment panel and sets its synthetic attachment count.
// HOTSHEET_TYPING_NOTES sets the visible synthetic note count on the inspected ticket (HS2-0BGD46).
test('profiles typing in ticket editors while an AI turn streams', async ({ page, browser }) => {
  test.setTimeout(600_000);
  const attachmentInput = process.env.HOTSHEET_TYPING_ATTACHMENTS;
  const attachmentCount = attachmentInput === undefined ? undefined : Number(attachmentInput);
  if (
    attachmentCount !== undefined &&
    (!Number.isInteger(attachmentCount) || attachmentCount < 0 || attachmentCount > 100)
  )
    throw new Error('HOTSHEET_TYPING_ATTACHMENTS must be an integer from 0 to 100.');
  const noteInput = process.env.HOTSHEET_TYPING_NOTES;
  const noteCount = noteInput === undefined ? undefined : Number(noteInput);
  if (noteCount !== undefined && (!Number.isInteger(noteCount) || noteCount < 1 || noteCount > 100))
    throw new Error('HOTSHEET_TYPING_NOTES must be an integer from 1 to 100.');
  if (noteCount !== undefined && attachmentCount !== undefined)
    throw new Error('Select either the note fixture or the attachment fixture for one profile.');
  const server = await realTicketServer(),
    drive = conversationDriveFixture(server.store);
  let streamTimer: ReturnType<typeof setInterval> | undefined;
  const chunkMs = Number(process.env.HOTSHEET_TYPING_CHUNK_MS ?? 50);
  try {
    const { created, rows } = await openProfileProject(page, server, (route, path, url) =>
      drive.handle(route, path, url),
    );
    await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
    await expect(page.locator('.app-shell')).toHaveAttribute('data-terminal-drawer-transitioning', 'false');
    const drawer = page.locator('[data-component="terminal-drawer"]');
    await drawer.getByRole('button', { name: 'New Drawer Item' }).click();
    await drawer.locator('[data-terminal-drawer-create]').getByText('AI Chat').click();
    const embedded = drawer.locator('[data-component="ai-conversation"][data-presentation="embedded"]'),
      composer = embedded.getByRole('textbox', { name: 'Message Codex' });
    await expect(composer).toBeVisible({ timeout: 15_000 });
    const messages = embedded.locator('[data-message-id]');
    // HOTSHEET_TYPING_EXCHANGES sets the transcript length before typing (HS2-7PRNC5), so the
    // per-pass transcript cost can be compared at different sizes.
    const exchanges = Number(process.env.HOTSHEET_TYPING_EXCHANGES ?? 10);
    for (let index = 1; index <= exchanges; index += 1) {
      await composer.fill(`Question ${index}: how does the composer keep up with the transcript?`);
      await composer.press('Enter');
      await expect(messages).toHaveCount(index * 2, { timeout: 15_000 });
    }
    const inspector = page.locator('#app-right-rail');
    const attachmentsTab = inspector.getByRole('tab', { name: /Attachments/u });
    const attachmentsPanel = inspector.locator('[data-component="ticket-attachments"]');
    const selectedRow = rows.first();
    if (attachmentCount !== undefined) {
      const slug = await selectedRow.getAttribute('data-ticket-slug');
      const ticket = created.find((candidate) => candidate.slug === slug);
      if (!ticket) throw new Error('The profile row must belong to the synthetic project.');
      await seedProfileAttachments(server, ticket.id, attachmentCount);
      await page.locator(`[data-action="select-ticket-row"][data-ticket-slug="${ticket.slug}"]`).click();
      await attachmentsTab.click();
      await expect(attachmentsPanel).toBeVisible();
      await expect(attachmentsPanel.locator('[data-attachment-id]')).toHaveCount(attachmentCount);
    } else if (noteCount !== undefined) {
      const ticket = defined(created[0]);
      // openProfileProject places one linked note on this ticket before these additional notes.
      for (let index = 1; index < noteCount; index += 1)
        await server.request(`/tickets/${ticket.id}`, 'PATCH', {
          note: `Synthetic note ${index} with **markdown**, a list, and a link to ${defined(created[1]).slug}.\n\n- first point\n- second point`,
        });
      await page.locator(`[data-action="select-ticket-row"][data-ticket-slug="${ticket.slug}"]`).click();
      await expect(inspector.locator('.ticket-notes__list [data-component="note-card"]')).toHaveCount(noteCount);
    } else {
      await selectedRow.click();
    }
    await page.waitForTimeout(800);
    const text = 'the quick brown fox jumps over the lazy dog and keeps typing';
    // HOTSHEET_TYPING_THROTTLE=4 slows the renderer's CPU 4x to approximate a slower machine.
    const throttle = Number(process.env.HOTSHEET_TYPING_THROTTLE ?? 1);
    if (throttle > 1)
      await (await page.context().newCDPSession(page)).send('Emulation.setCPUThrottlingRate', { rate: throttle });

    const installLoaf = () =>
      page.evaluate(() => {
        type Script = {
          invoker: string;
          sourceURL: string;
          sourceFunctionName: string;
          duration: number;
          forcedStyleAndLayoutDuration: number;
        };
        type Frame = PerformanceEntry & { blockingDuration: number; styleAndLayoutStart: number; scripts: Script[] };
        const state = window as typeof window & {
          __loaf?: Array<Record<string, unknown>>;
          __loafObserver?: PerformanceObserver;
        };
        state.__loaf = [];
        state.__loafObserver?.disconnect();
        state.__loafObserver = new PerformanceObserver((list) => {
          for (const entry of list.getEntries() as Frame[])
            state.__loaf!.push({
              duration: entry.duration,
              blocking: entry.blockingDuration,
              styleAndLayout: entry.startTime + entry.duration - entry.styleAndLayoutStart,
              scripts: entry.scripts.map((script) => ({
                invoker: script.invoker,
                source: `${script.sourceFunctionName} ${script.sourceURL.split('/').slice(-2).join('/')}`,
                duration: script.duration,
                forced: script.forcedStyleAndLayoutDuration,
              })),
            });
        });
        state.__loafObserver.observe({ type: 'long-animation-frame', buffered: false });
      });
    const readLoaf = () =>
      page.evaluate(() => {
        const state = window as typeof window & { __loaf?: unknown[]; __loafObserver?: PerformanceObserver };
        state.__loafObserver?.disconnect();
        return (state.__loaf ?? []) as LongFrame[];
      });

    const measure = async (label: string, field: ReturnType<Page['locator']>, streaming: boolean) => {
      await field.click();
      await page.waitForTimeout(300);
      if (streaming) {
        streamTimer = setInterval(() => {
          drive.streamChunk();
        }, chunkMs);
        await page.waitForTimeout(500);
      }
      await startRecording(page);
      await installLoaf();
      const session = await page.context().newCDPSession(page);
      await session.send('Profiler.enable');
      await session.send('Profiler.setSamplingInterval', { interval: 200 });
      const traceDir = process.env.HOTSHEET_TYPING_TRACE_DIR;
      if (traceDir)
        await browser.startTracing(page, {
          path: `${traceDir}/${label.replace(/[^a-z0-9]+/giu, '-')}.json`,
          categories: ['devtools.timeline', 'disabled-by-default-devtools.timeline', 'v8.execute', 'blink.user_timing'],
        });
      await session.send('Profiler.start');
      const before = await rendererMetrics(page);
      await page.keyboard.type(text, { delay: 60 });
      const typed = await rendererMetrics(page);
      const { profile } = await session.send('Profiler.stop');
      if (traceDir) await browser.stopTracing();
      await session.detach();
      if (streamTimer) clearInterval(streamTimer);
      streamTimer = undefined;
      const recording = await stopRecording(page);
      const loaf = await readLoaf();
      recording.split = metricSplit(before, typed, text.length);
      summarize(label, recording, text.length);
      // The probe's keydown-to-next-frame covers every key, including those under Event Timing's 16 ms.
      console.log(
        `${label} keydown-to-next-frame (${recording.frames.length} keys): p50 ${percentile(recording.frames, 0.5).toFixed(1)} p95 ${percentile(recording.frames, 0.95).toFixed(1)} max ${percentile(recording.frames, 1).toFixed(1)} ms`,
      );
      const long = loaf.filter((frame) => frame.duration >= 50).sort((left, right) => right.duration - left.duration);
      console.log(
        `${label} long animation frames >=50ms: ${long.length}, total ${long.reduce((sum, frame) => sum + frame.duration, 0).toFixed(0)} ms, blocking ${long.reduce((sum, frame) => sum + frame.blocking, 0).toFixed(0)} ms`,
      );
      const invokers = new Map<string, { count: number; ms: number }>();
      for (const frame of long)
        for (const script of frame.scripts) {
          const key = `${script.invoker} -> ${script.source}`;
          const entry = invokers.get(key) ?? { count: 0, ms: 0 };
          entry.count += 1;
          entry.ms += script.duration;
          invokers.set(key, entry);
        }
      console.log(
        `${label} long-frame scripts by invoker:\n${[...invokers.entries()]
          .sort((left, right) => right[1].ms - left[1].ms)
          .slice(0, 10)
          .map(([key, value]) => `  ${value.ms.toFixed(0)} ms x${value.count} ${key}`)
          .join('\n')}`,
      );
      for (const frame of long.slice(0, 3))
        console.log(
          `${label} top frame ${frame.duration.toFixed(0)} ms (style+layout ${frame.styleAndLayout.toFixed(0)}): ${frame.scripts
            .map((script) => `${script.invoker} ${script.duration.toFixed(0)}ms forced ${script.forced.toFixed(0)}`)
            .join('; ')}`,
        );
      const attributed = attributeProfile(profile, await chunkPackages(page, profile));
      console.log(
        `${label} CPU by owner (ms):\n${attributed.buckets.map(([key, ms]) => `  ${ms.toFixed(0)} ${key}`).join('\n')}`,
      );
      console.log(
        `${label} app self time (ms):\n${attributed.appFunctions.map(([key, ms]) => `  ${ms.toFixed(0)} ${key}`).join('\n')}`,
      );
      console.log(
        `${label} inclusive (ms):\n${attributed.inclusive.map(([key, ms]) => `  ${ms.toFixed(0)} ${key}`).join('\n')}`,
      );
      if (attachmentCount !== undefined)
        console.log(`${label} TicketAttachments inclusive: ${attributed.attachmentsMs.toFixed(2)} ms`);
      if (noteCount !== undefined)
        console.log(`${label} LoadedTicketNotes inclusive: ${attributed.notesMs.toFixed(2)} ms (${noteCount} notes)`);
    };

    const details = async () => {
      const source = inspector.locator('[name="markdown-source"]').first();
      if (!(await source.isVisible())) await inspector.locator('[data-action="edit-markdown"]').first().click();
      await expect(source).toBeVisible();
      return source;
    };
    const searchField = async () => {
      const toolbar = page.locator('[data-component="toolbar"][aria-label="Workspace Toolbar"]');
      const field = toolbar.getByRole('searchbox', { name: 'Search tickets' });
      if (!(await field.isVisible())) await toolbar.getByRole('button', { name: 'Search tickets' }).click();
      await field.fill('');
      return field;
    };
    const which = process.env.HOTSHEET_TYPING_ONLY;
    // Start the long-running streamed answer; chunks arrive only while a run streams.
    await composer.fill('Stream a long answer');
    await composer.press('Enter');
    await expect(embedded.getByText('Streaming the answer')).toBeVisible();
    if (attachmentCount !== undefined) {
      drive.setStreamKind('activity');
      const field = await searchField();
      await measure(`attachments ${attachmentCount} streaming tool activity`, field, true);
      await expect(field).toHaveText(text);
      await expect(attachmentsTab).toHaveAttribute('aria-selected', 'true');
      await expect(attachmentsPanel).toBeVisible();
      await expect(attachmentsPanel.locator('[data-attachment-id]')).toHaveCount(attachmentCount);
      drive.finishStream();
      return;
    }
    for (const [label, streaming] of [
      ['details turn running, no chunks', undefined],
      ['details streaming text', 'text'],
      ['details streaming tool activity', 'activity'],
      ['details streaming tool steps', 'tools'],
    ] as const) {
      if (which && !label.includes(which)) continue;
      drive.setStreamKind(streaming ?? 'text');
      await measure(label, await details(), streaming !== undefined);
      await page.waitForTimeout(800);
    }
    await inspector
      .locator('[name="markdown-source"]')
      .first()
      .evaluate((field) => {
        (field as HTMLTextAreaElement).blur();
      })
      .catch(() => undefined);
    // `activity` includes a usage event every third step; `tools` is a stamped tool-using turn whose
    // usage arrives once at its end (HS2-BWXC69).
    for (const [label, kind] of [
      ['search streaming tool activity', 'activity'],
      ['search streaming tool steps', 'tools'],
    ] as const) {
      if (which && !label.includes(which)) continue;
      drive.setStreamKind(kind);
      await measure(label, await searchField(), true);
      await page.waitForTimeout(800);
    }
    drive.finishStream();
  } finally {
    if (streamTimer) clearInterval(streamTimer);
    drive.close();
    await server.stop(page);
  }
});
