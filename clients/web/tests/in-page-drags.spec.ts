import { expect, type Locator, type Page, test } from '@playwright/test';

import type { Attachment } from '../src/api';
import { mockLayeredProjects, openProjects, source } from './layered-projects-fixture';

/**
 * In-page HTML5 drags whose release lands right after the pointer crosses onto a target's child
 * (HS2-21YB1W). WebKit sends only `dragenter` for that crossing move and takes its drop operation
 * from whether `dragenter` was cancelled; Chromium also repeats `dragover`. HS2-1CW64N made the
 * attachment group targets and the command settings list accept on `dragenter`, so these run in
 * the required WebKit route (`test:ci:webkit`), where only that acceptance lets the drop land.
 * Every attachment and command is synthetic.
 */

const center = async (target: Locator) => {
  const box = (await target.boundingBox())!;
  return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
};

/** Press on `from` and move far enough to start a native drag, staying over `from`. */
async function startDrag(page: Page, from: Locator) {
  const point = await center(from);
  await page.mouse.move(point.x, point.y);
  await page.mouse.down();
  await page.mouse.move(point.x + 4, point.y + 2, { steps: 4 });
  await page.mouse.move(point.x + 8, point.y + 3, { steps: 2 });
}

/** Record each drag event type, so a test can show which event preceded the drop. */
async function recordDragEvents(page: Page) {
  await page.evaluate(() => {
    const record = window as unknown as { dragEvents: string[] };
    record.dragEvents = [];
    for (const type of ['dragstart', 'dragenter', 'dragover', 'drop'])
      document.addEventListener(type, () => record.dragEvents.push(type), true);
  });
}

/**
 * The event right before the last drop. In WebKit it is `dragenter`: the drop followed the crossing
 * move's enter with no `dragover`, so only accepting on `dragenter` let it land. Chromium follows the
 * enter with a `dragover` on the same move.
 */
async function eventBeforeDrop(page: Page) {
  return page.evaluate(() => {
    const events = (window as unknown as { dragEvents: string[] }).dragEvents;
    return events[events.lastIndexOf('drop') - 1];
  });
}

const crossingEvent = (browserName: string) => (browserName === 'webkit' ? 'dragenter' : 'dragover');

/** One move straight onto `point`, then release: the crossing move is the last one before the drop. */
async function crossAndRelease(page: Page, point: { x: number; y: number }) {
  await page.mouse.move(point.x, point.y);
  await page.mouse.up();
}

async function statefulSourceAttachments(page: Page, initial: Attachment[]) {
  let attachments = [...initial];
  const writes: Array<Record<string, unknown>> = [];
  const ticketJson = () => ({
    store: source.connection_id,
    ...source,
    blocked_reason: null,
    concurrency_token: `token-source-${writes.length}`,
    notes: [],
    attachments,
  });
  await page.route('**/project-api/source-project/**/tickets/git-source%3Asource**', async (route) => {
    const request = route.request(),
      method = request.method(),
      path = decodeURIComponent(new URL(request.url()).pathname);
    if (method === 'GET' && /\/tickets\/[^/]+$/.test(path)) return route.fulfill({ json: ticketJson() });
    if (method !== 'PATCH' || !path.endsWith('/attachments')) return route.fallback();
    const body = request.postDataJSON() as Record<string, unknown>,
      ids = body.attachment_ids as string[];
    writes.push(body);
    attachments = attachments.map((item) =>
      ids.includes(item.id)
        ? {
            ...item,
            batch_id: body.batch_id as string,
            batch_label: body.batch_label as string | undefined,
            purpose: body.purpose as Attachment['purpose'],
          }
        : item,
    );
    return route.fulfill({ json: ticketJson() });
  });
  return writes;
}

