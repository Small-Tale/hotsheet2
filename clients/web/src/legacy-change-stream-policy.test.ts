import { readdirSync, readFileSync } from 'node:fs';
import { join, relative, resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

/**
 * HS2-AD0BXV policy: the legacy change stream (`/ws/sync`, `/ws/poll`) is gone from the web client
 * (HS2-S17XGB) and from the server (HS2-WFNQKA). Browser specs and web scripts take their change
 * events from the project's real-time channels (`tests/project-channels-fixture.ts`, or
 * `routeProjectChangeSocket` for a real server), so none of them names a legacy route. The only
 * exceptions assert that the published contract no longer lists them.
 */
const LEGACY_ROUTE = /ws\\?\/(?:sync|poll)\b/u;
const WEB = resolve(__dirname, '..');
const SOURCE = resolve(__dirname);
/** Files that name a legacy route only to assert its absence (HS2-WFNQKA). */
const ABSENCE_CHECKS: readonly string[] = ['scripts/sync-openapi-routes.test.mjs'];

function filesUnder(directory: string, name: RegExp): string[] {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) return filesUnder(path, name);
    return name.test(entry.name) ? [relative(WEB, path).split('\\').join('/')] : [];
  });
}

describe('HS2-AD0BXV legacy change stream in browser tests and web scripts', () => {
  const naming = [...filesUnder(join(WEB, 'tests'), /\.ts$/u), ...filesUnder(join(WEB, 'scripts'), /\.m?[jt]s$/u)]
    .filter((file) => LEGACY_ROUTE.test(readFileSync(join(WEB, file), 'utf8')))
    .sort();

  it('names /ws/sync or /ws/poll in no browser test or web script (HS2-WFNQKA)', () => {
    expect(naming.filter((file) => !ABSENCE_CHECKS.includes(file))).toEqual([]);
  });

  it('keeps each listed absence check naming the legacy routes', () => {
    expect(ABSENCE_CHECKS.filter((file) => !naming.includes(file))).toEqual([]);
  });
});

function clientSourceFiles(directory: string): string[] {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) return clientSourceFiles(path);
    return /\.tsx?$/u.test(entry.name) && !/\.test\.tsx?$/u.test(entry.name)
      ? [relative(SOURCE, path).split('\\').join('/')]
      : [];
  });
}

describe('HS2-S17XGB channel-only web client', () => {
  it('names no legacy change-stream route, mux endpoint or switch in client source', () => {
    const legacy = /ws\\?\/(?:sync|poll)\b|__hotsheet\/change-mux\/|hotsheet\.legacy-change-stream/u;
    expect(clientSourceFiles(SOURCE).filter((file) => legacy.test(readFileSync(join(SOURCE, file), 'utf8')))).toEqual(
      [],
    );
  });
});
