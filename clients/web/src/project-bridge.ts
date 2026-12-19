import { createHash, randomUUID } from 'node:crypto';
import { closeSync, mkdirSync, openSync, renameSync, statSync } from 'node:fs';
import { access, readdir, readFile, realpath, rename, rm, stat, writeFile } from 'node:fs/promises';
import { basename, dirname, extname, resolve } from 'node:path';

import { cargoDebugBinary } from '../scripts/cargo-debug-binary.mjs';
import type { Checkout } from './api';
import { CHANGE_MUX_PATH } from './change-mux-bridge';
import { spawn } from './child-process';
import { restoreLegacyCodexHookCli } from './codex-hook-compat';
import { assessCompatibility, type CompatibilityAssessment, type ServerCompatibility } from './compatibility';
import { dropHopByHopHeaders } from './hop-by-hop-headers';
import {
  type BackupGit,
  backupGit,
  hasCompletedHs1Import,
  hasHs1Backup,
  invalidateHs1Backup,
  readImportCompletion,
  recordHs1Backup,
  requireHs1Backup,
} from './hs1-backup';
import { errorMessageOf, errorText, isRecord, parseJson, responseJson, responseJsonBody } from './json-value';
import { hotsheetHome, hotsheetLegacyHome, type MachineHomeEnvironment, nonBlank } from './machine-home';
import { type McpLaunchNotice, mcpLaunchNotice } from './mcp-launch-notices';
import type { MigrationJob, MigrationProgress, MigrationResult } from './migration-progress';
import { parseGitProgress, parseMigrationProgress, runMigrationProcess } from './migration-stream';
import { pinnedHostLive } from './pinned-host-lease';
import {
  type CliCompatibility,
  cliCompatibilitySchema,
  type InstanceInfo,
  instanceInfoSchema,
} from './project-bridge-response-schema';
import { resolveProjectRoot } from './project-relocation';
import { PROJECT_SESSION_LOST_MESSAGE } from './project-session-recovery';
import {
  HOST_HEALTH_SNAPSHOT_TOPIC,
  HOST_NOTIFICATIONS_TOPIC,
  HOST_PERMISSIONS_TOPIC,
  isCheckoutWorkersTopic,
  isOrchestrationTargetLinesTopic,
  ORCHESTRATION_RUN_EVENTS_TOPIC,
  ORCHESTRATION_TIMELINE_TOPIC,
  SYSTEMS_CAPACITY_TOPIC,
} from './realtime-protocol';
import type { RegisteredProject } from './registered-projects-model';
import {
  remoteConnectionCreate,
  remoteConnectionItem,
  remoteConnectionList,
  type RemoteConnectionScope,
} from './remote-projects/connections';
import {
  type CredentialAccessCursor,
  type CredentialAccessHost,
  type CredentialAccessQuery,
  type CredentialAccessUpdate,
  parseCredentialAccessSnapshot,
} from './remote-projects/credential-access';
import {
  discoverRemoteProjects,
  type PrivateRemoteConnection,
  privateRemoteConnection,
  requireCurrentRemoteBinding,
} from './remote-projects/host';
import { remoteCheckoutPath, remoteHostLabel, remoteProjectId, remoteProjectTabName } from './remote-projects/identity';
import { remotePermissionList, type RemotePermissionScope } from './remote-projects/permissions';
import {
  remoteTerminalItem,
  remoteTerminalLaunchCwd,
  remoteTerminalList,
  type RemoteTerminalScope,
} from './remote-projects/terminals';
import { remoteRequest } from './remote-projects/transport';
import { developmentRepositoryRoot } from './repository-root';
import {
  ignoreBody,
  parseCheckout,
  parseCheckouts,
  parseCorruptTicketPaths,
  parseFollowedRelocation,
  parseOpenedCheckout,
  parseServerCompatibility,
  type ResponseParser,
} from './server-response-parsers';
import { type ServerStartPhase, ServerStartStatus } from './server-start-status';

export interface ProjectSession {
  id: string;
  root: string;
  name: string;
  stores: string[];
  apiPath: string;
  /** Advertises the multiplexed change long-poll (HS2-6W1NNF); older bridges omit it. */
  changeMuxPath?: string;
  /** An opaque scope shared only by admitted local opens on the same supervised server. */
  terminalControlServerId?: string;
  /** An opaque scope shared by desktop opens using the same reviewed remote credential revision. */
  remoteTerminalControlId?: string;
  /** HS2-CW8EY3: a remote project's machine, as its tab names it; absent for a local project. */
  remoteHost?: string;
  compatibility: CompatibilityAssessment;
  needsTicketSetup: boolean;
  needsHs1Migration: boolean;
  hs1ImportCompleted: boolean;
  hs1CleanupEligible: boolean;
  hs1RegistrationRepairAvailable: boolean;
  hs1SourcePath?: string;
  hs1DatabasePath?: string;
  hs1PostgresVersion?: string;
  /**
   * Why opening skipped the project's setup refresh (HS2-0TXM8S). The project is fully usable;
   * its AI-tool setup may be unchanged or only partially updated.
   */
  setupWarning?: string;
  /** New bundled sections preserved because their local bodies differ. */
  bundledGuidanceBlocked?: { path: string; section: string; installedVersion: number; bundledVersion: number }[];
  /** Codex hook bytes changed; the user must review them in this checkout (HS2-4AR09Z). */
  codexHooksChanged?: string;
  /**
   * The user's own Codex instruction budget is below what this project's instructions need, so Codex
   * cuts off their end (HS2-TJQFNS, HS2-XQPB6Q).
   */
  codexInstructionBudgetLow?: { path: string; value: number; needed: number };
  /** AI tools that may not start Hot Sheet's MCP server from the Dock or Finder (HS2-CATASJ). */
  mcpLaunchNotices?: McpLaunchNotice[];
  /**
   * The running machine server is not the build this pinned host selected and could not be
   * restarted yet (HS2-46BKH7). The project is fully usable through the running server.
   */
  serverBuildNotice?: string;
}

export type { InstanceInfo } from './project-bridge-response-schema';
export interface UnhealthyServerRecovery {
  store: string;
  expected: { pid: number; url: string; started_at: string };
}
interface SessionTarget {
  url: string;
  secret: string;
  root?: string;
  serverStore?: string;
  terminalControlServerId?: string;
  ticketStore?: string;
  storeIds?: string[];
  storeRefresh?: number;
  remote?: {
    bindingId: string;
    bindingRevision: number;
    checkoutId: string;
    connection: PrivateRemoteConnection;
    terminalControlId?: string;
    /** The checkout's root on the remote host, read once for terminal launch and ownership. */
    root?: string;
    /** Ticket stores linked by that checkout, for store-root AI connections. */
    stores?: string[];
  };
}
interface CorruptDiagnostic {
  path: string;
}
export type RevealLauncher = (command: string, args: string[]) => Promise<void>;
export type FolderChooserRunner = (command: string, args: string[]) => Promise<string | undefined>;
export type GitRunner = (command: string, args: string[]) => Promise<void>;

type ProjectBridgeProcess = typeof process & {
  __hotsheetProjectSessions?: Map<string, SessionTarget>;
  __hotsheetRemoteSessionListeners?: Set<(projectId: string) => void>;
  __hotsheetRemoteSessionWaiters?: Map<string, Set<() => void>>;
  __hotsheetPendingHookNotices?: Map<string, ProjectSetupRefreshResult>;
};

/** Vite evaluates config plugins and its SSR dev entry in separate module graphs. Keep the
 * authenticated project-session registry on their shared process object so HTTP opens and
 * terminal WebSocket upgrades resolve the same session without exposing credentials. */
export function projectSessionRegistry(host: ProjectBridgeProcess = process): Map<string, SessionTarget> {
  return (host.__hotsheetProjectSessions ??= new Map<string, SessionTarget>());
}

const sessions = projectSessionRegistry();
const remoteSessionListeners = ((process as ProjectBridgeProcess).__hotsheetRemoteSessionListeners ??= new Set<
  (projectId: string) => void
>());
const remoteSessionWaiters = ((process as ProjectBridgeProcess).__hotsheetRemoteSessionWaiters ??= new Map<
  string,
  Set<() => void>
>());

export function onRemoteProjectSessionClosed(listener: (projectId: string) => void): () => void {
  remoteSessionListeners.add(listener);
  return () => remoteSessionListeners.delete(listener);
}

export function closeRemoteServerSessions(bindingId: string): void {
  for (const [projectId, session] of sessions) {
    if (session.remote?.bindingId !== bindingId) continue;
    sessions.delete(projectId);
    for (const listener of remoteSessionListeners) listener(projectId);
  }
}

export function revealCommand(path: string, hostPlatform = process.platform): { command: string; args: string[] } {
  if (hostPlatform === 'darwin') return { command: 'open', args: ['-R', path] };
  if (hostPlatform === 'win32') return { command: 'explorer.exe', args: [`/select,${path}`] };
  return { command: 'xdg-open', args: [dirname(path)] };
}

export function requireReportedCorruptPath(diagnostics: CorruptDiagnostic[], path: string): void {
  if (!diagnostics.some((item) => item.path === path))
    throw new Error('The corrupt ticket is no longer present in this checkout.');
}

const launchReveal: RevealLauncher = (command, args) =>
  new Promise((resolveLaunch, reject) => {
    const child = spawn(command, args, { detached: true, stdio: 'ignore' });
    child.once('error', reject);
    child.once('spawn', () => {
      child.unref();
      resolveLaunch();
    });
  });

export function folderChooserCommand(hostPlatform = process.platform): { command: string; args: string[] } {
  if (hostPlatform === 'darwin')
    return {
      command: 'osascript',
      args: ['-e', 'POSIX path of (choose folder with prompt "Choose a folder for Hot Sheet")'],
    };
  if (hostPlatform === 'win32')
    return {
      command: 'powershell.exe',
      args: [
        '-NoProfile',
        '-Command',
        "Add-Type -AssemblyName System.Windows.Forms; $dialog = New-Object System.Windows.Forms.FolderBrowserDialog; if ($dialog.ShowDialog() -eq 'OK') { $dialog.SelectedPath }",
      ],
    };
  return { command: 'zenity', args: ['--file-selection', '--directory', '--title=Choose a folder for Hot Sheet'] };
}

const runFolderChooser: FolderChooserRunner = (command, args) =>
  new Promise((resolveChoice, reject) => {
    const child = spawn(command, args, { stdio: ['ignore', 'pipe', 'ignore'] }),
      chunks: Buffer[] = [];
    child.stdout.on('data', (chunk: Buffer) => {
      chunks.push(chunk);
    });
    child.once('error', reject);
    child.once('close', (code) => {
      resolveChoice(code === 0 ? Buffer.concat(chunks).toString('utf8').trim() || undefined : undefined);
    });
  });

export async function chooseLocalFolder(
  runner: FolderChooserRunner = runFolderChooser,
  hostPlatform = process.platform,
): Promise<string | undefined> {
  const command = folderChooserCommand(hostPlatform);
  return runner(command.command, command.args);
}

/** Open the host's native file chooser without moving the selected file into the browser. */
export function chooseLocalPairingBundle(
  runner: FolderChooserRunner = runFolderChooser,
  hostPlatform = process.platform,
): Promise<string | undefined> {
  if (hostPlatform === 'darwin')
    return runner('osascript', ['-e', 'POSIX path of (choose file with prompt "Choose a Hot Sheet pairing bundle")']);
  if (hostPlatform === 'win32')
    return runner('powershell.exe', [
      '-NoProfile',
      '-Command',
      "Add-Type -AssemblyName System.Windows.Forms; [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false); $dialog = New-Object System.Windows.Forms.OpenFileDialog; $dialog.Title = 'Choose a Hot Sheet pairing bundle'; if ($dialog.ShowDialog() -eq 'OK') { $dialog.FileName }",
    ]);
  return runner('zenity', ['--file-selection', '--title=Choose a Hot Sheet pairing bundle']);
}

/** Refuse API use across a negotiated hard boundary. Unknown metadata stays usable
 * for pre-handshake development servers, but an explicit skew result is authoritative. */
export function requireCompatibleServer(assessment: CompatibilityAssessment): void {
  if (assessment.kind === 'client_too_old') {
    throw new Error(
      `Hot Sheet 2 update required. This project cannot be opened because its server requires a newer HS2 client. ${assessment.detail ?? ''}`.trim(),
    );
  }
  if (assessment.kind === 'server_too_old') {
    throw new Error(
      `Hot Sheet 2 server update required. This client cannot open the project through the older server. ${assessment.detail ?? ''}`.trim(),
    );
  }
}

/** Refuse a store/bootstrap operation before it crosses a server format boundary. The
 * application version can remain identical during pre-release schema work, so negotiate
 * the actual store range instead of treating a version label as compatibility. */
export function requireStoreSchemaCompatibility(
  server: ServerCompatibility | undefined,
  cli: CliCompatibility,
  mode: 'open' | 'create',
): void {
  const schema = mode === 'create' ? cli.store_schema.creates : cli.selected_store_schema;
  if (schema === undefined || schema === null || !server?.store_schema || schema <= server.store_schema.max) return;
  const action =
    mode === 'create'
      ? 'No ticket repository was created.'
      : 'This ticket repository cannot be opened through that server.';
  throw new Error(
    `${action} This project is connected to an older Hot Sheet server build that supports ticket-store schema through ${server.store_schema.max}, while the current Hot Sheet CLI ${mode === 'create' ? 'creates' : 'found'} schema ${schema}. Finish any active work in this project, stop or restart its detached Hot Sheet server, then reopen the project.`,
  );
}

export { developmentRepositoryRoot };

async function exists(path: string) {
  try {
    await access(path);
    return true;
  } catch {
    return false;
  }
}

/**
 * Whether an executable is present at `path`. On Windows an override such as `HOTSHEET_CLI_BIN`
 * may name the binary without its `.exe` suffix, as Unix-style instructions do; `spawn` resolves
 * that name, so the existence check before it must too (HS2-C4AK2J).
 */
export async function executableExists(
  path: string,
  platform = process.platform,
  present: (candidate: string) => Promise<boolean> = exists,
): Promise<boolean> {
  if (await present(path)) return true;
  return platform === 'win32' && extname(path) === '' && present(`${path}.exe`);
}

/*
 * The bridge's binaries and migrator script: an explicit override wins, else each resolves from the
 * checkout. An unset, empty, or whitespace-only override counts as unset (HS2-GVSJ5Y), so a failed
 * `$(…)` substitution never names a binary of spaces in the working directory.
 */
export function toolBinary(environment: MachineHomeEnvironment = process.env): string {
  return (
    nonBlank(environment.HOTSHEET_CLI_BIN) ??
    cargoDebugBinary(developmentRepositoryRoot(process.cwd(), environment), 'hotsheet-cli', environment)
  );
}

export function migrateBinary(environment: MachineHomeEnvironment = process.env): string {
  return (
    nonBlank(environment.HOTSHEET_MIGRATE_BIN) ??
    cargoDebugBinary(developmentRepositoryRoot(process.cwd(), environment), 'hotsheet-migrate', environment)
  );
}

export function migratorScript(environment: MachineHomeEnvironment = process.env): string {
  return (
    nonBlank(environment.HOTSHEET_MIGRATOR) ??
    resolve(developmentRepositoryRoot(process.cwd(), environment), 'migrator/src/export.mjs')
  );
}

export function serverBinary(environment: MachineHomeEnvironment = process.env): string {
  return (
    nonBlank(environment.HOTSHEET_SERVER_BIN) ??
    cargoDebugBinary(developmentRepositoryRoot(process.cwd(), environment), 'hotsheet-server', environment)
  );
}

/** The durable hook CLI a snapshot host keeps outside its temporary directory, if any. */
export function hookCliBinary(environment: MachineHomeEnvironment = process.env): string | undefined {
  return nonBlank(environment.HOTSHEET_HOOK_CLI_BIN);
}

