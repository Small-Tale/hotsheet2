// HS2-EF4BGZ: the production host serves the catalog by default. The built browser entry only
// downloads the catalog chunk for its own route (HS2-ZF70Y9).
import { execFile } from 'node:child_process';
import { mkdir, mkdtemp, readdir, readFile, rm } from 'node:fs/promises';
import { createServer } from 'node:http';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

import { getRequestListener } from '@hono/node-server';
import { chromium } from '@playwright/test';
import { Hono } from 'hono';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { createLocalHostApp } from '../src/local-host.ts';

const webRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..'),
  run = promisify(execFile);
// Build without the test runner's Vite mode, as `npm run build` does.
const productionEnvironment = Object.fromEntries(
  Object.entries(process.env).filter(([name]) => !name.startsWith('VITEST') && name !== 'NODE_ENV' && name !== 'TEST'),
);

let buildRoot, demoChunk, browser;
const servers = [];

/** A local host over the production `dist/`, with a synthetic bridge and no machine server. */
async function host() {
  const bridge = new Hono();
  bridge.get('/__hotsheet/checkouts', (context) => context.json([]));
  bridge.get('/__hotsheet/registered-projects', (context) => context.json([]));
  bridge.all('/__hotsheet/*', (context) => context.json({ error: 'Synthetic endpoint unavailable.' }, 404));
  const app = createLocalHostApp(resolve(buildRoot, 'dist'), bridge, undefined, (_context, next) => next()),
    listener = getRequestListener(app.fetch),
    server = createServer((request, response) => void listener(request, response));
  await new Promise((done) => server.listen(0, '127.0.0.1', done));
  servers.push(server);
  return `http://127.0.0.1:${server.address().port}`;
}

/** Load `url` and record every script the page requests and every uncaught page error. */
async function open(url) {
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } }),
    scripts = [],
    errors = [];
  page.on('request', (request) => {
    const path = new URL(request.url()).pathname;
    if (path.endsWith('.js')) scripts.push(path.split('/').pop());
  });
  page.on('pageerror', (error) => errors.push(error.message));
  const response = await page.goto(url);
  return { page, response, scripts, errors };
}

beforeAll(async () => {
  await mkdir(resolve(webRoot, 'target'), { recursive: true });
  buildRoot = await mkdtemp(resolve(webRoot, 'target/ux-demo-feature-e2e-'));
  await run(
    process.execPath,
    [
      resolve(webRoot, 'node_modules/vite/bin/vite.js'),
      'build',
      '--outDir',
      resolve(buildRoot, 'dist'),
      '--emptyOutDir',
      '--logLevel',
      'error',
    ],
    {
      cwd: webRoot,
      env: productionEnvironment,
    },
  );
  // The catalog's chunk is the one whose source map lists its entry module.
  for (const name of await readdir(resolve(buildRoot, 'dist/assets'))) {
    if (!name.endsWith('.js.map')) continue;
    const { sources } = JSON.parse(await readFile(resolve(buildRoot, 'dist/assets', name), 'utf8'));
    if (sources.some((source) => source.endsWith('src/ux-demo/main.tsx'))) demoChunk = name.slice(0, -'.map'.length);
  }
  browser = await chromium.launch();
}, 180_000);

afterAll(async () => {
  await browser?.close();
  for (const server of servers) await new Promise((done) => server.close(done));
  if (buildRoot) await rm(buildRoot, { recursive: true, force: true });
});

describe('production /ux-demo without a launch flag (HS2-EF4BGZ)', () => {
  it('builds the catalog as its own chunk', () => {
    expect(demoChunk).toMatch(/\.js$/);
  });

  it('renders the standard application route without requesting the catalog chunk', async () => {
    const origin = await host();
    const app = await open(`${origin}/`);
    try {
      expect(app.response?.status()).toBe(200);
      await app.page.getByRole('button', { name: 'Open Project' }).first().waitFor();
      expect(app.scripts).not.toContain(demoChunk);
      expect(await app.page.locator('#ux-demo').count()).toBe(0);
    } finally {
      await app.page.close();
    }
  }, 60_000);

  it('opens and navigates the built catalog on the default host', async () => {
    const origin = await host();
    const { page, response, scripts, errors } = await open(`${origin}/ux-demo/?component=attachment-gallery`);
    try {
      expect(response?.status()).toBe(200);
      await page.locator('#ux-demo #kui-catalog [data-component="attachment-gallery"]').first().waitFor();
      expect(await page.title()).toBe('Hot Sheet UX components');
      expect(await page.locator('#app').count()).toBe(0);
      expect(await page.locator('meta[name="robots"]').getAttribute('content')).toBe('noindex,nofollow');
      expect(scripts).toContain(demoChunk);

      const captureDirectory = resolve(webRoot, 'target/visual-captures');
      await mkdir(captureDirectory, { recursive: true });
      const capture = (name) =>
        page.screenshot({ path: resolve(captureDirectory, `hs2-ef4bgz-${name}.png`), animations: 'disabled' });
      // The attachment gallery specimen owns the top layer. Start the navigation checks
      // at the bare catalog route, whose default entry has no open overlay.
      const catalogResponse = await page.goto(`${origin}/ux-demo`);
      expect(catalogResponse?.status()).toBe(200);
      const catalog = page.locator('#kui-catalog');
      const tagChipHeading = catalog.getByRole('heading', { name: 'TagChip', exact: true });
      await tagChipHeading.waitFor();
      await capture('catalog-wide');
      await page.setViewportSize({ width: 760, height: 800 });
      await tagChipHeading.waitFor();
      await capture('catalog-medium');
      await page.getByRole('button', { name: 'Hide UX components catalog' }).click();
      await page.setViewportSize({ width: 390, height: 844 });
      await tagChipHeading.waitFor();
      await capture('catalog-phone');
      await page.setViewportSize({ width: 1280, height: 800 });
      await page.getByRole('button', { name: 'Show UX components catalog' }).click();
      await catalog.getByRole('button', { name: /ProjectTabBar/u }).click();
      const selected = catalog.getByRole('heading', { name: 'ProjectTabBar', exact: true });
      await selected.waitFor();
      expect(new URL(page.url()).searchParams.get('component')).toBe('project-tabs');
      await page.reload();
      await selected.waitFor();
      await capture('catalog-returned-wide');
      expect(errors).toEqual([]);
    } finally {
      await page.close();
    }
  }, 60_000);
});
