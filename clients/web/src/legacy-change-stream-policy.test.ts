import { readdirSync, readFileSync } from 'node:fs';
import { join, relative, resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

/**
 * HS2-AD0BXV policy: the web client no longer runs the legacy change stream (`/ws/sync`, `/ws/poll`;
 * removed with HS2-S17XGB), so browser specs take their change events from the project's channels
 * (`tests/project-channels-fixture.ts`, or `routeProjectChangeSocket` for a real server). Only the
 * server contract spec still names the legacy routes, which the server answers until HS2-WFNQKA
 * removes them. The list only shrinks: a file that stops naming them must leave it, and a new file
 * that names them fails here.
 */
const LEGACY_BROWSER_TEST_FILES: readonly string[] = ['contracts.spec.ts'];

const LEGACY_ROUTE = /ws\\?\/(?:sync|poll)\b/u;
const TESTS = resolve(__dirname, '../tests');
const SOURCE = resolve(__dirname);

function browserTestFiles(directory: string): string[] {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) return browserTestFiles(path);
    return entry.name.endsWith('.ts') ? [relative(TESTS, path).split('\\').join('/')] : [];
  });
}

describe('HS2-AD0BXV legacy change stream in browser tests', () => {
  const naming = browserTestFiles(TESTS)
    .filter((file) => LEGACY_ROUTE.test(readFileSync(join(TESTS, file), 'utf8')))
    .sort();

  it('adds no browser test file that names /ws/sync or /ws/poll', () => {
    expect(naming.filter((file) => !LEGACY_BROWSER_TEST_FILES.includes(file))).toEqual([]);
  });

  it('drops a migrated file from the shrinking list', () => {
    expect(LEGACY_BROWSER_TEST_FILES.filter((file) => !naming.includes(file))).toEqual([]);
    expect([...LEGACY_BROWSER_TEST_FILES].sort()).toEqual(LEGACY_BROWSER_TEST_FILES);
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