const HS1_MARKER = '.hotsheet/db/PG_VERSION';
const HS1_CLEANUP_ENTRIES = new Set([
  '.db-content-marker.json',
  '.db-created-empty.json',
  'attachments',
  'auth-devices.json',
  'channel-port',
  'channel-ports.d',
  'codex-app-server.json',
  'db',
  'freeze.log',
  'hotsheet.lock',
  'mcp.log',
  'mcp.log.old',
  'open-tickets.md',
  'secret.json',
  'settings.json',
  'settings.local.json',
  'ticket-drafts',
  'worklist.md',
]);
export function hs1MigrationArgs(root: string, ticketStore: string, exporter: string): string[] {
  return [resolve(root, '.hotsheet'), '-C', ticketStore, '--migrator', exporter];
}
/** The migrator step that commits Hot Sheet's own store ignore rules before a backup push (HS2-HSHT2G). */
export function hs1BackupPreparationArgs(ticketStore: string): string[] {
  return ['-C', ticketStore, '--prepare-backup'];
}
export function preserveHs1Entry(name: string): boolean {
  return !HS1_CLEANUP_ENTRIES.has(name);
}
export function isHs2SettingsValue(value: unknown): boolean {
  return (
    typeof value === 'object' &&
    value !== null &&
    Number.isSafeInteger((value as Record<string, unknown>).$hotsheetSchema) &&
    Number((value as Record<string, unknown>).$hotsheetSchema) >= 1
  );
}
async function isHs2SettingsFile(path: string): Promise<boolean> {
  try {
    return isHs2SettingsValue(JSON.parse(await readFile(path, 'utf8')));
  } catch {
    return false;
  }
}

export interface Hs1MigrationResult {
  ticketStore: string;
  connectionId: string;
  tickets: number;
  attachments: number;
  toolsConfigured: boolean;
}
export type ProcessRunner = (command: string, args: string[], cwd: string) => Promise<string>;
const runProcess: ProcessRunner = (command, args, cwd) =>
  new Promise((resolveRun, reject) => {
    const child = spawn(command, args, { cwd, stdio: ['ignore', 'pipe', 'pipe'] }),
      stdout: Buffer[] = [],
      stderr: Buffer[] = [];
    child.stdout.on('data', (chunk: Buffer) => stdout.push(chunk));
    child.stderr.on('data', (chunk: Buffer) => stderr.push(chunk));
    child.once('error', reject);
    child.once('close', (code) => {
      const output = Buffer.concat(stdout).toString('utf8'),
        error = Buffer.concat(stderr).toString('utf8').trim();
      if (code === 0) resolveRun(output);
      else reject(new Error(error || `${command} exited with status ${code ?? 'unknown'}.`));
    });
  });

/** Validate `hotsheet-cli compatibility --json` output (HS2-3DA0FQ). */
export function parseCliCompatibility(value: unknown): CliCompatibility {
  if (!cliCompatibilitySchema.safeParse(value).success)
    throw new Error('hotsheet-cli returned an invalid compatibility report.');
  return value as CliCompatibility;
}

async function cliCompatibility(store: string | undefined, runner: ProcessRunner): Promise<CliCompatibility> {
  const args = [...(store ? ['-C', store] : []), 'compatibility', '--json'];
  return parseCliCompatibility(parseJson(await runner(toolBinary(), args, developmentRepositoryRoot())));
}

export async function developmentSetupAssetsFingerprint(repositoryRoot = developmentRepositoryRoot()): Promise<string> {
  const root = resolve(repositoryRoot, 'plugins'),
    hash = createHash('sha256');
  const byByteName = (a: { name: string }, b: { name: string }) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0);
  const directories = (await readdir(root, { withFileTypes: true }))
    .filter((entry) => entry.isDirectory())
    .sort(byByteName);
  for (const directory of directories) {
    hash.update(directory.name);
    hash.update('\0');
    const path = resolve(root, directory.name),
      files = (await readdir(path, { withFileTypes: true })).filter((entry) => entry.isFile()).sort(byByteName);
    for (const file of files) {
      hash.update(file.name);
      hash.update('\0');
      hash.update(await readFile(resolve(path, file.name)));
      hash.update('\0');
    }
  }
  return hash.digest('hex');
}

/** Set by `snapshotLocalHostArtifacts` when the host runs startup copies of its binaries (HS2-A3C894). */
export const LOCAL_HOST_SNAPSHOT_ENV = 'HOTSHEET_LOCAL_HOST_SNAPSHOT';

/** A stable host (production snapshot or stable dev server) whose pinned CLI predates later
 * in-tree template edits. Expected drift between deliberate restarts, not a broken build. */
export class SetupTemplatesChangedSinceHostStartError extends Error {}

/** True for the hosts `npm run {prod,dev}:rebuild` start: they stay on what they started with. */
export function isStableLocalHost(environment: Readonly<Record<string, string | undefined>> = process.env): boolean {
  return environment[LOCAL_HOST_SNAPSHOT_ENV] === '1' || environment.HOTSHEET_WEB_STABLE_DEV === '1';
}

export function requireCurrentSetupAssets(
  cli: CliCompatibility,
  sourceFingerprint: string,
  snapshotHost = isStableLocalHost(),
): void {
  if (cli.setup_assets_fingerprint === sourceFingerprint) return;
  // A snapshot host's CLI is intentionally pinned at startup, so in-tree template edits are expected
  // drift rather than a broken build. Still refuse the refresh (the pinned CLI would write older
  // guidance), but say what actually fixes it (HS2-A3C894).
  if (snapshotHost && cli.setup_assets_fingerprint)
    throw new SetupTemplatesChangedSinceHostStartError(
      'Setup templates changed after this Hot Sheet host started. Restart the host to apply the newer project guidance. No setup files were changed.',
    );
  const detail = cli.setup_assets_fingerprint
    ? 'does not match the current setup templates'
    : 'does not report a setup-template fingerprint';
  throw new Error(
    `The development Hot Sheet CLI ${detail} and may overwrite newer project guidance. Run cargo build -p hotsheet-cli, then reopen the project. No setup files were changed.`,
  );
}

async function requireCurrentSetupCli(store: string | undefined, runner: ProcessRunner): Promise<CliCompatibility> {
  const [cli, sourceFingerprint] = await Promise.all([
    cliCompatibility(store, runner),
    developmentSetupAssetsFingerprint(),
  ]);
  requireCurrentSetupAssets(cli, sourceFingerprint);
  return cli;
}

function sessionForRoot(root: string): SessionTarget | undefined {
  return [...sessions.values()].find((target) => target.root === root);
}

export interface ProjectSetupRefreshResult {
  warning?: string;
  codexHooksChanged?: string;
  codexInstructionBudgetLow?: { path: string; value: number; needed: number };
  bundledGuidanceBlocked?: { path: string; section: string; installedVersion: number; bundledVersion: number }[];
  mcpLaunchNotices?: McpLaunchNotice[];
}

export function setupRefreshNotices(report: unknown): ProjectSetupRefreshResult {
  if (!report || typeof report !== 'object' || !('set_up' in report) || !Array.isArray(report.set_up))
    throw new Error('The Hot Sheet CLI returned an invalid setup report.');
  const result: ProjectSetupRefreshResult = {};
  for (const tool of report.set_up as unknown[]) {
    if (!tool || typeof tool !== 'object' || !('notices' in tool) || !Array.isArray(tool.notices)) continue;
    for (const notice of tool.notices as unknown[]) {
      if (
        notice &&
        typeof notice === 'object' &&
        'kind' in notice &&
        notice.kind === 'codex_hooks_changed' &&
        'path' in notice &&
        typeof notice.path === 'string' &&
        notice.path.trim()
      )
        result.codexHooksChanged = notice.path;
      if (
        notice &&
        typeof notice === 'object' &&
        'kind' in notice &&
        notice.kind === 'codex_instruction_budget_low' &&
        'path' in notice &&
        typeof notice.path === 'string' &&
        notice.path.trim() &&
        'value' in notice &&
        typeof notice.value === 'number' &&
        Number.isSafeInteger(notice.value) &&
        'needed' in notice &&
        typeof notice.needed === 'number' &&
        Number.isSafeInteger(notice.needed)
      )
        result.codexInstructionBudgetLow = { path: notice.path, value: notice.value, needed: notice.needed };
      if (
        notice &&
        typeof notice === 'object' &&
        'kind' in notice &&
        notice.kind === 'bundled_guidance_blocked' &&
        'path' in notice &&
        typeof notice.path === 'string' &&
        'section' in notice &&
        typeof notice.section === 'string' &&
        'installed_version' in notice &&
        typeof notice.installed_version === 'number' &&
        Number.isSafeInteger(notice.installed_version) &&
        'bundled_version' in notice &&
        typeof notice.bundled_version === 'number' &&
        Number.isSafeInteger(notice.bundled_version)
      )
        (result.bundledGuidanceBlocked ??= []).push({
          path: notice.path,
          section: notice.section,
          installedVersion: notice.installed_version,
          bundledVersion: notice.bundled_version,
        });
      // HS2-762WT3: a customized section whose merge conflicts is held like a blocked one,
      // so it keeps the same review notice until the merge screen (HS2-7QHYWQ) ships.
      if (
        notice &&
        typeof notice === 'object' &&
        'kind' in notice &&
        notice.kind === 'guidance_merge_conflict' &&
        'path' in notice &&
        typeof notice.path === 'string' &&
        'section' in notice &&
        typeof notice.section === 'string' &&
        'installed_version' in notice &&
        typeof notice.installed_version === 'number' &&
        Number.isSafeInteger(notice.installed_version) &&
        'new_version' in notice &&
        typeof notice.new_version === 'number' &&
        Number.isSafeInteger(notice.new_version)
      )
        (result.bundledGuidanceBlocked ??= []).push({
          path: notice.path,
          section: notice.section,
          installedVersion: notice.installed_version,
          bundledVersion: notice.new_version,
        });
      // HS2-CATASJ: an AI tool may not start Hot Sheet when launched from the Dock or Finder.
      const launch = mcpLaunchNotice(notice);
      if (launch) (result.mcpLaunchNotices ??= []).push(launch);
    }
  }
  return result;
}

/** Retain an undelivered notice when the server/open step fails after setup already wrote hooks. */
export async function deliverProjectSetupNotice<T>(
  root: string,
  result: ProjectSetupRefreshResult,
  open: (result: ProjectSetupRefreshResult) => Promise<T>,
  pending: Map<string, ProjectSetupRefreshResult> = ((process as ProjectBridgeProcess).__hotsheetPendingHookNotices ??=
    new Map<string, ProjectSetupRefreshResult>()),
): Promise<T> {
  if (
    result.codexHooksChanged ||
    result.codexInstructionBudgetLow ||
    result.mcpLaunchNotices?.length ||
    result.warning ||
    result.bundledGuidanceBlocked?.length
  )
    pending.set(root, { ...pending.get(root), ...result });
  const notice = pending.get(root);
  const opened = await open({ ...notice, ...result });
  if (pending.get(root) === notice) pending.delete(root);
  return opened;
}

/**
 * Refresh a project's setup while opening it, without letting a refusal block the project
 * (HS2-0TXM8S). The refresh only rewrites AI-tool guidance; a stale development CLI must not
 * write it, but that is no reason to keep the user out of their tickets. Returns the reason the
 * refresh was skipped or changed Codex hooks, for the respective banner.
 */
export async function refreshProjectSetupOnOpen(
  root: string,
  store: string,
  refresh: (root: string, store: string) => Promise<ProjectSetupRefreshResult | undefined> = refreshLocalProjectSetup,
): Promise<ProjectSetupRefreshResult> {
  try {
    return (await refresh(root, store)) ?? {};
  } catch (reason) {
    return { warning: errorText(reason) };
  }
}

/** Run current-app setup writers independently of the detached server's build, after a
 * source/compiled-template handshake proves that the CLI cannot restore stale guidance. */
export async function refreshLocalProjectSetup(
  root: string,
  store: string,
  runner: ProcessRunner = runProcess,
): Promise<ProjectSetupRefreshResult> {
  try {
    await requireCurrentSetupCli(store, runner);
  } catch (error) {
    // HS2-6VQ5RV: a stable host must look the same on every refresh and device until the user
    // restarts it. Skip the refresh silently; the next deliberate relaunch picks the templates up.
    if (error instanceof SetupTemplatesChangedSinceHostStartError) return {};
    throw error;
  }
  await restoreLegacyCodexHookCli(root, hookCliBinary());
  let output: string;
  try {
    // HS2-K99RB5: `--on-open` honors ai_setup.refresh_on_open. Under Ask or Off it writes
    // nothing; under Ask the server's project-open refresh shows the permission card.
    output = await runner(
      toolBinary(),
      ['-C', store, 'setup', '--refresh', '--on-open', '--project', root, '--json'],
      developmentRepositoryRoot(),
    );
  } catch (error) {
    // HS2-DXTJ51: the server's project-open refresh reports a refused config in the inbox.
    if (isInboxReportedSetupRefusal(error)) return {};
    throw error;
  }
  return setupRefreshNotices(JSON.parse(output));
}

/** The wording every per-file setup refusal (`SetupError::UnreadableConfig` and `UnreadableFile`
 * in `crates/hotsheet-plugins/src/setup.rs`) carries; a policy test pins it to that source. */
export const SETUP_FILE_REFUSAL_MARKER = 'Hot Sheet left the file unchanged.';

/**
 * Whether a failed `setup --refresh` is a refused config or instruction file (HS2-DXTJ51). The
 * server's project-open refresh (HS2-52X9PN) runs right after the bridge's, holds only the refused
 * tool, and publishes the same refusal as a checkout warning in the notification inbox, deduped per
 * file until acknowledged. The inbox is its one surface, so the bridge raises no setup banner for it.
 * Bridge-only failures (a stale or missing CLI, an invalid report, any other refusal) keep the banner.
 */
export function isInboxReportedSetupRefusal(error: unknown): boolean {
  return error instanceof Error && error.message.includes(SETUP_FILE_REFUSAL_MARKER);
}

export async function migrateHs1Project(
  rootInput: string,
  locationInput?: string,
  runner: ProcessRunner = runProcess,
  observe?: (progress: MigrationProgress) => void | Promise<void>,
): Promise<Hs1MigrationResult> {
  const root = await realpath(rootInput.trim());
  if (!(await exists(resolve(root, HS1_MARKER))))
    throw new Error('Hot Sheet 1 data is no longer present in this project.');
  const ticketStore = locationInput?.trim() ? resolve(locationInput.trim()) : `${root}.hs2`,
    binary = migrateBinary(),
    exporter = migratorScript();
  if (!(await executableExists(binary)))
    throw new Error(
      `Hot Sheet migrator is not built at ${binary}. Run cargo build -p hotsheet-cli --bin hotsheet-migrate.`,
    );
  if (!(await exists(exporter))) throw new Error(`Hot Sheet 1 exporter is not available at ${exporter}.`);
  await requireCurrentSetupCli(undefined, runner);
  let tickets: number, attachments: number;
  if (observe) {
    let result: { tickets: number; attachments: number } | undefined;
    await runMigrationProcess(
      binary,
      [...hs1MigrationArgs(root, ticketStore, exporter), '--progress-json'],
      developmentRepositoryRoot(),
      (line) => {
        const event = parseMigrationProgress(line);
        void observe(event);
        if (event.result) result = event.result;
      },
      false,
      async (childPid) => {
        await observe({ version: 1, phase: 'export_start', childPid });
      },
    );
    if (!result) throw new Error('The migrator exited without its verified completion result.');
    tickets = result.tickets;
    attachments = result.attachments;
  } else {
    const output = await runner(binary, hs1MigrationArgs(root, ticketStore, exporter), developmentRepositoryRoot());
    const match = output.match(/Imported (\d+) ticket\(s\) \((\d+) attachment file\(s\)\), skipped (\d+)/);
    tickets = match ? Number(match[1]) + Number(match[3]) : 0;
    attachments = match ? Number(match[2]) : 0;
  }
  await observe?.({ version: 1, phase: 'configure_tools' });
  let toolsConfigured = true;
  try {
    await runner(
      toolBinary(),
      ['-C', ticketStore, 'setup', '--detect', '--project', root],
      developmentRepositoryRoot(),
    );
  } catch (error) {
    toolsConfigured = false;
    await observe?.({
      version: 1,
      phase: 'configure_tools',
      // Setup can succeed on a later attempt, so this warning offers Retry (HS2-22SYSB).
      warningActionable: true,
      warning: `AI-tool setup needs attention: ${errorText(error)}`,
    });
  }
  const canonicalStore = await realpath(ticketStore);
  for (const session of sessions.values()) {
    if (session.root === root) session.ticketStore = canonicalStore;
  }
  return {
    ticketStore: canonicalStore,
    connectionId: gitTicketStoreConnectionId(canonicalStore),
    tickets,
    attachments,
    toolsConfigured,
  };
}