test('HS2-21YB1W moves an attachment to another group when released right after crossing onto it @ci-webkit', async ({
  page,
  browserName,
}) => {
  const attachment = (id: string, batch: string, label: string): Attachment => ({
    id,
    filename: `${id.toLowerCase()}-synthetic.txt`,
    created_at: '2026-09-11T00:02:00Z',
    batch_id: batch,
    batch_label: label,
    purpose: 'reference',
  });
  const initial = [
    attachment('A1', 'before', 'Before'),
    attachment('A2', 'before', 'Before'),
    attachment('A3', 'after', 'After'),
  ];
  await mockLayeredProjects(page, [], false, { source: initial });
  const writes = await statefulSourceAttachments(page, initial);
  await page.setViewportSize({ width: 1440, height: 900 });
  await openProjects(page);
  const rail = page.locator('#app-right-rail');
  await rail.getByRole('tab', { name: /Attachments/ }).click();
  const surface = rail.locator('[data-component="ticket-attachments"]'),
    batch = (key: string) => surface.locator(`[data-attachment-batch="${key}"]`),
    item = (id: string) =>
      surface.locator(`[data-component="ticket-attachment-item"][data-drag-attachment-id="${id}"]`);
  await expect(batch('after').getByRole('heading', { name: 'After' })).toBeVisible();

  // Onto an existing group: the crossing move lands on the group's heading, a child of the target.
  await recordDragEvents(page);
  await startDrag(page, item('A1'));
  await expect(surface).toHaveAttribute('data-dragging-group-attachment', 'true');
  await crossAndRelease(page, await center(batch('after').getByRole('heading', { name: 'After' })));
  await expect.poll(() => writes.map((write) => [write.attachment_ids, write.batch_id])).toEqual([[['A1'], 'after']]);
  expect(await eventBeforeDrop(page)).toBe(crossingEvent(browserName));
  await expect(batch('after').locator('[data-drag-attachment-id]')).toHaveCount(2);
  await expect(surface).not.toHaveAttribute('data-dragging-group-attachment', 'true');
  await expect(surface.locator('[data-drag-over]')).toHaveCount(0);

  // Onto the new-group target, which shows only while an attachment drags: its label is the child.
  await startDrag(page, item('A2'));
  const newGroup = surface.locator('[data-attachment-new-group-drop-target]');
  await expect(newGroup).toBeVisible();
  await crossAndRelease(page, await center(newGroup.getByText('New group', { exact: true })));
  await expect.poll(() => writes.length).toBe(2);
  expect(await eventBeforeDrop(page)).toBe(crossingEvent(browserName));
  expect(writes[1]).toMatchObject({ attachment_ids: ['A2'], batch_label: 'New group' });
  expect(writes[1]?.batch_id).not.toBe('before');
  await expect(surface.getByRole('heading', { name: 'New group' })).toBeVisible();
  await expect(batch('before')).toHaveCount(0);
});

