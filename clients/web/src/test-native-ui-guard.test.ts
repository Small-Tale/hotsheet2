import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { createDevApp } from './dev-server';
import { defined } from './test-defined';
import {
  NATIVE_UI_BRIDGE_ROUTES,
  NATIVE_UI_REFUSED_CODE,
  NATIVE_UI_SERVER_ROUTES,
  nativeUiRefusalUnderTest,
  nativeUiRouteFor,
} from './test-native-ui-guard';

const underTest = { HOTSHEET_WEB_TEST_SERVER_ID: 'run-1' };
const post = (path: string, body: unknown = {}) =>
  new Request(`http://bridge.test${path}`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
  });

const nativePaths = [
  '/__hotsheet/folders/choose',
  '/__hotsheet/remotes/bundle/choose',
  '/__hotsheet/conversation-exports/destination',
  '/__hotsheet/conversation-exports/open',
  '/__hotsheet/projects/p-1/corrupt-tickets/reveal',
  '/__hotsheet/project-api/p-1/checkouts/c-1/repository/files/action',
  '/__hotsheet/project-api/p-1/checkouts/c-1/repository/review',
  '/__hotsheet/project-api/p-1/checkouts/c-1/tickets/t-1/code-review',
  '/__hotsheet/project-api/p-1/checkouts/c-1/tickets/t-1/attachments/a-1/action',
  '/__hotsheet/project-api/p-1/checkouts/c-1/tickets/t-1/attachments/by-name/shot.png/action',
];

describe('HS2-Z5S49Z: the dev bridge refuses native UI routes under Playwright', () => {
  it.each(nativePaths)('refuses POST %s and names the route to mock', async (path) => {
    const refusal = await nativeUiRefusalUnderTest(post(path, { action: 'open' }), underTest);
    expect(refusal).toContain('HS2-Z5S49Z');
    expect(refusal).toContain(`POST ${path}`);
    expect(refusal).toContain("page.route('**/");
  });

  it.each(nativePaths)('leaves POST %s alone outside a Playwright run', async (path) => {
    for (const environment of [{}, { HOTSHEET_WEB_TEST_SERVER_ID: '' }, { HOTSHEET_WEB_TEST_SERVER_ID: '  ' }])
      await expect(nativeUiRefusalUnderTest(post(path, { action: 'open' }), environment)).resolves.toBeUndefined();
  });

  it.each([
    ['GET', '/__hotsheet/project-api/p-1/checkouts/c-1/tickets/t-1/code-review'],
    ['POST', '/__hotsheet/conversation-exports/write'],
    ['POST', '/__hotsheet/projects/open'],
    ['POST', '/__hotsheet/project-api/p-1/checkouts/c-1/repository/init'],
    ['POST', '/__hotsheet/project-api/p-1/checkouts/c-1/repository/files/action/extra'],
    ['POST', '/__hotsheet/folders/choose-later'],
  ])('allows %s %s, which opens nothing', async (method, path) => {
    expect(nativeUiRouteFor(method, path)).toBeUndefined();
    const request = new Request(`http://bridge.test${path}`, { method });
    await expect(nativeUiRefusalUnderTest(request, underTest)).resolves.toBeUndefined();
  });

  it('allows an attachment `path` action, which only reports the host path', async () => {
    for (const path of nativePaths.filter((value) => value.includes('/attachments/'))) {
      await expect(nativeUiRefusalUnderTest(post(path, { action: 'path' }), underTest)).resolves.toBeUndefined();
      for (const body of [{ action: 'reveal' }, { action: 'open' }, {}, 'not json'])
        await expect(nativeUiRefusalUnderTest(post(path, body), underTest)).resolves.toContain('HS2-Z5S49Z');
    }
  });

  it('reads the action without consuming the body the proxy forwards', async () => {
    const request = post(defined(nativePaths[8]), { action: 'path' });
    await nativeUiRefusalUnderTest(request, underTest);
    await expect(request.json()).resolves.toEqual({ action: 'path' });
  });

  describe('through createDevApp', () => {
    const previous = process.env.HOTSHEET_WEB_TEST_SERVER_ID;
    beforeEach(() => {
      process.env.HOTSHEET_WEB_TEST_SERVER_ID = 'run-1';
    });
    afterEach(() => {
      if (previous === undefined) delete process.env.HOTSHEET_WEB_TEST_SERVER_ID;
      else process.env.HOTSHEET_WEB_TEST_SERVER_ID = previous;
    });

    it('never runs the folder chooser, the reveal launcher or the export chooser', async () => {
      const launched: string[] = [];
      const app = createDevApp(
        true,
        (_project: string, path: string) => {
          launched.push(`reveal ${path}`);
          return Promise.resolve();
        },
        () => {
          launched.push('choose');
          return Promise.resolve('/Users/synthetic/chosen');
        },
      );
      for (const path of [
        '/__hotsheet/folders/choose',
        '/__hotsheet/conversation-exports/destination',
        '/__hotsheet/conversation-exports/open',
        '/__hotsheet/projects/p-1/corrupt-tickets/reveal',
        '/__hotsheet/remotes/bundle/choose',
        '/__hotsheet/project-api/p-1/checkouts/c-1/repository/review',
      ]) {
        const response = await app.fetch(post(path, { suggestedName: 'x', path: '/Users/synthetic/t.md' }));
        expect(response.status, path).toBe(400);
        const body = (await response.json()) as { error: string; code: string };
        expect(body.code).toBe(NATIVE_UI_REFUSED_CODE);
        expect(body.error).toContain(path);
      }
      expect(launched).toEqual([]);
    });

    it('still serves the folder chooser outside a Playwright run', async () => {
      delete process.env.HOTSHEET_WEB_TEST_SERVER_ID;
      const app = createDevApp(true, undefined, () => Promise.resolve('/Users/synthetic/chosen'));
      const response = await app.fetch(post('/__hotsheet/folders/choose'));
      expect(response.status).toBe(200);
      expect(await response.json()).toEqual({ path: '/Users/synthetic/chosen' });
    });
  });
});