type ProcessProbe = (pid: number) => boolean;
function processIsRunning(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === 'EPERM';
  }
}
interface Hs1ChannelRegistration {
  pid: number;
  slug?: string;
}
/** Mirror HS1's channelSlug identity contract for `<project>/.hotsheet`. */
export function hs1ChannelSlug(directory: string): string {
  const name = basename(dirname(resolve(directory))),
    slug = name
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-+|-+$/g, '');
  return slug || 'project';
}
async function hs1ChannelPids(directory: string): Promise<number[]> {
  const paths = [resolve(directory, 'channel-port')];
  try {
    for (const entry of await readdir(resolve(directory, 'channel-ports.d'), { withFileTypes: true }))
      if (entry.isFile() && entry.name.endsWith('.json')) paths.push(resolve(directory, 'channel-ports.d', entry.name));
  } catch {
    /* no per-process registry */
  }
  const registrations = await Promise.all(
    paths.map(async (path) => {
      try {
        const value = parseJson(await readFile(path, 'utf8'));
        return isRecord(value) && typeof value.pid === 'number' && Number.isSafeInteger(value.pid) && value.pid > 0
          ? { pid: value.pid, ...(typeof value.slug === 'string' && value.slug ? { slug: value.slug } : {}) }
          : undefined;
      } catch {
        return undefined;
      }
    }),
  );
  const expectedSlug = hs1ChannelSlug(directory);
  return [
    ...new Set(
      registrations
        .filter(
          (entry): entry is Hs1ChannelRegistration =>
            entry !== undefined && (entry.slug === undefined || entry.slug === expectedSlug),
        )
        .map((entry) => entry.pid),
    ),
  ];
}

async function optionalFile(path: string): Promise<string | undefined> {
  try {
    return await readFile(path, 'utf8');
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return undefined;
    throw error;
  }
}

async function hs1LockPid(directory: string): Promise<number | undefined> {
  const raw = await optionalFile(resolve(directory, 'hotsheet.lock'));
  if (raw === undefined) return undefined;
  let value: unknown;
  try {
    value = JSON.parse(raw);
  } catch {
    throw new Error('Cannot verify the Hot Sheet 1 project lock; no files were removed.');
  }
  const pid = typeof value === 'object' && value !== null ? (value as { pid?: unknown }).pid : undefined;
  if (typeof pid !== 'number' || !Number.isSafeInteger(pid) || pid <= 0)
    throw new Error('Cannot verify the Hot Sheet 1 project lock; no files were removed.');
  return pid;
}

async function requireHs1Stopped(directory: string, probe: ProcessProbe): Promise<void> {
  const running = (await hs1ChannelPids(directory)).filter(probe);
  const lockPid = await hs1LockPid(directory);
  if (lockPid !== undefined && probe(lockPid) && !running.includes(lockPid)) running.push(lockPid);
  if (running.length)
    throw new Error(
      `Hot Sheet 1 is still running for this project (process${running.length === 1 ? '' : 'es'} ${running.join(', ')}). Quit Hot Sheet 1 and its AI-tool channel sessions, then retry; no files were removed.`,
    );
}

export async function removeHs1LiveData(directory: string, probe: ProcessProbe = processIsRunning): Promise<string[]> {
  if (!(await exists(resolve(directory, 'db/PG_VERSION')))) return [];
  await requireHs1Stopped(directory, probe);
  const removed: string[] = [];
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    if (preserveHs1Entry(entry.name)) continue;
    if (
      (entry.name === 'settings.json' || entry.name === 'settings.local.json') &&
      (await isHs2SettingsFile(resolve(directory, entry.name)))
    )
      continue;
    await rm(resolve(directory, entry.name), { recursive: true, force: true });
    removed.push(entry.name);
  }
  return removed.sort();
}

async function writeJsonAtomically(path: string, value: unknown): Promise<void> {
  const temporary = `${path}.${randomUUID()}.tmp`;
  try {
    const original = await stat(path);
    await writeFile(temporary, `${JSON.stringify(value, null, 2)}\n`, { flag: 'wx', mode: original.mode & 0o777 });
    await rename(temporary, path);
  } finally {
    await rm(temporary, { force: true });
  }
}

async function sameHs1Directory(candidate: string, directory: string): Promise<boolean> {
  if (resolve(candidate) === directory) return true;
  try {
    return (await realpath(candidate)) === (await realpath(directory));
  } catch {
    return false;
  }
}

async function hs1Registrations(root: string, legacyHome: string) {
  const directory = resolve(root, '.hotsheet');
  const projectsPath = resolve(legacyHome, 'projects.json');
  const projectsRaw = await optionalFile(projectsPath);
  let projects: string[] | undefined;
  if (projectsRaw !== undefined) {
    try {
      const parsed: unknown = JSON.parse(projectsRaw);
      if (!Array.isArray(parsed) || !parsed.every((entry) => typeof entry === 'string')) throw new Error();
      projects = parsed;
    } catch {
      throw new Error('Cannot read the Hot Sheet 1 saved project list; no files were removed.');
    }
  }
  const projectMatches = projects ? await Promise.all(projects.map((entry) => sameHs1Directory(entry, directory))) : [];
  const saved = projectMatches.includes(true);
  const mcpPath = resolve(root, '.mcp.json');
  const mcpRaw = await optionalFile(mcpPath);
  let mcp: Record<string, unknown> | undefined;
  let servers: Record<string, unknown> | undefined;
  if (mcpRaw !== undefined) {
    try {
      const parsed: unknown = JSON.parse(mcpRaw);
      if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) throw new Error();
      mcp = parsed as Record<string, unknown>;
      const listed = mcp.mcpServers;
      if (listed !== undefined) {
        if (typeof listed !== 'object' || listed === null || Array.isArray(listed)) throw new Error();
        servers = listed as Record<string, unknown>;
      }
    } catch {
      throw new Error('Cannot read the project MCP configuration; no files were removed.');
    }
  }
  const matchingKeys: string[] = [];
  for (const [key, server] of Object.entries(servers ?? {})) {
    if (key !== 'hotsheet-channel' && !key.startsWith('hotsheet-channel-')) continue;
    const args = typeof server === 'object' && server !== null ? (server as { args?: unknown }).args : undefined;
    if (!Array.isArray(args)) continue;
    for (let index = 0; index + 1 < args.length; index++) {
      const target: unknown = args[index + 1];
      if (args[index] === '--data-dir' && typeof target === 'string' && (await sameHs1Directory(target, directory))) {
        matchingKeys.push(key);
        break;
      }
    }
  }
  return { projectsPath, projects, projectMatches, saved, mcpPath, mcp, servers, matchingKeys };
}

/** Detect exact HS1 registrations left by cleanup runs that predate registry reconciliation. */
export async function hasHs1Registrations(root: string, legacyHome = hotsheetLegacyHome()): Promise<boolean> {
  const registrations = await hs1Registrations(root, legacyHome);
  return registrations.saved || registrations.matchingKeys.length > 0;
}

/** Remove only HS1 registrations for this checkout after verified backup and before live-data deletion. */
export async function reconcileHs1Registrations(
  root: string,
  legacyHome = hotsheetLegacyHome(),
  probe: ProcessProbe = processIsRunning,
): Promise<void> {
  const directory = resolve(root, '.hotsheet');
  await requireHs1Stopped(directory, probe);
  const { projectsPath, projects, projectMatches, saved, mcpPath, mcp, servers, matchingKeys } = await hs1Registrations(
    root,
    legacyHome,
  );
  if (saved) {
    const instanceRaw = await optionalFile(resolve(legacyHome, 'instance.json'));
    if (instanceRaw !== undefined) {
      let instance: unknown;
      try {
        instance = JSON.parse(instanceRaw);
      } catch {
        throw new Error('Cannot verify the Hot Sheet 1 app instance; no files were removed.');
      }
      const pid = typeof instance === 'object' && instance !== null ? (instance as { pid?: unknown }).pid : undefined;
      if (typeof pid !== 'number' || !Number.isSafeInteger(pid) || pid <= 0)
        throw new Error('Cannot verify the Hot Sheet 1 app instance; no files were removed.');
      if (probe(pid))
        throw new Error(`Hot Sheet 1 is still running (process ${pid}). Quit it, then retry; no files were removed.`);
    }
  }
  if (saved && projects)
    await writeJsonAtomically(
      projectsPath,
      projects.filter((_, index) => !projectMatches[index]),
    );
  if (matchingKeys.length && mcp && servers) {
    const remaining = Object.fromEntries(Object.entries(servers).filter(([key]) => !matchingKeys.includes(key)));
    await writeJsonAtomically(mcpPath, { ...mcp, mcpServers: remaining });
  }
}

export async function removeImportedHs1Data(projectId: string): Promise<string[]> {
  const session = sessions.get(projectId),
    root = session?.root;
  if (!root || !session.ticketStore) throw new Error('Project session has no imported ticket store.');
  await requireHs1Backup(session.ticketStore, root);
  await reconcileHs1Registrations(root);
  return removeHs1LiveData(resolve(root, '.hotsheet'));
}

// The CLI owns the default ticket prefix for every store it creates (HS2-WCF6NY), so the GUI never
// passes one and cannot drift from `init`, `import`, `launch` and `hotsheet-migrate`.
export function localStoreInitArgs(path: string, standalone = false): string[] {
  return standalone ? ['init', '--standalone', '--at', path] : ['init', '-C', path];
}

export function projectBootstrapArgs(root: string, store: string, remote?: string): string[] {
  return ['bootstrap', '--project', root, '--store', store, ...(remote ? ['--remote', remote] : [])];
}

export function projectServerPlan(
  bootstrapStore: string,
  root: string,
  ticketStore?: string,
): { serverStore: string; openBody: { root: string; stores?: string[] } } {
  return { serverStore: bootstrapStore, openBody: { root, ...(ticketStore ? { stores: [ticketStore] } : {}) } };
}

async function initializeStore(path: string, standaloneRoot?: string): Promise<void> {
  const binary = toolBinary();
  if (!(await executableExists(binary)))
    throw new Error(`Hot Sheet CLI is not built at ${binary}. Run cargo build -p hotsheet-cli.`);
  await new Promise<void>((resolveInit, reject) => {
    const child = spawn(binary, localStoreInitArgs(path, Boolean(standaloneRoot)), {
      cwd: standaloneRoot ?? developmentRepositoryRoot(),
      stdio: 'ignore',
    });
    child.once('error', reject);
    child.once('close', (code) => {
      if (code === 0) resolveInit();
      else reject(new Error(`Hot Sheet store setup exited with status ${code ?? 'unknown'}.`));
    });
  });
}

async function bootstrapStore(): Promise<string> {
  const path = resolve(hotsheetHome(), 'server-bootstrap.hs2');
  if (!(await exists(resolve(path, 'hotsheet-store.json')))) await initializeStore(path);
  return realpath(path);
}

async function localGitStorePaths(rootInput: string, locationInput?: string) {
  const root = await realpath(rootInput.trim());
  return { root, path: locationInput?.trim() ? resolve(locationInput.trim()) : `${root}.hs2` };
}

async function requireGitStoreServerCompatibility(root: string, cli: CliCompatibility, mode: 'open' | 'create') {
  const target = sessionForRoot(root);
  if (!target) return;
  const server = await serverRequest(target, '/compatibility', parseServerCompatibility).catch(() => undefined);
  requireStoreSchemaCompatibility(server, cli, mode);
}

export async function createLocalGitTicketStore(
  rootInput: string,
  locationInput?: string,
  runner: ProcessRunner = runProcess,
): Promise<string> {
  const { root, path } = await localGitStorePaths(rootInput, locationInput);
  const binary = toolBinary();
  if (!(await executableExists(binary)))
    throw new Error(`Hot Sheet CLI is not built at ${binary}. Run cargo build -p hotsheet-cli.`);
  const cli = await requireCurrentSetupCli((await exists(path)) ? path : undefined, runner);
  await requireGitStoreServerCompatibility(
    root,
    cli,
    (await exists(resolve(path, 'hotsheet-store.json'))) ? 'open' : 'create',
  );
  await runner(binary, projectBootstrapArgs(root, path), developmentRepositoryRoot());
  return realpath(path);
}

/** HS2-7VB81E: returning an existing candidate leaves both the project and the store untouched. */
export async function prepareLocalGitTicketStore(
  rootInput: string,
  locationInput?: string,
  existingOnly = false,
  runner: ProcessRunner = runProcess,
): Promise<{ ticketStore: string; existing: boolean }> {
  const { root, path } = await localGitStorePaths(rootInput, locationInput);
  if (await exists(resolve(path, 'hotsheet-store.json'))) {
    const ticketStore = await realpath(path);
    const cli = await cliCompatibility(ticketStore, runner);
    if (cli.selected_store_schema == null) throw new Error(`No Hot Sheet 2 ticket repository was found at ${path}.`);
    await requireGitStoreServerCompatibility(root, cli, 'open');
    return { ticketStore, existing: true };
  }
  if (existingOnly) throw new Error(`No Hot Sheet 2 ticket repository was found at ${path}.`);
  return { ticketStore: await createLocalGitTicketStore(root, path, runner), existing: false };
}

export const runGitCommand: GitRunner = (command, args) =>
  new Promise((resolveRun, reject) => {
    const child = spawn(command, args, { stdio: ['ignore', 'pipe', 'pipe'] }),
      stdout: Buffer[] = [],
      stderr: Buffer[] = [];
    child.stdout.on('data', (chunk: Buffer) => stdout.push(chunk));
    child.stderr.on('data', (chunk: Buffer) => stderr.push(chunk));
    child.once('error', reject);
    child.once('close', (code) => {
      if (code === 0) {
        resolveRun();
        return;
      }
      const detail = Buffer.concat(stderr).toString('utf8').trim() || Buffer.concat(stdout).toString('utf8').trim();
      reject(new Error(detail || `Git exited with status ${code ?? 'unknown'}.`));
    });
  });

export type GitRemoteOperation = 'add' | 'push';

/** Add actionable guidance for common Git-host failures while retaining Git's exact
 * diagnostic text. Unknown failures still keep both operation context and stderr. */
export function describeGitRemoteFailure(error: unknown, operation: GitRemoteOperation): Error {
  const detail = errorText(error).trim() || 'Git did not report any details.';
  const lower = detail.toLowerCase();
  let guidance: string;
  if (/remote .* already exists/.test(lower))
    guidance =
      'This ticket repository already has an origin remote. Use that remote, or remove or rename it before connecting a different one.';
  else if (/repository not found|does not appear to be a git repository/.test(lower))
    guidance =
      'The remote repository was not found, or your account cannot access it. Verify the clone URL and your access on the Git host, then try again.';
  else if (
    /permission denied|authentication failed|authentication required|could not read username|invalid username or (?:password|token)|access denied/.test(
      lower,
    )
  )
    guidance =
      'Git could not authenticate. Verify the clone URL and configure the required SSH key, access token, or credential manager for this account, then try again.';
  else if (/host key verification failed/.test(lower))
    guidance =
      'Git could not verify the SSH host key. Connect to the Git host once from a terminal to review and trust its host key, then try again.';
  else if (/could not resolve (?:host|hostname)|network is unreachable|connection (?:timed out|refused)/.test(lower))
    guidance =
      'Git could not reach the remote host. Check the hostname, network connection, VPN, or proxy, then try again.';
  else if (/non-fast-forward|fetch first|failed to push some refs/.test(lower))
    guidance =
      'The remote already contains commits that this new ticket repository does not have. Use an empty remote, or reconcile the two histories from a terminal before retrying.';
  else if (/src refspec .* does not match any|no commits yet/.test(lower))
    guidance = 'The ticket repository has no commit to push yet. Create its initial commit, then try again.';
  else
    guidance =
      operation === 'add'
        ? 'Git could not add the remote. Review Git’s diagnostic below and correct the repository or remote configuration before retrying.'
        : 'Git could not push the ticket repository. Review Git’s diagnostic below and correct the remote or authentication configuration before retrying.';
  return new Error(`${guidance} Git details: ${detail}`);
}

