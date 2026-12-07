/**
 * Local production host (HS2-587N4D): serves the built web client (`dist/`) with the same local
 * bridge the Vite dev server mounts, without loading Vite. `npm run prod` builds both and starts it.
 *
 * The bridge is `createDevApp('local-host')`: every local endpoint (project open, API proxy with the
 * server secret, folder picking, migration) stays enabled because this is the same local-machine host
 * as `npm run dev`, while development diagnostics (bridge `Server-Timing` stages, trace ids and
 * `/__hotsheet/dev/latency`) stay off (HS2-EA1RJC). The host always serves the `/ux-demo` component catalog (HS2-EF4BGZ).
 * The production browser bundle loads its code as a separate on-demand chunk.
 */
import { createHash } from 'node:crypto';
import {
  chmodSync,
  copyFileSync,
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  renameSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { createServer, type Server } from 'node:http';
import { isAbsolute, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { getRequestListener } from '@hono/node-server';
import { serveStatic } from '@hono/node-server/serve-static';
import { Hono, type MiddlewareHandler } from 'hono';

import { spawnSync } from './child-process';
import { servedClientBuildId } from './client-build-host';
import { localClientUrl, publishClientUrl } from './client-discovery';
import { desktopStorageBridge } from './desktop-storage-bridge';
import { packagedTicketSources } from './desktop-ticket-sources';
import { createDevApp } from './dev-server';
import { signMacOSSnapshotIfConfigured } from './dev-signing';
import { isUxDemoPath, parseHostFeatures } from './host-features';
import { isRecord, parseJson } from './json-value';
import { hotsheetHome, type MachineHomeEnvironment, nonBlank } from './machine-home';
import { installPeerWebSocketGateway, peerGateway } from './peer-gateway';
import {
  developmentRepositoryRoot,
  LOCAL_HOST_SNAPSHOT_ENV,
  machineServerRequest,
  remoteBrowserAuthRequired,
  SERVER_START_DEADLINE_MS,
} from './project-bridge';
import { useRemoteRegistryServer } from './remote-projects/host';
import { installProjectWebSocketBridge } from './terminal-ws-bridge';

export const LOCAL_HOST_DEFAULT_PORT = 4175;
const clientDiscoveryCleanup = new WeakMap<Server, () => Promise<void>>();

interface BinaryRevisionStatus {
  build_revision?: string | null;
  source_revision?: string | null;
  source_stale?: boolean;
}

const nullableString = (value: unknown) => value === undefined || value === null || typeof value === 'string';

/** Validate `--revision-status` output; any other shape is treated as unknown (HS2-3DA0FQ). */
export function parseBinaryRevisionStatus(value: unknown): BinaryRevisionStatus | undefined {
  if (
    !isRecord(value) ||
    !nullableString(value.build_revision) ||
    !nullableString(value.source_revision) ||
    (value.source_stale !== undefined && typeof value.source_stale !== 'boolean')
  )
    return undefined;
  return value;
}

/**
 * Liveness-based ceiling for the `--revision-status` probe (HS2-B74N07). On macOS the first launch
 * of a newly linked or copied executable waits in a host-wide assessment queue; a fresh copy took
 * 3.6 s under load against 0.19 s idle, so a short deadline misreported a current binary as unknown.
 * `spawnSync` returns as soon as the child exits, so the probe already fails fast on a crash or
 * a non-zero exit; it waits only while the child is still alive. The ceiling only stops a binary
 * that never exits, and is the server's own start deadline.
 */
export const REVISION_PROBE_CEILING_MS = SERVER_START_DEADLINE_MS;

/**
 * Probe one binary; anything but a zero exit with the expected JSON is unknown. `full` runs
 * `--revision-status`, which hashes the source tree; otherwise `--build-revision` reads only the
 * embedded revision (HS2-7JGDCC).
 */
export function binaryRevisionStatus(
  path: string,
  full = true,
  ceilingMs = REVISION_PROBE_CEILING_MS,
): BinaryRevisionStatus | undefined {
  try {
    const result = spawnSync(path, [full ? '--revision-status' : '--build-revision'], {
      encoding: 'utf8',
      timeout: ceilingMs,
      stdio: ['ignore', 'pipe', 'ignore'],
    });
    return result.status === 0 ? parseBinaryRevisionStatus(parseJson(result.stdout.toString())) : undefined;
  } catch {
    return undefined;
  }
}

function currentRevision(status: BinaryRevisionStatus | undefined): string | undefined {
  if (!status || status.source_stale !== false || !status.build_revision) return undefined;
  return status.build_revision === status.source_revision ? status.build_revision : undefined;
}

/** The Rust binaries the bridge launches, by the environment variable that overrides each. */
const HOST_BINARIES = {
  HOTSHEET_SERVER_BIN: 'hotsheet-server',
  HOTSHEET_CLI_BIN: 'hotsheet-cli',
  HOTSHEET_MIGRATE_BIN: 'hotsheet-migrate',
} as const;

const executableName = (name: string, platform = process.platform) => `${name}${platform === 'win32' ? '.exe' : ''}`;

/**
 * Release builds of the bridge's binaries for a production host (HS2-D2JQ9A). The bridge defaults to
 * `target/debug`, whose server is many times slower at hashing and walking stores. When a release
 * server is built, each binary prefers its current release build and falls back to its current
 * debug build independently. A local binary is eligible only when its embedded revision matches
 * the current workspace source and the selected server revision. A blank override counts as unset
 * and gets a selected binary (HS2-GVSJ5Y).
 */
export function releaseBinaryEnvironment(
  repositoryRoot: string,
  environment: Readonly<Record<string, string | undefined>> = process.env,
  exists: (path: string) => boolean = existsSync,
  inspect: (path: string, full: boolean) => BinaryRevisionStatus | undefined = binaryRevisionStatus,
  platform = process.platform,
): Record<string, string> {
  const release = (name: string) => resolve(repositoryRoot, 'target/release', executableName(name, platform));
  const debug = (name: string) => resolve(repositoryRoot, 'target/debug', executableName(name, platform));
  const chosen: Record<string, string> = {};
  let expectedRevision: string | undefined;
  // HS2-7JGDCC: the binaries share one source tree, so it is hashed once. The first full probe of a
  // current candidate learns the source revision; every later candidate only reports its embedded one.
  // Hashing per candidate (up to six) outlasted the probe timeout under a loaded gate.
  // HS2-02RXF1: a stale candidate's source revision is not trusted. A binary built in another worktree
  // hashes its own embedded source root, so caching that revision would reject the current binaries
  // here; the next candidate runs its own full probe instead.
  let sourceRevision: string | undefined;
  const current = (path: string) => {
    if (sourceRevision !== undefined) {
      const built = inspect(path, false)?.build_revision;
      return built === sourceRevision ? built : undefined;
    }
    const revision = currentRevision(inspect(path, true));
    if (revision) sourceRevision = revision;
    return revision;
  };
  for (const [variable, name] of Object.entries(HOST_BINARIES)) {
    if (nonBlank(environment[variable]) !== undefined) continue;
    let selected: { path: string; revision: string } | undefined;
    for (const path of [release(name), debug(name)]) {
      const revision = exists(path) ? current(path) : undefined;
      if (revision && (!expectedRevision || revision === expectedRevision)) {
        selected = { path, revision };
        break;
      }
    }
    if (!selected)
      throw new Error(
        `No current Hot Sheet ${name} binary is available. Run \`npm run server:rebuild\` or \`npm run server:rebuild:release\`.`,
      );
    chosen[variable] = selected.path;
    if (variable === 'HOTSHEET_SERVER_BIN') {
      expectedRevision = selected.revision;
      chosen.HOT_SHEET_BUILD_REVISION = selected.revision;
    } else if (!expectedRevision) {
      expectedRevision = selected.revision;
    }
  }
  return chosen;
}

/**
 * The stable `hotsheet-mcp` the server should record in AI-tool MCP configs (HS2-HNXE38). The host
 * runs the server from a private snapshot without the shim, so setup would otherwise write a bare
 * `hotsheet-mcp` that PATH can resolve to a stale install lacking the presence lease. The shim is
 * not snapshotted: its path is persisted in project configs and must outlive this host. It
 * prefers the build profile of the selected server, then the other profile.
 */
export function mcpBinaryEnvironment(
  repositoryRoot: string,
  serverBinary: string | undefined,
  environment: Readonly<Record<string, string | undefined>> = process.env,
  exists: (path: string) => boolean = existsSync,
  platform = process.platform,
): Record<string, string> {
  if (nonBlank(environment.HOTSHEET_MCP_BIN) !== undefined) return {};
  const profiles =
    serverBinary && /[\\/]target[\\/]release[\\/]/.test(serverBinary) ? ['release', 'debug'] : ['debug', 'release'];
  for (const profile of profiles) {
    const path = resolve(repositoryRoot, 'target', profile, executableName('hotsheet-mcp', platform));
    if (exists(path)) return { HOTSHEET_MCP_BIN: path };
  }
  return {};
}

/** The SHA-256 of a file's bytes. */
function fileSha256(path: string): string {
  return createHash('sha256').update(readFileSync(path)).digest('hex');
}

/**
 * Whether the stable hook CLI at `stable` was already made from `source`'s exact bytes (HS2-T1M4VA).
 * Every launch of a newly written executable makes macOS `syspolicyd` assess it, and the hook CLI is
 * launched on every AI tool call. Rewriting an identical copy at each host start therefore pays that
 * assessment again across every session and, under load, delays process starts and FSEvents
 * registration machine-wide. The copy may be re-signed, so its own bytes differ from the source;
 * the source's digest is recorded beside it instead.
 */
function stableHookCliCurrent(stable: string, sourceDigest: string): boolean {
  try {
    return existsSync(stable) && readFileSync(`${stable}.source-sha256`, 'utf8').trim() === sourceDigest;
  } catch {
    return false;
  }
}

/** The directory under the machine home that holds production host snapshots (HS2-CDSDSR). */
export const LOCAL_HOST_SNAPSHOTS_DIR = 'local-host-snapshots';
const SNAPSHOT_PREFIX = 'host-';
const SNAPSHOT_OWNER_FILE = '.owner.json';
/** An ownerless snapshot younger than this may still be copying, so pruning leaves it alone. */
const OWNERLESS_GRACE_MS = 10 * 60 * 1000;

function processIsAlive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === 'EPERM';
  }
}

