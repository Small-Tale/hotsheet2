import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import { existsSync } from 'node:fs';
import { mkdir, mkdtemp, readFile, realpath, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

import type { BrowserContext, Page, WebSocketRoute } from '@playwright/test';
import WebSocket from 'ws';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import { assertFixtureCli, assertFixtureServer } from '../scripts/test-fixture-capabilities.mjs';
import { defined } from '../src/test-defined.ts';

const execute = promisify(execFile);
const fixtureCleanup = { recursive: true, force: true, maxRetries: 5, retryDelay: 50 } as const;

/**
 * `hotsheet-cli` processes whose command line names `paths` (macOS and Linux; Windows has no such
 * listing here). Only the CLI: a fixture's terminal broker runs the server binary and lives until
 * this worker exits (HS2-PGA8Z8).
 */
async function cliProcessesNaming(paths: readonly string[]): Promise<string[]> {
  if (process.platform === 'win32') return [];
  // HS2-H438BK: on a busy host the full command lines of concurrent builds passed Node's 1 MB
  // default and `stop()` failed with "stdout maxBuffer length exceeded".
  const { stdout } = await execute('ps', ['-axww', '-o', 'pid=,args='], { maxBuffer: 64 * 1024 * 1024 });
  return stdout
    .split('\n')
    .map((line) => line.trim())
    .filter((line) => /hotsheet-cli(\.exe)?\s/u.test(line) && paths.some((path) => line.includes(path)));
}

/**
 * HS2-7WVW4B: wait until no Hot Sheet CLI process names the fixture directory. The Vite dev bridge runs
 * `hotsheet-cli -C <store> setup --refresh --project <root>` when a page opens the project; one
 * still running when the directory was removed wrote its setup files or the store's worklist back,
 * leaving a `hotsheet-browser-*` folder behind. Node cannot wait on processes it did not start, so
 * this re-checks the real process list with a growing interval, at most `budgetMs`.
 */
async function waitForWriters(paths: readonly string[], budgetMs = 30_000): Promise<void> {
  let running = await cliProcessesNaming(paths);
  for (let waited = 0, step = 25; running.length > 0 && waited < budgetMs; waited += step) {
    await new Promise((resolveWait) => setTimeout(resolveWait, step));
    step = Math.min(250, step * 2);
    running = await cliProcessesNaming(paths);
  }
  if (running.length > 0) throw new Error(`Processes still use the fixture directory:\n${running.join('\n')}`);
}

/**
 * Upstream sockets that test `routeWebSocket` handlers opened to a real server, by its host, and
 * the hosts whose server has stopped (HS2-N8FTCK). Playwright 1.63 has no way to remove a
 * WebSocket route (`unrouteAll` clears only HTTP routes), so a page that reconnects after `stop()`
 * still reaches the handler; `openUpstreamSocket` refuses it instead of dialing the closed port.
 */
const upstreamSockets = new Map<string, Set<WebSocket>>();
const stoppedHosts = new Set<string>();

/**
 * Open the real-server side of a test WebSocket proxy (HS2-N8FTCK). Every routed upstream goes
 * through here, so it always has an `error` listener (a refused or reset dial closes the route
 * instead of throwing an unhandled `ECONNREFUSED`), closes with its route in both directions, and
 * is refused once the target server's `stop()` has begun. Returns `undefined` when refused.
 * The helper owns `route.onClose`; callers wire only messages.
 */
export function openUpstreamSocket(route: WebSocketRoute, target: string | URL): WebSocket | undefined {
  const host = new URL(target).host;
  const closeRoute = () => {
    void route.close().catch(() => undefined);
  };
  if (stoppedHosts.has(host)) {
    closeRoute();
    return undefined;
  }
  const upstream = new WebSocket(target),
    sockets = upstreamSockets.get(host) ?? new Set<WebSocket>();
  upstreamSockets.set(host, sockets.add(upstream));
  upstream.on('error', closeRoute);
  upstream.on('close', () => {
    sockets.delete(upstream);
    closeRoute();
  });
  route.onClose(() => {
    if (upstream.readyState === WebSocket.OPEN || upstream.readyState === WebSocket.CONNECTING) upstream.close();
  });
  return upstream;
}

/** A page or browser context whose routes proxy to a real ticket server. */
export type RouteOwner = Pick<Page, 'unrouteAll'>;

function isClosedRouteOwner(error: unknown): boolean {
  return (
    error instanceof Error &&
    (error.name === 'TargetClosedError' ||
      /^(?:(?:page|browserContext)\.unrouteAll: )?Target page, context or browser has been closed(?::|$)/u.test(
        error.message,
      ))
  );
}

export interface RealTicketFixtureContext {
  store: string;
  root: string;
  env: NodeJS.ProcessEnv;
  /** The isolated fixture `hotsheet-cli` the store was initialised with (HS2-3KNAPN). */
  cli: string;
}

/**
 * Every registered feature id, read from the server registry (HS2-3GJZGG). The fixture runs under
 * plain Node too (the owner harness), so it reads the source rather than importing client modules.
 */
async function registeredFeatureIds(): Promise<string[]> {
  const rust = await readFile(new URL('../../../crates/hotsheet-ticketing/src/features.rs', import.meta.url), 'utf8');
  const autoGrouping = /pub const AUTO_GROUPING: &str = "([^"]+)";/.exec(rust)?.[1] ?? 'auto-grouping';
  return [
    ...rust.replaceAll('feature(AUTO_GROUPING,', `feature("${autoGrouping}",`).matchAll(/feature\("([^"]+)",/g),
  ].map((match) => defined(match[1]));
}