test('HS2-21YB1W reorders a command when released right after crossing onto another row @ci-webkit', async ({
  page,
  browserName,
}) => {
  let commands = ['Alpha', 'Beta', 'Gamma'].map((title) => ({
    id: title.toLowerCase(),
    title,
    kind: 'shell',
    command: `echo ${title.toLowerCase()}`,
  }));
  const writes: string[][] = [];
  await mockLayeredProjects(page);
  await page.route(/\/project-api\/source-project\/(?:commands|command-runs|command-groups)$/, async (route) => {
    const request = route.request();
    if (!request.url().endsWith('/commands'))
      return request.method() === 'GET' ? route.fulfill({ json: [] }) : route.fallback();
    if (request.method() === 'GET') return route.fulfill({ json: commands });
    if (request.method() !== 'PUT') return route.fallback();
    commands = request.postDataJSON() as typeof commands;
    writes.push(commands.map((command) => command.title));
    return route.fulfill({ json: commands });
  });
  await page.setViewportSize({ width: 1440, height: 900 });
  await openProjects(page);
  await page.getByLabel('Settings View').click();
  await page.getByRole('button', { name: 'Commands', exact: true }).click();
  const editor = page.locator('[data-component="command-settings-editor"]'),
    row = (title: string) => editor.locator('.command-settings-editor__row', { hasText: title });
  await expect(row('Gamma')).toBeVisible();

  await recordDragEvents(page);
  // Gamma above Alpha: the crossing move lands on Alpha's label, in its upper half.
  await startDrag(page, row('Gamma'));
  await expect(row('Gamma')).toHaveAttribute('data-dragging', 'true');
  const alpha = (await row('Alpha').getByText('Alpha', { exact: true }).boundingBox())!;
  await crossAndRelease(page, { x: alpha.x + alpha.width / 2, y: alpha.y + 2 });
  await expect.poll(() => writes.at(-1)).toEqual(['Gamma', 'Alpha', 'Beta']);
  expect(await eventBeforeDrop(page)).toBe(crossingEvent(browserName));
  await expect(editor.locator('[data-dragging], [data-drop-position]')).toHaveCount(0);

  // Alpha below Beta: the crossing move lands on Beta's label, in its lower half.
  await startDrag(page, row('Alpha'));
  const beta = (await row('Beta').getByText('Beta', { exact: true }).boundingBox())!;
  await crossAndRelease(page, { x: beta.x + beta.width / 2, y: beta.y + beta.height - 2 });
  await expect.poll(() => writes.at(-1)).toEqual(['Gamma', 'Beta', 'Alpha']);
  expect(await eventBeforeDrop(page)).toBe(crossingEvent(browserName));
  expect(writes).toHaveLength(2);
});

test('HS2-HG04S1 a file dropped on the inspector rail outside its own drop targets uploads to that ticket', async ({
  page,
}) => {
  await mockLayeredProjects(page, [], false, { source: [] });
  const uploads: string[] = [];
  await page.route('**/project-api/source-project/**/tickets/git-source%3Asource/attachments**', (route) => {
    if (route.request().method() !== 'POST') return route.fallback();
    uploads.push(decodeURIComponent(route.request().headers()['x-hotsheet-filename'] ?? ''));
    return route.fulfill({ json: { id: 'U1', filename: 'dropped-synthetic.txt' } });
  });
  await page.setViewportSize({ width: 1440, height: 900 });
  await openProjects(page);
  const rail = page.locator('#app-right-rail');
  // The rail matches as a fallback drop target only while Kerf's public hooks
  // ([data-workbench-panel-content] > Pane > [data-pane-header]) find the inspector header in it.
  await expect(
    rail.locator(
      ':scope > [data-workbench-panel-content] > [data-component="pane"] > [data-pane-header] [data-component="ticket-inspector-header"]',
    ),
  ).toBeVisible();
  // The pane header's toolbar is outside the header and body wrappers, which carry their own drop target.
  const header = rail.locator('[data-pane-header] > [data-component="toolbar"]');
  await expect(header).toBeVisible();
  expect(await header.evaluate((node) => node.closest('[data-attachment-drop-target]'))).toBeNull();
  const dataTransfer = await page.evaluateHandle(() => {
    const transfer = new DataTransfer();
    transfer.items.add(new File(['synthetic'], 'dropped-synthetic.txt', { type: 'text/plain' }));
    return transfer;
  });
  await header.dispatchEvent('dragenter', { dataTransfer });
  const accepted = await header.evaluate((node, transfer) => {
    const event = new DragEvent('dragover', { bubbles: true, cancelable: true, dataTransfer: transfer });
    node.dispatchEvent(event);
    return event.defaultPrevented;
  }, dataTransfer);
  expect(accepted, 'the rail accepts the drop as a fallback target').toBe(true);
  await header.dispatchEvent('drop', { dataTransfer });
  await expect.poll(() => uploads.length).toBe(1);
  expect(uploads).toEqual(['dropped-synthetic.txt']);
});