// HS2-8EWSPQ: standalone Connect & push uses the same native readiness check as headless backup.
export function connectStandaloneGitTicketStoreRemote(store: string, remote: string): Promise<void> {
  return connectGitTicketStoreRemote(store, remote, undefined, undefined, undefined, async (path) => {
    await runProcess(migrateBinary(), hs1BackupPreparationArgs(path), developmentRepositoryRoot());
  });
}

export async function connectGitTicketStoreRemote(
  storeInput: string,
  remoteInput: string,
  runner: GitRunner = runGitCommand,
  git: BackupGit = backupGit,
  observe?: (progress: MigrationProgress) => void | Promise<void>,
  /** Commits Hot Sheet's own store ignore rules before the readiness check (HS2-HSHT2G). */
  prepare?: (store: string) => Promise<void>,
): Promise<void> {
  const remote = remoteInput.trim();
  if (!remote || remote.startsWith('-') || /[\r\n]/.test(remote)) throw new Error('Enter a valid Git remote URL.');
  const store = await realpath(storeInput.trim());
  if (!(await exists(resolve(store, 'hotsheet-store.json'))))
    throw new Error('The ticket repository is no longer available.');
  // HS2-8SEWHJ: save the entered URL first, so a later readiness or push failure cannot
  // discard it. Hot Sheet records the origin it saved; only that origin may be replaced
  // by a corrected URL, and a user's own different origin is refused.
  const existing = await git(store, ['remote', 'get-url', 'origin']).catch(() => undefined);
  if (existing !== remote) {
    const saved = await git(store, ['config', '--get', SAVED_BACKUP_ORIGIN_KEY]).catch(() => undefined);
    if (existing && existing !== saved)
      throw describeGitRemoteFailure(new Error('remote origin already exists.'), 'add');
    try {
      await runner('git', ['-C', store, 'remote', existing ? 'set-url' : 'add', 'origin', remote]);
      await runner('git', ['-C', store, 'config', SAVED_BACKUP_ORIGIN_KEY, remote]);
    } catch (error) {
      throw describeGitRemoteFailure(error, 'add');
    }
  }
  let completion: Awaited<ReturnType<typeof readImportCompletion>>;
  try {
    await prepare?.(store);
    completion = await readImportCompletion(store, git);
  } catch (error) {
    throw savedOriginError(remote, error);
  }
  if (completion) await invalidateHs1Backup(store, git);
  try {
    if (observe) {
      await observe({ version: 1, phase: 'push_start' });
      await runMigrationProcess(
        'git',
        ['-C', store, 'push', '--progress', '-u', 'origin', 'HEAD'],
        developmentRepositoryRoot(),
        (line) => {
          const progress = parseGitProgress(line);
          if (progress) void observe(progress);
          if (/Writing objects:.*done\./.test(line)) void observe({ version: 1, phase: 'remote_acceptance' });
        },
        true,
        async (childPid) => {
          await observe({ version: 1, phase: 'push_start', childPid });
        },
      );
    } else await runner('git', ['-C', store, 'push', '-u', 'origin', 'HEAD']);
    await observe?.({ version: 1, phase: 'verify_backup' });
    if (completion) await recordHs1Backup(store, completion, git);
  } catch (error) {
    // The saved origin stays (HS2-8SEWHJ): Retry reuses it, and Change backup replaces it.
    throw savedOriginError(remote, describeGitRemoteFailure(error, 'push'));
  }
}

/** The store Git config key naming the origin Hot Sheet saved for a backup (HS2-8SEWHJ). */
export const SAVED_BACKUP_ORIGIN_KEY = 'hotsheet.backupOrigin';

/** Say that the entered URL is kept when a step after saving it fails (HS2-8SEWHJ). */
export function savedOriginError(remote: string, error: unknown): Error {
  const detail = errorText(error);
  return new Error(`Saved ${remote} as the ticket repository’s origin. ${detail}`);
}

export function gitTicketStoreConnectionId(path: string): string {
  return createHash('sha256').update(path).digest('hex').slice(0, 16);
}

/** Preserve the destination written by CLI linking across browser reloads. */
export async function linkedTicketStore(root: string): Promise<string | undefined> {
  for (const name of ['.hotsheet2/store', '.hotsheet/store']) {
    const linked = (
      await readFile(resolve(root, name), 'utf8').catch((error: unknown) => {
        if ((error as NodeJS.ErrnoException).code === 'ENOENT') return '';
        throw error;
      })
    ).trim();
    if (!linked) continue;
    const store = await realpath(resolve(root, linked));
    if (!(await exists(resolve(store, 'hotsheet-store.json'))))
      throw new Error('The linked ticket repository is unavailable or is not a Hot Sheet store.');
    return store;
  }
  return undefined;
}

export async function suggestedTicketStore(root: string): Promise<string | undefined> {
  const canonical = await realpath(root);
  const candidate = `${canonical}.hs2`;
  return (await exists(resolve(candidate, 'hotsheet-store.json'))) ? candidate : undefined;
}

/** Validate an instance registration file; undefined for any other shape (HS2-3DA0FQ). */
export function parseInstanceInfo(value: unknown): InstanceInfo | undefined {
  return instanceInfoSchema.safeParse(value).success ? (value as InstanceInfo) : undefined;
}

function storeInstanceId(canonicalStore: string): string {
  return createHash('sha256').update(canonicalStore).digest('hex').slice(0, 16);
}

async function instanceFor(store: string): Promise<InstanceInfo | undefined> {
  const canonical = await realpath(store);
  const id = storeInstanceId(canonical);
  try {
    const info = parseInstanceInfo(
      parseJson(await readFile(resolve(hotsheetHome(), 'instances', `${id}.json`), 'utf8')),
    );
    if (!info) throw new Error('invalid instance registration');
    process.kill(info.pid, 0);
    return info;
  } catch {
    return undefined;
  }
}

/** Whether a live process holds the store's writer lock: a server that has claimed the store
 * but has not registered yet (HS2-JC8B2Z). The lock file holds the holder's pid as text. */