/** Turn every feature area on in an isolated home's machine settings (HS2-3GJZGG). */
async function enableAllFeatures(home: string): Promise<void> {
  const path = resolve(home, 'settings.json');
  await mkdir(home, { recursive: true });
  const current = existsSync(path) ? (JSON.parse(await readFile(path, 'utf8')) as Record<string, unknown>) : {};
  for (const id of await registeredFeatureIds()) current[`features.${id}`] = true;
  await writeFile(path, `${JSON.stringify(current, null, 2)}\n`);
}

/** Real ticket storage, index, and HTTP mutations, isolated from the developer's registry. */
export async function realTicketServer(
  options: {
    /** Seed the fixture store or populate the supplied `env.CODEX_HOME` with an owned fake. */
    seed?: (fixture: RealTicketFixtureContext) => Promise<void>;
    autoCommit?: boolean;
    /**
     * Resolve the fixture directory through symlinks (macOS `/var` is `/private/var`), so a path the
     * server canonicalizes, such as the directory an orchestrator-started session launches in,
     * still lies under the project root the client opened (HS2-KTHJN2).
     */
    canonicalRoot?: boolean;
    /**
     * Extra environment for the server, the seed and the returned `cli` calls, such as a fake CI
     * provider's API root (HS2-8KV14Y). The fixture owns both home paths.
     */
    env?: NodeJS.ProcessEnv;
    /**
     * HS2-3GJZGG: the fixture turns every feature area on, because most specs exercise a feature
     * itself. `defaults` keeps the shipped defaults (experimental areas off).
     */
    features?: 'all' | 'defaults';
    /**
     * HS2-HSFVHC: host terminals in the detached broker, as a shipped server does, instead of
     * the in-process diagnostic fallback every other fixture uses.
     */
    terminalBroker?: boolean;
  } = {},
) {
  const repo = fileURLToPath(new URL('../../../', import.meta.url)),
    target = resolve(repo, process.env.CARGO_TARGET_DIR ?? 'target'),
    suffix = process.platform === 'win32' ? '.exe' : '',
    cli = process.env.HOTSHEET_TEST_CLI_BIN ?? resolve(target, `debug/hotsheet-cli${suffix}`),
    binary = process.env.HOTSHEET_TEST_SERVER_BIN ?? resolve(target, `debug/hotsheet-server${suffix}`);
  if (!existsSync(cli) || !existsSync(binary))
    throw new Error('Build the isolated browser test binaries with npm run test:e2e.');
  assertFixtureServer(binary);
  assertFixtureCli(cli);
  // HS2-F6R2HQ: playwright.config.ts turns installed AI-tool probes off for every worker.
  if (process.env.HOTSHEET_AI_TOOL_PROBES !== 'off')
    throw new Error('Run browser fixtures through playwright.config.ts so installed AI tools are never probed.');
  const created = await mkdtemp(resolve(tmpdir(), 'hotsheet-browser-')),
    directory = options.canonicalRoot ? await realpath(created) : created,
    store = resolve(directory, 'tickets'),
    root = resolve(directory, 'project'),
    // HS2-QEY2QC: UUID-bearing Codex reports can start a rollout watch in this home.
    codexHome = resolve(directory, 'codex'),
    secret = 'isolated-browser-test',
    // An inherited GIT_DIR (git hook, `git bisect run`) must not redirect the isolated store
    // into the developer checkout (HS2-RRD417).
    env = {
      ...withoutGitRepositoryEnv(process.env),
      HOTSHEET_NO_AUTOCOMMIT: options.autoCommit ? undefined : '1',
      GIT_AUTHOR_NAME: 'Hot Sheet browser test',
      GIT_AUTHOR_EMAIL: 'browser@example.invalid',
      GIT_COMMITTER_NAME: 'Hot Sheet browser test',
      GIT_COMMITTER_EMAIL: 'browser@example.invalid',
      // HS2-Y38X8G: session admission reads a roomy machine (the test build's fixed readings), so a
      // planner or worker start never depends on how loaded the machine running the suite is. Under
      // load the real default policy (90% CPU, 2 GB free memory) refused a template's planner. Admission
      // files and policy limits still apply; a spec that needs the real readings sets this to '0'.
      HOTSHEET_TEST_ROOMY_CAPACITY: '1',
      // HS2-PGA8Z8: the server, its terminal broker and any Job monitor it starts exit with this
      // worker. A worker killed before `stop()` otherwise left a detached monitor running for days.
      ...(process.platform === 'win32' ? {} : { HOTSHEET_TEST_SERVER_OWNER_PID: String(process.pid) }),
      // HS2-69PZNK: the server refuses open, reveal and diff tool launches on every platform, so a
      // spec that calls this port directly cannot act on the developer machine.
      HOTSHEET_TEST_REFUSE_HOST_LAUNCHERS: '1',
      ...options.env,
      HOTSHEET_HOME: resolve(directory, 'home'),
      CODEX_HOME: codexHome,
    };
  await mkdir(root);
  try {
    await mkdir(codexHome);
    await execute(cli, ['--test-fixture-credentials', 'init', '--standalone', '--at', store, '--prefix', 'HS2'], {
      cwd: root,
      env,
    });
    await options.seed?.({ store, root, env, cli });
    if (options.features !== 'defaults') await enableAllFeatures(resolve(directory, 'home'));
  } catch (error) {
    await rm(directory, fixtureCleanup);
    throw error;
  }
  // `--exit-on-stdin-eof` + a held stdin pipe: if this runner dies without reaching `stop()`
  // (SIGKILL, hard timeout, crash), the kernel closes the pipe and the server stops itself
  // instead of lingering as an orphan (HS2-VQ8ZWT).
  const child = spawn(
    binary,
    [
      '-C',
      store,
      '--bind',
      '127.0.0.1:0',
      '--secret',
      secret,
      ...(options.terminalBroker ? [] : ['--no-terminal-broker']),
      '--exit-on-stdin-eof',
    ],
    { cwd: root, env, stdio: ['pipe', 'pipe', 'pipe'] },
  );
  let output = '',
    host: string | undefined;
  /**
   * Stop the server. Pass every page or context that proxies to it: its routes are removed first
   * (`unrouteAll({ behavior: 'ignoreErrors' })`), so a poll the page sends while the server goes
   * down is not proxied to a closed port (HS2-QY232J). WebSocket routes cannot be removed, so their
   * upstreams are closed and refused from here on (HS2-N8FTCK). An already-closed target has no
   * routes to remove. Other failures are reported after cleanup (HS2-65YBWK).
   */
  const stop = async (...proxies: RouteOwner[]) => {
    const errors: unknown[] = [];
    const attempt = async (action: () => void | Promise<void>) => {
      try {
        await action();
      } catch (error) {
        errors.push(error);
      }
    };
    for (const proxy of proxies) {
      try {
        await proxy.unrouteAll({ behavior: 'ignoreErrors' });
      } catch (error) {
        if (!isClosedRouteOwner(error)) errors.push(error);
      }
    }
    if (host) {
      stoppedHosts.add(host);
      const sockets = upstreamSockets.get(host);
      upstreamSockets.delete(host);
      for (const upstream of sockets ?? [])
        await attempt(() => {
          upstream.close();
        });
    }
    await attempt(async () => {
      if (!child.pid || child.exitCode !== null || child.signalCode !== null) return;
      const exited = once(child, 'exit');
      child.kill('SIGTERM');
      const forced = setTimeout(() => {
        child.kill('SIGKILL');
      }, 5000);
      try {
        await exited;
      } finally {
        clearTimeout(forced);
      }
    });
    // HS2-A15HW5: the server starts a Job monitor on demand (HS2-DVJTQN) as a detached process that
    // outlives it. Stop it after the server, which could otherwise start another, and before the home goes.
    if (existsSync(resolve(directory, 'home', 'jobs')))
      await attempt(() =>
        execute(cli, ['job', 'watch', 'stop'], { cwd: root, env, timeout: 30_000 }).then(() => undefined),
      );
    // HS2-7WVW4B: a page still open after `stop()` can make the bridge start another setup refresh
    // while the directory is being removed, and that refresh then writes it back. Remove, wait for
    // any such writer to finish, and remove what it wrote, until a writer-free check finds it gone.
    await attempt(async () => {
      const paths = [...new Set([directory, await realpath(directory).catch(() => directory)])];
      for (let pass = 0; pass < 3; pass += 1) {
        await waitForWriters(paths);
        await rm(directory, fixtureCleanup);
        await waitForWriters(paths);
        if (!existsSync(directory)) return;
      }
      throw new Error(`The fixture directory was written again after removal: ${directory}`);
    });
    if (errors.length === 1) throw errors[0];
    if (errors.length > 1) throw new AggregateError(errors, 'Real ticket server fixture cleanup failed.');
  };
  try {
    const url = await new Promise<string>((resolveReady, reject) => {
      const timer = setTimeout(() => {
          reject(new Error(`Ticket server did not start: ${output}`));
        }, 20_000),
        inspect = (chunk: Buffer) => {
          output = `${output}${chunk.toString()}`.slice(-16_384);
          const address = output.match(/listening on (http:\/\/127\.0\.0\.1:\d+)/)?.[1];
          if (address) {
            clearTimeout(timer);
            resolveReady(address);
          }
        };
      child.stdout.on('data', inspect);
      child.stderr.on('data', inspect);
      child.once('error', (error) => {
        clearTimeout(timer);
        reject(error);
      });
      child.once('exit', () => {
        clearTimeout(timer);
        reject(new Error(`Ticket server stopped: ${output}`));
      });
    });
    // A later server may reuse a stopped server's port (HS2-N8FTCK).
    host = new URL(url).host;
    stoppedHosts.delete(host);
    const request = async <T>(path: string, method = 'GET', body?: unknown): Promise<T> => {
      const response = await fetch(`${url}${path}`, {
        method,
        headers: { 'content-type': 'application/json', 'X-Hotsheet-Secret': secret },
        ...(body === undefined ? {} : { body: JSON.stringify(body) }),
      });
      if (!response.ok) throw new Error(`${method} ${path}: ${response.status} ${await response.text()}`);
      return response.json() as Promise<T>;
    };
    const checkout = await request<{ id: string }>('/checkouts', 'POST', { root, stores: [store] });
    return {
      url,
      secret,
      checkoutId: checkout.id,
      root,
      store,
      pid: child.pid,
      home: env.HOTSHEET_HOME,
      /** The isolated fixture CLI and the environment the server runs in, for headless steps. */
      cli,
      env,
      request,
      stop,
    };
  } catch (error) {
    await stop();
    throw error;
  }
}

