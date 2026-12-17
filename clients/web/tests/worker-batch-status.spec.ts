import { execFile } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

import { expect, test } from '@playwright/test';
import Ajv2020 from 'ajv/dist/2020.js';
import addFormats from 'ajv-formats';
import YAML from 'yaml';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

const execute = promisify(execFile);

/** The published `WorkerView` schema, which admits no undeclared member. */
function workerViewSchema() {
  const openapi = YAML.parse(
    readFileSync(fileURLToPath(new URL('../../../docs/contracts/v1/openapi.yaml', import.meta.url)), 'utf8'),
  ) as { components: unknown };
  const ajv = new Ajv2020({ strict: false, allErrors: true });
  addFormats(ajv, ['date', 'date-time', 'int64']);
  return ajv.compile({ $ref: '#/components/schemas/WorkerView', components: openapi.components });
}

/** A synthetic batch ledger (`batches.json`, version 3) with members no assignment completes. */
function ledger(state: 'red' | 'green', tripped: boolean) {
  const member = (native: string) => ({
    assignment: `synthetic-${native}`,
    ticket: { connection_id: 'git-local', native_id: native },
    slug: `SY-${native}`,
    source_commit: `c${native}`,
    paths: [`src/${native}.rs`],
  });
  return {
    version: 3,
    batches: {
      b1: {
        id: 'b1',
        integrator: 'synthetic-integrator',
        generation: 'g1',
        state,
        opened_at: 1_766_000_000,
        tickets: [member('1'), member('2')],
        run: '50000000001',
        ...(state === 'red' ? { failures: [{ key: 'k1', follow_up: 'SY-9', suspects: ['SY-1'] }] } : {}),
      },
    },
    breaker: tripped
      ? { consecutive_red: 2, red_since: 1_766_000_100, tripped: { at: 1_766_000_200, reason: 'two red batches' } }
      : { consecutive_red: 0 },
  };
}

/** Every match is inside the viewport and the page does not scroll sideways. */
function fitsViewport(target: string): boolean {
  const rects = [...document.querySelectorAll(target)].map((node) => node.getBoundingClientRect());
  return (
    rects.length > 0 &&
    window.scrollX === 0 &&
    document.documentElement.scrollWidth === window.innerWidth &&
    rects.every((rect) => rect.left >= 0 && rect.right <= window.innerWidth)
  );
}

test('HS2-S76HW1 Workers view shows the real batch ledger and breaker across sizes and live changes', async ({
  page,
}) => {
  test.setTimeout(120_000);
  let ledgerPath = '';
  const server = await realTicketServer({
    seed: async ({ store, root, env, cli }) => {
      const cleanEnv = withoutGitRepositoryEnv(env);
      const git = (...args: string[]) => execute('git', args, { cwd: root, env: cleanEnv });
      await git('init', '-q', '-b', 'main');
      await git('commit', '-q', '--allow-empty', '-m', 'Synthetic base');
      await execute(cli, ['-C', store, 'coordination', '--project', root, 'setup'], { cwd: root, env: cleanEnv });
      ledgerPath = join(root, '.git', 'hotsheet-coordination', 'batches.json');
      await writeFile(ledgerPath, JSON.stringify(ledger('red', true)));
    },
  });
  try {
    const apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
      route.fulfill({
        status: 201,
        json: { id: server.checkoutId, root: server.root, name: 'Synthetic Batches', stores: [server.store], apiPath },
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
    // The real server serializes the projection: members by qualified ref, no ledger internals.
    const view = await server.request<{ batches: Record<string, unknown> }>(
      `/checkouts/${server.checkoutId}/workers?wait_ms=0`,
    );
    const schema = workerViewSchema();
    expect(schema(view), JSON.stringify(schema.errors)).toBe(true);
    expect(view.batches).toMatchObject({
      breaker_tripped: { at: 1_766_000_200, reason: 'two red batches' },
      active: [{ id: 'b1', state: 'red', run: '50000000001', follow_ups: ['SY-9'] }],
    });
    expect(JSON.stringify(view.batches)).not.toContain('src/1.rs');

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await page.locator('[data-segment-value="workers"]').first().click();
    const breaker = page.locator('[data-worker-batch$=":breaker"]'),
      batch = page.locator('[data-worker-batch$=":batch:b1"]');
    await expect(breaker).toContainText('Batch integration paused');
    await expect(breaker).toContainText('two red batches');
    await expect(breaker).toHaveAttribute('data-tone', 'warning');
    await expect(batch).toContainText('Batch b1 · Red');
    await expect(batch).toContainText('2 tickets: SY-1, SY-2 · CI run 50000000001 · Follow-ups: SY-9');
    await expect(batch).toHaveAttribute('data-tone', 'danger');
    await page.screenshot({ path: test.info().outputPath('batches-light-wide.png') });

    // A ledger change reaches the open view through the worker long poll, with no reload.
    await writeFile(ledgerPath, JSON.stringify(ledger('green', false)));
    await expect(breaker).toHaveCount(0, { timeout: 30_000 });
    await expect(batch).toContainText('Batch b1 · Green');
    await expect(batch).toHaveAttribute('data-tone', 'success');
    await expect(batch).not.toContainText('Follow-ups');

    for (const [width, height, scheme] of [
      [1024, 750, 'light'],
      [390, 760, 'dark'],
      [1440, 900, 'dark'],
    ] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await page.setViewportSize({ width, height });
      await page.locator('[data-segment-value="workers"]').first().click();
      await batch.scrollIntoViewIfNeeded();
      await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute(
        'data-mobile',
        width < 900 ? 'true' : 'false',
      );
      await waitForSettledMotion(page);
      expect(await page.evaluate(fitsViewport, '[data-worker-batch]')).toBe(true);
      await page.screenshot({ path: test.info().outputPath(`batches-${scheme}-${width}.png`) });
    }
  } finally {
    await server.stop(page);
  }
});