async function storeLockHeld(store: string): Promise<boolean> {
  try {
    const canonical = await realpath(store),
      text = await readFile(resolve(hotsheetHome(), 'instances', `${storeInstanceId(canonical)}.lock`), 'utf8'),
      pid = Number(text.trim());
    if (!Number.isSafeInteger(pid) || pid <= 0) return false;
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

export interface ServerSupervisorPlatform {
  discover(): Promise<InstanceInfo | undefined>;
  /** `attempt` is 0 for the first health check of a supervision call and increases per retry. */
  probe(instance: InstanceInfo, attempt: number): Promise<boolean>;
  launch(): Promise<void>;
  /** Pause before the next readiness check; `attempt` lets the platform back off. */
  wait(attempt?: number): Promise<void>;
  /** Whether a live process holds the store's writer lock without having registered yet. */
  starting?(): Promise<boolean>;
  /** How the process this platform launched ended (for example `exit code 1`); undefined while it runs. */
  launchedExit?(): string | undefined;
  now?(): number;
}

/** A launched machine server's whole startup budget (HS2-JC8B2Z). A debug server on a loaded
 * machine can take tens of seconds to open its index and register; the supervisor waits on its
 * registration and a healthy probe, and ends early when the launched process exits with no
 * other server starting. This deadline only bounds a server that never becomes ready. */
export const SERVER_START_DEADLINE_MS = 90_000;

/** How long an already-registered server we did not launch may stay unhealthy before the
 * supervisor reports it as unhealthy instead of waiting (HS2-JC8B2Z). */
export const REGISTERED_SERVER_HEALTH_DEADLINE_MS = 20_000;

export interface SuperviseServerOptions {
  /** Deadline for a server this call launched or found starting. */
  startDeadlineMs?: number;
  /** Deadline for a registered server that was unhealthy from the first check. */
  registeredDeadlineMs?: number;
  /** HS2-BMZV1D: told each start phase, for the launch screen. */
  report?: (phase: ServerStartPhase) => void;
}

/** The bridge's one machine-server start tracker, read by `GET /__hotsheet/server-start` (HS2-BMZV1D). */
export const serverStartStatus = new ServerStartStatus();

export class UnhealthyManagedServerError extends Error {
  constructor(
    readonly instance: InstanceInfo,
    readonly store?: string,
  ) {
    super(
      `The Hot Sheet server process ${instance.pid} is registered but unhealthy. Active work was preserved; use the explicit local recovery action to stop this exact process before starting another server.`,
    );
  }
}

function sameInstance(left: InstanceInfo | undefined, right: InstanceInfo | undefined): boolean {
  return Boolean(
    left && right && left.pid === right.pid && left.url === right.url && left.started_at === right.started_at,
  );
}

function seconds(ms: number): string {
  return `${(ms / 1000).toFixed(1)} s`;
}

/** Discover and health-check the machine server, launching only after its registered process
 * is gone. This is safe under concurrent clients: the server writer lock remains the final
 * join-don't-collide boundary. Calls are event-driven by project open/API/WS reconnects.
 *
 * Readiness is the server's own signal, its instance registration plus a healthy probe, not a
 * fixed attempt count (HS2-JC8B2Z). Waiting ends when the launched process exits while no other
 * process holds the store lock, or at a generous overall deadline; each failure names the phase
 * and the elapsed time. */
export async function superviseServer(
  platform: ServerSupervisorPlatform,
  {
    startDeadlineMs = SERVER_START_DEADLINE_MS,
    registeredDeadlineMs = REGISTERED_SERVER_HEALTH_DEADLINE_MS,
    report = () => {},
  }: SuperviseServerOptions = {},
): Promise<InstanceInfo> {
  try {
    const instance = await superviseServerPhases(platform, startDeadlineMs, registeredDeadlineMs, report);
    report('ready');
    return instance;
  } catch (error) {
    report('failed');
    throw error;
  }
}

async function superviseServerPhases(
  platform: ServerSupervisorPlatform,
  startDeadlineMs: number,
  registeredDeadlineMs: number,
  report: (phase: ServerStartPhase) => void,
): Promise<InstanceInfo> {
  const now = (): number => platform.now?.() ?? Date.now(),
    started = now();
  report('finding');
  const first = await platform.discover();
  let probes = 0;
  if (first && (await platform.probe(first, probes++))) return first;
  let launched = false;
  if (!first) {
    report('starting');
    await platform.launch();
    launched = true;
  } else report('connecting');
  // A registered server we did not launch keeps the short budget unless it goes away and a
  // replacement has to start.
  let deadline = started + (launched ? startDeadlineMs : registeredDeadlineMs);
  let phase = launched
    ? 'waiting for the launched server to register'
    : 'waiting for the registered server to answer /health';
  for (let attempt = 0; now() < deadline; attempt += 1) {
    await platform.wait(attempt);
    const current = await platform.discover();
    if (current) {
      report('connecting');
      if (await platform.probe(current, probes++)) return current;
      phase = `registered (pid ${current.pid}) but not yet answering /health`;
      continue;
    }
    if (!launched) {
      report('starting');
      await platform.launch();
      launched = true;
      deadline = Math.max(deadline, now() + startDeadlineMs);
      phase = 'waiting for the launched server to register';
      continue;
    }
    if (await platform.starting?.()) {
      // Our launch exited while the lock stays held: another window or the CLI is starting it.
      report(platform.launchedExit?.() ? 'joining' : 'starting');
      phase = 'starting (the store lock is held but the server has not registered)';
      continue;
    }
    const exit = platform.launchedExit?.();
    if (exit)
      throw new Error(
        `The Hot Sheet server exited (${exit}) before it registered, after ${seconds(now() - started)}, and no other server is starting. Its log is ${serverLogPath()}.`,
      );
    phase = 'waiting for the launched server to register';
  }
  if (first && !launched) throw new UnhealthyManagedServerError(first);
  throw new Error(`Timed out waiting for a healthy Hot Sheet server after ${seconds(now() - started)} (${phase}).`);
}

export interface ServerHealthProbeOptions {
  request?: typeof fetch;
  now?: () => number;
  /** Instances verified healthy per store: `sameInstance` identity plus when it was verified. */
  verified?: Map<string, { instance: InstanceInfo; at: number }>;
  /** The first check of a supervision call waits this long, so a busy but healthy server passes. */
  patientTimeoutMs?: number;
  /** Retries stay short, so a hung registered server is still reported in roughly the same time. */
  retryTimeoutMs?: number;
  /** A just-verified instance is trusted without another request for this long. */
  freshMs?: number;
}

const verifiedServerInstances = new Map<string, { instance: InstanceInfo; at: number }>();

/** Drop a store's recent health verification so the next supervision probes the server again. */
export function forgetVerifiedServer(
  store: string,
  verified: Map<string, { instance: InstanceInfo; at: number }> = verifiedServerInstances,
): void {
  verified.delete(store);
}

/** Health probe for the dev bridge's server supervisor (HS2-TANE0V). Project opens each supervise the
 * server, so a burst of opens re-probed `/health` back to back, and a 750 ms limit made a busy server
 * look unhealthy and restarted the retry loop. Opens now reuse a verification of the same instance
 * from the last few seconds (no request, no timer), and the first probe of a call is patient. */
export function createServerHealthProbe(
  store: string,
  {
    request = fetch,
    now = Date.now,
    verified = verifiedServerInstances,
    patientTimeoutMs = 3_000,
    retryTimeoutMs = 750,
    freshMs = 10_000,
  }: ServerHealthProbeOptions = {},
): ServerSupervisorPlatform['probe'] {
  return async (instance, attempt) => {
    const previous = verified.get(store);
    if (previous && sameInstance(previous.instance, instance) && now() - previous.at < freshMs) return true;
    verified.delete(store);
    try {
      const response = await request(`${instance.url}/health`, {
        signal: AbortSignal.timeout(attempt === 0 ? patientTimeoutMs : retryTimeoutMs),
      });
      if (!response.ok) return false;
      const health = await responseJson(response),
        healthy = isRecord(health) && health.status === 'ok';
      if (healthy) verified.set(store, { instance, at: now() });
      return healthy;
    } catch {
      return false;
    }
  };
}

/**
 * The launcher label the bridge records on the machine server it starts (HS2-GWFEAA), so
 * `hotsheet-cli serve --list` and `/health` can say which host owns the shared server.
 */
export function serverLauncherLabel(environment: Readonly<Record<string, string | undefined>> = process.env): string {
  if (environment[LOCAL_HOST_SNAPSHOT_ENV] === '1') return 'local-host-snapshot';
  if (environment.HOTSHEET_WEB_STABLE_DEV === '1') return 'stable-dev';
  return 'dev-bridge';
}

/** The launcher label of the pinned production host, whose machine server other hosts must not replace (HS2-9AWEX5). */
export const PINNED_SERVER_LAUNCHER = 'local-host-snapshot';

/**
 * Whether this host may restart or replace the running machine server (HS2-9AWEX5). Only a server
 * owned by the pinned production host is protected, and only from hosts that are not themselves
 * pinned: a dev host attaches to it as is, while another pinned host keeps reconciling as before.
 * A server that reports no launcher (an older build) is not protected, and neither is one whose
 * pinned host no longer holds a live lease (HS2-FDTZX3).
 */
export function mayReplaceServer(
  hostLauncher: string,
  serverLauncher: string | null | undefined,
  pinnedHostRunning: boolean,
): boolean {
  return serverLauncher !== PINNED_SERVER_LAUNCHER || hostLauncher === PINNED_SERVER_LAUNCHER || !pinnedHostRunning;
}

/**
 * Whether a pinned host should take ownership of the running server (HS2-9AWEX5): it reports a
 * launcher, and that launcher is a dev host or the CLI. Until the pinned host restarts it onto its
 * own snapshot, `server:rebuild` could stop it and a dev host could replace it again.
 */
export function serverNeedsOwnership(hostLauncher: string, server: ServerCompatibility | undefined): boolean {
  return (
    hostLauncher === PINNED_SERVER_LAUNCHER &&
    typeof server?.launcher === 'string' &&
    server.launcher !== PINNED_SERVER_LAUNCHER
  );
}

/** A non-pinned host needed to restart a server the pinned production host owns (HS2-9AWEX5). */
export class ServerOwnedByPinnedHostError extends Error {
  constructor(readonly server: ServerCompatibility | undefined) {
    super(
      `The Hot Sheet server on this machine belongs to the pinned production host (launcher ${PINNED_SERVER_LAUNCHER}, build ${server?.build_revision ?? 'unknown'}) and is older than this host needs. This host will not restart or replace it. Stop the production host, or relaunch it deliberately with npm run prod:rebuild to move it onto the newer build.`,
    );
  }
}

/** Size past which the machine server log is rotated to `server.log.old` at the next launch. */
export const SERVER_LOG_MAX_BYTES = 8 * 1024 * 1024;

/**
 * Open the append-only log that receives a bridge-launched server's stderr (HS2-DSYPTN). Its
 * `request_timing` warnings were sent to `/dev/null`, so a 60 s ticket create left no record of
 * where the time went. One rotation keeps the file bounded. The log is diagnostic only: a home
 * that cannot hold it falls back to discarding stderr rather than failing the launch.
 */
export function serverLogPath(home: string = hotsheetHome()): string {
  return resolve(home, 'logs', 'server.log');
}

export function openServerLog(home: string = hotsheetHome(), maxBytes = SERVER_LOG_MAX_BYTES): number | 'ignore' {
  try {
    const path = serverLogPath(home),
      directory = dirname(path);
    mkdirSync(directory, { recursive: true });
    try {
      if (statSync(path).size > maxBytes) renameSync(path, `${path}.old`);
    } catch {
      // No log yet.
    }
    return openSync(path, 'a', 0o600);
  } catch {
    return 'ignore';
  }
}

function serverPlatform(store: string): ServerSupervisorPlatform {
  const repoRoot = developmentRepositoryRoot();
  const binary = serverBinary();
  let exited: string | undefined;
  return {
    discover: () => instanceFor(store),
    probe: createServerHealthProbe(store),
    starting: () => storeLockHeld(store),
    launchedExit: () => exited,
    launch: async () => {
      exited = undefined;
      if (!(await executableExists(binary)))
        throw new Error(`Hot Sheet server is not built at ${binary}. Run cargo build -p hotsheet-server.`);
      const log = openServerLog();
      try {
        await new Promise<void>((resolveLaunch, reject) => {
          const child = spawn(binary, ['-C', store, '--bind', '127.0.0.1:0', '--launcher', serverLauncherLabel()], {
            cwd: repoRoot,
            detached: true,
            stdio: ['ignore', 'ignore', log],
            // Browser fixtures pass a sentinel; the host owns its detached test server
            // and broker until this exact host exits (HS2-BNGHKM).
            env:
              process.env.HOTSHEET_TEST_SERVER_OWNER_PID === 'host'
                ? { ...process.env, HOTSHEET_TEST_SERVER_OWNER_PID: String(process.pid) }
                : process.env,
          });
          child.once('error', reject);
          // A launched server that exits before registering ends the wait early (HS2-JC8B2Z).
          child.once('exit', (code, signal) => {
            exited = signal ? `signal ${signal}` : `exit code ${String(code)}`;
          });
          child.once('spawn', () => {
            child.unref();
            resolveLaunch();
          });
        });
      } finally {
        // The child holds its own copy of the descriptor.
        if (typeof log === 'number') closeSync(log);
      }
    },
    wait: (attempt = 0) => new Promise((resolveWait) => setTimeout(resolveWait, serverWaitDelayMs(attempt))),
  };
}

/** Startup readiness backoff (HS2-JC8B2Z): 100 ms at first so a fast start is seen at once,
 * growing by half each check to at most 1 s, so a slow start costs about one check a second. */
export function serverWaitDelayMs(attempt: number): number {
  return Math.min(1_000, Math.round(100 * 1.5 ** Math.max(0, attempt)));
}

/** Supervisions in flight, by store (HS2-EVNG66). */
const supervising = new Map<string, Promise<InstanceInfo>>();

/** Run `supervise` for `key` unless a run for it is already in flight, in which case join that run
 * (HS2-EVNG66). Concurrent bridge requests during one start then launch at most one server and report
 * one phase sequence, instead of each launching a server that loses the store lock and reporting
 * `starting` and `joining` in turn into the one start tracker. A settled run is forgotten, so the next
 * call supervises afresh. */
export function joinSupervision<T>(
  inFlight: Map<string, Promise<T>>,
  key: string,
  supervise: () => Promise<T>,
): Promise<T> {
  const running = inFlight.get(key);
  if (running) return running;
  const run = supervise().finally(() => {
    if (inFlight.get(key) === run) inFlight.delete(key);
  });
  inFlight.set(key, run);
  return run;
}

async function ensureServer(store: string): Promise<InstanceInfo> {
  try {
    return await joinSupervision(supervising, store, () =>
      superviseServer(serverPlatform(store), { report: serverStartStatus.report }),
    );
  } catch (error) {
    if (error instanceof UnhealthyManagedServerError) throw new UnhealthyManagedServerError(error.instance, store);
    throw error;
  }
}

export interface UnhealthyServerRecoveryPlatform extends ServerSupervisorPlatform {
  terminate(instance: InstanceInfo, signal: 'SIGTERM' | 'SIGKILL'): Promise<void>;
}

/** Explicit local-only recovery for a registered process whose health endpoint cannot
 * answer. Never signal a replacement: every signal is preceded by the complete
 * pid/url/start-identity check. */
export async function recoverUnhealthyServer(
  recovery: UnhealthyServerRecovery,
  platform?: UnhealthyServerRecoveryPlatform,
  graceAttempts = 20,
  killAttempts = 20,
): Promise<InstanceInfo> {
  const native = serverPlatform(recovery.store),
    host = platform ?? {
      ...native,
      terminate: (instance, signal) => {
        process.kill(instance.pid, signal);
        return Promise.resolve();
      },
    };
  const expected = (value: InstanceInfo | undefined) =>
    Boolean(
      value &&
      value.pid === recovery.expected.pid &&
      value.url === recovery.expected.url &&
      value.started_at === recovery.expected.started_at,
    );
  const replacement = async () => superviseServer(host, { report: serverStartStatus.report });
  let current = await host.discover();
  if (!expected(current)) return replacement();
  await host.terminate(current!, 'SIGTERM');
  for (let attempt = 0; attempt < graceAttempts; attempt += 1) {
    await host.wait();
    current = await host.discover();
    if (!expected(current)) return replacement();
  }
  current = await host.discover();
  if (!expected(current)) return replacement();
  await host.terminate(current!, 'SIGKILL');
  for (let attempt = 0; attempt < killAttempts; attempt += 1) {
    await host.wait();
    current = await host.discover();
    if (!expected(current)) return replacement();
  }
  throw new Error(`Hot Sheet server process ${recovery.expected.pid} remained registered after forced local recovery.`);
}

export function unhealthyServerRecovery(error: unknown): UnhealthyServerRecovery | undefined {
  if (!(error instanceof UnhealthyManagedServerError) || !error.store || !error.instance.started_at) return undefined;
  return {
    store: error.store,
    expected: { pid: error.instance.pid, url: error.instance.url, started_at: error.instance.started_at },
  };
}

export interface SafeRestartPlatform {
  request(): Promise<void>;
  discover(): Promise<InstanceInfo | undefined>;
  supervise(): Promise<InstanceInfo>;
  wait(): Promise<void>;
}

/** Ask the server to restart itself only through its quiescence gate, then wait for its
 * registration to change before supervising the replacement. The client never sends a
 * process signal and never starts a duplicate beside a still-live server. */
export async function safelyRestartServer(
  current: InstanceInfo,
  platform: SafeRestartPlatform,
  maxAttempts = 80,
): Promise<InstanceInfo> {
  await platform.request();
  for (let attempt = 0; attempt < maxAttempts; attempt += 1) {
    await platform.wait();
    const discovered = await platform.discover();
    if (!sameInstance(current, discovered)) return platform.supervise();
  }
  throw new Error(
    `Timed out waiting for Hot Sheet server process ${current.pid} to stop after accepting a safe restart.`,
  );
}

export function storeNeedsServerUpgrade(
  server: ServerCompatibility | undefined,
  cli: CliCompatibility | undefined,
): boolean {
  return Boolean(
    server?.store_schema && cli?.selected_store_schema && cli.selected_store_schema > server.store_schema.max,
  );
}

/** A locally selected binary must match the server already serving this store. */
export function serverNeedsSelectedBuild(
  server: ServerCompatibility | undefined,
  selectedRevision: string | undefined,
): boolean {
  return Boolean(selectedRevision && server?.build_revision !== selectedRevision);
}

/** Why a pinned host keeps using a server it did not select (HS2-46BKH7). */
export type ServerBuildDeferral =
  'busy' | 'unsupported' | 'still_mismatched' | 'recently_attempted' | 'owned_by_pinned_host';

/** A deferral carries a notice only when the running build differs from the selected one; a pinned
 * host that is merely waiting to take ownership of a same-build server stays silent (HS2-9AWEX5). */
export type ServerBuildReconciliation =
  | { outcome: 'matched' }
  | { outcome: 'restarted' }
  | { outcome: 'deferred'; reason: ServerBuildDeferral; notice?: string };

/** Last safe-restart request per store, so a persistent mismatch does not re-request one on every open. */
const serverBuildRestartAttempts = new Map<string, { instance: InstanceInfo; at: number }>();

/**
 * The notice a pinned host shows while it serves a project through a server it did not select.
 * It never tells the user to stop or rebuild the server from a running host: `server:rebuild`
 * stops the shared machine server and restarts the very cycle that produced the mismatch.
 */
export function serverBuildNoticeText(reason: ServerBuildDeferral): string {
  const shared =
    'The Hot Sheet server running on this machine was started by another host or build and does not match the build this host selected.';
  switch (reason) {
    case 'busy':
      return `${shared} It is busy with active work; this host will restart it onto its own build when the work finishes. The project stays usable meanwhile.`;
    case 'unsupported':
      return `${shared} It cannot be restarted safely from here. The project stays usable; relaunch this host deliberately (npm run prod:rebuild or dev:rebuild) to replace it.`;
    case 'still_mismatched':
      return `${shared} A restart did not produce the selected build, so this host is serving the project through the running server. Relaunch this host deliberately (npm run prod:rebuild or dev:rebuild) to replace it.`;
    case 'recently_attempted':
      return `${shared} A restart was requested recently; this host will try again shortly. The project stays usable meanwhile.`;
    case 'owned_by_pinned_host':
      return `${shared} It belongs to the pinned production host, so this host will not restart or replace it. The project stays usable through it; stop the production host to run this host's own build.`;
  }
}

export interface ServerBuildReconciliationPlatform {
  /** Request a quiescent restart and supervise the replacement; rejects when the server refuses. */
  restart(current: InstanceInfo): Promise<InstanceInfo>;
  /** Re-read the replacement server's compatibility metadata. */
  refresh(instance: InstanceInfo): Promise<ServerCompatibility | undefined>;
  now?: () => number;
  attempts?: Map<string, { instance: InstanceInfo; at: number }>;
  /** How long a refused restart waits before the next open requests one again. */
  retryAfterMs?: number;
  /**
   * This host's launcher label (HS2-9AWEX5). With it, a non-pinned host never restarts a pinned
   * server, and a pinned host also restarts a same-build server another host launched so it owns it.
   */
  hostLauncher?: string;
  /** Whether a pinned host still holds a live lease (HS2-FDTZX3); reads the machine home's lease. */
  pinnedHostLive?: () => boolean;
}

/**
 * Bring the running machine server onto the build this host selected, without ever failing the
 * project open for a protocol-compatible server (HS2-46BKH7). A pinned production host shares the
 * machine server with every other host on the box; when another host replaced it, every refresh and
 * every new device used to fail while the server was busy. Now a refused, unsupported, or ineffective
 * restart defers with a notice and the open proceeds through the running server. Only a server that
 * is actually incompatible (protocol or store schema) still blocks, and the caller checks that.
 */
export async function reconcileSelectedServerBuild(
  store: string,
  current: { instance: InstanceInfo; metadata: ServerCompatibility | undefined },
  selectedRevision: string | undefined,
  platform: ServerBuildReconciliationPlatform,
): Promise<ServerBuildReconciliation & { instance: InstanceInfo; metadata: ServerCompatibility | undefined }> {
  const { instance, metadata } = current,
    host = platform.hostLauncher,
    needsRestart = (server: ServerCompatibility | undefined) =>
      serverNeedsSelectedBuild(server, selectedRevision) || (host !== undefined && serverNeedsOwnership(host, server));
  if (!needsRestart(metadata)) return { outcome: 'matched', instance, metadata };
  const deferred = (reason: ServerBuildDeferral, server = metadata, running = instance) => ({
    outcome: 'deferred' as const,
    reason,
    ...(serverNeedsSelectedBuild(server, selectedRevision) ? { notice: serverBuildNoticeText(reason) } : {}),
    instance: running,
    metadata: server,
  });
  if (
    host !== undefined &&
    !mayReplaceServer(host, metadata?.launcher, (platform.pinnedHostLive ?? (() => pinnedHostLive(hotsheetHome())))())
  )
    return deferred('owned_by_pinned_host');
  if (!supportsSafeRestart(metadata)) return deferred('unsupported');
  const now = platform.now ?? Date.now,
    attempts = platform.attempts ?? serverBuildRestartAttempts,
    retryAfterMs = platform.retryAfterMs ?? 30_000,
    previous = attempts.get(store);
  if (previous && sameInstance(previous.instance, instance) && now() - previous.at < retryAfterMs)
    return deferred('recently_attempted');
  attempts.set(store, { instance, at: now() });
  let replacement: InstanceInfo;
  try {
    replacement = await platform.restart(instance);
  } catch {
    return deferred('busy');
  }
  const refreshed = await platform.refresh(replacement);
  if (needsRestart(refreshed)) {
    // The replacement is still not the selected build (for example the host's own binary changed
    // under it), or another host won the relaunch race. Remember it so the next opens do not restart
    // the server again before the cooldown.
    attempts.set(store, { instance: replacement, at: now() });
    return deferred('still_mismatched', refreshed, replacement);
  }
  attempts.delete(store);
  return { outcome: 'restarted', instance: replacement, metadata: refreshed };
}

function supportsSafeRestart(server: ServerCompatibility | undefined): boolean {
  return server?.capabilities?.lifecycle_restart === true && server.capabilities.lifecycle_quiescence === true;
}

async function restartForUpgrade(store: string, target: SessionTarget, current: InstanceInfo): Promise<InstanceInfo> {
  const platform = serverPlatform(store);
  return safelyRestartServer(current, {
    request: () => serverRequest(target, '/lifecycle/restart', ignoreBody, { method: 'POST' }).then(() => undefined),
    discover: () => platform.discover(),
    supervise: () => superviseServer(platform, { report: serverStartStatus.report }),
    wait: () => platform.wait(),
  });
}

async function serverRequest<T>(
  target: SessionTarget,
  path: string,
  parse: ResponseParser<T>,
  init: Omit<RequestInit, 'headers'> & { headers?: Record<string, string> } = {},
): Promise<T> {
  const response = await fetch(`${target.url}${path}`, {
    ...init,
    headers: { 'content-type': 'application/json', 'x-hotsheet-secret': target.secret, ...init.headers },
  });
  if (!response.ok) throw new Error(errorMessageOf(await responseJson(response)) || `${response.status}`);
  return parse(await responseJsonBody(response));
}

/** HS2-86ES0B: ask the bootstrap server which checkout a relocate moved away from `root`. */
async function followProjectRelocation(root: string): Promise<string | undefined> {
  const store = await bootstrapStore();
  const instance = await ensureServer(store);
  const followed = await serverRequest(
    { url: instance.url, secret: instance.secret, serverStore: store },
    '/projects/follow-relocation',
    parseFollowedRelocation,
    { method: 'POST', body: JSON.stringify({ root }) },
  );
  return followed?.root;
}

export async function openLocalProject(rootInput: string, ticketStoreInput?: string): Promise<ProjectSession> {
  // A remembered root that `checkout relocate` moved opens at the checkout's current root (HS2-86ES0B).
  // An explicitly chosen ticket store belongs to the path as typed, so it is never redirected.
  const root = ticketStoreInput?.trim()
    ? await realpath(rootInput.trim())
    : await resolveProjectRoot(rootInput.trim(), { realpath, followRelocation: followProjectRelocation });
  const ticketStore = ticketStoreInput?.trim()
    ? await realpath(ticketStoreInput.trim())
    : ((await linkedTicketStore(root)) ?? (await suggestedTicketStore(root)));
  const setupResult = await refreshProjectSetupOnOpen(root, ticketStore ?? (await bootstrapStore()));
  return deliverProjectSetupNotice(root, setupResult, (result) => openPreparedLocalProject(root, ticketStore, result));
}

/** Open an already hosted remote checkout without touching this machine's filesystem or
 * starting its local server. The browser id is composite; the remote API sees its native id. */
export async function openReviewedRemoteProject(bindingId: string, checkoutId: string): Promise<ProjectSession> {
  const discovery = await discoverRemoteProjects(bindingId);
  const checkout = discovery.checkouts?.find((item) => item.id === checkoutId && item.state === 'available');
  if (!checkout || discovery.remote.revoked) throw new Error('This remote project is unavailable. Retry discovery.');
  const connection = await privateRemoteConnection(bindingId);
  if (
    connection.binding.revision !== discovery.remote.revision ||
    connection.binding.identity.server_id !== discovery.remote.identity.server_id
  )
    throw new Error('The remote server changed during project open. Retry discovery.');
  const id = remoteProjectId(bindingId, checkoutId);
  const remote: NonNullable<SessionTarget['remote']> = {
    bindingId,
    bindingRevision: connection.binding.revision,
    checkoutId,
    connection,
  };
  const target: SessionTarget = { url: connection.binding.origin, secret: '', remote };
  sessions.set(id, target);
  for (const wake of remoteSessionWaiters.get(id) ?? []) wake();
  try {
    const response = await proxyProjectRequest(
      id,
      '/compatibility',
      new Request('http://bridge.invalid/compatibility'),
    );
    const metadata = response.ok ? parseServerCompatibility(await response.json()) : undefined;
    const compatibility = assessCompatibility(metadata);
    requireCompatibleServer(compatibility);
    const terminalControlId =
      response.ok && sessions.get(id) === target ? reviewedRemoteTerminalControlId(remote) : undefined;
    remote.terminalControlId = terminalControlId;
    return {
      id,
      root: id,
      // HS2-HGG426: the remote machine's name, not the label this device gave itself.
      name: remoteProjectTabName(discovery.host_name, connection.binding.origin, checkout.name),
      remoteHost: remoteHostLabel(discovery.host_name, connection.binding.origin),
      stores: [],
      apiPath: `/__hotsheet/project-api/${encodeURIComponent(id)}`,
      changeMuxPath: CHANGE_MUX_PATH,
      ...(terminalControlId ? { remoteTerminalControlId: terminalControlId } : {}),
      compatibility,
      needsTicketSetup: false,
      needsHs1Migration: false,
      hs1ImportCompleted: false,
      hs1CleanupEligible: false,
      hs1RegistrationRepairAvailable: false,
    };
  } catch (error) {
    sessions.delete(id);
    throw error;
  }
}

function reviewedRemoteTerminalControlId(remote: NonNullable<SessionTarget['remote']>): string | undefined {
  if (remoteBrowserAuthRequired()) return undefined;
  const { session_origin, session_csrf } = remote.connection.credentials;
  if (!session_origin || !session_csrf) return undefined;
  // The registry changes the revision when credentials change. A peer identity or origin can
  // describe more than one authorization audience. Each route still validates its binding.
  for (const { remote: current } of sessions.values()) {
    if (
      current?.bindingId === remote.bindingId &&
      current.bindingRevision === remote.bindingRevision &&
      current.terminalControlId
    )
      return current.terminalControlId;
  }
  return randomUUID();
}

function localTerminalControlId(serverStore: string): string | undefined {
  if (remoteBrowserAuthRequired()) return undefined;
  // Supervision retargets every session for this store together. Keep them in one browser
  // group across process replacement, and let protocol resets retire its old event cursor.
  for (const session of sessions.values()) {
    if (session.serverStore === serverStore && session.terminalControlServerId) return session.terminalControlServerId;
  }
  return randomUUID();
}

async function openPreparedLocalProject(
  root: string,
  ticketStore: string | undefined,
  setupResult: ProjectSetupRefreshResult,
): Promise<ProjectSession> {
  const plan = projectServerPlan(await bootstrapStore(), root, ticketStore);
  let instance = await ensureServer(plan.serverStore),
    target: SessionTarget = { url: instance.url, secret: instance.secret, root, serverStore: plan.serverStore };
  let metadata = await serverRequest(target, '/compatibility', parseServerCompatibility).catch(() => undefined);
  const cli = ticketStore ? await cliCompatibility(ticketStore, runProcess) : undefined;
  const selectedRevision = process.env.HOT_SHEET_BUILD_REVISION,
    hostLauncher = serverLauncherLabel();
  let compatibility = assessCompatibility(metadata, undefined, selectedRevision);
  const retarget = (next: InstanceInfo) => {
    instance = next;
    target = { url: next.url, secret: next.secret, root, serverStore: plan.serverStore };
  };
  if (
    (compatibility.kind === 'server_too_old' || storeNeedsServerUpgrade(metadata, cli)) &&
    supportsSafeRestart(metadata)
  ) {
    // A dev host never replaces the pinned production host's server (HS2-9AWEX5); say who owns it.
    if (!mayReplaceServer(hostLauncher, metadata?.launcher, pinnedHostLive(hotsheetHome())))
      throw new ServerOwnedByPinnedHostError(metadata);
    retarget(await restartForUpgrade(plan.serverStore, target, instance));
    metadata = await serverRequest(target, '/compatibility', parseServerCompatibility).catch(() => undefined);
    compatibility = assessCompatibility(metadata, undefined, selectedRevision);
  }
  // A running production host pins its selected binaries at launch. Source edits after that point
  // do not change the served client or server until an explicit rebuild. When another host already
  // replaced the shared machine server, bring it back when it is idle and otherwise keep serving the
  // project through the running, protocol-compatible server (HS2-46BKH7).
  const reconciled = await reconcileSelectedServerBuild(plan.serverStore, { instance, metadata }, selectedRevision, {
    hostLauncher,
    restart: (running) => restartForUpgrade(plan.serverStore, target, running),
    refresh: (replacement) =>
      serverRequest(
        { url: replacement.url, secret: replacement.secret, root, serverStore: plan.serverStore },
        '/compatibility',
        parseServerCompatibility,
      ).catch(() => undefined),
  });
  if (reconciled.instance !== instance) {
    retarget(reconciled.instance);
    metadata = reconciled.metadata;
    compatibility = assessCompatibility(metadata, undefined, selectedRevision);
  }
  const serverBuildNotice = reconciled.outcome === 'deferred' ? reconciled.notice : undefined;
  if (ticketStore && cli) requireStoreSchemaCompatibility(metadata, cli, 'open');
  requireCompatibleServer(compatibility);
  const opened = await serverRequest(target, '/projects/open', parseOpenedCheckout, {
    method: 'POST',
    body: JSON.stringify(plan.openBody),
  });
  const activeStore = ticketStore ?? opened.checkout.stores[0],
    hs1SourcePath = resolve(root, '.hotsheet'),
    hs1DatabasePath = resolve(root, '.hotsheet/db'),
    hs1MarkerPath = resolve(root, HS1_MARKER),
    hs1DataPresent = await exists(hs1MarkerPath),
    imported = await hasCompletedHs1Import(activeStore, root),
    backedUp = imported && (await hasHs1Backup(activeStore, root)),
    registrationRepairAvailable =
      !hs1DataPresent && backedUp ? await hasHs1Registrations(root).catch(() => true) : false,
    hs1PostgresVersion = hs1DataPresent ? (await readFile(hs1MarkerPath, 'utf8').catch(() => '')).trim() : '';
  const storeIds = await changeStoreIds(opened.checkout.stores);
  const terminalControlServerId = localTerminalControlId(plan.serverStore);
  sessions.set(opened.checkout.id, { ...target, ticketStore: activeStore, storeIds, terminalControlServerId });
  return {
    id: opened.checkout.id,
    root: opened.checkout.root,
    name: opened.checkout.alias,
    stores: opened.checkout.stores,
    apiPath: `/__hotsheet/project-api/${encodeURIComponent(opened.checkout.id)}`,
    changeMuxPath: CHANGE_MUX_PATH,
    ...(terminalControlServerId ? { terminalControlServerId } : {}),
    compatibility,
    ...(setupResult.warning ? { setupWarning: setupResult.warning } : {}),
    ...(setupResult.bundledGuidanceBlocked?.length
      ? { bundledGuidanceBlocked: setupResult.bundledGuidanceBlocked }
      : {}),
    ...(setupResult.codexHooksChanged ? { codexHooksChanged: setupResult.codexHooksChanged } : {}),
    ...(setupResult.codexInstructionBudgetLow
      ? { codexInstructionBudgetLow: setupResult.codexInstructionBudgetLow }
      : {}),
    ...(setupResult.mcpLaunchNotices?.length ? { mcpLaunchNotices: setupResult.mcpLaunchNotices } : {}),
    ...(serverBuildNotice ? { serverBuildNotice } : {}),
    needsTicketSetup: opened.checkout.sources.length === 0,
    needsHs1Migration: hs1DataPresent && !imported,
    hs1ImportCompleted: imported,
    hs1CleanupEligible: hs1DataPresent && backedUp,
    hs1RegistrationRepairAvailable: registrationRepairAvailable,
    ...(hs1DataPresent ? { hs1SourcePath, hs1DatabasePath, hs1PostgresVersion } : {}),
  };
}

/** A remote browser asked to open a root the host server has not registered. */
export class UnregisteredRemoteProjectError extends Error {
  constructor() {
    super('This project is not open on the Hot Sheet server. Open it on the host first.');
    this.name = 'UnregisteredRemoteProjectError';
  }
}

/** Open a checkout for an approved remote browser (HS2-3HC9HT). The remote client names a root or
 * checkout id, never a ticket-store path; only a checkout the host server already lists is opened,
 * with its own linked store, and the setup refresh that writes into the host repository is skipped. */
export async function openRegisteredProject(
  rootOrId: string,
  list: () => Promise<Checkout[]> = listServerCheckouts,
  open: (root: string, ticketStore: string | undefined) => Promise<ProjectSession> = (root, ticketStore) =>
    openPreparedLocalProject(root, ticketStore, {}),
  linkedStore: (root: string) => Promise<string | undefined> = linkedTicketStore,
): Promise<ProjectSession> {
  const wanted = rootOrId.trim();
  if (!wanted) throw new UnregisteredRemoteProjectError();
  const canonical = await realpath(wanted).catch(() => wanted);
  const checkout = (await list()).find(
    (entry) => entry.id === wanted || entry.root === wanted || entry.root === canonical,
  );
  if (!checkout) throw new UnregisteredRemoteProjectError();
  return open(checkout.root, await linkedStore(checkout.root));
}

/** List openable checkouts for the remote/cross-device project picker: a non-loopback client
 * can't browse the server filesystem, so it picks from these (HS2-VFNCXG, HS2-HFP3HM).
 * This queries the same singleton bootstrap server `openLocalProject` opens projects through — it was
 * never wired to the client's `GET /__hotsheet/checkouts`, so the remote picker only ever errored
 * (HS2-QMR41J). Dependencies are injectable for testing. */
export async function listServerCheckouts(
  ensure: (store: string) => Promise<InstanceInfo> = ensureServer,
  request: (target: SessionTarget, path: string) => Promise<unknown> = (target, path) =>
    serverRequest(target, path, (value) => value),
  resolveStore: () => Promise<string> = bootstrapStore,
): Promise<Checkout[]> {
  const store = await resolveStore();
  const instance = await ensure(store);
  const checkouts = parseCheckouts(
    await request({ url: instance.url, secret: instance.secret, serverStore: store }, '/checkouts'),
  );
  const available = await Promise.all(
    checkouts.map(async (checkout) => {
      try {
        return (await stat(checkout.root)).isDirectory();
      } catch {
        return false;
      }
    }),
  );
  return checkouts.filter((_, index) => available[index]);
}

/** Every project registered with the bootstrap server, with whether its folder exists, for
 * App Settings → Projects (HS2-R806FZ). Unlike {@link listServerCheckouts}, which feeds the
 * picker, it keeps a missing folder so the person can see and remove it. */
export async function listRegisteredProjects(
  ensure: (store: string) => Promise<InstanceInfo> = ensureServer,
  request: (target: SessionTarget, path: string) => Promise<unknown> = (target, path) =>
    serverRequest(target, path, (value) => value),
  resolveStore: () => Promise<string> = bootstrapStore,
): Promise<RegisteredProject[]> {
  const store = await resolveStore();
  const instance = await ensure(store);
  const checkouts = parseCheckouts(
    await request({ url: instance.url, secret: instance.secret, serverStore: store }, '/checkouts'),
  );
  return Promise.all(
    checkouts.map(async (checkout) => {
      let available = false;
      try {
        available = (await stat(checkout.root)).isDirectory();
      } catch {
        // A deleted, unmounted, or unreadable folder is reported as missing.
      }
      return { id: checkout.id, alias: checkout.alias, root: checkout.root, available };
    }),
  );
}

/** Unregister one project through the server's removal workflow (HS2-X4RZ73). It never deletes
 * files; the server refuses while a window has the project open, and that reason is thrown. */
export async function removeRegisteredProject(
  id: string,
  ensure: (store: string) => Promise<InstanceInfo> = ensureServer,
  request: (target: SessionTarget, path: string, method: 'DELETE') => Promise<unknown> = (target, path, method) =>
    serverRequest(target, path, (value) => value, { method }),
  resolveStore: () => Promise<string> = bootstrapStore,
): Promise<void> {
  const store = await resolveStore();
  const instance = await ensure(store);
  await request(
    { url: instance.url, secret: instance.secret, serverStore: store },
    `/checkouts/${encodeURIComponent(id)}`,
    'DELETE',
  );
}

/** The browser-facing host must opt in before it can serve remote clients. Its backend
 * may still be loopback, so backend address alone cannot select the auth boundary. */
export function remoteBrowserAuthRequired(): boolean {
  return process.env.HOTSHEET_BROWSER_AUTH_MODE === 'remote';
}

export function remoteCsrfCookie(headers: Headers): string | undefined {
  return headers
    .get('cookie')
    ?.split(';')
    .map((part) => part.trim())
    .find((part) => part.startsWith('hs2_remote_csrf='))
    ?.slice('hs2_remote_csrf='.length);
}

/** Forward a browser session to this machine server without exposing or injecting its
 * loopback bearer. A host in local browser mode is the trusted owner and authorizes device
 * management with its secret; a remote-mode host forwards only the browser's own session, which
 * the server accepts for device management only with the admin grant (HS2-DXM0YN). */
/** This host's own machine server, which answers a paired peer through the gateway (HS2-H4REBS).
 * Only the URL leaves here; the machine secret never does. */
export async function bootstrapServerUrl(): Promise<string> {
  return (await ensureServer(await bootstrapStore())).url;
}

/** HS2-5NH6E4: a request to this machine's own server with its local secret, for the remote
 * registry operations that read a pairing credential ([`useRemoteRegistryServer`]). Never
 * reachable from a page: callers build the path and headers here. */
export async function machineServerRequest(
  method: string,
  path: string,
  init: { headers?: Record<string, string>; body?: string; signal?: AbortSignal } = {},
): Promise<Response> {
  const instance = await ensureServer(await bootstrapStore());
  return fetch(new URL(path, instance.url), {
    method,
    headers: { ...init.headers, 'x-hotsheet-secret': instance.secret },
    body: init.body,
    redirect: 'manual',
    signal: init.signal,
  });
}

function waitForPairedProject(projectId: string, signal: AbortSignal): Promise<boolean> {
  if (sessions.get(projectId)?.remote) return Promise.resolve(true);
  if (signal.aborted) return Promise.resolve(false);
  const waiters = remoteSessionWaiters.get(projectId) ?? new Set<() => void>();
  remoteSessionWaiters.set(projectId, waiters);
  return new Promise((resolve) => {
    const wake = () => {
      waiters.delete(wake);
      if (!waiters.size) remoteSessionWaiters.delete(projectId);
      signal.removeEventListener('abort', wake);
      resolve(!signal.aborted && Boolean(sessions.get(projectId)?.remote));
    };
    waiters.add(wake);
    signal.addEventListener('abort', wake, { once: true });
  });
}

/** HS2-286111: one browser long poll observes both Macs. To reach the peer, wait for
 * the ordinary open to acquire and register its paired connection. */
export async function watchStartupCredentialAccess(
  projectId: string,
  query: CredentialAccessQuery,
  caller: AbortSignal,
): Promise<CredentialAccessUpdate | null> {
  const finish = new AbortController(),
    signal = AbortSignal.any([caller, finish.signal, AbortSignal.timeout(query.waitMs + 1_000)]);
  if (signal.aborted || (query.local === 'off' && query.peer === 'off')) return null;

  const dispatch = async (host: CredentialAccessHost, cursor: CredentialAccessCursor) => {
    const params = new URLSearchParams({ wait_ms: String(query.waitMs) });
    if (typeof cursor === 'number') params.set('after', String(cursor));
    const path = `/remote-identity/credential-access?${params}`;
    if (host === 'peer' && !(await waitForPairedProject(projectId, signal))) throw signal.reason;
    const response =
      host === 'local'
        ? await machineServerRequest('GET', path, { signal })
        : await proxyProjectRequest(projectId, path, new Request('http://bridge.invalid/'), signal);
    if ([401, 403, 404, 410, 501].includes(response.status)) return { host, snapshot: null };
    if (!response.ok) throw new Error('Credential access status is unavailable.');
    const snapshot = parseCredentialAccessSnapshot(await responseJson(response));
    if (!snapshot) throw new Error('Credential access status is invalid.');
    return { host, snapshot };
  };
  const watches: Promise<CredentialAccessUpdate>[] = [];
  if (query.local !== 'off') watches.push(dispatch('local', query.local));
  if (query.peer !== 'off') watches.push(dispatch('peer', query.peer));
  const canceled = new Promise<null>((resolve) => {
    signal.addEventListener(
      'abort',
      () => {
        resolve(null);
      },
      { once: true },
    );
  });
  try {
    return await Promise.race([Promise.any(watches), canceled]);
  } finally {
    finish.abort();
  }
}

export async function browserAuthRequest(path: string, request: Request, owner = false): Promise<Response> {
  const store = await bootstrapStore();
  const instance = await ensureServer(store);
  const headers = dropHopByHopHeaders(new Headers(request.headers));
  headers.delete('host');
  headers.delete('x-hotsheet-secret');
  headers.delete('x-hotsheet-bridge-credential');
  if (owner && !remoteBrowserAuthRequired()) headers.set('x-hotsheet-secret', instance.secret);
  else if (remoteBrowserAuthRequired() && request.method !== 'GET' && request.method !== 'HEAD') {
    headers.delete('x-hotsheet-csrf');
    const csrf = remoteCsrfCookie(headers);
    if (csrf) headers.set('x-hotsheet-csrf', csrf);
  }
  const body = request.method === 'GET' || request.method === 'HEAD' ? undefined : await request.arrayBuffer();
  const response = await fetch(new URL(path, instance.url), {
    method: request.method,
    headers,
    body,
    redirect: 'manual',
    signal: request.signal,
  });
  return new Response(response.body, { status: response.status, headers: response.headers });
}

async function changeStoreIds(stores: string[]): Promise<string[]> {
  return Promise.all(
    stores.map(async (store) =>
      createHash('sha256')
        .update(await realpath(store).catch(() => store))
        .digest('hex')
        .slice(0, 16),
    ),
  );
}

/** Source mutations can change several open checkouts when a shared source is relinked. */
async function refreshChangeStoreMembership(target: SessionTarget): Promise<void> {
  const affected = [...sessions.entries()].filter(
    ([, session]) => session.serverStore === target.serverStore && session.url === target.url,
  );
  // Unknown membership is safely fanned out by the WebSocket bridge during refresh or failure.
  for (const [, session] of affected) {
    session.storeIds = undefined;
    session.storeRefresh = (session.storeRefresh ?? 0) + 1;
  }
  await Promise.all(
    affected.map(async ([id, session]) => {
      const revision = session.storeRefresh;
      try {
        const checkout = await serverRequest(target, `/checkouts/${encodeURIComponent(id)}`, parseCheckout);
        const ids = await changeStoreIds(checkout.stores);
        if (sessions.get(id) === session && session.storeRefresh === revision) session.storeIds = ids;
      } catch {
        // Keep safe fan-out until a later source mutation or project reopen refreshes it.
      }
    }),
  );
}

/** The remote checkout's root on its own host, cached on the session (HS2-PPHJMZ). Only the
 * trusted bridge holds it; the browser keeps addressing the project by composite id. */
async function remoteCheckoutRoot(projectId: string, target: SessionTarget): Promise<string | undefined> {
  if (!target.remote) return undefined;
  if (target.remote.root !== undefined) return target.remote.root;
  const path = `/checkouts/${encodeURIComponent(projectId)}`;
  const response = await proxyProjectRequest(projectId, path, new Request(`http://bridge.invalid${path}`));
  if (!response.ok) return undefined;
  const checkout = (await response.json().catch(() => undefined)) as unknown;
  const root = isRecord(checkout) && typeof checkout.root === 'string' && checkout.root ? checkout.root : undefined;
  if (root !== undefined && sessions.get(projectId) === target) {
    target.remote.root = root;
    target.remote.stores =
      isRecord(checkout) && Array.isArray(checkout.stores)
        ? checkout.stores.filter((store): store is string => typeof store === 'string')
        : [];
  }
  return root;
}

/** Every open tab on the same reviewed server, with its remote root, for terminal ownership. */
async function remoteTerminalScopes(target: SessionTarget): Promise<RemoteTerminalScope[]> {
  const bindingId = target.remote?.bindingId;
  const peers = [...sessions.entries()].filter(([, session]) => session.remote?.bindingId === bindingId);
  const roots = await Promise.all(peers.map(([id, session]) => remoteCheckoutRoot(id, session).catch(() => undefined)));
  return peers.flatMap(([id], index) => {
    const root = roots[index];
    return root === undefined ? [] : [{ id, root }];
  });
}

/** A host's connection registry is machine-wide. Only tabs on this reviewed binding may
 * participate in ownership, even when another host exposes an equal native checkout id. */
async function remoteConnectionScopes(target: SessionTarget): Promise<RemoteConnectionScope[]> {
  const current = target.remote;
  if (!current) return [];
  const peers = [...sessions.entries()].filter(
    ([, session]) =>
      session.remote?.bindingId === current.bindingId &&
      session.remote.bindingRevision === current.bindingRevision &&
      session.remote.connection.binding.identity.server_id === current.connection.binding.identity.server_id,
  );
  const roots = await Promise.all(peers.map(([id, session]) => remoteCheckoutRoot(id, session).catch(() => undefined)));
  return peers.flatMap(([id, session], index) => {
    const root = roots[index];
    return root === undefined ? [] : [{ id, root, stores: session.remote?.stores ?? [] }];
  });
}

/** Every open tab on the same reviewed server, in the host's checkout terms, for permission
 * ownership (HS2-HSFVHC). Like {@link remoteConnectionScopes}, only the current binding counts. */
async function remotePermissionScopes(target: SessionTarget): Promise<RemotePermissionScope[]> {
  const current = target.remote;
  if (!current) return [];
  const peers = [...sessions.entries()].filter(
    ([, session]) =>
      session.remote?.bindingId === current.bindingId &&
      session.remote.bindingRevision === current.bindingRevision &&
      session.remote.connection.binding.identity.server_id === current.connection.binding.identity.server_id,
  );
  const roots = await Promise.all(peers.map(([id, session]) => remoteCheckoutRoot(id, session).catch(() => undefined)));
  return peers.flatMap(([id, session], index) => {
    const root = roots[index];
    return root === undefined || !session.remote
      ? []
      : [{ id, checkoutId: session.remote.checkoutId, root, stores: session.remote.stores ?? [] }];
  });
}

/** A remote host's pending permission requests, each labelled with the open tab that owns it. */
async function remotePermissionResponse(response: Response, target: SessionTarget): Promise<Response> {
  const text = await response.text();
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return new Response(text, { status: response.status, headers: response.headers });
  }
  const headers = new Headers(response.headers);
  headers.delete('content-length');
  headers.delete('content-encoding');
  headers.set('content-type', 'application/json');
  return new Response(JSON.stringify(remotePermissionList(value, await remotePermissionScopes(target))), {
    status: response.status,
    headers,
  });
}

function remoteConnectionCreateBody(body: ArrayBuffer | undefined, projectId: string, checkoutId: string): ArrayBuffer {
  const text = body ? Buffer.from(body).toString('utf8') : '';
  const value: unknown = text.trim() ? JSON.parse(text) : {};
  const encoded = Buffer.from(JSON.stringify(remoteConnectionCreate(value, projectId, checkoutId)), 'utf8');
  return encoded.buffer.slice(encoded.byteOffset, encoded.byteOffset + encoded.byteLength);
}

async function remoteConnectionResponse(
  response: Response,
  projectId: string,
  target: SessionTarget,
  list: boolean,
): Promise<Response> {
  const text = await response.text();
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return new Response(text, { status: response.status, headers: response.headers });
  }
  const scopes = await remoteConnectionScopes(target);
  const projected = list
    ? remoteConnectionList(value, projectId, scopes)
    : remoteConnectionItem(value, projectId, scopes);
  if (projected === undefined)
    return Response.json({ error: 'The remote AI connection belongs to a different project.' }, { status: 502 });
  const headers = new Headers(response.headers);
  headers.delete('content-length');
  headers.delete('content-encoding');
  headers.set('content-type', 'application/json');
  return new Response(JSON.stringify(projected), {
    status: response.status,
    headers,
  });
}