/**
 * Release a snapshot's copied build and binaries. Sessions opened before a setup refresh may still
 * hold the snapshot's CLI path, so when the stable hook CLI exists that path becomes a small alias to
 * it, which keeps their next hook working after the host has exited. Otherwise the whole snapshot goes.
 */
function retireLocalHostSnapshot(snapshotRoot: string, stable: string | undefined, platform: NodeJS.Platform): void {
  const pinnedCli = resolve(snapshotRoot, 'bin', executableName('hotsheet-cli', platform));
  if (stable && existsSync(stable) && existsSync(pinnedCli)) {
    const alias = resolve(snapshotRoot, 'bin/.hook-cli-alias');
    try {
      symlinkSync(stable, alias);
      renameSync(alias, pinnedCli);
    } catch {
      rmSync(alias, { force: true });
      // Keep the copied CLI if this platform cannot replace an open executable.
    }
    rmSync(resolve(snapshotRoot, 'dist'), { recursive: true, force: true });
    for (const name of Object.values(HOST_BINARIES)) {
      if (name !== 'hotsheet-cli')
        rmSync(resolve(snapshotRoot, 'bin', executableName(name, platform)), { force: true });
    }
    rmSync(resolve(snapshotRoot, SNAPSHOT_OWNER_FILE), { force: true });
    return;
  }
  rmSync(snapshotRoot, { recursive: true, force: true });
}

