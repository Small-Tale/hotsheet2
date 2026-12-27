import { readdirSync, readFileSync } from 'node:fs';
import { mkdtemp, readdir, readFile, rm, stat, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, relative, sep } from 'node:path';

import { afterEach, describe, expect, it } from 'vitest';

import { createDesktopDraftOwnership, type DesktopDraftOwnership } from './desktop-draft-ownership';
import { desktopStorageBridge } from './desktop-storage-bridge';
import {
  DESKTOP_STORAGE_BODY_LIMIT,
  DESKTOP_STORAGE_PATH,
  DESKTOP_STORAGE_VALUE_LIMIT,
} from './desktop-storage-contract';
import { defined } from './test-defined';

// HS2-R4XTCB: Windows has no POSIX modes; Node reports 0o666 for a writable private entry.
const privateMode = (posix: number): number => (process.platform === 'win32' ? 0o666 : posix);

// HS2-ZHRHKR: close every bridge's ownership index before its directory is removed; Windows refuses
// to unlink the open SQLite file (EBUSY).
const ownerships: DesktopDraftOwnership[] = [];
function ownedBridge(directory: string) {
  const ownership = createDesktopDraftOwnership(directory);
  ownerships.push(ownership);
  return desktopStorageBridge(directory, ownership);
}
const roots: string[] = [];
afterEach(async () => {
  await Promise.all(ownerships.splice(0).map((ownership) => ownership.close()));
  await Promise.all(roots.splice(0).map((root) => rm(root, { recursive: true, force: true })));
});
async function directory() {
  const root = await mkdtemp(join(tmpdir(), 'hs2-desktop-storage-'));
  roots.push(root);
  return join(root, 'preferences');
}
const url = `http://127.0.0.1:45678${DESKTOP_STORAGE_PATH}`;
let revision = 0;
const put = (key: string, value: string | null) => ({
  method: 'PUT',
  headers: { 'Content-Type': 'application/json', Origin: 'http://127.0.0.1:45678' },
  body: JSON.stringify({ key, value, clientId: 'synthetic-client', revision: ++revision }),
});
describe('private desktop storage bridge (HS2-RKZKX7)', () => {
  it('survives bridge recreation with private atomic files and tombstones', async () => {
    const root = await directory(),
      app = ownedBridge(root);
    expect(await (await app.request(url)).json()).toEqual([]);
    expect((await app.request(url, put('hotsheet.open-projects', '["/synthetic/project"]'))).status).toBe(204);
    await app.request(url, put('hotsheet.layout', 'board'));
    await app.request(url, put('hotsheet.layout', null));
    expect(await (await ownedBridge(root).request(url)).json()).toEqual(
      expect.arrayContaining([
        { key: 'hotsheet.layout', value: null },
        { key: 'hotsheet.open-projects', value: '["/synthetic/project"]' },
      ]),
    );
    // The draft-file directory holds the draft ownership index (HS2-K17CD0); the listing skips it.
    const names = (await readdir(root)).filter((name) => name !== 'draft-files-v1');
    expect(names).toHaveLength(2);
    expect(names.every((name) => /^[a-f0-9]{64}\.json$/.test(name))).toBe(true);
    expect((await stat(root)).mode & 0o777).toBe(privateMode(0o700));
    for (const name of names) expect((await stat(join(root, name))).mode & 0o777).toBe(privateMode(0o600));
  });
  it('preserves independent keys across concurrent bridges and isolates other roots', async () => {
    const root = await directory(),
      one = ownedBridge(root),
      two = ownedBridge(root);
    await Promise.all([one.request(url, put('hotsheet.one', '1')), two.request(url, put('hotsheet.two', '2'))]);
    expect(await (await one.request(url)).json()).toHaveLength(2);
    await one.request(url, put('hotsheet.one', 'last'));
    expect(await (await two.request(url)).json()).toContainEqual({ key: 'hotsheet.one', value: 'last' });
    expect(await (await ownedBridge(await directory()).request(url)).json()).toEqual([]);
  });
  it('rejects cross-origin/non-JSON writes, oversized values and invalid/traversal keys', async () => {
    const app = ownedBridge(await directory());
    expect(
      (
        await app.request(url, {
          ...put('hotsheet.valid', 'x'),
          headers: { Origin: 'https://attacker.invalid', 'Content-Type': 'application/json' },
        })
      ).status,
    ).toBe(403);
    expect((await app.request(url, { headers: { 'Sec-Fetch-Site': 'cross-site' } })).status).toBe(403);
    expect((await app.request('http://rebound.invalid:45678/__hotsheet/desktop-storage')).status).toBe(403);
    expect(
      (await app.request(url, { ...put('hotsheet.large', 'x'), body: 'x'.repeat(DESKTOP_STORAGE_BODY_LIMIT + 1) }))
        .status,
    ).toBe(413);
    expect((await app.request(url, { method: 'PUT', body: '{}' })).status).toBe(415);
    for (const [key, value] of [
      ['other', 'x'],
      ['../outside', 'x'],
      ['hotsheet.' + 'x'.repeat(512), 'x'],
      ['hotsheet.large', 'x'.repeat(DESKTOP_STORAGE_VALUE_LIMIT + 1)],
    ]) {
      expect((await app.request(url, put(defined(key), defined(value)))).status).toBe(400);
    }
    expect((await app.request(url, { ...put('hotsheet.valid', 'x'), body: '{' })).status).toBe(400);
    expect(await (await app.request(url)).json()).toEqual([]);
  });
  it('accepts valid multibyte values whose UTF-8 JSON exceeds the former body limit', async () => {
    const app = ownedBridge(await directory()),
      value = '\u754c'.repeat(2 * 1024 * 1024);
    expect((await app.request(url, put('hotsheet.draft', value))).status).toBe(204);
  });

  it('keeps the latest revision when close-time retries and earlier writes arrive out of order', async () => {
    const app = ownedBridge(await directory());
    const mutation = (revision: number, value: string) => ({
      ...put('hotsheet.layout', value),
      body: JSON.stringify({ key: 'hotsheet.layout', value, clientId: 'one-window', revision }),
    });
    await Promise.all([
      app.request(url, mutation(1, 'list')),
      app.request(url, mutation(3, 'settings')),
      app.request(url, mutation(2, 'board')),
      app.request(url, mutation(3, 'settings')),
    ]);
    expect(await (await app.request(url)).json()).toEqual([{ key: 'hotsheet.layout', value: 'settings' }]);
  });

  it('ignores incomplete temporary files and refuses corrupt committed data', async () => {
    const root = await directory(),
      app = ownedBridge(root);
    await app.request(url);
    await writeFile(join(root, 'interrupted.tmp'), 'unfinished');
    expect(await (await app.request(url)).json()).toEqual([]);
    await app.request(url, put('hotsheet.layout', 'board'));
    const name = (await readdir(root)).find((name) => name.endsWith('.json'))!;
    await writeFile(join(root, name), '{');
    const response = await app.request(url);
    expect(response.status).toBe(500);
    expect(await response.json()).toEqual({ error: 'Could not access desktop preferences.' });
    expect(await readFile(join(root, name), 'utf8')).toBe('{');
  });
});

describe('HS2-ZHRHKR test bridges close their ownership index', () => {
  it('builds no test or fixture bridge on an ownership it cannot close', () => {
    // A bridge built with the default ownership keeps the SQLite index open with no way to close it, and
    // Windows then refuses to remove the app data (EBUSY). Pass an ownership the case closes.
    const webRoot = join(import.meta.dirname, '..'),
      offenders: string[] = [];
    const visit = (directory: string) => {
      for (const entry of readdirSync(directory, { withFileTypes: true })) {
        const path = join(directory, entry.name);
        if (entry.isDirectory()) visit(path);
        else if (/\.test\.tsx?$/.test(entry.name) || (directory.endsWith(`${sep}tests`) && entry.name.endsWith('.ts')))
          readFileSync(path, 'utf8')
            .split('\n')
            .forEach((line, index) => {
              if (/desktopStorageBridge\((?:[^(),]|\([^()]*\))*\)/.test(line))
                offenders.push(`${relative(webRoot, path).split(sep).join('/')}:${index + 1}`);
            });
      }
    };
    for (const directory of ['src', 'tests']) visit(join(webRoot, directory));
    expect(offenders).toEqual([]);
  });
});