function remoteTerminalLaunchBody(body: ArrayBuffer | undefined, projectId: string, root: string): ArrayBuffer {
  const text = body ? Buffer.from(body).toString('utf8') : '';
  const value: unknown = text.trim() ? JSON.parse(text) : {};
  if (!isRecord(value)) throw new Error('Terminal launch must be a JSON object.');
  const encoded = Buffer.from(
    JSON.stringify({ ...value, cwd: remoteTerminalLaunchCwd(value.cwd, projectId, root) }),
    'utf8',
  );
  return encoded.buffer.slice(encoded.byteOffset, encoded.byteOffset + encoded.byteLength);
}

/** A remote host lists all of its terminals; a tab sees only the ones it owns (HS2-JJKVJJ). */
async function remoteTerminalResponse(
  response: Response,
  projectId: string,
  target: SessionTarget,
  list: boolean,
): Promise<Response> {
  const text = await response.text();
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return new Response(text, { status: response.status, headers: response.headers });
  }
  const scopes = await remoteTerminalScopes(target);
  const headers = new Headers(response.headers);
  headers.delete('content-length');
  headers.delete('content-encoding');
  headers.set('content-type', 'application/json');
  return new Response(
    JSON.stringify(list ? remoteTerminalList(value, projectId, scopes) : remoteTerminalItem(value, projectId, scopes)),
    { status: response.status, headers },
  );
}