function readStableHookCli(snapshotRoot: string): string | undefined {
  try {
    return nonBlank(readFileSync(resolve(snapshotRoot, 'bin/.stable-hook-cli'), 'utf8'));
  } catch {
    return undefined;
  }
}

/**
 * Retire snapshots whose owning host has exited without disposing them (a crash or a kill). Their
 * copies sit outside the OS temporary directory, so nothing else reclaims them; a live host's
 * snapshot is never touched. Returns the retired snapshot roots.
 */
export function pruneOrphanedLocalHostSnapshots(
  machineHome: string,
  {
    isAlive = processIsAlive,
    now = Date.now(),
    platform = process.platform,
  }: { isAlive?: (pid: number) => boolean; now?: number; platform?: NodeJS.Platform } = {},
): string[] {
  const parent = resolve(machineHome, LOCAL_HOST_SNAPSHOTS_DIR);
  let entries: string[];
  try {
    entries = readdirSync(parent);
  } catch {
    return [];
  }
  const retired: string[] = [];
  for (const name of entries) {
    if (!name.startsWith(SNAPSHOT_PREFIX)) continue;
    const snapshotRoot = resolve(parent, name);
    // An already retired snapshot keeps only its CLI alias.
    if (!existsSync(resolve(snapshotRoot, 'dist'))) continue;
    let owner: unknown;
    try {
      const record = parseJson(readFileSync(resolve(snapshotRoot, SNAPSHOT_OWNER_FILE), 'utf8'));
      owner = isRecord(record) ? record.pid : undefined;
    } catch {
      owner = undefined;
    }
    let keep: boolean;
    try {
      keep =
        typeof owner === 'number' && Number.isInteger(owner)
          ? isAlive(owner)
          : now - statSync(snapshotRoot).mtimeMs < OWNERLESS_GRACE_MS;
    } catch {
      continue;
    }
    if (keep) continue;
    retireLocalHostSnapshot(snapshotRoot, readStableHookCli(snapshotRoot), platform);
    retired.push(snapshotRoot);
  }
  return retired;
}

