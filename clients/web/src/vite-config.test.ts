import type { ViteDevServer } from 'vite';
import { describe, expect, it, vi } from 'vitest';

import {
  bundleClientBuildId,
  clientBuildIdPlugin,
  devAllowedHosts,
  developmentClientBuildId,
  sourceWatchPlugin,
  stableDevHmr,
  stableDevInjectClientScript,
  stripStableDevClientTag,
  testServerIdentityPlugin,
  viteDependencyIsolation,
} from '../vite.config';

describe('Vite dependency isolation', () => {
  it('disables runtime discovery, pre-bundles the scanned browser dependencies, and uses the stable session cache', () => {
    expect(
      viteDependencyIsolation({ HOTSHEET_WEB_STABLE_DEV: '1', HOTSHEET_VITE_CACHE_DIR: '/tmp/stable-cache' }, () => [
        'kerfjs',
        'lucide',
      ]),
    ).toEqual({
      cacheDir: '/tmp/stable-cache',
      optimizeDeps: { noDiscovery: true, include: ['kerfjs', 'lucide'] },
    });
  });

  it('scans the real browser graph for stable dev by default (HS2-N9RD7X)', () => {
    const include = viteDependencyIsolation({ HOTSHEET_WEB_STABLE_DEV: '1' }).optimizeDeps?.include ?? [];
    expect(include).toContain('kerfjs');
    expect(include).toContain('@xterm/xterm');
  });

  it('isolates a hot test server cache without disabling hot dependency discovery', () => {
    expect(viteDependencyIsolation({ HOTSHEET_VITE_CACHE_DIR: '/tmp/test-cache' })).toEqual({
      cacheDir: '/tmp/test-cache',
    });
    expect(viteDependencyIsolation({})).toEqual({});
  });

  it('HS2-GVSJ5Y ignores a blank cache directory and keeps a relative or absolute one', () => {
    for (const blank of ['', ' ', '\t\n '])
      expect(viteDependencyIsolation({ HOTSHEET_VITE_CACHE_DIR: blank })).toEqual({});
    expect(viteDependencyIsolation({ HOTSHEET_VITE_CACHE_DIR: 'relative/cache' })).toEqual({
      cacheDir: 'relative/cache',
    });
  });

  it('disables HMR only in the frozen stable-dev snapshot (HS2-8JV12R)', () => {
    expect(stableDevHmr({ HOTSHEET_WEB_STABLE_DEV: '1' })).toBe(false);
    expect(stableDevHmr({})).toBeUndefined();
  });

  it('accepts tailnet Host names only for a remote-mode dev host (HS2-747RTD)', () => {
    expect(devAllowedHosts({ HOTSHEET_BROWSER_AUTH_MODE: 'remote' })).toEqual(['.ts.net']);
    expect(devAllowedHosts({ HOTSHEET_BROWSER_AUTH_MODE: 'local' })).toBeUndefined();
    expect(devAllowedHosts({})).toBeUndefined();
  });

  it('turns the source watcher off only when a server asks to keep its port through tree writes (HS2-1AYVAZ)', () => {
    const resolvedWatch = (environment: NodeJS.ProcessEnv) => {
      // A plugin's merged watch options, as the resolved config carries them.
      const config = { server: { watch: { ignored: ['**/target/**'] } } };
      const hook = sourceWatchPlugin(environment).configResolved as (resolved: unknown) => void;
      hook(config);
      return config.server.watch;
    };
    expect(resolvedWatch({ HOTSHEET_VITE_SOURCE_WATCH: 'off' })).toBeNull();
    expect(resolvedWatch({})).toEqual({ ignored: ['**/target/**'] });
    expect(resolvedWatch({ HOTSHEET_VITE_SOURCE_WATCH: '' })).toEqual({ ignored: ['**/target/**'] });
    expect(resolvedWatch({ HOTSHEET_VITE_SOURCE_WATCH: 'on' })).toEqual({ ignored: ['**/target/**'] });
  });

  it('skips the @hono/vite-dev-server client injection only in stable-dev so nothing auto-reloads (HS2-8JV12R)', () => {
    // false → no `<script>import("/@vite/client")</script>`, so no websocket and no connection-loss reload.
    expect(stableDevInjectClientScript({ HOTSHEET_WEB_STABLE_DEV: '1' })).toBe(false);
    // undefined → the dev-server injects the client as usual (npm run dev:hot / Playwright keep HMR).
    expect(stableDevInjectClientScript({})).toBeUndefined();
  });

  it('removes Vite core client tags only from stable-dev index HTML (HS2-8JV12R)', () => {
    const html =
      '<head><script type="module" src="/@vite/client"></script><script type="module" src="/src/main.tsx"></script></head>';
    expect(stripStableDevClientTag(html, { HOTSHEET_WEB_STABLE_DEV: '1' })).toBe(
      '<head><script type="module" src="/src/main.tsx"></script></head>',
    );
    expect(stripStableDevClientTag(html, {})).toBe(html);
    expect(
      stripStableDevClientTag('<script src="/base/@vite/client" type="module"></script><main>ok</main>', {
        HOTSHEET_WEB_STABLE_DEV: '1',
      }),
    ).toBe('<main>ok</main>');
  });
});

