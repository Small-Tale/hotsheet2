import { execFileSync } from 'node:child_process';
import { once } from 'node:events';
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { URL } from 'node:url';
import { resolveEngine } from 'pglite-migrate/engines';
import { PGlite } from 'pglite-pg18-fixture';
import { afterAll, beforeAll, expect, it, vi } from 'vitest';
import { exportDatadir } from '../src/export.mjs';

const release = resolveEngine(18);
const tarballPath = `/@electric-sql/pglite/-/pglite-${release.version}.tgz`;
const marker = '.hs2-pg18-acquisition-case';
const fixtures = new Map();
const scratch = mkdtempSync(join(tmpdir(), 'hs2-engine-acquisition-'));
let tarball;

// Keep all real acquisition code and caller options. Only the test's own URL and cache are redirected.
vi.mock('pglite-migrate', async (importOriginal) => {
  const original = await importOriginal();
  return {
    ...original,
    async openDataDir(datadir, modulePath, options) {
      const owner = readFileSync(join(datadir, marker), 'utf8');
      const fixture = fixtures.get(owner);
      if (!fixture) throw new Error('No PG18 acquisition fixture owns this datadir copy');
      try {
        const cluster = await original.openDataDir(datadir, modulePath, {
          ...options,
          cacheDir: fixture.cacheDir,
          registryUrl: fixture.registryUrl,
        });
        fixture.acquisitions.push(cluster.acquired);
        return cluster;
      } catch (error) {
        fixture.refusals.push({ database: options.pgliteOptions.database, error });
        throw error;
      }
    },
  };
});

afterAll(() => rmSync(scratch, { recursive: true, force: true }));

beforeAll(() => {
  // npm ci primes its dependency cache with the exact dev-only alias. Packing that URL in offline
  // mode returns the verified archive bytes, unlike repacking the extracted node_modules package.
  const lock = JSON.parse(readFileSync(new URL('../package-lock.json', import.meta.url), 'utf8'));
  const installed = lock.packages['node_modules/pglite-pg18-fixture'];
  const url = `https://registry.npmjs.org${tarballPath}`;
  expect(installed).toMatchObject({ version: release.version, resolved: url, integrity: release.integrity, dev: true });
  const args = ['pack', '--offline', '--json', '--ignore-scripts', '--logs-max=0', '--no-update-notifier', url];
  const options = { cwd: scratch, encoding: 'utf8', timeout: 15_000 };
  const npmEntry = process.env.npm_execpath;
  let packed;
  try {
    if (npmEntry?.endsWith('npm-cli.js')) {
      packed = execFileSync(process.execPath, [npmEntry, ...args], options);
    } else if (process.platform === 'win32') {
      // All arguments, including the verified release URL, come from fixed test inputs above.
      packed = execFileSync(process.env.ComSpec || 'cmd.exe', ['/d', '/s', '/c', `npm.cmd ${args.join(' ')}`], options);
    } else {
      packed = execFileSync('npm', args, options);
    }
  } catch (cause) {
    throw new Error('Run npm ci in migrator with the same npm cache before testing the offline PG18 fixture.', {
      cause,
    });
  }
  const [archive] = JSON.parse(packed);
  expect(archive.integrity).toBe(release.integrity);
  tarball = readFileSync(join(scratch, archive.filename));
});

async function openFixture(name, archive, onTestFinished) {
  const project = join(scratch, name, '.hotsheet');
  const datadir = join(project, 'db');
  const cacheDir = join(scratch, name, 'engine-cache');
  mkdirSync(project, { recursive: true });
  mkdirSync(cacheDir);
  const db = new PGlite(datadir);
  try {
    await db.exec(`create table tickets (id serial primary key, ticket_number text, title text not null);
      insert into tickets (ticket_number, title) values ('HS-18', 'Synthetic PG18 ticket');`);
  } finally {
    await db.close();
  }
  expect(readFileSync(join(datadir, 'PG_VERSION'), 'utf8').trim()).toBe('18');
  writeFileSync(join(datadir, marker), name);
  const fixture = { project, cacheDir, requests: [], acquisitions: [], refusals: [] };
  const server = createServer((request, response) => {
    fixture.requests.push([request.method, request.url]);
    if (request.method !== 'GET' || request.url !== tarballPath) {
      response.writeHead(404).end();
      return;
    }
    response.writeHead(200, { 'content-type': 'application/octet-stream' }).end(archive);
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  onTestFinished(async () => {
    fixtures.delete(name);
    await new Promise((resolve, reject) => server.close((error) => (error ? reject(error) : resolve())));
  });
  fixture.registryUrl = `http://127.0.0.1:${server.address().port}`;
  fixtures.set(name, fixture);
  return fixture;
}

it('HS2-1V0XZB fetches, verifies, and reuses a real PG18 engine during export', async ({ onTestFinished }) => {
  const fixture = await openFixture('valid', tarball, onTestFinished);
  for (const fromCache of [false, true]) {
    const result = await exportDatadir(fixture.project, null);
    expect(result.tickets).toMatchObject([{ ticket_number: 'HS-18', title: 'Synthetic PG18 ticket' }]);
    expect(fixture.acquisitions.at(-1)).toEqual({ version: release.version, fromCache });
  }
  expect(fixture.requests).toEqual([['GET', tarballPath]]);
  expect(fixture.refusals).toEqual([]);
});

it('HS2-1V0XZB refuses a modified engine archive on both exporter probes', async ({ onTestFinished }) => {
  const corrupt = Buffer.from(tarball);
  corrupt[corrupt.length - 1] ^= 1;
  const fixture = await openFixture('corrupt', corrupt, onTestFinished);
  await expect(exportDatadir(fixture.project, null)).rejects.toThrow(
    /See docs\/07 \/ HS2-1V0XZB\. Causes: postgres: Integrity check failed.*; template1: Integrity check failed/s,
  );
  expect(fixture.requests).toEqual([
    ['GET', tarballPath],
    ['GET', tarballPath],
  ]);
  expect(fixture.acquisitions).toEqual([]);
  expect(fixture.refusals).toMatchObject(
    ['postgres', 'template1'].map((database) => ({
      database,
      error: { name: 'IntegrityError', version: release.version, expected: release.integrity },
    })),
  );
  expect(readdirSync(fixture.cacheDir)).toEqual([]);
});