/**
 * HS2-Z5S49Z policy: every bridge route is classified. A new route registered in the bridge fails
 * here until it is listed below as opening nothing on the host, or added to
 * `NATIVE_UI_BRIDGE_ROUTES` so Playwright runs refuse it. Server handlers that launch a host program
 * (the HS2-S8R3PD launcher inventory in `hotsheet-server/src/routes/auth.rs`) must match
 * `NATIVE_UI_SERVER_ROUTES` exactly.
 */
describe('HS2-Z5S49Z policy: native UI routes are classified', () => {
  const web = resolve(__dirname, '..');
  const server = resolve(web, '../../crates/hotsheet-server/src');
  const read = (path: string) => readFileSync(path, 'utf8');

  /** Bridge routes that never open native UI on the host. */
  const NOT_NATIVE = new Set([
    'ALL /__hotsheet/project-api/:project/*',
    'ALL /__hotsheet/remote-auth/*',
    'DELETE ${REGISTERED_PROJECTS_PATH}/:id',
    'DELETE /__hotsheet/projects/:project/hs1-data',
    'DELETE /__hotsheet/remotes/:id',
    'DELETE /__hotsheet/remotes/:id/projects/:checkout',
    'GET /__hotsheet/checkouts',
    'GET /__hotsheet/dev/latency',
    'GET /__hotsheet/projects/migration-jobs',
    'GET /__hotsheet/remote-auth/mode',
    'GET /__hotsheet/remotes',
    'GET /__hotsheet/remotes/:id/checkouts',
    'GET /__hotsheet/remotes/:id/machine/*',
    'GET /__hotsheet/remotes/:id/projects/:checkout/credential-access',
    'GET /__hotsheet/remotes/:id/session',
    'GET /__hotsheet/remotes/selected-projects',
    'GET /__hotsheet/server-start',
    'GET /ux-demo',
    'GET REGISTERED_PROJECTS_PATH',
    'GET REMOTE_MIGRATION_JOBS_PATH',
    'POST /__hotsheet/conversation-exports/write',
    'POST /__hotsheet/dev/latency',
    'POST /__hotsheet/projects/migration-jobs',
    'POST /__hotsheet/projects/open',
    'POST /__hotsheet/projects/setup-git',
    'POST /__hotsheet/projects/setup-git-remote',
    'POST /__hotsheet/remotes/:id/projects/:checkout/open',
    'POST /__hotsheet/remotes/:id/renew',
    'POST /__hotsheet/remotes/pair',
    'POST /__hotsheet/remotes/pair/:handle/redeem',
    'POST /__hotsheet/server/recover-unhealthy',
    'POST /__hotsheet/remotes/bundle/:handle/register',
    'POST CHANGE_MUX_PATH',
    'POST REMOTE_PROJECT_OPEN_PATH',
  ]);

  const bridgeRoutes = () => {
    const routes: string[] = [];
    const sources: [string, Record<string, string>][] = [
      [join(web, 'src/dev-server.ts'), {}],
      [join(web, 'src/remote-projects/pairing-bundle-bridge.ts'), { '${prefix}': '/__hotsheet/remotes/bundle' }],
    ];
    for (const [file, substitutions] of sources) {
      const source = read(file);
      for (const match of source.matchAll(
        /\bapp\.(get|post|put|delete|patch|all)\(\s*(?:(['`])(.*?)\2|([A-Z_]+)\b)/g,
      )) {
        let path = match.slice(3).find(Boolean) ?? '';
        for (const [from, to] of Object.entries(substitutions)) path = path.replace(from, to);
        routes.push(`${defined(match[1]).toUpperCase()} ${path}`);
      }
    }
    return routes;
  };

  it('every bridge route is either native and refused, or listed as opening nothing', () => {
    const routes = bridgeRoutes();
    expect(routes.length).toBeGreaterThan(30);
    const native = new Set(NATIVE_UI_BRIDGE_ROUTES.map(({ route }) => `POST ${route}`));
    const unclassified = routes.filter((route) => !native.has(route) && !NOT_NATIVE.has(route));
    expect(unclassified, 'classify each new bridge route in test-native-ui-guard (HS2-Z5S49Z)').toEqual([]);
    expect(routes.filter((route) => native.has(route)).sort()).toEqual([...native].sort());
    expect(
      [...NOT_NATIVE].filter((route) => !routes.includes(route)),
      'stale NOT_NATIVE entries',
    ).toEqual([]);
  });

  it('every server handler that launches a host program is a refused native route', () => {
    const auth = read(join(server, 'routes/auth.rs'));
    const launcherBlock = /const LAUNCHERS: &\[&str\] = &\[([\s\S]*?)\];/.exec(auth)?.[1] ?? '';
    const launchers = [...launcherBlock.matchAll(/"([^"]+)"/g)].map((match) => match[1]);
    expect(launchers.length).toBeGreaterThanOrEqual(4);

    const handlers = new Set<string>();
    const pending = [join(server, 'routes')];
    while (pending.length) {
      const dir = pending.pop()!;
      for (const name of readdirSync(dir)) {
        const path = join(dir, name);
        if (statSync(path).isDirectory()) pending.push(path);
        else if (name.endsWith('.rs')) {
          const production = read(path).split('#[cfg(test)]')[0] ?? '';
          for (const handler of production.split('pub(crate) async fn ').slice(1))
            if (launchers.some((launcher) => handler.includes(defined(launcher))))
              handlers.add(defined(handler.split('(')[0]).trim());
        }
      }
    }
    expect(handlers.size).toBeGreaterThanOrEqual(5);

    const lib = read(join(server, 'lib.rs'));
    const launching = new Set<string>();
    for (const match of lib.matchAll(/\.route\(\s*"([^"]+)",([\s\S]*?)\)\s*\n\s*(?=\.|;)/g)) {
      const [, path, methods] = match;
      if ([...handlers].some((handler) => new RegExp(`\\b${handler}\\b`).test(defined(methods))))
        launching.add(defined(path));
    }
    expect([...launching].sort(), 'add the route to NATIVE_UI_SERVER_ROUTES (HS2-Z5S49Z)').toEqual(
      NATIVE_UI_SERVER_ROUTES.map(({ route }) => route).sort(),
    );
  });
});