/**
 * Keep a production host on the artifacts it selected at launch while working builds replace dist/ and
 * target/. The snapshot lives under the machine home, never the OS temporary directory (HS2-CDSDSR):
 * age-based temporary-file cleanup (including macOS's daily `$TMPDIR` sweep) deleted a live host's
 * snapshot, after which it answered 404 for every page. The snapshot records its owning process, and
 * each start retires the snapshots of hosts that exited without disposing theirs.
 */
export function snapshotLocalHostArtifacts(
  distRoot: string,
  binaryEnvironment: Record<string, string>,
  machineHome: string,
  signSnapshot: typeof signMacOSSnapshotIfConfigured = signMacOSSnapshotIfConfigured,
  platform = process.platform,
  ownerPid = process.pid,
): { distRoot: string; environment: Record<string, string>; dispose: () => void } {
  pruneOrphanedLocalHostSnapshots(machineHome, { platform });
  const parent = resolve(machineHome, LOCAL_HOST_SNAPSHOTS_DIR);
  mkdirSync(parent, { recursive: true });
  const snapshotRoot = mkdtempSync(resolve(parent, SNAPSHOT_PREFIX)),
    environment = { ...binaryEnvironment },
    dispose = () => {
      retireLocalHostSnapshot(snapshotRoot, nonBlank(environment.HOTSHEET_HOOK_CLI_BIN), platform);
    };
  // Record the owner first, so a concurrent start never mistakes a snapshot being copied for an orphan.
  writeFileSync(resolve(snapshotRoot, SNAPSHOT_OWNER_FILE), JSON.stringify({ pid: ownerPid }));
  try {
    const pinnedDistRoot = resolve(snapshotRoot, 'dist');
    cpSync(distRoot, pinnedDistRoot, { recursive: true, dereference: true });
    mkdirSync(resolve(snapshotRoot, 'bin'));
    for (const [variable, name] of Object.entries(HOST_BINARIES)) {
      const source = nonBlank(environment[variable]);
      if (source === undefined || !isAbsolute(source)) continue;
      const pinned = resolve(snapshotRoot, 'bin', executableName(name, platform));
      copyFileSync(source, pinned);
      chmodSync(pinned, statSync(source).mode & 0o777);
      if (name === 'hotsheet-server' || name === 'hotsheet-cli') signSnapshot(source, pinned, name, machineHome);
      // Codex retains its hook command while its TUI stays open. Keep a separate CLI
      // outside the temporary host snapshot so that command survives a host restart.
      if (variable === 'HOTSHEET_CLI_BIN') {
        const stableDir = resolve(machineHome, 'bin');
        mkdirSync(stableDir, { recursive: true });
        const stable = resolve(stableDir, executableName(name, platform)),
          sourceDigest = fileSha256(source);
        // An unchanged CLI keeps its file, so macOS does not assess a fresh executable (HS2-T1M4VA).
        if (!stableHookCliCurrent(stable, sourceDigest)) {
          const staging = mkdtempSync(resolve(stableDir, '.hook-cli-'));
          try {
            const staged = resolve(staging, executableName(name, platform));
            copyFileSync(source, staged);
            chmodSync(staged, statSync(source).mode & 0o777);
            signSnapshot(source, staged, 'hotsheet-cli', machineHome);
            renameSync(staged, stable);
            writeFileSync(`${stable}.source-sha256`, `${sourceDigest}\n`);
          } finally {
            rmSync(staging, { recursive: true, force: true });
          }
        }
        environment.HOTSHEET_HOOK_CLI_BIN = stable;
        // A detached server may refresh setup independently of the host's environment.
        // Let either snapshotted binary recover the durable path from its own directory.
        writeFileSync(resolve(snapshotRoot, 'bin/.stable-hook-cli'), stable);
      }
      environment[variable] = pinned;
    }
    environment[LOCAL_HOST_SNAPSHOT_ENV] = '1';
    return { distRoot: pinnedDistRoot, environment, dispose };
  } catch (error) {
    dispose();
    throw error;
  }
}