export async function proxyProjectRequest(
  projectId: string,
  path: string,
  request: Request,
  /** Cancels the upstream request for change multiplexing or startup credential status. */
  signal?: AbortSignal,
  /** Development bridge timing hook; absent in the production host. */
  mark?: (phase: 'dispatch' | 'headers') => void,
): Promise<Response> {
  const target = sessions.get(projectId);
  if (!target) return Response.json({ error: PROJECT_SESSION_LOST_MESSAGE }, { status: 404 });
  if (target.remote) {
    // On a remote-mode host the bridge admits only a local-grant session here (HS2-F04J42).
    try {
      await requireCurrentRemoteBinding(target.remote.connection);
      const control = /^\/terminal-control\/([^/]+)(\/rt\/terminal\/poll(?:\?.*)?)$/.exec(path);
      if (control) {
        if (target.remote.terminalControlId !== control[1] || sessions.get(projectId) !== target)
          return Response.json({ error: PROJECT_SESSION_LOST_MESSAGE }, { status: 404 });
        path = control[2] ?? path;
      }
      if (path.split('?')[0] === '/close') {
        sessions.delete(projectId);
        return Response.json({ closed: true });
      }
      const credentials = target.remote.connection.credentials;
      const token = credentials.bearer_secret.startsWith('session:')
        ? credentials.bearer_secret.slice('session:'.length)
        : undefined;
      if (!token) return Response.json({ error: 'Remote session approval is required.' }, { status: 401 });
      const headers = new Headers(request.headers);
      for (const name of [
        'host',
        'cookie',
        'authorization',
        'x-hotsheet-secret',
        'x-hotsheet-csrf',
        'x-hotsheet-bridge-credential',
        'origin',
      ])
        headers.delete(name);
      headers.set('cookie', `hs2_remote_session=${token}`);
      if (request.method !== 'GET' && request.method !== 'HEAD') {
        if (!credentials.session_origin || !credentials.session_csrf)
          return Response.json({ error: 'Remote session needs a new write approval.' }, { status: 403 });
        headers.set('origin', credentials.session_origin);
        headers.set('x-hotsheet-csrf', credentials.session_csrf);
      }
      const [pathname = '', query] = path.split('?', 2);
      const terminalPath = pathname === '/terminals' || /^\/terminals\/[^/]+$/.test(pathname);
      const connectionList =
        request.method === 'GET' && (pathname === '/connections' || pathname === '/drive/sessions');
      const connectionCreate = pathname === '/drive/connections' && request.method === 'POST';
      const permissionList = request.method === 'GET' && pathname === '/permissions';
      // Terminal answers are rewritten for ownership, so they must arrive uncompressed (HS2-JJKVJJ).
      if (terminalPath || connectionList || connectionCreate || permissionList) headers.delete('accept-encoding');
      let body = request.method === 'GET' || request.method === 'HEAD' ? undefined : await request.arrayBuffer();
      if (pathname === '/terminals' && request.method === 'POST') {
        const root = await remoteCheckoutRoot(projectId, target);
        if (root === undefined)
          return Response.json({ error: 'Could not read the remote project directory.' }, { status: 503 });
        try {
          body = remoteTerminalLaunchBody(body, projectId, root);
        } catch (error) {
          return Response.json(
            { error: error instanceof Error ? error.message : 'Invalid terminal launch.' },
            { status: 400 },
          );
        }
      }
      if (connectionCreate) {
        try {
          body = remoteConnectionCreateBody(body, projectId, target.remote.checkoutId);
        } catch (error) {
          return Response.json(
            { error: error instanceof Error ? error.message : 'Invalid AI connection creation.' },
            { status: 400 },
          );
        }
      }
      let nativePath = path;
      if (pathname.startsWith('/checkouts/')) {
        const translated = remoteCheckoutPath(pathname, query, projectId, target.remote.checkoutId);
        if (!translated)
          return Response.json({ error: 'This tab belongs to a different remote project.' }, { status: 403 });
        nativePath = translated;
      }
      const serverPath = projectScopedServerPath(target.remote.checkoutId, nativePath);
      const upstreamSignal = signal ?? (control ? request.signal : undefined);
      const response = await remoteRequest(
        new URL(serverPath, target.url),
        {
          method: request.method,
          headers,
          body,
          redirect: 'manual',
          ...(upstreamSignal ? { signal: upstreamSignal } : {}),
        },
        credentials,
      );
      if (control) {
        // A pending poll may finish after its representative closes or its approval changes.
        const current = await requireCurrentRemoteBinding(target.remote.connection).then(
          () => sessions.get(projectId) === target,
          () => false,
        );
        if (!current) {
          void response.body?.cancel().catch(() => undefined);
          return Response.json({ error: PROJECT_SESSION_LOST_MESSAGE }, { status: 404 });
        }
      }
      if (terminalPath && response.ok && request.method !== 'HEAD' && request.method !== 'DELETE')
        return await remoteTerminalResponse(
          response,
          projectId,
          target,
          pathname === '/terminals' && request.method === 'GET',
        );
      if ((connectionList || connectionCreate) && response.ok)
        return await remoteConnectionResponse(response, projectId, target, connectionList);
      if (permissionList && response.ok) return await remotePermissionResponse(response, target);
      return new Response(response.body, { status: response.status, headers: response.headers });
    } catch {
      return Response.json({ error: 'Remote server is unavailable or its approval changed.' }, { status: 503 });
    }
  }
  const headers = dropHopByHopHeaders(new Headers(request.headers));
  headers.delete('x-hotsheet-secret');
  // HS2-5NH6E4: only the bridge itself may ask the server for a pairing credential.
  headers.delete('x-hotsheet-bridge-credential');
  if (remoteBrowserAuthRequired()) {
    const bootstrap = await ensureServer(await bootstrapStore());
    if (bootstrap.url !== target.url)
      return Response.json({ error: 'Session belongs to a different server.' }, { status: 403 });
    headers.delete('x-hotsheet-csrf');
    const csrf = remoteCsrfCookie(headers);
    if (csrf) headers.set('x-hotsheet-csrf', csrf);
  } else {
    headers.set('x-hotsheet-secret', target.secret);
  }
  headers.delete('host');
  const body = request.method === 'GET' || request.method === 'HEAD' ? undefined : await request.arrayBuffer();
  const serverPath = projectScopedServerPath(projectId, path);
  const [serverPathname = ''] = serverPath.split('?');
  const sourceMutation =
    /\/checkouts\/[^/]+\/sources\/[^/]+(?:\/relink)?$/.test(serverPathname) &&
    (request.method === 'PUT' || request.method === 'DELETE' || request.method === 'PATCH') &&
    !serverPathname.endsWith('/color');
  const forward = async () => {
    mark?.('dispatch');
    const response = await fetch(
      remoteBrowserAuthRequired()
        ? new URL(serverPath, target.url)
        : authenticatedServerUrl(target.url, serverPath, target.secret),
      {
        method: request.method,
        headers,
        body,
        redirect: 'manual',
        ...(signal ? { signal } : {}),
      },
    );
    mark?.('headers');
    if (response.ok && sourceMutation) await refreshChangeStoreMembership(target);
    return new Response(response.body, { status: response.status, headers: response.headers });
  };
  try {
    return await forward();
  } catch (error) {
    // A cancelled multiplexed poll is not evidence that the server went away.
    if (signal?.aborted) throw error;
    if (!target.serverStore) throw error;
    // A failed forward means the verified instance may be gone: re-probe instead of trusting it.
    forgetVerifiedServer(target.serverStore);
    await refreshSupervisedTarget(target);
    if (request.method !== 'GET' && request.method !== 'HEAD')
      return Response.json(
        {
          error:
            'The server restarted while this write was in flight. Its completion is unknown; refresh before retrying.',
        },
        { status: 503 },
      );
    return forward();
  }
}

