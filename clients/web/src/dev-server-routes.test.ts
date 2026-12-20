import { describe, expect, it } from 'vitest';

import { devServerRouteExclude } from './dev-server-routes';

describe('development server route boundary', () => {
  it.each([
    '/ux-demo',
    '/__hotsheet/checkouts',
    '/__hotsheet/registered-projects',
    '/__hotsheet/registered-projects/web-1',
    '/__hotsheet/dev/latency',
    '/__hotsheet/folders/choose',
    '/__hotsheet/conversation-exports/open',
    '/__hotsheet/projects/open',
    '/__hotsheet/server/recover-unhealthy',
    '/__hotsheet/project-api/project/tickets',
    '/__hotsheet/remote-auth/mode',
  ])('passes %s through to the Hono bridge', (path) => {
    expect(devServerRouteExclude.test(path)).toBe(false);
  });

  it.each([
    '/__hotsheet/remote/projects/open',
    '/__hotsheet/remote/projects/migration-jobs',
    '/__hotsheet/remote/projects/migration-jobs?root=synthetic&after=2',
  ])('HS2-HPFVMH passes %s to the registered bridge handler', (path) => {
    expect(devServerRouteExclude.test(path)).toBe(false);
  });

  it.each(['/__hotsheet/server-start', '/__hotsheet/server-start?after=3&wait_ms=20000'])(
    'HS2-EVNG66 passes the launch screen start route %s to the bridge',
    (path) => {
      expect(devServerRouteExclude.test(path)).toBe(false);
    },
  );

  it.each([
    '/',
    '/src/main.tsx',
    '/__hotsheet/not-a-route',
    '/__hotsheet/server-started',
    // HS2-AD0BXV removed the legacy change long-poll mux.
    '/__hotsheet/change-mux/poll',
    '/__hotsheet/remote/projects/opening',
    '/__hotsheet/remote/projects/migration-jobs-archive',
  ])('leaves %s with Vite', (path) => {
    expect(devServerRouteExclude.test(path)).toBe(true);
  });
});