// HS2-QY232J: the helper lives in its own types-only module so `src/` integration tests share it.
export { proxyFetch } from './proxy-fetch.ts';

/**
 * Route a mocked project's change WebSocket to this real server (HS2-B3Z8DS). Tests that mock the
 * project as `demo-checkout` and proxy only its HTTP routes left `/ws/sync` to reach the shared
 * Vite bridge, which has no session for the mocked project (or another test's stale one), so it
 * refused the upgrade (1006). The page then ran on its long-poll fallback, and under parallel load
 * events such as a terminal halt arrived late. Pipe the socket to the same server the HTTP proxy
 * uses, so the page receives live events the way a real bridge session does.
 *
 * HS2-AD0BXV: the project's `tickets` and `host` channel sockets are piped the same way, with the
 * bridge's binding (`terminal-ws-bridge.ts`): the server secret and the real checkout, and for a
 * tickets socket whose tab names itself, the checkout scope (docs/40 §40.15). The page then follows
 * the real server's changes on its channels, which outlive the legacy stream.
 *
 * HS2-KDMHCQ: Terminal control's `terminal` channel socket of a project that names a
 * `terminalControlServerId` is piped too, without a checkout, as the bridge sends it.
 */
export async function routeProjectChangeSocket(
  page: Pick<Page, 'routeWebSocket'> | Pick<BrowserContext, 'routeWebSocket'>,
  server: { url: string; secret: string; checkoutId?: string },
  projectId = 'demo-checkout',
  observe?: (route: WebSocketRoute) => void,
): Promise<void> {
  // HS2-9A9G83: this route replaces the Vite terminal/sync bridge for the test, so it must not read
  // as a `project-api/*/ws` route hook of that bridge in the gate's exercise index (HS2-N7EY18);
  // as a fixture hook it would select all of providers.spec for every bridge change.
  const prefix = ['', '__hotsheet', 'project-api', projectId].join('/');
  // The channel paths are joined from segments for the same reason (HS2-AD0BXV).
  const legacy = ['', 'ws', 'sync'].join('/');
  const channelPath = (channel: string) => ['', 'rt', channel, 'ws'].join('/');
  const path = new RegExp(`${prefix}(?:${legacy}|${channelPath('(?:tickets|host|terminal)')})(?:\\?.*)?$`);
  await page.routeWebSocket(path, (route) => {
    const incoming = new URL(route.url()),
      rest = incoming.pathname.slice(incoming.pathname.indexOf(prefix) + prefix.length),
      channel = ['tickets', 'host', 'terminal'].find((name) => rest === channelPath(name)),
      target = new URL(channel ? channelPath(channel) : legacy, server.url);
    target.protocol = target.protocol === 'https:' ? 'wss:' : 'ws:';
    target.searchParams.set('secret', server.secret);
    if (server.checkoutId && channel !== 'terminal') target.searchParams.set('checkout', server.checkoutId);
    const clients = incoming.searchParams.getAll('client');
    const client = clients.length === 1 ? clients[0] : undefined;
    if (client && channel === 'tickets' && server.checkoutId) {
      target.searchParams.set('scope', 'checkout');
      target.searchParams.set('client', client);
    } else if (client && !channel) target.searchParams.set('client', client);
    const upstream = openUpstreamSocket(route, target);
    if (!upstream) return;
    const pending: Array<string | Buffer> = [];
    route.onMessage((message) => {
      if (upstream.readyState === WebSocket.OPEN) upstream.send(message);
      else pending.push(message);
    });
    upstream.on('open', () => {
      for (const message of pending.splice(0)) upstream.send(message);
    });
    upstream.on('message', (data: Buffer, binary) => {
      if (upstream.readyState === WebSocket.OPEN) route.send(binary ? data : data.toString('utf8'));
    });
    // The project's change socket: its tickets channel, which carries the ticket and job kinds.
    if (channel === 'tickets') observe?.(route);
  });
}