describe('client build id stamping (HS2-KPJWBK)', () => {
  type Handler = (html: string, context: { bundle?: Record<string, { type: string; fileName: string }> }) => unknown;
  const handler = (id: string) => {
    const hook = clientBuildIdPlugin(id).transformIndexHtml as { order: string; handler: Handler };
    expect(hook.order).toBe('post');
    return hook.handler;
  };

  it('derives the production id from the hashed bundle names, independent of order', () => {
    const id = bundleClientBuildId(['assets/index-AAA.js', 'assets/index-BBB.css']);
    expect(id).toMatch(/^bundle-[0-9a-f]{16}$/);
    expect(bundleClientBuildId(['assets/index-BBB.css', 'assets/index-AAA.js'])).toBe(id);
    expect(bundleClientBuildId(['assets/index-CCC.js', 'assets/index-BBB.css'])).not.toBe(id);
  });

  it('stamps the bundle id in a build and the process id under the dev server', () => {
    const bundle = {
      'assets/index-AAA.js': { type: 'chunk', fileName: 'assets/index-AAA.js' },
      'assets/index-BBB.css': { type: 'asset', fileName: 'assets/index-BBB.css' },
      'assets/index-AAA.js.map': { type: 'asset', fileName: 'assets/index-AAA.js.map' },
      'favicon.svg': { type: 'asset', fileName: 'favicon.svg' },
    };
    expect(handler('dev-x')('<html></html>', { bundle })).toEqual([
      {
        tag: 'meta',
        attrs: {
          name: 'hotsheet-client-build',
          content: bundleClientBuildId(['assets/index-AAA.js', 'assets/index-BBB.css']),
        },
        injectTo: 'head',
      },
    ]);
    expect(handler('dev-x')('<html></html>', {})).toEqual([
      { tag: 'meta', attrs: { name: 'hotsheet-client-build', content: 'dev-x' }, injectTo: 'head' },
    ]);
  });

  it('gives each development server process its own id', () => {
    expect(developmentClientBuildId(36, 'ab12cd34')).toBe('dev-10-ab12cd34');
    expect(developmentClientBuildId()).not.toBe(developmentClientBuildId());
  });
});

describe('test server identity readiness (HS2-BJ00D1, HS2-15EYK1)', () => {
  type Middleware = (
    request: { url?: string },
    response: { statusCode: number; end: () => void },
    next: () => void,
  ) => void;

  function serve(environment: NodeJS.ProcessEnv, warm: () => Promise<unknown>) {
    let middleware: Middleware | undefined;
    const warn = vi.fn();
    const server = {
      middlewares: {
        use: (handler: Middleware) => {
          middleware = handler;
        },
      },
      config: { logger: { warn } },
    } as unknown as ViteDevServer;
    const plugin = testServerIdentityPlugin(environment, warm);
    (plugin.configureServer as (server: ViteDevServer) => void)(server);
    const status = (url: string) => {
      const response = { statusCode: 0, end: () => undefined };
      const next = vi.fn();
      middleware!({ url }, response, next);
      return next.mock.calls.length > 0 ? 'next' : response.statusCode;
    };
    return { status, warn };
  }

  it('answers 503 until the module graph is warm, warms once, then answers 200', async () => {
    let finish!: () => void;
    const warm = vi.fn(() => new Promise<void>((resolve) => (finish = resolve)));
    const { status } = serve({ HOTSHEET_WEB_STABLE_DEV: '1', HOTSHEET_WEB_TEST_SERVER_ID: 'own' }, warm);
    expect(status('/__hotsheet-test-server/own')).toBe(503);
    expect(status('/__hotsheet-test-server/own?again')).toBe(503);
    expect(status('/__hotsheet-test-server/other')).toBe(404);
    expect(status('/src/main.tsx')).toBe('next');
    expect(warm).toHaveBeenCalledTimes(1);
    finish();
    await vi.waitFor(() => {
      expect(status('/__hotsheet-test-server/own')).toBe(200);
    });
    expect(warm).toHaveBeenCalledTimes(1);
  });

  it('a foreign identity request never starts the warm-up', () => {
    const warm = vi.fn(() => Promise.resolve());
    const { status } = serve({ HOTSHEET_WEB_STABLE_DEV: '1', HOTSHEET_WEB_TEST_SERVER_ID: 'own' }, warm);
    expect(status('/__hotsheet-test-server/other')).toBe(404);
    expect(warm).not.toHaveBeenCalled();
  });

  it('becomes ready after a failed warm-up and logs the failure', async () => {
    const { status, warn } = serve({ HOTSHEET_WEB_STABLE_DEV: '1', HOTSHEET_WEB_TEST_SERVER_ID: 'own' }, () =>
      Promise.reject(new Error('transform failed')),
    );
    expect(status('/__hotsheet-test-server/own')).toBe(503);
    await vi.waitFor(() => {
      expect(status('/__hotsheet-test-server/own')).toBe(200);
    });
    expect(warn).toHaveBeenCalledWith(expect.stringContaining('transform failed'));
  });

  it('a hot dev server answers at once without warming, and an id-less server answers 404', () => {
    const warm = vi.fn(() => Promise.resolve());
    expect(serve({ HOTSHEET_WEB_TEST_SERVER_ID: 'own' }, warm).status('/__hotsheet-test-server/own')).toBe(200);
    expect(serve({ HOTSHEET_WEB_STABLE_DEV: '1' }, warm).status('/__hotsheet-test-server/own')).toBe(404);
    expect(warm).not.toHaveBeenCalled();
  });
});
