import { watch, writeFile } from 'node:fs/promises';
import { join } from 'node:path';

import { expect, test } from '@playwright/test';

test('opens a synthetic local project through the bridge (HS2-DRMA9G)', async ({ page }) => {
  const root = process.env.HOTSHEET_BRIDGE_HOME_TEST_ROOT;
  if (!root) throw new Error('Run this fixture through npm run test:playwright-bridge-home');
  const project = join(root, 'project');
  await page.goto('/');
  const opened = await page.evaluate(async (projectRoot) => {
    const response = await fetch('/__hotsheet/projects/open', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ root: projectRoot }),
    });
    return { status: response.status, body: await response.json() };
  }, project);
  expect(opened.status, JSON.stringify(opened.body)).toBe(201);
  expect(opened.body).toMatchObject({ root: project });

  // Keep the worker alive until the outer test has observed the actual detached server.
  const changes = watch(root, { signal: AbortSignal.timeout(30_000) })[Symbol.asyncIterator]();
  const firstChange = changes.next();
  await writeFile(join(root, 'project-open'), '');
  try {
    let change = await firstChange;
    while (!change.done && change.value.filename !== 'finish') change = await changes.next();
    expect(change.done).toBe(false);
  } finally {
    await changes.return?.();
  }
});
