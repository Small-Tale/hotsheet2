import { once } from 'node:events';
import { existsSync, readdirSync, readFileSync, statSync, utimesSync } from 'node:fs';
import { chmod, mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { Agent, request as httpRequest } from 'node:http';
import { request as httpsRequest } from 'node:https';
import { tmpdir } from 'node:os';
import { basename, dirname, relative, resolve, sep } from 'node:path';

import { Hono } from 'hono';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import WebSocket, { WebSocketServer } from 'ws';

import { spawnSync } from './child-process';
import { CLIENT_BUILD_META_NAME } from './client-build';
import { DESKTOP_STORAGE_PATH } from './desktop-storage-contract';
import { generationReferences, GENERATIONS_DIR } from './host-generations';
import {
  binaryRevisionStatus,
  clientReadyFile,
  createLocalHostApp,
  desktopStorageDirectoryFrom,
  LOCAL_HOST_SNAPSHOTS_DIR,
  localHostTlsFrom,
  mcpBinaryEnvironment,
  missingBuildGuard,
  pruneOrphanedLocalHostSnapshots,
  releaseBinaryEnvironment,
  RETIRED_SNAPSHOT_RETENTION_MS,
  REVISION_PROBE_CEILING_MS,
  snapshotLocalHostArtifacts,
  stampBrowserAuthMode,
  startLocalHost,
} from './local-host';
import { projectSessionRegistry } from './project-bridge';
import { CHANNEL_MUX_PATH } from './realtime-channel-mux';
import { webSocketRawText } from './terminal-ws-bridge';
import { defined } from './test-defined';

/** The generation folder holding a pinned binary (HS2-AAG6JM). */
const generationRoot = (binary: string) => dirname(dirname(binary));

describe('local production host (HS2-587N4D)', () => {
  let dist: string;
  beforeAll(async () => {
    dist = await mkdtemp(resolve(tmpdir(), 'hs-local-host-'));
    await mkdir(resolve(dist, 'assets'));
    await writeFile(resolve(dist, 'index.html'), '<!doctype html><title>Hot Sheet</title>');
    await writeFile(resolve(dist, 'assets', 'app-abc123.js'), 'console.log(1)');
    await writeFile(resolve(dist, 'manifest.webmanifest'), '{}');
  });
  afterAll(async () => {
    await rm(dist, { recursive: true, force: true });
  });
  const app = () => {
    const bridge = new Hono();
    bridge.get('/__hotsheet/checkouts', (context) => context.json([{ id: 'one' }]));
    bridge.get('/ux-demo', (context) => context.text('catalog'));
    return createLocalHostApp(dist, bridge);
  };

  it('routes the bridge, immutable assets, other static files, and client routes to the document', async () => {
    const host = app();
    expect(await (await host.request('/__hotsheet/checkouts')).json()).toEqual([{ id: 'one' }]);
    const asset = await host.request('/assets/app-abc123.js');
    expect(asset.status).toBe(200);
    expect(asset.headers.get('cache-control')).toBe('public, max-age=31536000, immutable');
    expect((await host.request('/manifest.webmanifest')).status).toBe(200);
    for (const path of ['/', '/some/client/route']) {
      const document = await host.request(path);
      expect(document.status).toBe(200);
      expect(await document.text()).toContain('<title>Hot Sheet</title>');
    }
    // HS2-XXENE2: every path that returns the application document revalidates.
    for (const path of ['/', '/index.html', '/some/client/route']) {
      expect((await host.request(path)).headers.get('cache-control')).toBe('no-cache');
      expect((await host.request(path, { method: 'HEAD' })).headers.get('cache-control')).toBe('no-cache');
    }
    // Other static files keep their default caching; hashed assets stay immutable.
    expect((await host.request('/manifest.webmanifest')).headers.get('cache-control')).toBeNull();
  });

  it('serves the built catalog document by default (HS2-EF4BGZ)', async () => {
    const host = app();
    for (const path of ['/ux-demo', '/ux-demo?component=tag-chip', '/ux-demo/', '/ux-demo/example']) {
      const response = await host.request(path);
      expect(response.status).toBe(200);
      expect(response.headers.get('cache-control')).toBe('no-cache');
      expect(await response.text()).toContain('<title>Hot Sheet</title>');
    }
    const head = await host.request('/ux-demo', { method: 'HEAD' });
    expect(head.status).toBe(200);
    expect(head.headers.get('cache-control')).toBe('no-cache');
    expect(await head.text()).toBe('');
    expect((await host.request('/ux-demo', { method: 'POST' })).status).toBe(404);
    expect((await host.request('/ux-demos')).status).toBe(200);
    expect((await host.request('/assets/missing.js')).status).toBe(404);
  });

  it('stamps the browser auth mode on the catalog document', async () => {
    const built = await mkdtemp(resolve(tmpdir(), 'hs-local-host-ux-demo-'));
    try {
      await writeFile(
        resolve(built, 'index.html'),
        '<!doctype html><html><head><title>Hot Sheet</title></head></html>',
      );
      const host = createLocalHostApp(built, new Hono());
      const document = await (await host.request('/ux-demo')).text();
      expect(document).toContain('<meta name="hotsheet-browser-auth" content="local">');
      expect(document).not.toContain('hotsheet-features');
    } finally {
      await rm(built, { recursive: true, force: true });
    }
  });

  it('answers 404 when the built catalog document is absent (HS2-EF4BGZ)', async () => {
    const host = createLocalHostApp(resolve(dist, 'assets'), new Hono());
    expect((await host.request('/ux-demo')).status).toBe(404);
  });
});

describe('desktop storage directory override (HS2-1VF50T)', () => {
  it('treats an unset, empty, or whitespace-only value as unset and keeps any other value as given', () => {
    expect(desktopStorageDirectoryFrom({})).toBeUndefined();
    expect(desktopStorageDirectoryFrom({ HOTSHEET_DESKTOP_STORAGE_DIRECTORY: '' })).toBeUndefined();
    expect(desktopStorageDirectoryFrom({ HOTSHEET_DESKTOP_STORAGE_DIRECTORY: ' ' })).toBeUndefined();
    expect(desktopStorageDirectoryFrom({ HOTSHEET_DESKTOP_STORAGE_DIRECTORY: ' \t\n ' })).toBeUndefined();
    expect(desktopStorageDirectoryFrom({ HOTSHEET_DESKTOP_STORAGE_DIRECTORY: 'relative/prefs' })).toBe(
      'relative/prefs',
    );
    expect(desktopStorageDirectoryFrom({ HOTSHEET_DESKTOP_STORAGE_DIRECTORY: '/abs/prefs' })).toBe('/abs/prefs');
  });

  it('mounts the desktop storage bridge only for a non-blank directory', async () => {
    const root = await mkdtemp(resolve(tmpdir(), 'hs-local-host-storage-')),
      dist = resolve(root, 'dist'),
      storage = resolve(root, 'prefs'),
      url = `http://127.0.0.1:4175${DESKTOP_STORAGE_PATH}`;
    try {
      await mkdir(dist);
      await writeFile(resolve(dist, 'index.html'), '<!doctype html><title>Hot Sheet</title>');
      for (const blank of [undefined, '', ' ', '\t']) {
        const response = await createLocalHostApp(dist, new Hono(), blank).request(url);
        // Without the bridge the path falls through to the client document, and no directory is made.
        expect(response.headers.get('content-type')).toContain('text/html');
      }
      expect(existsSync(resolve(process.cwd(), ' '))).toBe(false);
      const mounted = await createLocalHostApp(dist, new Hono(), storage).request(url);
      expect(mounted.status).toBe(200);
      expect(await mounted.json()).toEqual([]);
      expect(statSync(storage).isDirectory()).toBe(true);
    } finally {
      await rm(root, { recursive: true, force: true });
    }
  });
});

describe.skipIf(process.platform === 'win32')('revision probe of a slow first launch (HS2-B74N07)', () => {
  const revision = 'a'.repeat(40),
    status = JSON.stringify({ build_revision: revision, source_revision: revision, source_stale: false });
  let root: string;
  beforeAll(async () => {
    root = await mkdtemp(resolve(tmpdir(), 'hs-revision-probe-'));
  });
  afterAll(async () => {
    await rm(root, { recursive: true, force: true });
  });
  /** A fake binary: a shell script in the temp dir, never a real Hot Sheet binary. */
  const fake = async (path: string, body: string) => {
    await mkdir(dirname(path), { recursive: true });
    await writeFile(path, `#!/bin/sh\n${body}\n`);
    await chmod(path, 0o755);
    return path;
  };
  const timed = <T>(run: () => T) => {
    const started = performance.now(),
      value = run();
    return { value, elapsed: performance.now() - started };
  };

  it('waits for a live child that is slow to start instead of a short deadline', async () => {
    // macOS measured 3.6 s for a fresh copy's first launch under load; the old bound was 10 s.
    expect(REVISION_PROBE_CEILING_MS).toBeGreaterThanOrEqual(60_000);
    const slow = await fake(resolve(root, 'slow'), `sleep 1.5\necho '${status}'`);
    const { value, elapsed } = timed(() => binaryRevisionStatus(slow));
    expect(value).toEqual(JSON.parse(status));
    expect(elapsed).toBeGreaterThanOrEqual(1_400);
  });

  it('fails fast once the child exits, and the ceiling still stops a child that never exits', async () => {
    const failing = await fake(resolve(root, 'failing'), `echo '${status}'\nexit 3`);
    const failed = timed(() => binaryRevisionStatus(failing));
    expect(failed.value).toBeUndefined();
    expect(failed.elapsed).toBeLessThan(5_000);
    const garbage = await fake(resolve(root, 'garbage'), 'echo not-json');
    expect(binaryRevisionStatus(garbage)).toBeUndefined();
    expect(binaryRevisionStatus(resolve(root, 'missing'))).toBeUndefined();
    const hung = await fake(resolve(root, 'hung'), 'exec sleep 30');
    const stopped = timed(() => binaryRevisionStatus(hung, true, 300));
    expect(stopped.value).toBeUndefined();
    expect(stopped.elapsed).toBeLessThan(5_000);
  });

  it('selects a current binary whose first launch is slow through the shipped selection', async () => {
    const repo = resolve(root, 'repo');
    await fake(resolve(repo, 'target/release/hotsheet-server'), `sleep 1.5\necho '${status}'`);
    await fake(resolve(repo, 'target/release/hotsheet-cli'), `echo '${status}'`);
    await fake(resolve(repo, 'target/release/hotsheet-migrate'), `echo '${status}'`);
    expect(releaseBinaryEnvironment(repo, {}, existsSync, undefined, 'linux')).toEqual({
      HOTSHEET_SERVER_BIN: resolve(repo, 'target/release/hotsheet-server'),
      HOTSHEET_CLI_BIN: resolve(repo, 'target/release/hotsheet-cli'),
      HOTSHEET_MIGRATE_BIN: resolve(repo, 'target/release/hotsheet-migrate'),
      HOT_SHEET_BUILD_REVISION: revision,
    });
  });
});

describe('client ready file (HS2-GVSJ5Y)', () => {
  it('treats unset, empty, and whitespace-only values as no ready file and uses any other as given', () => {
    for (const blank of [undefined, '', ' ', '\t\n '])
      expect(clientReadyFile({ HOTSHEET_CLIENT_READY_FILE: blank })).toBeUndefined();
    expect(clientReadyFile({})).toBeUndefined();
    expect(clientReadyFile({ HOTSHEET_CLIENT_READY_FILE: 'relative/ready.json' })).toBe('relative/ready.json');
    expect(clientReadyFile({ HOTSHEET_CLIENT_READY_FILE: '/tmp/ready.json' })).toBe('/tmp/ready.json');
  });
});

describe('production browser auth mode (HS2-7DBJMS)', () => {
  it('stamps the running host mode into the same built document', () => {
    const built = '<!doctype html><head><meta name="hotsheet-browser-auth" content="local"></head>';
    expect(stampBrowserAuthMode(built, true)).toContain('name="hotsheet-browser-auth" content="remote"');
    expect(stampBrowserAuthMode(built, false)).toContain('name="hotsheet-browser-auth" content="local"');
    expect(stampBrowserAuthMode(built, true).match(/name="hotsheet-browser-auth"/g)).toHaveLength(1);
    const backToLocal = stampBrowserAuthMode(stampBrowserAuthMode(built, true), false);
    expect(backToLocal).toBe(built);
  });
});

describe('local host client build announcement (HS2-KPJWBK)', () => {
  let dist: string, home: string;
  const previousHome = process.env.HOTSHEET_HOME;
  beforeAll(async () => {
    dist = await mkdtemp(resolve(tmpdir(), 'hs-local-host-build-'));
    // Client discovery writes under HOTSHEET_HOME; never touch the developer's real home.
    home = await mkdtemp(resolve(tmpdir(), 'hs-local-host-home-'));
    process.env.HOTSHEET_HOME = home;
  });
  afterAll(async () => {
    if (previousHome === undefined) delete process.env.HOTSHEET_HOME;
    else process.env.HOTSHEET_HOME = previousHome;
    await rm(dist, { recursive: true, force: true });
    await rm(home, { recursive: true, force: true });
  });
  const stamp = (id: string) =>
    writeFile(
      resolve(dist, 'index.html'),
      `<!doctype html><head><meta name="${CLIENT_BUILD_META_NAME}" content="${id}"></head>`,
    );
  /**
   * Start a real host, open one channel socket through its bridge to a synthetic project server, and
   * return the build the bridge added to the channel's `welcome` (HS2-00JF6R; the legacy change mux
   * that announced it before was removed with HS2-AD0BXV).
   */
  const announcedAfterStart = async (): Promise<unknown> => {
    const upstream = new WebSocketServer({ port: 0, host: '127.0.0.1' });
    await once(upstream, 'listening');
    upstream.on('connection', (socket) => {
      socket.send(JSON.stringify({ type: 'welcome', protocol: 1, epoch: 'E1', seq: 0, heartbeat_ms: 20_000 }));
    });
    const upstreamAddress = upstream.address();
    if (!upstreamAddress || typeof upstreamAddress === 'string') throw new Error('missing upstream address');
    const registry = projectSessionRegistry();
    registry.set('build-fixture', { url: `http://127.0.0.1:${upstreamAddress.port}`, secret: 'synthetic-secret' });
    const server = await startLocalHost({ port: 0, distRoot: dist });
    try {
      const address = server.address();
      if (!address || typeof address === 'string') throw new Error('missing host address');
      const browser = new WebSocket(
        `ws://127.0.0.1:${address.port}/__hotsheet/project-api/build-fixture/rt/tickets/ws`,
      );
      const answer = once(browser, 'message');
      const [data] = (await answer) as [WebSocket.RawData];
      browser.close();
      await once(browser, 'close');
      return (JSON.parse(webSocketRawText(data)) as { client_build?: unknown }).client_build;
    } finally {
      registry.delete('build-fixture');
      server.closeAllConnections();
      await new Promise((resolveClose) => server.close(resolveClose));
      for (const client of upstream.clients) client.terminate();
      await new Promise((resolveClose) => {
        upstream.close(resolveClose);
      });
    }
  };

  it('announces the pinned dist build, and a restart onto a newer dist announces the new one', async () => {
    await stamp('bundle-first');
    expect(await announcedAfterStart()).toBe('bundle-first');
    // Restarting onto the same dist announces the same build: an open page raises nothing.
    expect(await announcedAfterStart()).toBe('bundle-first');
    await stamp('bundle-second');
    expect(await announcedAfterStart()).toBe('bundle-second');
    // An unstamped dist (an older build) announces nothing.
    await writeFile(resolve(dist, 'index.html'), '<!doctype html><title>Hot Sheet</title>');
    expect(await announcedAfterStart()).toBeUndefined();
  });

  it('HS2-B8V0NT HS2-747RTD sends the stamped document with its own length, so a keep-alive proxy stays in step', async () => {
    await writeFile(resolve(dist, 'index.html'), '<!doctype html><head><title>Hot Sheet</title></head>');
    const server = await startLocalHost({ port: 0, distRoot: dist });
    // One connection for every request, like Tailscale Serve's reverse proxy.
    const agent = new Agent({ keepAlive: true, maxSockets: 1 });
    try {
      const address = server.address();
      if (!address || typeof address === 'string') throw new Error('missing host address');
      const get = (path: string) =>
        new Promise<{ length?: string; body: string }>((resolveRequest, reject) => {
          const request = httpRequest(`http://127.0.0.1:${address.port}${path}`, { agent }, (response) => {
            let body = '';
            response.setEncoding('utf8');
            response.on('data', (chunk: string) => (body += chunk));
            response.on('end', () => {
              resolveRequest({ length: response.headers['content-length'], body });
            });
          });
          request.on('error', reject);
          request.end();
        });
      for (const path of ['/', '/index.html', '/a/client/route', '/']) {
        const { length, body } = await get(path);
        expect(body).toContain('<meta name="hotsheet-browser-auth" content="local">');
        if (length !== undefined) expect(Number(length)).toBe(Buffer.byteLength(body));
      }
    } finally {
      agent.destroy();
      server.closeAllConnections();
      await new Promise((resolveClose) => server.close(resolveClose));
    }
  });

  it('HS2-VZDF1S binds a distinct port when another production host is already listening', async () => {
    const first = await startLocalHost({ port: 0, distRoot: dist });
    try {
      const occupied = first.address();
      if (!occupied || typeof occupied === 'string') throw new Error('missing first host address');
      await expect(startLocalHost({ port: occupied.port, distRoot: dist })).rejects.toMatchObject({
        code: 'EADDRINUSE',
      });

      const second = await startLocalHost({ port: 0, distRoot: dist });
      try {
        const address = second.address();
        if (!address || typeof address === 'string') throw new Error('missing second host address');
        expect(address.port).toBeGreaterThan(0);
        expect(address.port).not.toBe(occupied.port);
      } finally {
        await new Promise((resolveClose) => second.close(resolveClose));
      }
    } finally {
      await new Promise((resolveClose) => first.close(resolveClose));
    }
  });
});

describe('direct TLS browser host (HS2-747RTD)', () => {
  it('needs both PEM paths, reads them, and names only the path of an unreadable file', () => {
    const read = (path: string) => {
      if (path.endsWith('missing.pem')) throw Object.assign(new Error('secret-free'), { code: 'ENOENT' });
      return Buffer.from(`pem:${path}`);
    };
    expect(localHostTlsFrom(undefined, undefined, read)).toBeUndefined();
    expect(localHostTlsFrom(' ', '', read)).toBeUndefined();
    expect(() => localHostTlsFrom('/c.pem', undefined, read)).toThrow('both --tls-cert');
    expect(() => localHostTlsFrom(undefined, '/k.pem', read)).toThrow('both --tls-cert');
    expect(() => localHostTlsFrom('/c.pem', '/missing.pem', read)).toThrow(
      'Cannot read the TLS private key at /missing.pem (ENOENT).',
    );
    expect(localHostTlsFrom('/c.pem', '/k.pem', read)).toEqual({
      cert: Buffer.from('pem:/c.pem'),
      key: Buffer.from('pem:/k.pem'),
    });
  });

  const openssl = spawnSync('openssl', ['version'], { encoding: 'utf8' });
  describe.skipIf(openssl.status !== 0)('with a real certificate', () => {
    let dist: string, home: string, certificate: Buffer, key: Buffer;
    const previousHome = process.env.HOTSHEET_HOME;
    beforeAll(async () => {
      dist = await mkdtemp(resolve(tmpdir(), 'hs-local-host-tls-'));
      home = await mkdtemp(resolve(tmpdir(), 'hs-local-host-tls-home-'));
      process.env.HOTSHEET_HOME = home;
      await writeFile(resolve(dist, 'index.html'), '<!doctype html><head><title>Hot Sheet</title></head>');
      const made = spawnSync(
        'openssl',
        [
          'req',
          '-x509',
          '-newkey',
          'ec',
          '-pkeyopt',
          'ec_paramgen_curve:prime256v1',
          '-nodes',
          '-days',
          '1',
          '-subj',
          '/CN=127.0.0.1',
          '-addext',
          'subjectAltName=IP:127.0.0.1',
          '-keyout',
          resolve(home, 'key.pem'),
          '-out',
          resolve(home, 'cert.pem'),
        ],
        { encoding: 'utf8' },
      );
      if (made.status !== 0) throw new Error(`openssl failed: ${String(made.stderr)}`);
      ({ cert: certificate, key } = localHostTlsFrom(resolve(home, 'cert.pem'), resolve(home, 'key.pem'))!);
    });
    afterAll(async () => {
      if (previousHome === undefined) delete process.env.HOTSHEET_HOME;
      else process.env.HOTSHEET_HOME = previousHome;
      await rm(dist, { recursive: true, force: true });
      await rm(home, { recursive: true, force: true });
    });

    it('serves the document over HTTPS, upgrades WSS on the same port, and publishes an https origin', async () => {
      const server = await startLocalHost({ port: 0, distRoot: dist, tls: { cert: certificate, key } });
      try {
        const address = server.address();
        if (!address || typeof address === 'string') throw new Error('missing host address');
        const origin = `https://127.0.0.1:${address.port}`;
        const document = await new Promise<{ status?: number; body: string }>((resolveRequest, reject) => {
          const request = httpsRequest(`${origin}/`, { ca: certificate }, (response) => {
            let body = '';
            response.setEncoding('utf8');
            response.on('data', (chunk: string) => (body += chunk));
            response.on('end', () => {
              resolveRequest({ status: response.statusCode, body });
            });
          });
          request.on('error', reject);
          request.end();
        });
        expect(document.status).toBe(200);
        expect(document.body).toContain('<meta name="hotsheet-browser-auth" content="local">');

        const browser = new WebSocket(`wss://127.0.0.1:${address.port}${CHANNEL_MUX_PATH}`, { ca: certificate });
        await once(browser, 'open');
        browser.close();
        await once(browser, 'close');

        const published = JSON.parse(readFileSync(resolve(home, 'client.json'), 'utf8')) as { url: string };
        expect(published.url).toBe(origin);
      } finally {
        server.closeAllConnections();
        await new Promise((resolveClose) => server.close(resolveClose));
      }
    });
  });
});

describe('release binaries for the production host (HS2-D2JQ9A)', () => {
  const root = resolve(tmpdir(), 'synthetic-repo'),
    executable = (name: string, platform = process.platform) => `${name}${platform === 'win32' ? '.exe' : ''}`,
    release = (name: string, platform = process.platform) =>
      resolve(root, 'target/release', executable(name, platform)),
    debug = (name: string, platform = process.platform) => resolve(root, 'target/debug', executable(name, platform)),
    built =
      (...names: string[]) =>
      (path: string) =>
        names.some((name) => path === release(name) || path === debug(name)),
    current = () => ({
      build_revision: 'source-sha256:current',
      source_revision: 'source-sha256:current',
      source_stale: false,
    });

  it('selects only matching Windows executables from one source revision (HS2-NRYAXT)', () => {
    const names = ['hotsheet-server', 'hotsheet-cli', 'hotsheet-migrate'];
    const windowsBinaries = new Set(names.map((name) => debug(name, 'win32')));
    const selected = releaseBinaryEnvironment(root, {}, (path) => windowsBinaries.has(path), current, 'win32');
    expect(selected).toEqual({
      HOTSHEET_SERVER_BIN: debug('hotsheet-server', 'win32'),
      HOTSHEET_CLI_BIN: debug('hotsheet-cli', 'win32'),
      HOTSHEET_MIGRATE_BIN: debug('hotsheet-migrate', 'win32'),
      HOT_SHEET_BUILD_REVISION: 'source-sha256:current',
    });
    expect(() =>
      releaseBinaryEnvironment(
        root,
        {},
        (path) => windowsBinaries.has(path),
        (path) =>
          path === debug('hotsheet-migrate', 'win32')
            ? { build_revision: 'source-sha256:other', source_revision: 'source-sha256:other', source_stale: false }
            : current(),
        'win32',
      ),
    ).toThrow('No current Hot Sheet hotsheet-migrate binary');
  });

  it('prefers current release binaries', () => {
    expect(
      releaseBinaryEnvironment(root, {}, built('hotsheet-server', 'hotsheet-cli', 'hotsheet-migrate'), current),
    ).toEqual({
      HOTSHEET_SERVER_BIN: release('hotsheet-server'),
      HOTSHEET_CLI_BIN: release('hotsheet-cli'),
      HOTSHEET_MIGRATE_BIN: release('hotsheet-migrate'),
      HOT_SHEET_BUILD_REVISION: 'source-sha256:current',
    });
  });

  it('hashes the source tree once and reads only embedded revisions after that (HS2-7JGDCC)', () => {
    const probes: Array<[string, boolean]> = [];
    const selected = releaseBinaryEnvironment(
      root,
      {},
      built('hotsheet-server', 'hotsheet-cli', 'hotsheet-migrate'),
      (path, full) => {
        probes.push([path, full]);
        if (path === release('hotsheet-server') || path === release('hotsheet-migrate'))
          return full
            ? { build_revision: 'old', source_revision: 'source-sha256:current', source_stale: true }
            : { build_revision: 'old' };
        return full ? current() : { build_revision: 'source-sha256:current' };
      },
    );
    expect(selected).toEqual({
      HOTSHEET_SERVER_BIN: debug('hotsheet-server'),
      HOTSHEET_CLI_BIN: release('hotsheet-cli'),
      HOTSHEET_MIGRATE_BIN: debug('hotsheet-migrate'),
      HOT_SHEET_BUILD_REVISION: 'source-sha256:current',
    });
    // The stale release server's source revision is not trusted (HS2-02RXF1), so the debug server
    // runs the one full probe that the rest reuse.
    expect(probes).toEqual([
      [release('hotsheet-server'), true],
      [debug('hotsheet-server'), true],
      [release('hotsheet-cli'), false],
      [release('hotsheet-migrate'), false],
      [debug('hotsheet-migrate'), false],
    ]);
  });

  it('selects the current debug group past a stale release server from another worktree (HS2-02RXF1)', () => {
    // The release server was built in another worktree: its full probe hashes that worktree's
    // source root, which differs from this checkout's. Only the debug group matches this source.
    const foreign = 'source-sha256:other-worktree',
      local = 'source-sha256:current';
    const builds = new Map([
      [release('hotsheet-server'), 'source-sha256:older-other-worktree'],
      [release('hotsheet-cli'), 'source-sha256:older-other-worktree'],
      [release('hotsheet-migrate'), 'source-sha256:older-other-worktree'],
      [debug('hotsheet-server'), local],
      [debug('hotsheet-cli'), local],
      [debug('hotsheet-migrate'), local],
    ]);
    const probes: Array<[string, boolean]> = [];
    const selected = releaseBinaryEnvironment(
      root,
      {},
      built('hotsheet-server', 'hotsheet-cli', 'hotsheet-migrate'),
      (path, full) => {
        probes.push([path, full]);
        const build_revision = builds.get(path)!;
        if (!full) return { build_revision };
        const source_revision = path.includes('target/release') ? foreign : local;
        return { build_revision, source_revision, source_stale: build_revision !== source_revision };
      },
    );
    expect(selected).toEqual({
      HOTSHEET_SERVER_BIN: debug('hotsheet-server'),
      HOTSHEET_CLI_BIN: debug('hotsheet-cli'),
      HOTSHEET_MIGRATE_BIN: debug('hotsheet-migrate'),
      HOT_SHEET_BUILD_REVISION: local,
    });
    // The validated debug server establishes the revision; the remaining candidates read only their
    // embedded revision, and the stale release companions are rejected by it.
    expect(probes).toEqual([
      [release('hotsheet-server'), true],
      [debug('hotsheet-server'), true],
      [release('hotsheet-cli'), false],
      [debug('hotsheet-cli'), false],
      [release('hotsheet-migrate'), false],
      [debug('hotsheet-migrate'), false],
    ]);
  });

  it('falls back to current debug companions when release generations are stale', () => {
    expect(
      releaseBinaryEnvironment(root, {}, built('hotsheet-server', 'hotsheet-cli', 'hotsheet-migrate'), (path) =>
        path === release('hotsheet-cli') || path === release('hotsheet-migrate')
          ? { build_revision: 'old', source_revision: 'source-sha256:current', source_stale: true }
          : current(),
      ),
    ).toEqual({
      HOTSHEET_SERVER_BIN: release('hotsheet-server'),
      HOTSHEET_CLI_BIN: debug('hotsheet-cli'),
      HOTSHEET_MIGRATE_BIN: debug('hotsheet-migrate'),
      HOT_SHEET_BUILD_REVISION: 'source-sha256:current',
    });
  });

  it('uses current debug binaries when the release server is stale', () => {
    expect(
      releaseBinaryEnvironment(root, {}, built('hotsheet-server', 'hotsheet-cli', 'hotsheet-migrate'), (path) =>
        path === release('hotsheet-server')
          ? { build_revision: 'old', source_revision: 'source-sha256:current', source_stale: true }
          : current(),
      ),
    ).toEqual({
      HOTSHEET_SERVER_BIN: debug('hotsheet-server'),
      HOTSHEET_CLI_BIN: release('hotsheet-cli'),
      HOTSHEET_MIGRATE_BIN: release('hotsheet-migrate'),
      HOT_SHEET_BUILD_REVISION: 'source-sha256:current',
    });
  });

  it('rejects stale release and debug servers before opening a project', () => {
    expect(() =>
      releaseBinaryEnvironment(root, {}, built('hotsheet-server'), () => ({
        build_revision: 'old',
        source_revision: 'current',
        source_stale: true,
      })),
    ).toThrow('No current Hot Sheet hotsheet-server binary');
  });

  it('rejects a stale companion even when its server is current', () => {
    expect(() =>
      releaseBinaryEnvironment(root, {}, built('hotsheet-server', 'hotsheet-cli', 'hotsheet-migrate'), (path) =>
        path.includes('hotsheet-migrate') ? undefined : current(),
      ),
    ).toThrow('No current Hot Sheet hotsheet-migrate binary');
  });

  it('rejects a companion from a different current source snapshot', () => {
    expect(() =>
      releaseBinaryEnvironment(root, {}, built('hotsheet-server', 'hotsheet-cli', 'hotsheet-migrate'), (path) =>
        path.includes('hotsheet-cli')
          ? { build_revision: 'source-sha256:other', source_revision: 'source-sha256:other', source_stale: false }
          : current(),
      ),
    ).toThrow('No current Hot Sheet hotsheet-cli binary');
  });

  it('keeps explicit overrides and skips binaries that are not built', () => {
    expect(
      releaseBinaryEnvironment(
        root,
        { HOTSHEET_SERVER_BIN: '/custom/server' },
        built('hotsheet-cli', 'hotsheet-migrate'),
        current,
      ),
    ).toEqual({ HOTSHEET_CLI_BIN: release('hotsheet-cli'), HOTSHEET_MIGRATE_BIN: release('hotsheet-migrate') });
    expect(
      releaseBinaryEnvironment(
        root,
        { HOTSHEET_CLI_BIN: '/custom/cli' },
        built('hotsheet-server', 'hotsheet-migrate'),
        current,
      ),
    ).toEqual({
      HOTSHEET_SERVER_BIN: release('hotsheet-server'),
      HOTSHEET_MIGRATE_BIN: release('hotsheet-migrate'),
      HOT_SHEET_BUILD_REVISION: 'source-sha256:current',
    });
  });

  it('HS2-GVSJ5Y selects a binary for an unset, empty, or whitespace-only override and keeps any other', () => {
    const all = built('hotsheet-server', 'hotsheet-cli', 'hotsheet-migrate');
    const selected = {
      HOTSHEET_SERVER_BIN: release('hotsheet-server'),
      HOTSHEET_CLI_BIN: release('hotsheet-cli'),
      HOTSHEET_MIGRATE_BIN: release('hotsheet-migrate'),
      HOT_SHEET_BUILD_REVISION: 'source-sha256:current',
    };
    for (const blank of [undefined, '', ' ', '\t\n ']) {
      const environment = { HOTSHEET_SERVER_BIN: blank, HOTSHEET_CLI_BIN: blank, HOTSHEET_MIGRATE_BIN: blank };
      expect(releaseBinaryEnvironment(root, environment, all, current)).toEqual(selected);
    }
    for (const explicit of ['relative/hotsheet-cli', '/custom/hotsheet-cli']) {
      expect(releaseBinaryEnvironment(root, { HOTSHEET_CLI_BIN: explicit }, all, current)).toEqual({
        HOTSHEET_SERVER_BIN: release('hotsheet-server'),
        HOTSHEET_MIGRATE_BIN: release('hotsheet-migrate'),
        HOT_SHEET_BUILD_REVISION: 'source-sha256:current',
      });
    }
  });
});

describe('pinned production artifacts (HS2-6VQ5RV)', () => {
  it('HS2-FYXRRM signs the copied server and both CLI copies without touching build outputs', async () => {
    const root = await mkdtemp(resolve(tmpdir(), 'hs-signing-snapshot-')),
      dist = resolve(root, 'dist'),
      server = resolve(root, 'hotsheet-server'),
      cli = resolve(root, 'hotsheet-cli'),
      home = resolve(root, 'home');
    let snapshot: ReturnType<typeof snapshotLocalHostArtifacts> | undefined;
    try {
      await mkdir(dist);
      await writeFile(resolve(dist, 'index.html'), 'host');
      await writeFile(server, 'server build');
      await writeFile(cli, 'cli build');
      const calls: [string, string, string][] = [];
      snapshot = snapshotLocalHostArtifacts(
        dist,
        { HOTSHEET_SERVER_BIN: server, HOTSHEET_CLI_BIN: cli },
        home,
        (source, copy, name) => {
          calls.push([source, copy, name]);
        },
      );
      expect(calls.map(([source, , name]) => [source, name])).toEqual([
        [server, 'hotsheet-server'],
        [cli, 'hotsheet-cli'],
        [cli, 'hotsheet-cli'],
      ]);
      // HS2-AAG6JM: the generation is signed while staged, before it is published under its name.
      const generationBin = dirname(defined(snapshot.environment.HOTSHEET_SERVER_BIN));
      expect(calls[0]?.[1]).toContain(`${sep}.staging-`);
      // HS2-4WMG49: the staged copy carries the platform's executable name (`.exe` on Windows).
      const serverName = `hotsheet-server${process.platform === 'win32' ? '.exe' : ''}`;
      expect(calls[0]?.[1].endsWith(`${sep}bin${sep}${serverName}`)).toBe(true);
      expect(calls[1]?.[1]).toContain(`${sep}.staging-`);
      expect(dirname(defined(snapshot.environment.HOTSHEET_CLI_BIN))).toBe(generationBin);
      expect(calls[2]?.[1]).toContain(`${sep}.hook-cli-`);
      expect(readFileSync(server, 'utf8')).toBe('server build');
      expect(readFileSync(cli, 'utf8')).toBe('cli build');
      // A second host of the same build reuses the signed generation and the stable CLI: no signing.
      const again = snapshotLocalHostArtifacts(
        dist,
        { HOTSHEET_SERVER_BIN: server, HOTSHEET_CLI_BIN: cli },
        home,
        (source, copy, name) => {
          calls.push([source, copy, name]);
        },
      );
      expect(calls).toHaveLength(3);
      expect(again.environment.HOTSHEET_SERVER_BIN).toBe(snapshot.environment.HOTSHEET_SERVER_BIN);
      again.dispose();
    } finally {
      snapshot?.dispose();
      if (snapshot) await rm(resolve(snapshot.distRoot, '..'), { recursive: true, force: true });
      await rm(root, { recursive: true, force: true });
    }
  });

  it('keeps Windows executable names in pinned and stable copies (HS2-NRYAXT)', async () => {
    const root = await mkdtemp(resolve(tmpdir(), 'hs-windows-snapshot-')),
      dist = resolve(root, 'dist'),
      server = resolve(root, 'hotsheet-server.exe'),
      cli = resolve(root, 'hotsheet-cli.exe'),
      migrator = resolve(root, 'hotsheet-migrate.exe');
    let snapshot: ReturnType<typeof snapshotLocalHostArtifacts> | undefined;
    try {
      await mkdir(dist);
      await writeFile(resolve(dist, 'index.html'), 'host');
      for (const binary of [server, cli, migrator]) await writeFile(binary, 'current fixture');
      snapshot = snapshotLocalHostArtifacts(
        dist,
        { HOTSHEET_SERVER_BIN: server, HOTSHEET_CLI_BIN: cli, HOTSHEET_MIGRATE_BIN: migrator },
        resolve(root, 'home'),
        () => {},
        'win32',
      );
      for (const [variable, name] of [
        ['HOTSHEET_SERVER_BIN', 'hotsheet-server.exe'],
        ['HOTSHEET_CLI_BIN', 'hotsheet-cli.exe'],
        ['HOTSHEET_MIGRATE_BIN', 'hotsheet-migrate.exe'],
      ] as const) {
        expect(snapshot.environment[variable]).toBe(
          resolve(generationRoot(defined(snapshot.environment.HOTSHEET_SERVER_BIN)), 'bin', name),
        );
        expect(dirname(generationRoot(defined(snapshot.environment[variable])))).toBe(
          resolve(root, 'home', LOCAL_HOST_SNAPSHOTS_DIR, GENERATIONS_DIR),
        );
        expect(readFileSync(defined(snapshot.environment[variable]), 'utf8')).toBe('current fixture');
      }
      expect(snapshot.environment.HOTSHEET_HOOK_CLI_BIN).toBe(resolve(root, 'home/bin/hotsheet-cli.exe'));
    } finally {
      snapshot?.dispose();
      if (snapshot) await rm(dirname(snapshot.distRoot), { recursive: true, force: true });
      await rm(root, { recursive: true, force: true });
    }
  });

  it('serves and launches the selected build after working outputs change or disappear', async () => {
    const root = await mkdtemp(resolve(tmpdir(), 'hs-local-host-source-'));
    const dist = resolve(root, 'dist');
    const server = resolve(root, 'hotsheet-server');
    const cli = resolve(root, 'hotsheet-cli');
    let snapshot: ReturnType<typeof snapshotLocalHostArtifacts> | undefined;
    try {
      await mkdir(resolve(dist, 'assets'), { recursive: true });
      await writeFile(resolve(dist, 'index.html'), '<title>selected</title>');
      await writeFile(resolve(dist, 'assets', 'app.js'), 'selected build');
      await writeFile(server, 'selected server');
      await chmod(server, 0o755);
      await writeFile(cli, 'stable hook cli');
      await chmod(cli, 0o755);
      snapshot = snapshotLocalHostArtifacts(
        dist,
        {
          HOTSHEET_SERVER_BIN: server,
          HOTSHEET_CLI_BIN: cli,
          HOT_SHEET_BUILD_REVISION: 'selected',
        },
        resolve(root, 'home'),
      );
      const pinnedServer = defined(snapshot.environment.HOTSHEET_SERVER_BIN);
      expect(snapshot.environment.HOTSHEET_CLI_BIN).not.toBe(cli);
      expect(snapshot.environment.HOTSHEET_HOOK_CLI_BIN).toBe(
        resolve(root, 'home/bin', `hotsheet-cli${process.platform === 'win32' ? '.exe' : ''}`),
      );
      expect(readFileSync(resolve(dirname(pinnedServer), '.stable-hook-cli'), 'utf8')).toBe(
        snapshot.environment.HOTSHEET_HOOK_CLI_BIN,
      );
      const host = createLocalHostApp(snapshot.distRoot, new Hono());

      await writeFile(resolve(dist, 'index.html'), '<title>new build</title>');
      await writeFile(resolve(dist, 'assets', 'app.js'), 'new build');
      await writeFile(server, 'new server');
      expect(await (await host.request('/')).text()).toContain('selected');
      expect(await (await host.request('/assets/app.js')).text()).toBe('selected build');
      expect(readFileSync(pinnedServer, 'utf8')).toBe('selected server');
      // HS2-R4XTCB: Windows has no execute bit (it runs by file extension), so Node reports none.
      if (process.platform !== 'win32') expect(statSync(pinnedServer).mode & 0o111).toBeTruthy();
      expect(snapshot.environment.HOT_SHEET_BUILD_REVISION).toBe('selected');
      expect(snapshot.environment.HOTSHEET_LOCAL_HOST_SNAPSHOT).toBe('1');

      await rm(dist, { recursive: true });
      await rm(server);
      await rm(cli);
      expect(await (await host.request('/')).text()).toContain('selected');
      expect(await (await host.request('/assets/app.js')).text()).toBe('selected build');
      expect(readFileSync(pinnedServer, 'utf8')).toBe('selected server');
      expect(readFileSync(defined(snapshot.environment.HOTSHEET_HOOK_CLI_BIN), 'utf8')).toBe('stable hook cli');
    } finally {
      const pinnedRoot = snapshot?.distRoot,
        pinnedCli = snapshot?.environment.HOTSHEET_CLI_BIN;
      snapshot?.dispose();
      if (pinnedRoot) expect(existsSync(pinnedRoot)).toBe(false);
      if (pinnedCli) expect(readFileSync(pinnedCli, 'utf8')).toBe('stable hook cli');
      if (snapshot)
        expect(readFileSync(defined(snapshot.environment.HOTSHEET_HOOK_CLI_BIN), 'utf8')).toBe('stable hook cli');
      if (pinnedRoot) await rm(resolve(pinnedRoot, '..'), { recursive: true, force: true });
      await rm(root, { recursive: true, force: true });
    }
  });

  it('keeps an old Codex hook command usable through a host restart', async () => {
    const root = await mkdtemp(resolve(tmpdir(), 'hs-hook-restart-')),
      dist = resolve(root, 'dist'),
      cli = resolve(root, 'hotsheet-cli'),
      home = resolve(root, 'home');
    let first: ReturnType<typeof snapshotLocalHostArtifacts> | undefined,
      second: ReturnType<typeof snapshotLocalHostArtifacts> | undefined;
    try {
      await mkdir(dist);
      await writeFile(resolve(dist, 'index.html'), 'host');
      await writeFile(cli, 'first cli');
      first = snapshotLocalHostArtifacts(dist, { HOTSHEET_CLI_BIN: cli }, home);
      const oldCommand = defined(first.environment.HOTSHEET_CLI_BIN);
      first.dispose();
      expect(readFileSync(oldCommand, 'utf8')).toBe('first cli');

      // HS2-AAG6JM: a retained generation still runs the build the command named.
      await writeFile(cli, 'second cli');
      second = snapshotLocalHostArtifacts(dist, { HOTSHEET_CLI_BIN: cli }, home);
      expect(second.environment.HOTSHEET_HOOK_CLI_BIN).toBe(first.environment.HOTSHEET_HOOK_CLI_BIN);
      expect(readFileSync(oldCommand, 'utf8')).toBe('first cli');
      // Once evicted, the command's path becomes an alias to the stable hook CLI.
      second.dispose();
      second = snapshotLocalHostArtifacts(dist, { HOTSHEET_CLI_BIN: cli }, home, undefined, undefined, undefined, {
        processTable: () => [],
        agents: () => [],
        keepNewest: 1,
        graceMs: 0,
      });
      // Windows may lack the symbolic-link privilege; then the old name goes away with its generation.
      if (process.platform !== 'win32') expect(readFileSync(oldCommand, 'utf8')).toBe('second cli');
      expect(readFileSync(defined(second.environment.HOTSHEET_CLI_BIN), 'utf8')).toBe('second cli');
    } finally {
      second?.dispose();
      for (const snapshot of [first, second]) {
        if (snapshot) await rm(resolve(snapshot.distRoot, '..'), { recursive: true, force: true });
      }
      await rm(root, { recursive: true, force: true });
    }
  });
});

describe('production host snapshot survives temporary-file cleanup (HS2-CDSDSR)', () => {
  const cliName = `hotsheet-cli${process.platform === 'win32' ? '.exe' : ''}`;
  async function fixture(prefix: string) {
    const root = await mkdtemp(resolve(tmpdir(), prefix)),
      dist = resolve(root, 'dist'),
      cli = resolve(root, 'hotsheet-cli'),
      server = resolve(root, 'hotsheet-server'),
      home = resolve(root, 'home');
    await mkdir(dist);
    await writeFile(resolve(dist, 'index.html'), '<title>pinned</title>');
    await writeFile(cli, 'cli');
    await writeFile(server, 'server');
    return { root, dist, cli, server, home };
  }

  it('pins the build under the machine home with its owner, never in the OS temporary directory', async () => {
    const { root, dist, cli, server, home } = await fixture('hs-snapshot-home-');
    try {
      const snapshot = snapshotLocalHostArtifacts(
        dist,
        { HOTSHEET_CLI_BIN: cli, HOTSHEET_SERVER_BIN: server },
        home,
        () => undefined,
        process.platform,
        4242,
        { processTable: () => [{ pid: 4242, birth: 'synthetic', executable: '/synthetic/node' }] },
      );
      const snapshotRoot = dirname(snapshot.distRoot),
        generation = generationRoot(defined(snapshot.environment.HOTSHEET_SERVER_BIN));
      expect(dirname(snapshotRoot)).toBe(resolve(home, LOCAL_HOST_SNAPSHOTS_DIR));
      expect(relative(tmpdir(), snapshotRoot).startsWith('..') || snapshotRoot.startsWith(root)).toBe(true);
      expect(JSON.parse(readFileSync(resolve(snapshotRoot, '.owner.json'), 'utf8'))).toEqual({
        pid: 4242,
        generation: basename(generation),
      });
      // HS2-AAG6JM: the binaries live in the build's shared generation under the same snapshots folder.
      expect(dirname(generation)).toBe(resolve(home, LOCAL_HOST_SNAPSHOTS_DIR, GENERATIONS_DIR));
      expect(generationReferences(generation)).toHaveLength(1);
      snapshot.dispose();
      // The disposed snapshot is gone; its generation stays, unreferenced, for a later prune.
      expect(existsSync(snapshotRoot)).toBe(false);
      expect(generationReferences(generation)).toEqual([]);
      expect(readFileSync(resolve(generation, 'bin', cliName), 'utf8')).toBe('cli');
    } finally {
      await rm(root, { recursive: true, force: true });
    }
  });

  it('retires snapshots of exited hosts at the next start and keeps live and starting ones', async () => {
    const { root, dist, cli, server, home } = await fixture('hs-snapshot-prune-');
    try {
      // Every start prunes with the real process table, so each host is started as this live test
      // process and its owner record is rewritten afterwards.
      const start = () =>
        snapshotLocalHostArtifacts(dist, { HOTSHEET_CLI_BIN: cli, HOTSHEET_SERVER_BIN: server }, home, () => undefined);
      const live = start(),
        crashed = start(),
        ownerless = start(),
        starting = start();
      const rootOf = (snapshot: ReturnType<typeof start>) => dirname(snapshot.distRoot);
      await writeFile(resolve(rootOf(live), '.owner.json'), JSON.stringify({ pid: 101 }));
      await writeFile(resolve(rootOf(crashed), '.owner.json'), JSON.stringify({ pid: 202 }));
      await rm(resolve(rootOf(ownerless), '.owner.json'));
      await rm(resolve(rootOf(starting), '.owner.json'));
      const hourAgo = new Date(Date.now() - 60 * 60 * 1000);
      utimesSync(rootOf(ownerless), hourAgo, hourAgo);
      const retired = pruneOrphanedLocalHostSnapshots(home, { isAlive: (pid) => pid === 101 });
      expect(retired.sort()).toEqual([rootOf(crashed), rootOf(ownerless)].sort());
      // The live host and a snapshot still being copied keep everything.
      expect(readFileSync(resolve(live.distRoot, 'index.html'), 'utf8')).toContain('pinned');
      expect(existsSync(starting.distRoot)).toBe(true);
      // A retired snapshot holds no binaries of its own; the shared generation keeps serving the others.
      expect(existsSync(rootOf(crashed))).toBe(false);
      expect(readFileSync(defined(live.environment.HOTSHEET_SERVER_BIN), 'utf8')).toBe('server');
      expect(crashed.environment.HOTSHEET_SERVER_BIN).toBe(live.environment.HOTSHEET_SERVER_BIN);
      expect(pruneOrphanedLocalHostSnapshots(home, { isAlive: (pid) => pid === 101 })).toEqual([]);
      expect(readdirSync(resolve(home, LOCAL_HOST_SNAPSHOTS_DIR)).sort()).toEqual(
        [basename(rootOf(live)), basename(rootOf(starting)), GENERATIONS_DIR].sort(),
      );
      for (const snapshot of [live, starting]) snapshot.dispose();
    } finally {
      await rm(root, { recursive: true, force: true });
    }
  });

  it('HS2-ZCP4QG keeps a pre-generation snapshot a detached server still executes, then retires it', async () => {
    const { root, home } = await fixture('hs-snapshot-legacy-');
    try {
      const parent = resolve(home, LOCAL_HOST_SNAPSHOTS_DIR),
        legacy = resolve(parent, 'host-legacy1'),
        stable = resolve(home, 'bin', cliName),
        // HS2-4WMG49: `prune` below models a macOS host, so the snapshot carries its binary names
        // on every platform; Windows names left the retirement no pinned CLI to alias.
        legacyCli = resolve(legacy, 'bin', 'hotsheet-cli'),
        legacyServer = resolve(legacy, 'bin', 'hotsheet-server');
      await mkdir(resolve(legacy, 'dist'), { recursive: true });
      await mkdir(resolve(legacy, 'bin'), { recursive: true });
      await mkdir(dirname(stable), { recursive: true });
      await writeFile(stable, 'stable cli');
      await writeFile(legacyCli, 'legacy cli');
      await writeFile(legacyServer, 'legacy server');
      await writeFile(resolve(legacy, 'bin/.stable-hook-cli'), stable);
      await writeFile(resolve(legacy, '.owner.json'), JSON.stringify({ pid: 303 }));
      const detached = [{ pid: 404, birth: 'b', executable: legacyServer }];
      const prune = (table: readonly { pid: number; birth: string; executable: string }[] | undefined) =>
        pruneOrphanedLocalHostSnapshots(home, { isAlive: () => false, processTable: () => table, platform: 'darwin' });
      // The host is gone, but its detached server (and a broker re-executing it) still runs from it.
      expect(prune(detached)).toEqual([]);
      expect(prune(undefined)).toEqual([]);
      expect(readFileSync(legacyServer, 'utf8')).toBe('legacy server');
      // Once nothing executes from it, it is retired to the hook alias as before.
      expect(prune([])).toEqual([legacy]);
      expect(existsSync(legacyServer)).toBe(false);
      expect(existsSync(resolve(legacy, 'dist'))).toBe(false);
      // The alias stays for the retention window, then the folder is removed.
      expect(prune([])).toEqual([]);
      const old = new Date(Date.now() - RETIRED_SNAPSHOT_RETENTION_MS - 60_000);
      utimesSync(legacy, old, old);
      expect(prune([{ pid: 505, birth: 'c', executable: legacyCli }])).toEqual([]);
      expect(prune([])).toEqual([legacy]);
      expect(existsSync(legacy)).toBe(false);
    } finally {
      await rm(root, { recursive: true, force: true });
    }
  });

  it('answers 503 with the recovery step once the served build is removed', async () => {
    const { root, dist } = await fixture('hs-snapshot-missing-');
    try {
      const logged: string[] = [];
      const app = new Hono();
      app.use(
        '*',
        missingBuildGuard(dist, (message) => logged.push(message)),
      );
      app.get('*', (context) => context.text('page'));
      expect((await app.request('/')).status).toBe(200);
      await rm(dist, { recursive: true });
      for (const path of ['/', '/assets/app.js', '/tickets/HS2-1']) {
        const response = await app.request(path);
        expect(response.status).toBe(503);
        expect(response.headers.get('cache-control')).toBe('no-store');
        expect(await response.text()).toContain('npm run prod');
      }
      expect(logged).toHaveLength(1);
      expect(logged[0]).toContain(dist);
      // The shipped host app routes pages through the guard.
      const host = createLocalHostApp(dist, new Hono());
      expect((await host.request('/')).status).toBe(503);
    } finally {
      await rm(root, { recursive: true, force: true });
    }
  });
});

describe('stable hook CLI reuse (HS2-T1M4VA)', () => {
  it('keeps an unchanged stable hook CLI file across host starts and replaces a changed one', async () => {
    const root = await mkdtemp(resolve(tmpdir(), 'hs-hook-reuse-')),
      dist = resolve(root, 'dist'),
      cli = resolve(root, 'hotsheet-cli'),
      home = resolve(root, 'home'),
      starts: ReturnType<typeof snapshotLocalHostArtifacts>[] = [];
    const signed: string[] = [];
    const sign = (_source: string, snapshot: string) => {
      signed.push(snapshot);
    };
    try {
      await mkdir(dist);
      await writeFile(resolve(dist, 'index.html'), 'host');
      await writeFile(cli, 'same cli');
      await chmod(cli, 0o755);
      starts.push(snapshotLocalHostArtifacts(dist, { HOTSHEET_CLI_BIN: cli }, home, sign));
      const stable = defined(defined(starts[0]).environment.HOTSHEET_HOOK_CLI_BIN),
        first = statSync(stable);
      const stagedSignatures = () => signed.filter((path) => path.includes('.hook-cli-')).length;
      expect(stagedSignatures()).toBe(1);
      // A second host start with the same CLI bytes leaves the stable file itself untouched.
      starts.push(snapshotLocalHostArtifacts(dist, { HOTSHEET_CLI_BIN: cli }, home, sign));
      const again = statSync(stable);
      expect(again.ino).toBe(first.ino);
      expect(again.mtimeMs).toBe(first.mtimeMs);
      expect(stagedSignatures()).toBe(1);
      expect(starts[1]?.environment.HOTSHEET_HOOK_CLI_BIN).toBe(stable);
      // A rebuilt CLI replaces it, and a removed digest record forces a fresh copy.
      await writeFile(cli, 'rebuilt cli');
      starts.push(snapshotLocalHostArtifacts(dist, { HOTSHEET_CLI_BIN: cli }, home, sign));
      expect(readFileSync(stable, 'utf8')).toBe('rebuilt cli');
      expect(stagedSignatures()).toBe(2);
      await rm(`${stable}.source-sha256`);
      starts.push(snapshotLocalHostArtifacts(dist, { HOTSHEET_CLI_BIN: cli }, home, sign));
      expect(stagedSignatures()).toBe(3);
    } finally {
      for (const snapshot of starts) {
        snapshot.dispose();
        await rm(resolve(snapshot.distRoot, '..'), { recursive: true, force: true });
      }
      await rm(root, { recursive: true, force: true });
    }
  });
});

describe('stable MCP shim for AI-tool configs (HS2-HNXE38)', () => {
  const root = resolve(tmpdir(), 'synthetic-repo'),
    release = resolve(root, 'target/release', `hotsheet-mcp${process.platform === 'win32' ? '.exe' : ''}`),
    debug = resolve(root, 'target/debug', `hotsheet-mcp${process.platform === 'win32' ? '.exe' : ''}`),
    server = (profile: 'release' | 'debug') =>
      resolve(root, 'target', profile, `hotsheet-server${process.platform === 'win32' ? '.exe' : ''}`),
    present =
      (...paths: string[]) =>
      (path: string) =>
        paths.includes(path);

  it('follows the selected server profile, then the other profile', () => {
    const both = present(release, debug);
    expect(mcpBinaryEnvironment(root, server('release'), {}, both)).toEqual({
      HOTSHEET_MCP_BIN: release,
    });
    expect(mcpBinaryEnvironment(root, server('debug'), {}, both)).toEqual({
      HOTSHEET_MCP_BIN: debug,
    });
    expect(mcpBinaryEnvironment(root, server('release'), {}, present(debug))).toEqual({
      HOTSHEET_MCP_BIN: debug,
    });
    expect(mcpBinaryEnvironment(root, undefined, {}, present(release))).toEqual({ HOTSHEET_MCP_BIN: release });
  });

  it('keeps an explicit override and selects nothing when no shim is built', () => {
    expect(mcpBinaryEnvironment(root, undefined, { HOTSHEET_MCP_BIN: '/custom/mcp' }, present(debug))).toEqual({});
    expect(mcpBinaryEnvironment(root, server('debug'), {}, present())).toEqual({});
  });

  it('HS2-GVSJ5Y treats a blank override as unset and keeps a relative or absolute one', () => {
    for (const blank of [undefined, '', ' ', '\t\n ']) {
      expect(mcpBinaryEnvironment(root, server('debug'), { HOTSHEET_MCP_BIN: blank }, present(debug))).toEqual({
        HOTSHEET_MCP_BIN: debug,
      });
    }
    for (const explicit of ['relative/hotsheet-mcp', '/custom/hotsheet-mcp'])
      expect(mcpBinaryEnvironment(root, server('debug'), { HOTSHEET_MCP_BIN: explicit }, present(debug))).toEqual({});
  });

  it('keeps the native executable extension when a Windows server selects its MCP shim (HS2-NRYAXT)', () => {
    const releaseExe = resolve(root, 'target/release/hotsheet-mcp.exe');
    expect(
      mcpBinaryEnvironment(root, 'C:\\repo\\target\\release\\hotsheet-server.exe', {}, present(releaseExe), 'win32'),
    ).toEqual({ HOTSHEET_MCP_BIN: releaseExe });
  });
});