/** A tab id the server accepts as a tickets checkout scope's `client` (docs/40 §40.15). */
export function isTicketsScopeClient(client: string | null | undefined): client is string {
  return typeof client === 'string' && client.length > 0 && client.length <= 128 && /^[A-Za-z0-9._-]+$/u.test(client);
}

/** Whether a `tickets` poll topic reads this project's own checkout (HS2-PYP3P1, HS2-MA5VQA, HS2-MV2YGD,
 * HS2-RK9DY5). */
function isProjectCheckoutTicketsTopic(topic: string): boolean {
  return (
    isOrchestrationTargetLinesTopic(topic) ||
    topic === ORCHESTRATION_TIMELINE_TOPIC ||
    topic === ORCHESTRATION_RUN_EVENTS_TOPIC ||
    isCheckoutWorkersTopic(topic)
  );
}

/** Route project-owned settings through checkout-scoped server APIs. Ticket and host-wide
 * endpoints retain their existing paths; this boundary also works for source-free projects. */
export function projectScopedServerPath(projectId: string, path: string): string {
  const [pathname = '', ...query] = path.split('?'),
    scoped =
      pathname === '/close' ||
      pathname === '/commands' ||
      pathname === '/command-groups' ||
      pathname === '/command-runs' ||
      /^\/command-schedules(?:\/preview|\/[^/]+)?$/.test(pathname) ||
      pathname === '/views' ||
      pathname === '/terminal-settings' ||
      pathname === '/permission-automation' ||
      pathname === '/permission-automation/migrate' ||
      // AI tool defaults are per project (HS2-SW5S13).
      pathname === '/ai-settings' ||
      // A project addresses only the ticket sources its checkout links (HS2-3SCH1K) and owns
      // (HS2-SM9PM8); there is no machine-wide catalog of sources to browse.
      pathname === '/providers' ||
      /^\/provider-connections(?:\/[^/]+(?:\/disabled)?)?$/.test(pathname) ||
      // A shell or AI launch joins the same checkout's run history as a program run (HS2-PWNPM2);
      // an AI command's configured action runs on the host (HS2-17Y2EC).
      /^\/commands\/[^/]+\/(?:run|launches|ai-run)$/.test(pathname) ||
      /^\/command-runs\/[^/]+(?:\/cancel)?$/.test(pathname);
  // The server learns which projects are open from which checkout each change stream serves
  // (HS2-ARJ9J1); the browser only knows its project, so the bridge names the checkout.
  let search = query.join('?');
  if (pathname === '/ws/poll') search = `${search}${search ? '&' : ''}checkout=${encodeURIComponent(projectId)}`;
  if (pathname === '/rt/host/poll') {
    const params = new URLSearchParams(search);
    const topics = params.getAll('topic');
    if (
      topics.some((topic) =>
        [SYSTEMS_CAPACITY_TOPIC, HOST_NOTIFICATIONS_TOPIC, HOST_PERMISSIONS_TOPIC, HOST_HEALTH_SNAPSHOT_TOPIC].includes(
          topic,
        ),
      )
    )
      params.set('checkout', projectId);
    else params.delete('checkout');
    search = params.toString();
  }
  // HS2-PYP3P1, HS2-MA5VQA, HS2-MV2YGD, HS2-RK9DY5: the tickets channel's target lines, orchestration timeline,
  // run events and worker views belong to this project's own checkout.
  if (pathname === '/rt/tickets/poll') {
    const params = new URLSearchParams(search);
    // HS2-44YMZ1: a tab that names itself follows its project's change events in the checkout scope
    // (docs/40 §40.15); the checkout is always this project's own.
    const client = params.get('client');
    params.delete('scope');
    if (params.getAll('client').length === 1 && isTicketsScopeClient(client)) params.set('scope', 'checkout');
    else params.delete('client');
    if (params.has('scope') || params.getAll('topic').some(isProjectCheckoutTicketsTopic))
      params.set('checkout', projectId);
    else params.delete('checkout');
    search = params.toString();
  }
  return `${scoped ? `/checkouts/${encodeURIComponent(projectId)}` : ''}${pathname}${search ? `?${search}` : ''}`;
}

async function refreshSupervisedTarget(target: SessionTarget): Promise<void> {
  if (!target.serverStore) return;
  const instance = await ensureServer(target.serverStore);
  for (const session of sessions.values())
    if (session.serverStore === target.serverStore) {
      session.url = instance.url;
      session.secret = instance.secret;
    }
}

/** Reveal only a path the authenticated server still reports as corrupt for this checkout. */
export async function revealCorruptTicket(
  projectId: string,
  path: string,
  launch: RevealLauncher = launchReveal,
): Promise<void> {
  const target = sessions.get(projectId);
  if (!target) throw new Error(PROJECT_SESSION_LOST_MESSAGE);
  const diagnostics = await serverRequest(
    target,
    `/checkouts/${encodeURIComponent(projectId)}/corrupt-tickets`,
    parseCorruptTicketPaths,
  );
  requireReportedCorruptPath(diagnostics, path);
  const command = revealCommand(path);
  await launch(command.command, command.args);
}

/** Build the loopback-only upstream URL, retaining poll auth for older HS2 servers. */
export function authenticatedServerUrl(origin: string, path: string, secret: string): string {
  const url = new URL(path, origin);
  // Polling originally predated standard API header auth. Keep the legacy query form on
  // this server-side hop so a new client bridge can long-poll an older running server.
  // The browser-facing bridge URL never contains this secret.
  if (url.pathname === '/ws/poll' && !url.searchParams.has('secret')) url.searchParams.set('secret', secret);
  return url.toString();
}

/** Resolve a browser-facing project session to its authenticated terminal attach URL.
 * This runs only inside the local bridge; the returned URL and secret never reach browser JS. */
export async function projectTerminalWebSocketUrl(projectId: string, terminalId: string): Promise<string | undefined> {
  const target = sessions.get(projectId);
  if (!target) return undefined;
  if (target.remote) {
    // A remote tab attaches to its own reviewed server's PTY (HS2-PPHJMZ). The upgrade carries that
    // server's private session, Origin and CSRF from projectRemoteWebSocketOptions; the server
    // requires a read-write session and ends the stream when the session is revoked.
    await requireCurrentRemoteBinding(target.remote.connection);
    const url = new URL(`/terminals/${encodeURIComponent(terminalId)}/attach`, target.url);
    url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:';
    return url.toString();
  }
  await refreshSupervisedTarget(target);
  if (remoteBrowserAuthRequired()) {
    const bootstrap = await ensureServer(await bootstrapStore());
    if (bootstrap.url !== target.url) return undefined;
    const url = new URL(`/terminals/${encodeURIComponent(terminalId)}/attach`, target.url);
    url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:';
    return url.toString();
  }
  return authenticatedTerminalWebSocketUrl(target.url, terminalId, target.secret);
}

/** Resolve a browser-facing project session to its authenticated change-stream URL.
 * The browser connects only to the credential-free Vite bridge path. */
export async function projectChangeWebSocketUrl(projectId: string, client?: string): Promise<string | undefined> {
  const target = sessions.get(projectId);
  if (!target) return undefined;
  if (target.remote) await requireCurrentRemoteBinding(target.remote.connection);
  await refreshSupervisedTarget(target);
  if (remoteBrowserAuthRequired() && !target.remote) {
    const bootstrap = await ensureServer(await bootstrapStore());
    if (bootstrap.url !== target.url) return undefined;
  }
  const url = new URL('/ws/sync', target.url);
  url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:';
  if (!remoteBrowserAuthRequired() && !target.remote) url.searchParams.set('secret', target.secret);
  // Which checkout and tab this stream serves, so the server knows the project is open (HS2-ARJ9J1).
  url.searchParams.set('checkout', target.remote?.checkoutId ?? projectId);
  if (client) url.searchParams.set('client', client);
  return url.toString();
}

/** Private, per-project upgrade material. It never enters the browser URL or page state. */
export async function projectRemoteWebSocketOptions(
  projectId: string,
  terminalControl?: { id: string; upstream: string },
): Promise<
  | {
      headers: Record<string, string>;
      ca?: string;
      cert?: string;
      key?: string;
    }
  | undefined
> {
  const target = sessions.get(projectId);
  if (!target?.remote) return undefined;
  // The upgrade handler refuses a remote tab to a session without the local grant (HS2-F04J42).
  await requireCurrentRemoteBinding(target.remote.connection);
  if (terminalControl) {
    const upstream = new URL(target.url);
    upstream.protocol = upstream.protocol === 'https:' ? 'wss:' : 'ws:';
    if (
      target.remote.terminalControlId !== terminalControl.id ||
      sessions.get(projectId) !== target ||
      upstream.origin !== new URL(terminalControl.upstream).origin
    )
      return undefined;
  }
  const credentials = target.remote.connection.credentials;
  if (!credentials.bearer_secret.startsWith('session:') || !credentials.session_origin || !credentials.session_csrf)
    throw new Error('Remote session needs a new approval.');
  return {
    headers: {
      cookie: `hs2_remote_session=${credentials.bearer_secret.slice('session:'.length)}`,
      origin: credentials.session_origin,
      'x-hotsheet-csrf': credentials.session_csrf,
    },
    ...(credentials.ca_pem ? { ca: credentials.ca_pem } : {}),
    ...(credentials.client_certificate_pem ? { cert: credentials.client_certificate_pem } : {}),
    ...(credentials.client_key_pem ? { key: credentials.client_key_pem } : {}),
  };
}

/** Hosted Git store ids used to route a shared upstream event to its open projects. */
export function projectChangeStoreIds(projectId: string): string[] | undefined {
  return sessions.get(projectId)?.storeIds;
}

export function authenticatedTerminalWebSocketUrl(origin: string, terminalId: string, secret: string): string {
  const url = new URL(`/terminals/${encodeURIComponent(terminalId)}/attach`, origin);
  url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:';
  url.searchParams.set('secret', secret);
  return url.toString();
}

/** Completion belongs to the captured project even if its browser tab disappears. */
export async function runHs1MigrationJob(
  job: MigrationJob,
  observe: (event: MigrationProgress) => void | Promise<void>,
): Promise<MigrationResult | undefined> {
  const ownedRunner: ProcessRunner = async (command, args, cwd) => {
    let output = '';
    await runMigrationProcess(
      command,
      args,
      cwd,
      (line) => {
        output = `${output}${line}\n`;
        if (output.length > 16 * 1024 * 1024) throw new Error('Migration command output exceeds 16 MB.');
      },
      false,
      async (childPid) => {
        await observe({ version: 1, phase: 'process_owner', childPid });
      },
    );
    return output;
  };
  const target = sessions.get(job.projectId);
  if (!target || target.root !== job.root) throw new Error('Reopen the owning project before retrying migration.');
  if (job.kind === 'backup') {
    if (target.ticketStore !== job.store || !job.remote)
      throw new Error('The backup repository no longer belongs to this project.');
    await connectGitTicketStoreRemote(
      job.store,
      job.remote,
      async (command, args) => {
        await ownedRunner(command, args, job.root);
      },
      async (store, args) => (await ownedRunner('git', ['-C', store, ...args], job.root)).trim(),
      observe,
      async (store) => {
        await ownedRunner(migrateBinary(), hs1BackupPreparationArgs(store), job.root);
      },
    );
    return undefined;
  }
  const result = await migrateHs1Project(job.root, job.store, ownedRunner, observe);
  await observe({ version: 1, phase: 'register_source' });
  const checkout = await serverRequest(
    target,
    `/checkouts/${encodeURIComponent(job.projectId)}/sources/${encodeURIComponent(result.connectionId)}`,
    parseCheckout,
    {
      method: 'PUT',
      body: JSON.stringify({ provider: 'git', locator: result.ticketStore, make_default: true }),
    },
  );
  await refreshChangeStoreMembership(target);
  await ownedRunner(toolBinary(), ['link', result.ticketStore], job.root);
  return { ...result, stores: checkout.stores };
}
