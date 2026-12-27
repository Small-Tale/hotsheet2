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
import {
  chmodSync,
  constants,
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
import { createServer as createTlsServer, type Server as TlsServer } from 'node:https';
import { basename, dirname, isAbsolute, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { getRequestListener } from '@hono/node-server';
import { serveStatic } from '@hono/node-server/serve-static';
import { Hono, type MiddlewareHandler } from 'hono';

import { spawnSync } from './child-process';
import { servedClientBuildId } from './client-build-host';
import { localClientUrl, publishClientUrl } from './client-discovery';
import { collectDesktopDraftFilesCommand } from './desktop-draft-ownership';
import { desktopStorageBridge } from './desktop-storage-bridge';
import {
  packagedAiDrives,
  packagedClaimBackends,
  packagedNotifiers,
  packagedTicketSources,
} from './desktop-ticket-sources';
import { createDevApp } from './dev-server';
import { signMacOSSnapshotIfConfigured } from './dev-signing';
import { isUxDemoPath, parseHostFeatures } from './host-features';
import {
  acquireGeneration,
  ALIAS_RETENTION_MS,
  executesFrom,
  type GenerationLease,
  processBirth,
  type ProcessEntry,
  type ProcessTable,
  pruneGenerations,
  type PruneOptions,
  systemProcessTable,
} from './host-generations';
import { isRecord, parseJson } from './json-value';
import { hotsheetHome, type MachineHomeEnvironment, nonBlank } from './machine-home';
import { installPeerWebSocketGateway, peerGateway } from './peer-gateway';
import { holdPinnedHostLease } from './pinned-host-lease';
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
/** The browser host's listener: plain HTTP, or direct TLS (HS2-747RTD). */
export type LocalHostServer = Server | TlsServer;
const clientDiscoveryCleanup = new WeakMap<LocalHostServer, () => Promise<void>>();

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

/**
 * Whether the stable hook CLI at `stable` was already made from source bytes with `sourceDigest`
 * (HS2-T1M4VA). Every launch of a newly written executable makes macOS `syspolicyd` assess it, and
 * the hook CLI is launched on every AI tool call. Rewriting an identical copy at each host start
 * therefore pays that assessment again across every session and, under load, delays process starts
 * and FSEvents registration machine-wide. The copy may be re-signed, so its own bytes differ from
 * the source; the source's digest is recorded beside it instead.
 */
function stableHookCliCurrent(stable: string, sourceDigest: string | undefined): boolean {
  if (sourceDigest === undefined) return false;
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
 * Release a host snapshot. Current snapshots hold only the pinned client build; their binaries
 * live in a shared generation (HS2-AAG6JM). A snapshot from before that change also holds copied
 * binaries. Sessions opened before a setup refresh may still hold its CLI path, so when the stable
 * hook CLI exists that path becomes a small alias to it, which keeps their next hook working after
 * the host has exited. Otherwise the whole snapshot goes.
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
 * Whether a process may still execute a binary in `snapshotRoot` (HS2-ZCP4QG): a detached server
 * outlives its host, and its broker re-executes the server's own path. A snapshot without a `bin/`
 * holds nothing executable. Without a process table POSIX keeps everything; Windows refuses to
 * remove a running image itself, so there the removal is attempted.
 */
function snapshotInUse(
  snapshotRoot: string,
  table: readonly ProcessEntry[] | undefined,
  platform: NodeJS.Platform,
): boolean {
  if (!existsSync(resolve(snapshotRoot, 'bin'))) return false;
  if (!table) return platform !== 'win32';
  return executesFrom(snapshotRoot, table);
}

/** A retired snapshot keeps its hook-CLI alias this long (HS2-AAG6JM). */
export const RETIRED_SNAPSHOT_RETENTION_MS = ALIAS_RETENTION_MS;

/**
 * Retire snapshots whose owning host has exited without disposing them (a crash or a kill), and
 * remove retired snapshots' hook aliases after {@link RETIRED_SNAPSHOT_RETENTION_MS}. Their copies
 * sit outside the OS temporary directory, so nothing else reclaims them. A live host's snapshot,
 * and any snapshot a running process still executes from, is never touched. Returns the retired
 * or removed snapshot roots.
 */
export function pruneOrphanedLocalHostSnapshots(
  machineHome: string,
  {
    isAlive = processIsAlive,
    now = Date.now(),
    platform = process.platform,
    processTable = systemProcessTable(platform),
  }: {
    isAlive?: (pid: number) => boolean;
    now?: number;
    platform?: NodeJS.Platform;
    processTable?: ProcessTable;
  } = {},
): string[] {
  const parent = resolve(machineHome, LOCAL_HOST_SNAPSHOTS_DIR);
  let entries: string[];
  try {
    entries = readdirSync(parent);
  } catch {
    return [];
  }
  let table: readonly ProcessEntry[] | undefined | null = null;
  const inUse = (snapshotRoot: string) => {
    if (table === null) table = processTable();
    return snapshotInUse(snapshotRoot, table, platform);
  };
  const retired: string[] = [];
  for (const name of entries) {
    if (!name.startsWith(SNAPSHOT_PREFIX)) continue;
    const snapshotRoot = resolve(parent, name);
    try {
      // An already retired snapshot keeps only its CLI alias, until its retention ends.
      if (!existsSync(resolve(snapshotRoot, 'dist'))) {
        if (now - statSync(snapshotRoot).mtimeMs > RETIRED_SNAPSHOT_RETENTION_MS && !inUse(snapshotRoot)) {
          rmSync(snapshotRoot, { recursive: true, force: true });
          retired.push(snapshotRoot);
        }
        continue;
      }
      let owner: unknown;
      try {
        const record = parseJson(readFileSync(resolve(snapshotRoot, SNAPSHOT_OWNER_FILE), 'utf8'));
        owner = isRecord(record) ? record.pid : undefined;
      } catch {
        owner = undefined;
      }
      const keep =
        typeof owner === 'number' && Number.isInteger(owner)
          ? isAlive(owner)
          : now - statSync(snapshotRoot).mtimeMs < OWNERLESS_GRACE_MS;
      if (keep || inUse(snapshotRoot)) continue;
      retireLocalHostSnapshot(snapshotRoot, readStableHookCli(snapshotRoot), platform);
      retired.push(snapshotRoot);
    } catch {
      // Unreadable, or Windows refused to remove a running image: a later start tries again.
    }
  }
  return retired;
}

/** The signing policy a generation is keyed by: the configured development identity, if any. */
function signingPolicy(machineHome: string, platform: NodeJS.Platform): string {
  if (platform !== 'darwin') return 'none';
  try {
    return `identity:${readFileSync(resolve(machineHome, 'dev-signing-identity'), 'utf8').trim()}`;
  } catch {
    return 'none';
  }
}

/** Process table, relay agents and retention for the binary generations; tests inject them. */
export type SnapshotGenerationOptions = Pick<
  PruneOptions,
  'processTable' | 'agents' | 'keepNewest' | 'graceMs' | 'now' | 'isAlive'
>;

/**
 * Keep a production host on the artifacts it selected at launch while working builds replace dist/ and
 * target/. The snapshot lives under the machine home, never the OS temporary directory (HS2-CDSDSR):
 * age-based temporary-file cleanup (including macOS's daily `$TMPDIR` sweep) deleted a live host's
 * snapshot, after which it answered 404 for every page. The snapshot records its owning process, and
 * each start retires the snapshots of hosts that exited without disposing theirs.
 *
 * The client build is copied per host. The binaries come from the build's shared, immutable
 * generation (HS2-AAG6JM): a restart of the same build launches files macOS has already assessed
 * and writes nothing, and a new build is cloned where the file system can (HS2-JGFNMA). The host
 * references its generation before launching anything from it, and generations are evicted only
 * once no host, detached server, broker, migration or relay LaunchAgent can still execute them
 * (HS2-ZCP4QG).
 */
export function snapshotLocalHostArtifacts(
  distRoot: string,
  binaryEnvironment: Record<string, string>,
  machineHome: string,
  signSnapshot: typeof signMacOSSnapshotIfConfigured = signMacOSSnapshotIfConfigured,
  platform = process.platform,
  ownerPid = process.pid,
  { processTable = systemProcessTable(platform), ...retention }: SnapshotGenerationOptions = {},
): { distRoot: string; environment: Record<string, string>; dispose: () => void } {
  // One process-table read serves this start's pruning and the owner's birth stamp.
  let table: readonly ProcessEntry[] | undefined | null = null;
  const currentTable = () => {
    if (table === null) table = processTable();
    return table;
  };
  pruneOrphanedLocalHostSnapshots(machineHome, { platform, processTable: currentTable });
  const parent = resolve(machineHome, LOCAL_HOST_SNAPSHOTS_DIR);
  mkdirSync(parent, { recursive: true });
  const snapshotRoot = mkdtempSync(resolve(parent, SNAPSHOT_PREFIX)),
    ownerFile = resolve(snapshotRoot, SNAPSHOT_OWNER_FILE),
    environment = { ...binaryEnvironment };
  let generation: GenerationLease | undefined;
  const dispose = () => {
    generation?.release();
    retireLocalHostSnapshot(snapshotRoot, nonBlank(environment.HOTSHEET_HOOK_CLI_BIN), platform);
  };
  // Record the owner first, so a concurrent start never mistakes a snapshot being copied for an orphan.
  writeFileSync(ownerFile, JSON.stringify({ pid: ownerPid }));
  try {
    const pinnedDistRoot = resolve(snapshotRoot, 'dist');
    cpSync(distRoot, pinnedDistRoot, { recursive: true, dereference: true });
    const selected = Object.entries(HOST_BINARIES).flatMap(([variable, role]) => {
      const source = nonBlank(environment[variable]);
      return source !== undefined && isAbsolute(source)
        ? [{ variable, role, name: executableName(role, platform), source }]
        : [];
    });
    const cli = selected.find(({ variable }) => variable === 'HOTSHEET_CLI_BIN');
    // Codex retains its hook command while its TUI stays open. Keep a separate CLI
    // outside the host's artifacts so that command survives a host restart.
    const stable = cli ? resolve(machineHome, 'bin', cli.name) : undefined;
    if (selected.length > 0) {
      generation = acquireGeneration(
        parent,
        selected.map(({ name, source }) => ({ name, source })),
        {
          sign: (source, staged, name) => {
            const role = selected.find((entry) => entry.name === name)?.role;
            if (role === 'hotsheet-server' || role === 'hotsheet-cli') signSnapshot(source, staged, role, machineHome);
          },
          signingPolicy: signingPolicy(machineHome, platform),
          // A detached server may refresh setup independently of the host's environment.
          // Let either pinned binary recover the durable path from its own directory.
          stableHookCli: stable,
          owner: { pid: ownerPid, birth: processBirth(ownerPid, currentTable()) },
          platform,
          ...(retention.now ? { now: retention.now } : {}),
        },
      );
      writeFileSync(ownerFile, JSON.stringify({ pid: ownerPid, generation: basename(generation.root) }));
      for (const { variable, name } of selected) environment[variable] = generation.path(name);
    }
    if (cli && stable && generation) {
      const stableDir = dirname(stable),
        sourceDigest = generation.digests[cli.name];
      mkdirSync(stableDir, { recursive: true });
      // An unchanged CLI keeps its file, so macOS does not assess a fresh executable (HS2-T1M4VA).
      if (!stableHookCliCurrent(stable, sourceDigest)) {
        const staging = mkdtempSync(resolve(stableDir, '.hook-cli-'));
        try {
          const staged = resolve(staging, cli.name);
          copyFileSync(cli.source, staged, constants.COPYFILE_FICLONE);
          chmodSync(staged, statSync(cli.source).mode & 0o777);
          signSnapshot(cli.source, staged, 'hotsheet-cli', machineHome);
          renameSync(staged, stable);
          writeFileSync(`${stable}.source-sha256`, `${sourceDigest}\n`);
        } finally {
          rmSync(staging, { recursive: true, force: true });
        }
      }
      environment.HOTSHEET_HOOK_CLI_BIN = stable;
    }
    environment[LOCAL_HOST_SNAPSHOT_ENV] = '1';
    try {
      pruneGenerations(parent, {
        processTable: currentTable,
        stableHookCli: stable,
        cliName: executableName('hotsheet-cli', platform),
        ...retention,
      });
    } catch (error) {
      // Leftover generations cost disk space only; never fail a start over them.
      console.error(`Hot Sheet could not prune old binary generations: ${String(error)}`);
    }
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
    const headers = new Headers(context.res.headers),
      status = context.res.status,
      html = stampBrowserAuthMode(await context.res.text());
    headers.delete('content-length');
    // Hono's `res` setter copies every header of the response it replaces, which restored the
    // unstamped file's Content-Length; a keep-alive client (Tailscale Serve's proxy) then read the
    // rest of the document as the next response. Clear it first (HS2-B8V0NT).
    context.res = undefined;
    context.res = new Response(html, { status, headers });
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

/** A direct TLS listener's PEM certificate chain and private key (HS2-747RTD). */
export interface LocalHostTls {
  cert: Buffer;
  key: Buffer;
}

/**
 * Direct TLS for the browser host (HS2-747RTD): `--tls-cert <pem>` and `--tls-key <pem>` are given
 * together or not at all. Only the paths are ever reported; the key never leaves this process.
 */
export function localHostTlsFrom(
  certPath: string | undefined,
  keyPath: string | undefined,
  read: (path: string) => Buffer = (path) => readFileSync(path),
): LocalHostTls | undefined {
  const cert = nonBlank(certPath),
    key = nonBlank(keyPath);
  if (cert === undefined && key === undefined) return undefined;
  if (cert === undefined || key === undefined)
    throw new Error('Direct TLS needs both --tls-cert <certificate.pem> and --tls-key <key.pem>.');
  const readPem = (path: string, what: string) => {
    try {
      return read(path);
    } catch (error) {
      const code = isRecord(error) && typeof error.code === 'string' ? ` (${error.code})` : '';
      throw new Error(`Cannot read the TLS ${what} at ${path}${code}.`, { cause: error });
    }
  };
  return { cert: readPem(cert, 'certificate'), key: readPem(key, 'private key') };
}

export function startLocalHost({
  host = '127.0.0.1',
  port = LOCAL_HOST_DEFAULT_PORT,
  distRoot = fileURLToPath(new URL('../dist', import.meta.url)),
  tls,
}: { host?: string; port?: number; distRoot?: string; tls?: LocalHostTls } = {}): Promise<LocalHostServer> {
  if (!['127.0.0.1', '::1', 'localhost'].includes(host) && !remoteBrowserAuthRequired())
    throw new Error('A non-loopback browser host requires HOTSHEET_BROWSER_AUTH_MODE=remote.');
  // HS2-5NH6E4: the desktop bridge reads pairing credentials through its machine server, so a
  // rebuilt host asks for Keychain access once rather than once per CLI process.
  useRemoteRegistryServer(machineServerRequest);
  const listener = getRequestListener(createLocalHostApp(distRoot).fetch),
    handle = (request: Parameters<typeof listener>[0], response: Parameters<typeof listener>[1]) => {
      void listener(request, response);
    },
    // HS2-747RTD: a direct TLS listener serves HTTPS and WSS through the same app and bridges. Its
    // origin is https, so the server issues Secure session cookies (remote_auth.rs).
    server: LocalHostServer = tls ? createTlsServer({ cert: tls.cert, key: tls.key }, handle) : createServer(handle),
    scheme = tls ? 'https' : 'http';
  const clientBuild = servedClientBuildId(distRoot);
  installProjectWebSocketBridge({ httpServer: server }, undefined, undefined, () => clientBuild);
  installPeerWebSocketGateway(server);
  return new Promise((resolveListen, reject) => {
    server.once('error', reject);
    server.listen(port, host, () => {
      const address = server.address();
      if (!address || typeof address === 'string') {
        reject(new Error('Hot Sheet client listener has no network address.'));
        return;
      }
      void publishClientUrl(localClientUrl(address.address, address.port, scheme))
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

// Started directly (`node dist-host/local-host.js [--host <address>] [--port <port>]
// [--tls-cert <pem> --tls-key <pem>] [--feature <name>]…`).
if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  // HS2-RR4PMF: the headless desktop draft collection runs alone, with no host or snapshot work.
  if (process.argv.includes('--collect-desktop-draft-files')) {
    const { code, output } = await collectDesktopDraftFilesCommand(argument('collect-desktop-draft-files'));
    (code === 2 ? process.stderr : process.stdout).write(`${output}\n`);
    process.exit(code);
  }
  const host = argument('host') ?? '127.0.0.1',
    port = Number(argument('port') ?? LOCAL_HOST_DEFAULT_PORT),
    // Read before any snapshot work, so a wrong path fails at once (HS2-747RTD).
    tls = localHostTlsFrom(argument('tls-cert'), argument('tls-key')),
    scheme = tls ? 'https' : 'http';
  // Validate legacy feature arguments before any snapshot work (HS2-EF4BGZ).
  parseHostFeatures(process.argv.slice(2), process.env);
  const bundledTicketSources = packagedTicketSources(import.meta.url, process.execPath);
  if (bundledTicketSources) process.env.HOTSHEET_DESKTOP_TICKET_SOURCES = bundledTicketSources;
  else delete process.env.HOTSHEET_DESKTOP_TICKET_SOURCES;
  // HS2-FDNC72: the packaged ai_drive plugin; the server routes nothing through it unapproved.
  const bundledAiDrives = packagedAiDrives(import.meta.url, process.execPath);
  if (bundledAiDrives) process.env.HOTSHEET_DESKTOP_AI_DRIVES = bundledAiDrives;
  else delete process.env.HOTSHEET_DESKTOP_AI_DRIVES;
  // HS2-4JVJEV: the packaged notifiers; the server delivers nothing through them unapproved.
  const bundledNotifiers = packagedNotifiers(import.meta.url, process.execPath);
  if (bundledNotifiers) process.env.HOTSHEET_DESKTOP_NOTIFIERS = bundledNotifiers;
  else delete process.env.HOTSHEET_DESKTOP_NOTIFIERS;
  // HS2-EPAEFN: the packaged claim-backends bridge; nothing claims through it unapproved.
  const bundledClaimBackends = packagedClaimBackends(import.meta.url, process.execPath);
  if (bundledClaimBackends) process.env.HOTSHEET_DESKTOP_CLAIM_BACKENDS = bundledClaimBackends;
  else delete process.env.HOTSHEET_DESKTOP_CLAIM_BACKENDS;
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
  // HS2-FDTZX3: this pinned host protects its machine server only while it holds a live lease.
  const releaseLease = holdPinnedHostLease(hotsheetHome());
  let server: LocalHostServer;
  try {
    server = await startLocalHost({ host, port, distRoot: snapshot.distRoot, tls });
  } catch (error) {
    releaseLease();
    snapshot.dispose();
    throw error;
  }
  server.once('close', snapshot.dispose);
  const address = server.address(),
    listening = typeof address === 'object' && address ? address.port : port;
  const readyFile = clientReadyFile();
  if (readyFile !== undefined)
    writeFileSync(readyFile, JSON.stringify({ url: localClientUrl(host, listening, scheme), pid: process.pid }), {
      mode: 0o600,
    });
  console.log(`Hot Sheet production client on ${scheme}://${host}:${listening}/`);
  console.log(`UX component catalog on ${scheme}://${host}:${listening}/ux-demo`);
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
      releaseLease();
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