/**
 * Answer page and asset requests with an explicit 503 once the served build's `index.html` is gone, such
 * as a snapshot removed while the host runs (HS2-CDSDSR). Serving on would answer every page with a bare
 * 404 that looks like a routing defect. The message names the missing build and the restart that fixes
 * it, and the host logs it once.
 */
export function missingBuildGuard(distRoot: string, log: (message: string) => void = console.error): MiddlewareHandler {
  let reported = false;
  return async (context, next) => {
    if (existsSync(resolve(distRoot, 'index.html'))) {
      await next();
      return;
    }
    const message = `Hot Sheet's client build at ${distRoot} is missing; it was removed while this host was running. Restart the host (\`npm run prod\` in clients/web) to serve a current build.`;
    if (!reported) {
      reported = true;
      log(message);
    }
    return context.text(message, 503, { 'Cache-Control': 'no-store' });
  };
}

/** Set `Cache-Control` on a successful response produced by the handlers after this middleware. */
function cacheControl(value: string): MiddlewareHandler {
  return async (context, next) => {
    await next();
    if (context.res.status !== 200) return;
    const headers = new Headers(context.res.headers);
    headers.set('Cache-Control', value);
    context.res = new Response(context.res.body, { status: context.res.status, headers });
  };
}
/** Revalidate every application document, whichever route served it (HS2-XXENE2). */
function documentNoCache(): MiddlewareHandler {
  return async (context, next) => {
    await next();
    if (context.res.status !== 200 || !context.res.headers.get('content-type')?.startsWith('text/html')) return;
    const headers = new Headers(context.res.headers);
    headers.set('Cache-Control', 'no-cache');
    context.res = new Response(context.res.body, { status: context.res.status, headers });
  };
}
/** The same production dist can be served locally or remotely; stamp the running host's mode. */
export function stampBrowserAuthMode(html: string, remote = remoteBrowserAuthRequired()): string {
  const tag = `<meta name="hotsheet-browser-auth" content="${remote ? 'remote' : 'local'}">`;
  const existing = /<meta\s+name=["']hotsheet-browser-auth["']\s+content=["'](?:local|remote)["']\s*\/?\s*>/i;
  if (existing.test(html)) return html.replace(existing, tag);
  return html.replace(/<\/head>/i, `${tag}</head>`);
}

/**
 * The desktop shell's preference directory (HS2-1VF50T). Like the Rust path overrides (HS2-15ZN8E),
 * an unset, empty, or whitespace-only value counts as unset, so a blank value never mounts the
 * storage bridge on a directory named by spaces in the working directory. A non-blank value,
 * relative or absolute, is used as given.
 */
export function desktopStorageDirectoryFrom(environment: MachineHomeEnvironment = process.env): string | undefined {
  return nonBlank(environment.HOTSHEET_DESKTOP_STORAGE_DIRECTORY);
}

/** The file the desktop shell waits on for the host URL; a blank value means none (HS2-GVSJ5Y). */
export function clientReadyFile(environment: MachineHomeEnvironment = process.env): string | undefined {
  return nonBlank(environment.HOTSHEET_CLIENT_READY_FILE);
}

/**
 * Build the host app: the bridge owns `/__hotsheet`, and `/ux-demo` receives the built application
 * document (HS2-EF4BGZ). Intercept the route before the bridge's development shell, which needs
 * source modules unavailable in a production `dist/`.
 */
export function createLocalHostApp(
  distRoot: string,
  bridge: Hono = createDevApp('local-host'),
  desktopStorageDirectory = desktopStorageDirectoryFrom(),
  gateway: MiddlewareHandler = peerGateway(),
): Hono {
  const app = new Hono();
  app.use('*', async (context, next) => {
    if (!isUxDemoPath(context.req.path)) {
      await next();
      return;
    }
    if (!['GET', 'HEAD'].includes(context.req.method)) return context.notFound();
    let html: string;
    try {
      html = readFileSync(resolve(distRoot, 'index.html'), 'utf8');
    } catch {
      return context.notFound();
    }
    const response = context.html(stampBrowserAuthMode(html));
    response.headers.set('Cache-Control', 'no-cache');
    return response;
  });
  const storageDirectory = nonBlank(desktopStorageDirectory);
  if (storageDirectory !== undefined && !remoteBrowserAuthRequired())
    app.route('/', desktopStorageBridge(storageDirectory));
  app.route('/', bridge);
  // A paired peer reaches this host's machine server through the same proxy (HS2-H4REBS).
  app.use('*', gateway);
  app.use('*', async (context, next) => {
    await next();
    if (context.req.method === 'HEAD' || !context.res.headers.get('content-type')?.includes('text/html')) return;
    const headers = new Headers(context.res.headers);
    headers.delete('content-length');
    context.res = new Response(stampBrowserAuthMode(await context.res.text()), { status: context.res.status, headers });
  });
  // HS2-CDSDSR: a pinned build that disappears while the host runs is reported, not answered with 404.
  app.use('*', missingBuildGuard(distRoot));
  // Hashed build assets never change for a given URL; the application document always revalidates.
  app.use('/assets/*', cacheControl('public, max-age=31536000, immutable'));
  app.use('/assets/*', serveStatic({ root: distRoot }));
  app.all('/assets/*', (context) => context.notFound());
  // `/` and `/index.html` are answered here, before the client-route fallback; a cached document
  // would keep loading a stale bundle's hashed assets (HS2-XXENE2).
  app.use('*', documentNoCache());
  app.use('*', serveStatic({ root: distRoot }));
  // Client-side routes resolve to the application document.
  app.get('*', cacheControl('no-cache'), serveStatic({ root: distRoot, path: 'index.html' }));
  return app;
}

export function startLocalHost({
  host = '127.0.0.1',
  port = LOCAL_HOST_DEFAULT_PORT,
  distRoot = fileURLToPath(new URL('../dist', import.meta.url)),
}: { host?: string; port?: number; distRoot?: string } = {}): Promise<Server> {
  if (!['127.0.0.1', '::1', 'localhost'].includes(host) && !remoteBrowserAuthRequired())
    throw new Error('A non-loopback browser host requires HOTSHEET_BROWSER_AUTH_MODE=remote.');
  // HS2-5NH6E4: the desktop bridge reads pairing credentials through its machine server, so a
  // rebuilt host asks for Keychain access once rather than once per CLI process.
  useRemoteRegistryServer(machineServerRequest);
  const listener = getRequestListener(createLocalHostApp(distRoot).fetch),
    server = createServer((request, response) => {
      void listener(request, response);
    });
  const clientBuild = servedClientBuildId(distRoot);
  installProjectWebSocketBridge({ httpServer: server }, undefined, undefined, undefined, () => clientBuild);
  installPeerWebSocketGateway(server);
  return new Promise((resolveListen, reject) => {
    server.once('error', reject);
    server.listen(port, host, () => {
      const address = server.address();
      if (!address || typeof address === 'string') {
        reject(new Error('Hot Sheet client listener has no network address.'));
        return;
      }
      void publishClientUrl(localClientUrl(address.address, address.port))
        .then((dispose) => {
          clientDiscoveryCleanup.set(server, dispose);
          server.once('close', () => void dispose());
          resolveListen(server);
        })
        .catch((error: unknown) => {
          server.close();
          reject(error instanceof Error ? error : new Error(String(error)));
        });
    });
  });
}

function argument(name: string): string | undefined {
  const index = process.argv.indexOf(`--${name}`);
  return index >= 0 ? process.argv[index + 1] : undefined;
}

// Started directly (`node dist-host/local-host.js [--host <address>] [--port <port>] [--feature <name>]…`).
if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const host = argument('host') ?? '127.0.0.1',
    port = Number(argument('port') ?? LOCAL_HOST_DEFAULT_PORT);
  // Validate legacy feature arguments before any snapshot work (HS2-EF4BGZ).
  parseHostFeatures(process.argv.slice(2), process.env);
  const bundledTicketSources = packagedTicketSources(import.meta.url, process.execPath);
  if (bundledTicketSources) process.env.HOTSHEET_DESKTOP_TICKET_SOURCES = bundledTicketSources;
  else delete process.env.HOTSHEET_DESKTOP_TICKET_SOURCES;
  // A packaged desktop host supplies all binaries from its own resources. It has no
  // source checkout or target directory to inspect (HS2-5R706Q).
  // A blank override counts as unset (HS2-GVSJ5Y).
  const release = Object.keys(HOST_BINARIES).every((variable) => nonBlank(process.env[variable]) !== undefined)
    ? {}
    : releaseBinaryEnvironment(developmentRepositoryRoot());
  const selected: Record<string, string> = { ...release };
  for (const variable of Object.keys(HOST_BINARIES)) {
    const explicit = nonBlank(process.env[variable]);
    if (explicit !== undefined) selected[variable] = explicit;
  }
  // Announce the selection before the snapshot copies several hundred megabytes of binaries, so a
  // slow start shows which phase it is in (HS2-SNH42P).
  console.log(
    'HOTSHEET_SERVER_BIN' in release && release.HOTSHEET_SERVER_BIN.includes('/target/release/')
      ? `Using release Hot Sheet binaries (${release.HOTSHEET_SERVER_BIN}).`
      : 'Using debug Hot Sheet binaries; run `npm run server:rebuild:release` for a faster server.',
  );
  const snapshot = snapshotLocalHostArtifacts(
    fileURLToPath(new URL('../dist', import.meta.url)),
    selected,
    hotsheetHome(),
  );
  Object.assign(
    process.env,
    snapshot.environment,
    mcpBinaryEnvironment(developmentRepositoryRoot(), selected.HOTSHEET_SERVER_BIN),
  );
  let server: Server;
  try {
    server = await startLocalHost({ host, port, distRoot: snapshot.distRoot });
  } catch (error) {
    snapshot.dispose();
    throw error;
  }
  server.once('close', snapshot.dispose);
  const address = server.address(),
    listening = typeof address === 'object' && address ? address.port : port;
  const readyFile = clientReadyFile();
  if (readyFile !== undefined)
    writeFileSync(readyFile, JSON.stringify({ url: localClientUrl(host, listening), pid: process.pid }), {
      mode: 0o600,
    });
  console.log(`Hot Sheet production client on http://${host}:${listening}/`);
  console.log(`UX component catalog on http://${host}:${listening}/ux-demo`);
  let stopping = false;
  const stop = () => {
    if (stopping) return;
    stopping = true;
    if (readyFile !== undefined) rmSync(readyFile, { force: true });
    // Upgraded terminal sockets can keep server.close pending after the desktop
    // window disappears. Bound bridge teardown; the Rust server stays detached.
    const finish = async () => {
      clearTimeout(deadline);
      await clientDiscoveryCleanup.get(server)?.();
      snapshot.dispose();
      process.exit(0);
    };
    const deadline = setTimeout(() => void finish(), 3_000);
    server.close(() => void finish());
    server.closeAllConnections();
  };
  process.once('SIGINT', stop);
  process.once('SIGTERM', stop);
  // The Tauri shell holds stdin open. Its exit, including a crash, closes the pipe;
  // the bridge exits and the independently launched Rust server keeps running.
  if (process.env.HOTSHEET_HOST_EXIT_ON_STDIN_EOF === '1') {
    process.stdin.resume();
    process.stdin.once('end', stop);
  }
}
