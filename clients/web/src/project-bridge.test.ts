import { createHash } from 'node:crypto';
import { closeSync, writeSync } from 'node:fs';
import {
  chmod,
  mkdir,
  mkdtemp,
  readdir,
  readFile,
  realpath,
  rename,
  rm,
  stat,
  symlink,
  writeFile,
} from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';

import { describe, expect, it, vi } from 'vitest';

import { cargoExecutableName } from '../scripts/cargo-debug-binary.mjs';
import { createDevApp } from './dev-server';
import { backupGit } from './hs1-backup';
import { migrationJobsDirectory } from './migration-job-bridge';
import {
  authenticatedTerminalWebSocketUrl,
  bootstrapStore,
  chooseLocalFolder,
  chooseLocalPairingBundle,
  connectGitTicketStoreRemote,
  createLocalGitTicketStore,
  createServerHealthProbe,
  deliverProjectSetupNotice,
  describeGitRemoteFailure,
  developmentRepositoryRoot,
  developmentSetupAssetsFingerprint,
  executableExists,
  folderChooserCommand,
  forgetVerifiedServer,
  hasHs1Registrations,
  hookCliBinary,
  hs1ChannelSlug,
  hs1MigrationArgs,
  isInboxReportedSetupRefusal,
  isStableLocalHost,
  joinSupervision,
  linkedTicketStore,
  listServerCheckouts,
  localStoreInitArgs,
  mayReplaceServer,
  migrateBinary,
  migratorScript,
  openServerLog,
  PINNED_SERVER_LAUNCHER,
  prepareLocalGitTicketStore,
  preserveHs1Entry,
  projectBootstrapArgs,
  projectScopedServerPath,
  projectServerPlan,
  projectSessionRegistry,
  type ProjectSetupRefreshResult,
  reconcileHs1Registrations,
  reconcileSelectedServerBuild,
  recoverUnhealthyServer,
  refreshLocalProjectSetup,
  refreshProjectSetupOnOpen,
  removeHs1LiveData,
  requireCompatibleServer,
  requireCurrentSetupAssets,
  requireReportedCorruptPath,
  requireStoreSchemaCompatibility,
  revealCommand,
  runGitCommand,
  safelyRestartServer,
  serverBinary,
  serverLauncherLabel,
  serverNeedsOwnership,
  serverNeedsSelectedBuild,
  ServerOwnedByPinnedHostError,
  serverWaitDelayMs,
  SETUP_FILE_REFUSAL_MARKER,
  setupRefreshNotices,
  storeNeedsServerUpgrade,
  superviseServer,
  toolBinary,
} from './project-bridge';
import { ServerStartStatus } from './server-start-status';
import { defined } from './test-defined';

// HS2-R4XTCB: Windows has no POSIX modes; Node reports 0o666 for a writable private entry.
const privateMode = (posix: number): number => (process.platform === 'win32' ? 0o666 : posix);

/** These tests inject a runner; only the bootstrap's executable-presence check needs a file. */
async function placeMockCheckoutCli(directory: string): Promise<string> {
  const target = resolve(directory, 'native-output');
  const binary = resolve(target, 'debug', cargoExecutableName('hotsheet-cli'));
  await mkdir(resolve(target, 'debug'), { recursive: true });
  await writeFile(binary, '');
  vi.stubEnv('HOTSHEET_CLI_BIN', undefined);
  vi.stubEnv('CARGO_TARGET_DIR', target);
  return binary;
}

describe('linked migration destination', () => {
  it('prefers the current durable link, supports legacy links, and fails closed for a broken selected store', async () => {
    const root = await realpath(await mkdtemp(resolve(tmpdir(), 'linked-migration-')));
    try {
      expect(await linkedTicketStore(root)).toBeUndefined();
      await mkdir(resolve(root, '.hotsheet2'));
      await mkdir(resolve(root, '.hotsheet'));
      for (const store of ['custom.hs2', 'legacy.hs2']) {
        await mkdir(resolve(root, store));
        await writeFile(resolve(root, store, 'hotsheet-store.json'), '{}');
      }
      await writeFile(resolve(root, '.hotsheet/store'), `${root}/legacy.hs2\n`);
      expect(await linkedTicketStore(root)).toBe(resolve(root, 'legacy.hs2'));
      await writeFile(resolve(root, '.hotsheet2/store'), `${root}/custom.hs2\n`);
      expect(await linkedTicketStore(root)).toBe(resolve(root, 'custom.hs2'));
      await rm(resolve(root, 'custom.hs2/hotsheet-store.json'));
      await expect(linkedTicketStore(root)).rejects.toThrow(/linked ticket repository/);
    } finally {
      await rm(root, { recursive: true, force: true });
    }
  });
});

describe('projectSessionRegistry', () => {
  it('shares project sessions across separately evaluated Vite module graphs', async () => {
    const moduleUrl = new URL('./project-bridge.ts', import.meta.url).href;
    const configGraph = await import(`${moduleUrl}?graph=config`),
      ssrGraph = await import(`${moduleUrl}?graph=ssr`);
    configGraph.projectSessionRegistry().set('module-graph-checkout', { url: 'http://127.0.0.1:1', secret: 'private' });
    await expect(ssrGraph.projectTerminalWebSocketUrl('module-graph-checkout', 'terminal')).resolves.toBe(
      'ws://127.0.0.1:1/terminals/terminal/attach?secret=private',
    );
    await expect(ssrGraph.projectChannelWebSocketUrl('module-graph-checkout')).resolves.toBe(
      'ws://127.0.0.1:1/rt/tickets/ws?secret=private&checkout=module-graph-checkout',
    );
  });
});

describe('bootstrap store initialization (HS2-2XFAK9)', () => {
  function deferred() {
    let resolve!: () => void;
    const promise = new Promise<void>((complete) => {
      resolve = complete;
    });
    return { promise, resolve };
  }

  it('joins initial requests across Vite graphs even after the marker becomes visible', async () => {
    const home = await realpath(await mkdtemp(resolve(tmpdir(), 'hotsheet-bootstrap-')));
    const markerWritten = deferred();
    const finish = deferred();
    const callers: Promise<string>[] = [];
    const initialize = vi.fn(async (store: string) => {
      await mkdir(store);
      await writeFile(resolve(store, 'hotsheet-store.json'), '{}');
      markerWritten.resolve();
      await finish.promise;
    });
    try {
      const moduleUrl = new URL('./project-bridge.ts', import.meta.url).href;
      const graph = await import(`${moduleUrl}?graph=bootstrap-ssr`);
      expect(graph.bootstrapStore).not.toBe(bootstrapStore);
      const first = bootstrapStore(home, initialize);
      const joined = graph.bootstrapStore(home, initialize);
      callers.push(first, joined);
      expect(joined).toBe(first);
      await markerWritten.promise;
      // A marker alone must not release a concurrent request while the CLI is still working.
      const late = graph.bootstrapStore(home, initialize);
      callers.push(late);
      expect(late).toBe(first);
      expect(initialize).toHaveBeenCalledTimes(1);
      finish.resolve();
      await expect(first).resolves.toBe(resolve(home, 'server-bootstrap.hs2'));
      // An existing metadata-only MachineAnchor remains valid and needs no reinitialization.
      await expect(bootstrapStore(home, initialize)).resolves.toBe(resolve(home, 'server-bootstrap.hs2'));
      expect(initialize).toHaveBeenCalledTimes(1);
    } finally {
      finish.resolve();
      await Promise.allSettled(callers);
      await rm(home, { recursive: true, force: true });
    }
  });

  it('shares a failed initialization, lets another home proceed, and permits a fresh attempt', async () => {
    const root = await realpath(await mkdtemp(resolve(tmpdir(), 'hotsheet-bootstrap-')));
    const firstHome = resolve(root, 'first');
    const secondHome = resolve(root, 'second');
    const failure = new Error('Synthetic initialization failure');
    const started = deferred();
    const finish = deferred();
    const callers: Promise<string>[] = [];
    const initialize = vi.fn(async (store: string) => {
      if (store === resolve(firstHome, 'server-bootstrap.hs2') && initialize.mock.calls.length === 1) {
        started.resolve();
        await finish.promise;
        throw failure;
      }
      await mkdir(store, { recursive: true });
      await writeFile(resolve(store, 'hotsheet-store.json'), '{}');
    });
    try {
      const first = bootstrapStore(firstHome, initialize);
      const joined = bootstrapStore(firstHome, initialize);
      callers.push(first, joined);
      expect(joined).toBe(first);
      const rejected = expect(first).rejects.toBe(failure);
      await started.promise;
      await expect(bootstrapStore(secondHome, initialize)).resolves.toBe(resolve(secondHome, 'server-bootstrap.hs2'));
      finish.resolve();
      await rejected;
      await expect(bootstrapStore(firstHome, initialize)).resolves.toBe(resolve(firstHome, 'server-bootstrap.hs2'));
      expect(initialize.mock.calls.map(([store]) => store)).toEqual([
        resolve(firstHome, 'server-bootstrap.hs2'),
        resolve(secondHome, 'server-bootstrap.hs2'),
        resolve(firstHome, 'server-bootstrap.hs2'),
      ]);
    } finally {
      finish.resolve();
      await Promise.allSettled(callers);
      await rm(root, { recursive: true, force: true });
    }
  });
});

describe('local project bridge transport recovery (HS2-ZNHM85)', () => {
  it.each(['GET', 'PATCH'] as const)(
    'recovers the server after a failed %s without replaying writes',
    async (method) => {
      const root = await realpath(await mkdtemp(resolve(tmpdir(), 'project-bridge-recovery-')));
      const store = resolve(root, 'store.hs2'),
        instances = resolve(root, 'instances'),
        storeId = createHash('sha256').update(store).digest('hex').slice(0, 16),
        registry = projectSessionRegistry(),
        projectId = 'transport-recovery',
        oldServer = 'http://127.0.0.1:19001',
        replacement = 'http://127.0.0.1:19002',
        secret = 'fixture-secret',
        read = method === 'GET',
        path = read ? '/tickets?fields=slug&limit=1' : '/tickets/HS2-FIXTURE',
        body = read ? undefined : JSON.stringify({ title: 'Synthetic edit' });
      const fetchMock = vi
        .spyOn(globalThis, 'fetch')
        .mockRejectedValue(new Error('Unexpected upstream request'))
        .mockRejectedValueOnce(new TypeError('Synthetic transport disconnected'))
        .mockResolvedValueOnce(Response.json({ status: 'ok' }))
        .mockResolvedValueOnce(Response.json([]));
      try {
        vi.stubEnv('HOTSHEET_HOME', root);
        vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'local');
        vi.stubEnv('HOTSHEET_SERVER_BIN', resolve(root, 'no-server-binary'));
        await mkdir(store);
        await mkdir(instances);
        await writeFile(
          resolve(instances, `${storeId}.json`),
          JSON.stringify({ pid: process.pid, url: replacement, secret }),
        );
        registry.set(projectId, { url: oldServer, secret, serverStore: store });

        const response = await createDevApp(true).request(`/__hotsheet/project-api/${projectId}${path}`, {
          method,
          body,
        });

        const upstreamCalls = fetchMock.mock.calls.map(([input, init]) => [
          input instanceof Request ? input.url : input instanceof URL ? input.href : input,
          init?.method ?? 'GET',
        ]);
        expect(upstreamCalls).toEqual([
          [`${oldServer}${path}`, method],
          [`${replacement}/health`, 'GET'],
          ...(read ? [[`${replacement}${path}`, 'GET']] : []),
        ]);
        expect(registry.get(projectId)?.url).toBe(replacement);
        if (read) {
          expect(response.status).toBe(200);
          expect(await response.json()).toEqual([]);
        } else {
          expect(fetchMock.mock.calls[0]?.[1]?.body).toEqual(new TextEncoder().encode(body).buffer);
          expect(response.status).toBe(503);
          expect(await response.json()).toEqual({
            error:
              'The server restarted while this write was in flight. Its completion is unknown; refresh before retrying.',
          });
        }
      } finally {
        forgetVerifiedServer(store);
        registry.delete(projectId);
        fetchMock.mockRestore();
        vi.unstubAllEnvs();
        await rm(root, { force: true, recursive: true });
      }
    },
  );
});

describe('developmentRepositoryRoot', () => {
  it('uses the explicit original repository root inside a stable snapshot', () => {
    expect(
      developmentRepositoryRoot('/tmp/hotsheet-web-stable-123', {
        HOTSHEET_REPO_ROOT: '/work/hotsheet2',
      }),
    ).toBe(resolve('/work/hotsheet2'));
  });

  it('retains the normal clients/web fallback for hot development', () => {
    expect(developmentRepositoryRoot('/work/hotsheet2/clients/web', {})).toBe(resolve('/work/hotsheet2'));
  });

  it('HS2-GVSJ5Y treats an empty or whitespace-only root as unset, never as the working directory', () => {
    for (const blank of [undefined, '', ' ', '\t\n '])
      expect(developmentRepositoryRoot('/work/hotsheet2/clients/web', { HOTSHEET_REPO_ROOT: blank })).toBe(
        resolve('/work/hotsheet2'),
      );
    expect(developmentRepositoryRoot('/work/elsewhere', { HOTSHEET_REPO_ROOT: 'relative/checkout' })).toBe(
      resolve('relative/checkout'),
    );
    expect(developmentRepositoryRoot('/work/elsewhere', { HOTSHEET_REPO_ROOT: '/srv/checkout' })).toBe(
      resolve('/srv/checkout'),
    );
  });
});

describe('bridge binary overrides (HS2-GVSJ5Y)', () => {
  const root = resolve('/work/hotsheet2');
  const resolvers = [
    ['HOTSHEET_CLI_BIN', toolBinary, 'hotsheet-cli'],
    ['HOTSHEET_MIGRATE_BIN', migrateBinary, 'hotsheet-migrate'],
    ['HOTSHEET_SERVER_BIN', serverBinary, 'hotsheet-server'],
  ] as const;

  it('falls back to the checkout for an unset, empty, or whitespace-only override', () => {
    for (const blank of [undefined, '', ' ', '\t\n ']) {
      const environment = { HOTSHEET_REPO_ROOT: root, CARGO_TARGET_DIR: blank };
      for (const [variable, resolver, name] of resolvers)
        expect(resolver({ ...environment, [variable]: blank }), variable).toBe(
          resolve(root, 'target/debug', cargoExecutableName(name)),
        );
      expect(migratorScript({ ...environment, HOTSHEET_MIGRATOR: blank })).toBe(
        resolve(root, 'migrator/src/export.mjs'),
      );
    }
  });

  it('uses a relative or absolute binary override ahead of the Cargo target', () => {
    for (const [variable, resolver] of [...resolvers, ['HOTSHEET_MIGRATOR', migratorScript] as const])
      for (const explicit of ['relative/override', '/pinned/override'])
        expect(
          resolver({ [variable]: explicit, HOTSHEET_REPO_ROOT: root, CARGO_TARGET_DIR: 'isolated build' }),
          variable,
        ).toBe(explicit);
  });

  it('HS2-0XGJ5K follows the absolute or checkout-relative Cargo target', () => {
    for (const target of ['isolated build', resolve('/separate build')])
      for (const [variable, resolver, name] of resolvers)
        expect(resolver({ HOTSHEET_REPO_ROOT: root, CARGO_TARGET_DIR: target }), variable).toBe(
          resolve(root, target, 'debug', cargoExecutableName(name)),
        );
  });

  it('reports no hook CLI for a blank value and keeps any other', () => {
    for (const blank of [undefined, '', ' ', '\t\n '])
      expect(hookCliBinary({ HOTSHEET_HOOK_CLI_BIN: blank })).toBeUndefined();
    expect(hookCliBinary({ HOTSHEET_HOOK_CLI_BIN: 'relative/cli' })).toBe('relative/cli');
    expect(hookCliBinary({ HOTSHEET_HOOK_CLI_BIN: '/stable/cli' })).toBe('/stable/cli');
  });

  it('places migration jobs under the machine home unless a non-blank directory is named', () => {
    for (const blank of [undefined, '', ' ', '\t\n '])
      expect(migrationJobsDirectory({ HOTSHEET_HOME: '/h2', HOTSHEET_MIGRATION_JOBS: blank })).toBe(
        resolve('/h2', 'migration-jobs'),
      );
    expect(migrationJobsDirectory({ HOTSHEET_MIGRATION_JOBS: 'relative/jobs' })).toBe('relative/jobs');
    expect(migrationJobsDirectory({ HOTSHEET_MIGRATION_JOBS: '/srv/jobs' })).toBe('/srv/jobs');
  });
});

describe('executable overrides without a suffix (HS2-C4AK2J)', () => {
  const present = (files: string[]) => (candidate: string) => Promise.resolve(files.includes(candidate));

  it('accepts an extensionless Windows override whose .exe is present, as spawn does', async () => {
    const cli = resolve('synthetic-build/hotsheet-cli');
    expect(await executableExists(cli, 'win32', present([`${cli}.exe`]))).toBe(true);
    expect(await executableExists(`${cli}.exe`, 'win32', present([`${cli}.exe`]))).toBe(true);
    expect(await executableExists(cli, 'win32', present([]))).toBe(false);
  });

  it('never adds a suffix on Unix or to a path that already has an extension', async () => {
    const cli = resolve('synthetic-build/hotsheet-cli');
    expect(await executableExists(cli, 'linux', present([`${cli}.exe`]))).toBe(false);
    expect(await executableExists(cli, 'darwin', present([cli]))).toBe(true);
    expect(await executableExists(`${cli}.cmd`, 'win32', present([`${cli}.cmd.exe`]))).toBe(false);
  });
});

describe('project setup compatibility', () => {
  const cli = { generation: 'hs2', store_schema: { min: 1, max: 3, creates: 3 }, selected_store_schema: 3 };
  const oldServer = { generation: 'hs2', protocol: { min: 1, max: 1 }, store_schema: { min: 1, max: 2 } };
  it('rejects create and open before a newer store crosses an older server boundary', () => {
    expect(() => {
      requireStoreSchemaCompatibility(oldServer, cli, 'create');
    }).toThrow(/No ticket repository was created.*supports ticket-store schema through 2.*creates schema 3/i);
    expect(() => {
      requireStoreSchemaCompatibility(oldServer, cli, 'open');
    }).toThrow(/cannot be opened through that server.*found schema 3/i);
    expect(() => {
      requireStoreSchemaCompatibility({ ...oldServer, store_schema: { min: 1, max: 3 } }, cli, 'open');
    }).not.toThrow();
  });
  it('exposes the same setup refresh as a non-graphical CLI operation', async () => {
    const fingerprint = await developmentSetupAssetsFingerprint(),
      runner = vi
        .fn()
        .mockResolvedValueOnce(JSON.stringify({ ...cli, setup_assets_fingerprint: fingerprint }))
        .mockResolvedValueOnce(JSON.stringify({ set_up: [], removed: [] }));
    await refreshLocalProjectSetup('/work/code', '/work/tickets.hs2', runner);
    expect(runner).toHaveBeenNthCalledWith(
      1,
      expect.stringContaining('hotsheet-cli'),
      ['-C', '/work/tickets.hs2', 'compatibility', '--json'],
      expect.any(String),
    );
    expect(runner).toHaveBeenNthCalledWith(
      2,
      expect.stringContaining('hotsheet-cli'),
      ['-C', '/work/tickets.hs2', 'setup', '--refresh', '--on-open', '--project', '/work/code', '--json'],
      expect.any(String),
    );
  });
  it('opens a project even when its setup refresh is refused, reporting why (HS2-0TXM8S)', async () => {
    const refreshed: string[] = [];
    expect(
      await refreshProjectSetupOnOpen('/work/code', '/work/tickets.hs2', (root, store) => {
        refreshed.push(`${root}|${store}`);
        return Promise.resolve(undefined);
      }),
    ).toEqual({});
    expect(refreshed).toEqual(['/work/code|/work/tickets.hs2']);
    // The stale-CLI guard still refuses to write, but opening continues with its explanation.
    const staleRunner = vi.fn().mockResolvedValue(JSON.stringify(cli));
    const warning = await refreshProjectSetupOnOpen('/work/code', '/work/tickets.hs2', (root, store) =>
      refreshLocalProjectSetup(root, store, staleRunner),
    );
    expect(warning.warning).toMatch(/does not report.*cargo build -p hotsheet-cli.*No setup files were changed/i);
    expect(staleRunner).not.toHaveBeenCalledWith(
      expect.anything(),
      expect.arrayContaining(['setup']),
      expect.anything(),
    );
    expect(
      await refreshProjectSetupOnOpen('/work/code', '/work/tickets.hs2', () =>
        Promise.reject(new Error('plain failure')),
      ),
    ).toEqual({ warning: 'plain failure' });
  });
  it('leaves a refused config to the inbox instead of a second setup banner (HS2-DXTJ51)', async () => {
    const fingerprint = await developmentSetupAssetsFingerprint(),
      compatible = JSON.stringify({ ...cli, setup_assets_fingerprint: fingerprint }),
      refusal =
        "Error: cannot add Hot Sheet's settings to /work/code/opencode.json for opencode: expected value at line 1 column 3. Hot Sheet left the file unchanged. Fix the file (or move it aside), then rerun `hotsheet-cli setup opencode`",
      sharedFile =
        'Error: cannot update /work/code/AGENTS.md: stream did not contain valid UTF-8. Hot Sheet left the file unchanged. Fix the file (or move it aside), then rerun `hotsheet-cli setup --refresh`';
    for (const message of [refusal, sharedFile]) {
      const runner = vi.fn().mockResolvedValueOnce(compatible).mockRejectedValueOnce(new Error(message));
      expect(
        await refreshProjectSetupOnOpen('/work/code', '/work/tickets.hs2', (root, store) =>
          refreshLocalProjectSetup(root, store, runner),
        ),
      ).toEqual({});
      expect(runner).toHaveBeenCalledTimes(2);
    }
    // Any other refusal or a failed spawn is the bridge's own, so it still explains itself once.
    for (const failure of [
      new Error('Error: invalid push_policy in /work/code/.hotsheet/settings.json'),
      Object.assign(new Error('spawn hotsheet-cli ENOENT'), { code: 'ENOENT' }),
    ]) {
      const runner = vi.fn().mockResolvedValueOnce(compatible).mockRejectedValueOnce(failure);
      expect(
        await refreshProjectSetupOnOpen('/work/code', '/work/tickets.hs2', (root, store) =>
          refreshLocalProjectSetup(root, store, runner),
        ),
      ).toEqual({ warning: failure.message });
    }
    expect(isInboxReportedSetupRefusal(refusal)).toBe(false);
    expect(isInboxReportedSetupRefusal(new Error(refusal))).toBe(true);
  });
  it('pins the refusal marker to both per-file setup refusals in the Rust source (HS2-DXTJ51)', async () => {
    const source = await readFile(
      resolve(import.meta.dirname, '../../../crates/hotsheet-plugins/src/setup.rs'),
      'utf8',
    );
    for (const variant of ['UnreadableConfig {', 'UnreadableFile {']) {
      const at = source.indexOf(`    ${variant}`);
      expect(at, variant).toBeGreaterThan(0);
      const attribute = source.slice(source.lastIndexOf('#[error(', at), at);
      expect(attribute, variant).toContain(SETUP_FILE_REFUSAL_MARKER);
    }
  });
  it('carries a low Codex instruction budget and ignores malformed ones (HS2-XQPB6Q)', () => {
    const low = { kind: 'codex_instruction_budget_low', path: '.codex/config.toml', value: 40000, needed: 59768 };
    expect(setupRefreshNotices({ set_up: [{ tool: 'Codex', notices: [low] }], removed: [] })).toEqual({
      codexInstructionBudgetLow: { path: '.codex/config.toml', value: 40000, needed: 59768 },
    });
    expect(
      setupRefreshNotices({
        set_up: [
          {
            notices: [
              { ...low, path: ' ' },
              { ...low, value: '40000' },
              { ...low, needed: 1.5 },
              { kind: 'codex_instruction_budget_low', path: '.codex/config.toml', value: 40000 },
            ],
          },
        ],
      }),
    ).toEqual({});
  });
  it('carries the MCP launch notices of every tool and ignores incomplete ones (HS2-CATASJ)', async () => {
    const shared = { kind: 'shared_mcp_without_local_layer', tool: 'Codex', path: '.codex/config.toml' },
      skipped = {
        kind: 'mcp_local_override_skipped',
        tool: 'Claude Code',
        path: '.mcp.json',
        local_path: '~/.claude.json',
        reason: 'its local scope already defines a same-named server',
      };
    const result = setupRefreshNotices({
      set_up: [
        { tool: 'Codex', notices: [shared] },
        {
          tool: 'Claude Code',
          notices: [skipped, { ...skipped, local_path: '' }, { ...shared, tool: 3 }, { kind: 'unknown_notice' }],
        },
      ],
      removed: [],
    });
    expect(result).toEqual({
      mcpLaunchNotices: [
        { kind: 'shared_mcp_without_local_layer', tool: 'Codex', path: '.codex/config.toml' },
        {
          kind: 'mcp_local_override_skipped',
          tool: 'Claude Code',
          path: '.mcp.json',
          localPath: '~/.claude.json',
          reason: 'its local scope already defines a same-named server',
        },
      ],
    });
    // Like the other setup notices, they wait for an open that succeeds.
    const pending = new Map<string, ProjectSetupRefreshResult>();
    await expect(
      deliverProjectSetupNotice('/work/code', result, () => Promise.reject(new Error('open failed')), pending),
    ).rejects.toThrow('open failed');
    expect(await deliverProjectSetupNotice('/work/code', {}, (opened) => Promise.resolve(opened), pending)).toEqual(
      result,
    );
  });
  it('keeps a low Codex instruction budget for delivery after a failed open (HS2-XQPB6Q)', async () => {
    const pending = new Map<string, ProjectSetupRefreshResult>();
    const notice = { codexInstructionBudgetLow: { path: '.codex/config.toml', value: 40000, needed: 59768 } };
    await expect(
      deliverProjectSetupNotice('/work/code', notice, () => Promise.reject(new Error('open failed')), pending),
    ).rejects.toThrow('open failed');
    expect(pending.get('/work/code')).toEqual(notice);
    const opened = await deliverProjectSetupNotice('/work/code', {}, (result) => Promise.resolve(result), pending);
    expect(opened).toEqual(notice);
    expect(pending.has('/work/code')).toBe(false);
  });
  it('carries changed-hook notices separately from failures and ignores no-op or unrelated notices (HS2-4AR09Z)', async () => {
    const changed = {
      set_up: [{ tool: 'Codex', notices: [{ kind: 'codex_hooks_changed', path: '.codex/hooks.json' }] }],
      removed: [],
    };
    expect(setupRefreshNotices(changed)).toEqual({ codexHooksChanged: '.codex/hooks.json' });
    expect(
      setupRefreshNotices({
        set_up: [
          {
            notices: [
              { kind: 'codex_hooks_changed', path: '.codex/hooks.json' },
              {
                kind: 'bundled_guidance_blocked',
                path: 'AGENTS.md',
                section: 'ticket-driven-work',
                installed_version: 1,
                bundled_version: 6,
              },
              {
                kind: 'bundled_guidance_blocked',
                path: 'AGENTS.md',
                section: 'invalid',
                installed_version: '1',
                bundled_version: 6,
              },
            ],
          },
        ],
      }),
    ).toEqual({
      codexHooksChanged: '.codex/hooks.json',
      bundledGuidanceBlocked: [
        { path: 'AGENTS.md', section: 'ticket-driven-work', installedVersion: 1, bundledVersion: 6 },
      ],
    });
    // HS2-762WT3: a merge conflict reaches the same review notice; a clean merge adds none.
    expect(
      setupRefreshNotices({
        set_up: [
          {
            notices: [
              {
                kind: 'guidance_merge_conflict',
                path: 'AGENTS.md',
                section: 'sandbox-recovery',
                installed_version: 1,
                new_version: 2,
              },
              {
                kind: 'guidance_merged',
                path: 'AGENTS.md',
                section: 'visual-qa',
                installed_version: 1,
                new_version: 2,
              },
              { kind: 'guidance_merge_conflict', path: 'AGENTS.md', section: 'invalid', installed_version: 1 },
            ],
          },
        ],
      }),
    ).toEqual({
      bundledGuidanceBlocked: [
        { path: 'AGENTS.md', section: 'sandbox-recovery', installedVersion: 1, bundledVersion: 2 },
      ],
    });
    expect(setupRefreshNotices({ set_up: [{ tool: 'Codex', wrote: ['.codex/hooks.json'] }] })).toEqual({});
    expect(
      setupRefreshNotices({
        set_up: [
          {
            notices: [
              { kind: 'future_notice', path: 'other' },
              { kind: 'codex_hooks_changed', path: '' },
            ],
          },
        ],
      }),
    ).toEqual({});
    expect(() => setupRefreshNotices(null)).toThrow('invalid setup report');
    const fingerprint = await developmentSetupAssetsFingerprint();
    const runner = vi
      .fn()
      .mockResolvedValueOnce(JSON.stringify({ ...cli, setup_assets_fingerprint: fingerprint }))
      .mockResolvedValueOnce(JSON.stringify(changed));
    expect(
      await refreshProjectSetupOnOpen('/work/code', '/work/tickets.hs2', (root, store) =>
        refreshLocalProjectSetup(root, store, runner),
      ),
    ).toEqual({ codexHooksChanged: '.codex/hooks.json' });
    expect(await refreshProjectSetupOnOpen('/work/code', '/work/tickets.hs2', async () => ({}))).toEqual({});
  });
  it('retains changed-hook review across failed opens, isolates roots, and clears after delivery (HS2-4AR09Z)', async () => {
    const pending = new Map<string, { warning?: string; codexHooksChanged?: string }>();
    const changed = { codexHooksChanged: '.codex/hooks.json' };
    await expect(
      deliverProjectSetupNotice(
        '/one',
        changed,
        async () => {
          throw new Error('server unavailable');
        },
        pending,
      ),
    ).rejects.toThrow('server unavailable');
    expect(await deliverProjectSetupNotice('/two', {}, async (result) => result, pending)).toEqual({});
    await expect(
      deliverProjectSetupNotice(
        '/one',
        {},
        async () => {
          throw new Error('still unavailable');
        },
        pending,
      ),
    ).rejects.toThrow('still unavailable');
    expect(
      await deliverProjectSetupNotice('/one', { warning: 'refresh refused' }, async (result) => result, pending),
    ).toEqual({ ...changed, warning: 'refresh refused' });
    expect(await deliverProjectSetupNotice('/one', {}, async (result) => result, pending)).toEqual({});
    expect(pending.size).toBe(0);
    const partial = { warning: 'Later setup failed. Run /hooks in Codex for this checkout.' };
    await expect(
      deliverProjectSetupNotice(
        '/one',
        partial,
        async () => {
          throw new Error('open failed');
        },
        pending,
      ),
    ).rejects.toThrow('open failed');
    expect(await deliverProjectSetupNotice('/one', {}, async (result) => result, pending)).toEqual(partial);
    expect(await deliverProjectSetupNotice('/one', {}, async (result) => result, pending)).toEqual({});
  });
  it('refuses missing or mismatched compiled setup assets with rebuild guidance before writing', async () => {
    const fingerprint = await developmentSetupAssetsFingerprint();
    expect(fingerprint).toMatch(/^[a-f0-9]{64}$/);
    expect(() => {
      requireCurrentSetupAssets(cli, fingerprint);
    }).toThrow(/does not report.*cargo build -p hotsheet-cli.*No setup files were changed/i);
    expect(() => {
      requireCurrentSetupAssets({ ...cli, setup_assets_fingerprint: '0'.repeat(64) }, fingerprint);
    }).toThrow(/does not match.*cargo build -p hotsheet-cli/i);
    expect(() => {
      requireCurrentSetupAssets({ ...cli, setup_assets_fingerprint: fingerprint }, fingerprint);
    }).not.toThrow();
    // HS2-A3C894: a snapshot host keeps the protection but names the actual remedy.
    expect(() => {
      requireCurrentSetupAssets({ ...cli, setup_assets_fingerprint: '0'.repeat(64) }, fingerprint, true);
    }).toThrow(/changed after this Hot Sheet host started.*Restart the host.*No setup files were changed/i);
    expect(() => {
      requireCurrentSetupAssets(cli, fingerprint, true);
    }).toThrow(/does not report.*cargo build -p hotsheet-cli/i);
    expect(() => {
      requireCurrentSetupAssets({ ...cli, setup_assets_fingerprint: fingerprint }, fingerprint, true);
    }).not.toThrow();
    const staleRunner = vi.fn().mockResolvedValue(JSON.stringify(cli));
    await expect(refreshLocalProjectSetup('/work/code', '/work/tickets.hs2', staleRunner)).rejects.toThrow(
      /No setup files were changed/i,
    );
    expect(staleRunner).toHaveBeenCalledOnce();
  });
  it('keeps a stable host silent across refreshes and devices after later template edits (HS2-6VQ5RV)', async () => {
    const fingerprint = await developmentSetupAssetsFingerprint();
    expect(isStableLocalHost({})).toBe(false);
    expect(isStableLocalHost({ HOTSHEET_LOCAL_HOST_SNAPSHOT: '1' })).toBe(true);
    expect(isStableLocalHost({ HOTSHEET_WEB_STABLE_DEV: '1' })).toBe(true);
    for (const variable of ['HOTSHEET_LOCAL_HOST_SNAPSHOT', 'HOTSHEET_WEB_STABLE_DEV']) {
      vi.stubEnv(variable, '1');
      try {
        // Pinned CLI from host start; templates edited in the checkout afterwards.
        const pinned = vi.fn().mockResolvedValue(JSON.stringify({ ...cli, setup_assets_fingerprint: '0'.repeat(64) }));
        // First page load, a refresh, and a second device: no warning and no setup write each time.
        for (let open = 0; open < 3; open += 1)
          await expect(refreshLocalProjectSetup('/work/code', '/work/tickets.hs2', pinned)).resolves.toEqual({});
        expect(pinned).toHaveBeenCalledTimes(3);
        expect(pinned.mock.calls.every(([, args]) => (args as string[]).includes('compatibility'))).toBe(true);
        // After a deliberate rebuild/relaunch the CLI matches again and the refresh runs.
        const relaunched = vi
          .fn()
          .mockResolvedValueOnce(JSON.stringify({ ...cli, setup_assets_fingerprint: fingerprint }))
          .mockResolvedValueOnce(JSON.stringify({ set_up: [], removed: [] }));
        await expect(refreshLocalProjectSetup('/work/code', '/work/tickets.hs2', relaunched)).resolves.toEqual({});
        expect(relaunched).toHaveBeenCalledTimes(2);
        // A CLI with no digest at all is a broken build, not drift: still reported.
        const missing = vi.fn().mockResolvedValue(JSON.stringify(cli));
        await expect(refreshLocalProjectSetup('/work/code', '/work/tickets.hs2', missing)).rejects.toThrow(
          /cargo build -p hotsheet-cli/i,
        );
      } finally {
        vi.unstubAllEnvs();
      }
    }
  });
});

describe('projectScopedServerPath', () => {
  it('binds an exact permission topic to the native checkout (HS2-5K3XFW)', () => {
    expect(
      projectScopedServerPath('native-checkout', '/rt/host/poll?checkout=other&topic=permissions&checkout=third'),
    ).toBe('/rt/host/poll?checkout=native-checkout&topic=permissions');
    expect(projectScopedServerPath('native-checkout', '/rt/host/poll?checkout=other&topic=permission*')).toBe(
      '/rt/host/poll?topic=permission*',
    );
  });
  it('binds the exact host health snapshot to the native checkout (HS2-5K3XFW)', () => {
    expect(
      projectScopedServerPath(
        'native-checkout',
        '/rt/host/poll?checkout=other&topic=host_health_snapshot&checkout=third',
      ),
    ).toBe('/rt/host/poll?checkout=native-checkout&topic=host_health_snapshot');
    expect(projectScopedServerPath('native-checkout', '/rt/host/poll?checkout=other&topic=host_health*')).toBe(
      '/rt/host/poll?topic=host_health*',
    );
  });
  it('uses its own checkout for the Systems capacity topic (HS2-5K3XFW)', () => {
    const path = projectScopedServerPath(
      'native-checkout',
      '/rt/host/poll?checkout=other&topic=systems_capacity&topic=host_cpu&checkout=third',
    );
    const request = new URL(path, 'http://bridge.invalid');
    expect(request.searchParams.getAll('checkout')).toEqual(['native-checkout']);
    expect(request.searchParams.getAll('topic')).toEqual(['systems_capacity', 'host_cpu']);
    expect(projectScopedServerPath('native-checkout', '/rt/host/poll?checkout=other&topic=*')).toBe(
      '/rt/host/poll?topic=*',
    );
  });
  it('binds the tickets channel target lines to its own checkout (HS2-PYP3P1)', () => {
    expect(
      projectScopedServerPath(
        'native-checkout',
        '/rt/tickets/poll?checkout=other&topic=orchestration_target_lines&checkout=third',
      ),
    ).toBe('/rt/tickets/poll?checkout=native-checkout&topic=orchestration_target_lines');
    const remote = 'orchestration_remote_target_lines:01ARZ3NDEKTSV4RRFFQ69G5FAV:peer-0123456789ab';
    expect(
      new URL(
        projectScopedServerPath('native-checkout', `/rt/tickets/poll?topic=${encodeURIComponent(remote)}`),
        'http://bridge.invalid',
      ).searchParams.getAll('checkout'),
    ).toEqual(['native-checkout']);
    // A wildcard or another topic never carries a checkout, even a forged one.
    expect(projectScopedServerPath('native-checkout', '/rt/tickets/poll?checkout=other&topic=orchestration_*')).toBe(
      '/rt/tickets/poll?topic=orchestration_*',
    );
    expect(projectScopedServerPath('native-checkout', '/rt/tickets/poll?checkout=other&topic=store%3A*')).toBe(
      '/rt/tickets/poll?topic=store%3A*',
    );
  });
  it('binds a named tab to the checkout scope of its own project (HS2-44YMZ1)', () => {
    const scoped = (path: string) => {
      const params = new URL(projectScopedServerPath('native-checkout', path), 'http://bridge.invalid').searchParams;
      return Object.fromEntries([...new Set(params.keys())].map((key) => [key, params.getAll(key)]));
    };
    // The checkout is always the project's own, whatever the page names.
    expect(scoped('/rt/tickets/poll?topic=store%3A*&client=tab-1&checkout=other&scope=other')).toEqual({
      topic: ['store:*'],
      client: ['tab-1'],
      scope: ['checkout'],
      checkout: ['native-checkout'],
    });
    // A repeated or malformed tab id is not a scope, and keeps the unscoped protocol.
    for (const client of ['client=a&client=b', 'client=tab%2F1', `client=${'a'.repeat(129)}`, 'client='])
      expect(scoped(`/rt/tickets/poll?topic=store%3A*&${client}&scope=checkout`), client).toEqual({
        topic: ['store:*'],
      });
    // Target lines with a tab id keep the one checkout.
    expect(scoped('/rt/tickets/poll?topic=orchestration_target_lines&client=tab-1')).toEqual({
      topic: ['orchestration_target_lines'],
      client: ['tab-1'],
      scope: ['checkout'],
      checkout: ['native-checkout'],
    });
  });
  it('binds the exact orchestration timeline topic to the native checkout (HS2-MA5VQA)', () => {
    expect(
      projectScopedServerPath(
        'native-checkout',
        '/rt/tickets/poll?checkout=other&topic=orchestration_timeline&checkout=third',
      ),
    ).toBe('/rt/tickets/poll?checkout=native-checkout&topic=orchestration_timeline');
    expect(projectScopedServerPath('native-checkout', '/rt/tickets/poll?checkout=other&topic=*')).toBe(
      '/rt/tickets/poll?topic=*',
    );
    // HS2-PYP3P1, HS2-MA5VQA: one poll for the lines and the timeline keeps the one checkout.
    expect(
      projectScopedServerPath(
        'native-checkout',
        '/rt/tickets/poll?topic=orchestration_target_lines&topic=orchestration_timeline',
      ),
    ).toBe('/rt/tickets/poll?topic=orchestration_target_lines&topic=orchestration_timeline&checkout=native-checkout');
  });
  it('binds the exact orchestration run events topic to the native checkout, within the one condition (HS2-MV2YGD)', () => {
    expect(
      projectScopedServerPath(
        'native-checkout',
        '/rt/tickets/poll?checkout=other&topic=orchestration_run_events&checkout=third',
      ),
    ).toBe('/rt/tickets/poll?checkout=native-checkout&topic=orchestration_run_events');
    // A wildcard or a look-alike topic never takes the checkout, and a forged one is dropped.
    expect(
      projectScopedServerPath('native-checkout', '/rt/tickets/poll?checkout=other&topic=orchestration_run_events*'),
    ).toBe('/rt/tickets/poll?topic=orchestration_run_events*');
    expect(
      projectScopedServerPath('native-checkout', '/rt/tickets/poll?checkout=other&topic=orchestration_run_events_x'),
    ).toBe('/rt/tickets/poll?topic=orchestration_run_events_x');
    // One poll for the timeline and the run events keeps the one checkout.
    expect(
      projectScopedServerPath(
        'native-checkout',
        '/rt/tickets/poll?topic=orchestration_timeline&topic=orchestration_run_events',
      ),
    ).toBe('/rt/tickets/poll?topic=orchestration_timeline&topic=orchestration_run_events&checkout=native-checkout');
  });
  it('binds an exact worker view topic to the native checkout, within the one condition (HS2-RK9DY5)', () => {
    for (const topic of ['checkout_workers:0123abcd', 'checkout_workers_past:0123abcd'])
      expect(
        projectScopedServerPath('native-checkout', `/rt/tickets/poll?checkout=other&topic=${topic}&checkout=third`),
      ).toBe(`/rt/tickets/poll?checkout=native-checkout&topic=${encodeURIComponent(topic)}`);
    // A wildcard, an empty source or a look-alike topic never takes the checkout, and a forged one is dropped.
    for (const topic of ['checkout_workers*', 'checkout_workers:*', 'checkout_workers:', 'checkout_workers_x:a'])
      expect(projectScopedServerPath('native-checkout', `/rt/tickets/poll?checkout=other&topic=${topic}`)).toBe(
        `/rt/tickets/poll?topic=${encodeURIComponent(topic)}`,
      );
    // One poll for the worker views and the timeline keeps the one checkout.
    expect(
      projectScopedServerPath(
        'native-checkout',
        '/rt/tickets/poll?topic=orchestration_timeline&topic=checkout_workers:0123abcd',
      ),
    ).toBe('/rt/tickets/poll?topic=orchestration_timeline&topic=checkout_workers%3A0123abcd&checkout=native-checkout');
  });
  it('scopes project settings independently of ticket sources and leaves host APIs alone', () => {
    expect(projectScopedServerPath('project one', '/commands')).toBe('/checkouts/project%20one/commands');
    // Kept (possibly empty) command groups live beside the project's commands (HS2-EZ5KMC).
    expect(projectScopedServerPath('project one', '/command-groups')).toBe('/checkouts/project%20one/command-groups');
    // AI tool defaults belong to the project (HS2-SW5S13); the tool inventory stays machine-wide.
    expect(projectScopedServerPath('project one', '/ai-settings')).toBe('/checkouts/project%20one/ai-settings');
    // A project lists only its checkout's linked sources (HS2-3SCH1K) and reads, creates, edits, and
    // disables only the connections it owns (HS2-SM9PM8); accounts stay machine-wide.
    expect(projectScopedServerPath('project one', '/providers')).toBe('/checkouts/project%20one/providers');
    expect(projectScopedServerPath('project one', '/provider-connections')).toBe(
      '/checkouts/project%20one/provider-connections',
    );
    expect(projectScopedServerPath('project one', '/provider-connections/github-a')).toBe(
      '/checkouts/project%20one/provider-connections/github-a',
    );
    expect(projectScopedServerPath('project one', '/provider-connections/github-a/disabled')).toBe(
      '/checkouts/project%20one/provider-connections/github-a/disabled',
    );
    expect(projectScopedServerPath('project one', '/accounts')).toBe('/accounts');
    expect(projectScopedServerPath('project one', '/accounts/github-app-1/github-repositories')).toBe(
      '/accounts/github-app-1/github-repositories',
    );
    expect(projectScopedServerPath('project one', '/ai-tools?refresh=true')).toBe('/ai-tools?refresh=true');
    expect(projectScopedServerPath('project one', '/commands/review/run?confirm=true')).toBe(
      '/checkouts/project%20one/commands/review/run?confirm=true',
    );
    expect(projectScopedServerPath('project one', '/command-runs/run-1?after=3')).toBe(
      '/checkouts/project%20one/command-runs/run-1?after=3',
    );
    expect(projectScopedServerPath('project one', '/command-runs/run-1/cancel')).toBe(
      '/checkouts/project%20one/command-runs/run-1/cancel',
    );
    expect(projectScopedServerPath('project one', '/views')).toBe('/checkouts/project%20one/views');
    expect(projectScopedServerPath('project one', '/terminal-settings')).toBe(
      '/checkouts/project%20one/terminal-settings',
    );
    // A project's explicit close carries the checkout (HS2-ARJ9J1); the removed legacy `/ws/poll`
    // no longer gets one (HS2-AD0BXV).
    expect(projectScopedServerPath('project one', '/close?client=tab-1')).toBe(
      '/checkouts/project%20one/close?client=tab-1',
    );
    expect(projectScopedServerPath('project one', '/ws/poll')).toBe('/ws/poll');
    expect(projectScopedServerPath('project one', '/checkouts/project%20one/tickets')).toBe(
      '/checkouts/project%20one/tickets',
    );
  });

  it('records shell and AI launches in the checkout run history (HS2-PWNPM2)', () => {
    expect(projectScopedServerPath('project one', '/commands/git-status/launches')).toBe(
      '/checkouts/project%20one/commands/git-status/launches',
    );
  });

  // HS2-PWNPM2: the launch route shipped on the server without a bridge mapping, so launches landed in the
  // machine server's unscoped history and the project's run history said Never run. Every checkout-scoped
  // command route the server defines must reach the checkout through the bridge.
  it('maps every checkout-scoped command route the server defines (HS2-PWNPM2)', async () => {
    const source = await readFile(new URL('../../../crates/hotsheet-server/src/lib.rs', import.meta.url), 'utf8'),
      routes = [...source.matchAll(/"\/checkouts\/\{reference\}(\/command[^"]*)"/g)].map((match) => match[1]);
    expect(routes).toEqual(expect.arrayContaining(['/commands/{id}/run', '/commands/{id}/launches']));
    for (const route of routes) {
      const path = defined(route).replaceAll(/\{[^}]+\}/g, 'x');
      expect(projectScopedServerPath('project one', path), route).toBe(`/checkouts/project%20one${path}`);
    }
  });
});

describe('authenticatedTerminalWebSocketUrl', () => {
  it('adds the secret only to the loopback upstream and escapes terminal identity', () => {
    expect(authenticatedTerminalWebSocketUrl('http://127.0.0.1:5511', 'codex/main', 'private value')).toBe(
      'ws://127.0.0.1:5511/terminals/codex%2Fmain/attach?secret=private+value',
    );
    expect(authenticatedTerminalWebSocketUrl('https://hs.test', 'term', 'secret')).toMatch(/^wss:/);
  });
});

describe('revealCommand', () => {
  it('uses argument arrays and the platform-native file location action without a shell', () => {
    expect(revealCommand('/tmp/broken ticket.md', 'darwin')).toEqual({
      command: 'open',
      args: ['-R', '/tmp/broken ticket.md'],
    });
    expect(revealCommand('C:\\work\\broken.md', 'win32')).toEqual({
      command: 'explorer.exe',
      args: ['/select,C:\\work\\broken.md'],
    });
    expect(revealCommand('/work/tickets/broken.md', 'linux')).toEqual({ command: 'xdg-open', args: ['/work/tickets'] });
  });

  it('allows only an exact path from current authenticated corrupt diagnostics', () => {
    const diagnostics = [{ path: '/work/store/tickets/broken.md' }];
    expect(() => {
      requireReportedCorruptPath(diagnostics, '/work/store/tickets/broken.md');
    }).not.toThrow();
    expect(() => {
      requireReportedCorruptPath(diagnostics, '/work/store/../secrets.txt');
    }).toThrow(/no longer present/);
  });

  it('routes a specific project and path through an injected launcher boundary', async () => {
    const reveal = vi.fn().mockResolvedValue(undefined);
    const response = await createDevApp(true, reveal).request('/__hotsheet/projects/demo/corrupt-tickets/reveal', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: '{"path":"/work/broken.md"}',
    });
    expect(response.status).toBe(200);
    expect(await response.json()).toEqual({ revealed: true });
    expect(reveal).toHaveBeenCalledWith('demo', '/work/broken.md');
    expect(
      (
        await createDevApp(false, reveal).request('/__hotsheet/projects/demo/corrupt-tickets/reveal', {
          method: 'POST',
        })
      ).status,
    ).toBe(404);
  });
});

describe('native folder chooser', () => {
  it('passes a selected bundle path only to its host caller and handles native cancellation (HS2-P8N4H0)', async () => {
    const path = '/work/synthetic-bundle.json';
    const runner = vi.fn().mockResolvedValue(path);
    for (const [platform, executable, argument] of [
      ['darwin', 'osascript', 'choose file'],
      ['win32', 'powershell.exe', 'OpenFileDialog'],
      ['linux', 'zenity', '--file-selection'],
    ] as const) {
      await expect(chooseLocalPairingBundle(runner, platform)).resolves.toBe(path);
      expect(runner).toHaveBeenLastCalledWith(executable, expect.arrayContaining([expect.stringContaining(argument)]));
    }
    runner.mockResolvedValueOnce(undefined);
    await expect(chooseLocalPairingBundle(runner, 'darwin')).resolves.toBeUndefined();
  });

  it('uses fixed argument arrays for each host platform and returns the selected path', async () => {
    expect(folderChooserCommand('darwin')).toMatchObject({
      command: 'osascript',
      args: ['-e', expect.stringContaining('choose folder')],
    });
    expect(folderChooserCommand('win32')).toMatchObject({ command: 'powershell.exe' });
    expect(folderChooserCommand('linux')).toEqual({
      command: 'zenity',
      args: ['--file-selection', '--directory', '--title=Choose a folder for Hot Sheet'],
    });
    const runner = vi.fn().mockResolvedValue('/work/selected');
    await expect(chooseLocalFolder(runner, 'darwin')).resolves.toBe('/work/selected');
    expect(runner).toHaveBeenCalledWith('osascript', expect.any(Array));
  });
  it('exposes selection and cancellation only from the local development bridge', async () => {
    const choose = vi.fn().mockResolvedValueOnce('/work/selected').mockResolvedValueOnce(undefined),
      app = createDevApp(true, undefined, choose);
    expect(await (await app.request('/__hotsheet/folders/choose', { method: 'POST' })).json()).toEqual({
      path: '/work/selected',
    });
    expect(await (await app.request('/__hotsheet/folders/choose', { method: 'POST' })).json()).toEqual({});
    expect((await createDevApp(false).request('/__hotsheet/folders/choose', { method: 'POST' })).status).toBe(404);
  });
  it('creates bootstrap and standalone stores through explicit CLI argument arrays', () => {
    // HS2-WCF6NY: no prefix argument, so every store gets the CLI's single default prefix.
    expect(localStoreInitArgs('/tmp/bootstrap')).toEqual(['init', '-C', '/tmp/bootstrap']);
    expect(localStoreInitArgs('/work/demo.hs2', true)).toEqual(['init', '--standalone', '--at', '/work/demo.hs2']);
    expect(projectBootstrapArgs('/work/demo', '/work/demo.hs2')).toEqual([
      'bootstrap',
      '--project',
      '/work/demo',
      '--store',
      '/work/demo.hs2',
    ]);
    expect(projectBootstrapArgs('/work/demo', '/work/demo.hs2', 'git@example.com:tickets.git')).toEqual([
      'bootstrap',
      '--project',
      '/work/demo',
      '--store',
      '/work/demo.hs2',
      '--remote',
      'git@example.com:tickets.git',
    ]);
    for (const args of [
      localStoreInitArgs('/tmp/bootstrap'),
      localStoreInitArgs('/work/demo.hs2', true),
      projectBootstrapArgs('/work/demo', '/work/demo.hs2'),
    ])
      expect(args).not.toContain('--prefix');
    const first = projectServerPlan('/machine/bootstrap.hs2', '/work/one', '/work/one.hs2'),
      second = projectServerPlan('/machine/bootstrap.hs2', '/work/two', '/work/two.hs2');
    expect(first).toEqual({
      serverStore: '/machine/bootstrap.hs2',
      openBody: { root: '/work/one', stores: ['/work/one.hs2'] },
    });
    expect(second).toEqual({
      serverStore: first.serverStore,
      openBody: { root: '/work/two', stores: ['/work/two.hs2'] },
    });
    expect(projectServerPlan('/machine/bootstrap.hs2', '/work/empty').openBody).toEqual({ root: '/work/empty' });
  });

  it('has the graphical bridge invoke the same headless bootstrap workflow on every setup', async () => {
    const directory = await mkdtemp(resolve(tmpdir(), 'hotsheet-client-bootstrap-')),
      project = resolve(directory, 'project'),
      store = resolve(directory, 'tickets.hs2'),
      calls: Array<{ command: string; args: string[]; cwd: string }> = [];
    await mkdir(project);
    const fingerprint = await developmentSetupAssetsFingerprint();
    const runner = async (command: string, args: string[], cwd: string) => {
      calls.push({ command, args, cwd });
      if (args.includes('compatibility'))
        return JSON.stringify({
          generation: 'hs2',
          setup_assets_fingerprint: fingerprint,
          store_schema: { min: 1, max: 3, creates: 3 },
        });
      await mkdir(store, { recursive: true });
      return '';
    };
    try {
      const binary = await placeMockCheckoutCli(directory);
      const canonicalProject = await realpath(project);
      const first = await createLocalGitTicketStore(project, store, runner),
        canonicalStore = await realpath(store);
      expect(first).toBe(canonicalStore);
      await expect(createLocalGitTicketStore(project, store, runner)).resolves.toBe(canonicalStore);
      expect(calls).toHaveLength(4);
      expect(calls.map(({ command }) => command)).toEqual(Array(4).fill(binary));
      const bootstraps = calls.filter((call) => call.args.includes('bootstrap'));
      expect(bootstraps).toHaveLength(2);
      expect(bootstraps[0]?.args).toEqual(projectBootstrapArgs(canonicalProject, store));
      expect(bootstraps[1]).toEqual(bootstraps[0]);
    } finally {
      vi.unstubAllEnvs();
      await rm(directory, { recursive: true, force: true });
    }
  });
  it('preflights the active project server and leaves no store when its schema range is older', async () => {
    const directory = await mkdtemp(resolve(tmpdir(), 'hotsheet-client-schema-')),
      project = resolve(directory, 'project'),
      store = resolve(directory, 'tickets.hs2');
    await mkdir(project);
    const canonicalProject = await realpath(project),
      sessions = projectSessionRegistry(),
      fingerprint = await developmentSetupAssetsFingerprint(),
      runner = vi.fn().mockResolvedValue(
        JSON.stringify({
          generation: 'hs2',
          setup_assets_fingerprint: fingerprint,
          store_schema: { min: 1, max: 3, creates: 3 },
        }),
      );
    sessions.set('schema-preflight', { url: 'http://older-server.test', secret: 'private', root: canonicalProject });
    vi.stubGlobal(
      'fetch',
      vi
        .fn()
        .mockResolvedValue(
          new Response(
            JSON.stringify({ generation: 'hs2', protocol: { min: 1, max: 1 }, store_schema: { min: 1, max: 2 } }),
            { status: 200, headers: { 'content-type': 'application/json' } },
          ),
        ),
    );
    try {
      const binary = await placeMockCheckoutCli(directory);
      await expect(createLocalGitTicketStore(project, store, runner)).rejects.toThrow(
        /No ticket repository was created.*schema through 2/i,
      );
      expect(runner).toHaveBeenCalledOnce();
      expect(runner.mock.calls[0]?.slice(0, 2)).toEqual([binary, ['compatibility', '--json']]);
      await expect(realpath(store)).rejects.toThrow();
    } finally {
      sessions.delete('schema-preflight');
      vi.unstubAllEnvs();
      vi.unstubAllGlobals();
      await rm(directory, { recursive: true, force: true });
    }
  });
  it('HS2-7VB81E inspects existing repositories without bootstrapping or creating missing folders', async () => {
    const directory = await mkdtemp(resolve(tmpdir(), 'hs2-7vb81e-')),
      project = resolve(directory, 'project'),
      store = `${project}.hs2`,
      other = resolve(directory, 'not-a-store');
    await mkdir(project);
    await mkdir(store);
    await mkdir(other);
    await writeFile(resolve(store, 'hotsheet-store.json'), '{}');
    const runner = vi
      .fn()
      .mockResolvedValue(
        JSON.stringify({ generation: 'hs2', store_schema: { min: 1, max: 3, creates: 3 }, selected_store_schema: 3 }),
      );
    try {
      const canonicalStore = await realpath(store);
      await expect(prepareLocalGitTicketStore(project, undefined, false, runner)).resolves.toEqual({
        ticketStore: canonicalStore,
        existing: true,
      });
      expect(runner.mock.calls.map(([, args]) => args)).toEqual([['-C', canonicalStore, 'compatibility', '--json']]);
      await expect(prepareLocalGitTicketStore(project, other, true, runner)).rejects.toThrow(
        'No Hot Sheet 2 ticket repository was found',
      );
      await expect(prepareLocalGitTicketStore(project, resolve(other, 'missing'), true, runner)).rejects.toThrow(
        'No Hot Sheet 2 ticket repository was found',
      );
      expect(runner).toHaveBeenCalledOnce();
      expect(await readdir(project)).toEqual([]);
      expect(await readdir(other)).toEqual([]);
    } finally {
      await rm(directory, { recursive: true, force: true });
    }
  });
  it('exposes git ticket-store setup only through the local development bridge', async () => {
    const setup = vi
        .fn()
        .mockResolvedValueOnce({ ticketStore: '/work/demo.hs2', existing: false })
        .mockResolvedValueOnce({ ticketStore: '/chosen/tickets', existing: false })
        .mockResolvedValueOnce({ ticketStore: '/chosen/existing', existing: true }),
      app = createDevApp(true, undefined, undefined, setup);
    const response = await app.request('/__hotsheet/projects/setup-git', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: '{"root":"/work/demo"}',
    });
    expect(response.status).toBe(201);
    expect(await response.json()).toEqual({
      ticketStore: '/work/demo.hs2',
      connectionId: '719abfebc935ba14',
      existing: false,
    });
    expect(setup).toHaveBeenCalledWith('/work/demo', undefined, undefined);
    const custom = await app.request('/__hotsheet/projects/setup-git', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: '{"root":"/work/demo","location":"/chosen/tickets"}',
    });
    expect(custom.status).toBe(201);
    expect(setup).toHaveBeenLastCalledWith('/work/demo', '/chosen/tickets', undefined);
    expect(await custom.json()).toMatchObject({
      ticketStore: '/chosen/tickets',
      connectionId: expect.stringMatching(/^[a-f0-9]{16}$/),
    });
    const existing = await app.request('/__hotsheet/projects/setup-git', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: '{"root":"/work/demo","location":"/chosen/existing","existingOnly":true}',
    });
    expect(existing.status).toBe(200);
    expect(await existing.json()).toMatchObject({ ticketStore: '/chosen/existing', existing: true });
    expect(setup).toHaveBeenLastCalledWith('/work/demo', '/chosen/existing', true);
    expect(
      (
        await createDevApp(false, undefined, undefined, setup).request('/__hotsheet/projects/setup-git', {
          method: 'POST',
        })
      ).status,
    ).toBe(404);
  });
});

describe('Hot Sheet 1 project import bridge', () => {
  it('derives the same normalized project identity stored by HS1 channels', () => {
    expect(hs1ChannelSlug('/work/Kerf Project/.hotsheet')).toBe('kerf-project');
  });
  it('uses argument arrays for the standalone migrator and preserves backups, snapshots, unknown files, and the HS2 link', () => {
    expect(hs1MigrationArgs('/work/demo', '/tickets/demo.hs2', '/app/migrator/export.mjs')).toEqual([
      resolve('/work/demo', '.hotsheet'),
      '-C',
      '/tickets/demo.hs2',
      '--migrator',
      '/app/migrator/export.mjs',
    ]);
    expect(['db', 'attachments', 'settings.json'].filter(preserveHs1Entry)).toEqual([]);
    expect(['store', 'db.hs1-backup', 'Backup-2026', 'snapshot.tar.gz', 'notes.txt'].filter(preserveHs1Entry)).toEqual([
      'store',
      'db.hs1-backup',
      'Backup-2026',
      'snapshot.tar.gz',
      'notes.txt',
    ]);
  });
  it('removes only explicit live HS1 entries and keeps every backup and unknown file', async () => {
    const parent = await mkdtemp(resolve(tmpdir(), 'hotsheet-hs1-cleanup-')),
      directory = resolve(parent, '.hotsheet');
    try {
      await mkdir(resolve(directory, 'db'), { recursive: true });
      await writeFile(resolve(directory, 'db/PG_VERSION'), '17');
      await mkdir(resolve(directory, 'attachments'));
      await writeFile(resolve(directory, 'settings.json'), '{}');
      await writeFile(resolve(directory, 'worklist.md'), 'generated');
      await mkdir(resolve(directory, 'backups'));
      await writeFile(resolve(directory, 'backups/keep.tar.gz'), 'backup');
      await writeFile(resolve(directory, 'snapshot.tar.gz'), 'backup');
      await writeFile(resolve(directory, 'notes.txt'), 'unknown');
      await writeFile(resolve(directory, 'store'), '/tickets/demo.hs2');
      await expect(removeHs1LiveData(directory, () => false)).resolves.toEqual([
        'attachments',
        'db',
        'settings.json',
        'worklist.md',
      ]);
      expect((await readdir(directory)).sort()).toEqual(['backups', 'notes.txt', 'snapshot.tar.gz', 'store']);
      await expect(removeHs1LiveData(directory, () => false)).resolves.toEqual([]);
    } finally {
      await rm(parent, { recursive: true, force: true });
    }
  });
  it('preserves schema-marked HS2 project settings while removing unmarked HS1 settings', async () => {
    const parent = await mkdtemp(resolve(tmpdir(), 'hotsheet-hs2-settings-cleanup-')),
      directory = resolve(parent, '.hotsheet');
    try {
      await mkdir(resolve(directory, 'db'), { recursive: true });
      await writeFile(resolve(directory, 'db/PG_VERSION'), '17');
      await writeFile(resolve(directory, 'settings.json'), '{"$hotsheetSchema":1,"views":[]}');
      await writeFile(resolve(directory, 'settings.local.json'), '{"$hotsheetSchema":2,"commands":[]}');
      await expect(removeHs1LiveData(directory, () => false)).resolves.toEqual(['db']);
      expect((await readdir(directory)).sort()).toEqual(['settings.json', 'settings.local.json']);
      await mkdir(resolve(directory, 'db'), { recursive: true });
      await writeFile(resolve(directory, 'db/PG_VERSION'), '17');
      await writeFile(resolve(directory, 'settings.local.json'), '{"custom_commands":[]}');
      await expect(removeHs1LiveData(directory, () => false)).resolves.toEqual(['db', 'settings.local.json']);
      expect((await readdir(directory)).sort()).toEqual(['settings.json']);
    } finally {
      await rm(parent, { recursive: true, force: true });
    }
  });
  it('refuses partial cleanup while a registered HS1 channel is still live', async () => {
    const parent = await mkdtemp(resolve(tmpdir(), 'hotsheet-hs1-running-')),
      directory = resolve(parent, '.hotsheet');
    try {
      await mkdir(resolve(directory, 'db'), { recursive: true });
      await writeFile(resolve(directory, 'db/PG_VERSION'), '17');
      await writeFile(resolve(directory, 'settings.json'), '{}');
      await mkdir(resolve(directory, 'channel-ports.d'));
      await writeFile(
        resolve(directory, 'channel-ports.d/42.json'),
        JSON.stringify({ pid: 42, slug: hs1ChannelSlug(directory) }),
      );
      await expect(removeHs1LiveData(directory, (pid) => pid === 42)).rejects.toThrow(
        /still running.*42.*no files were removed/i,
      );
      expect((await readdir(directory)).sort()).toEqual(['channel-ports.d', 'db', 'settings.json']);
    } finally {
      await rm(parent, { recursive: true, force: true });
    }
  });
  it('keeps identity-less legacy channel registrations conservatively blocking', async () => {
    const parent = await mkdtemp(resolve(tmpdir(), 'hotsheet-hs1-legacy-running-')),
      directory = resolve(parent, '.hotsheet');
    try {
      await mkdir(resolve(directory, 'db'), { recursive: true });
      await writeFile(resolve(directory, 'db/PG_VERSION'), '17');
      await mkdir(resolve(directory, 'channel-ports.d'));
      await writeFile(resolve(directory, 'channel-ports.d/43.json'), '{"pid":43}');
      await expect(removeHs1LiveData(directory, (pid) => pid === 43)).rejects.toThrow(
        /still running.*43.*no files were removed/i,
      );
      expect((await readdir(directory)).sort()).toEqual(['channel-ports.d', 'db']);
    } finally {
      await rm(parent, { recursive: true, force: true });
    }
  });
  it('refuses cleanup while the HS1 project lock is live even without a channel registration', async () => {
    const parent = await mkdtemp(resolve(tmpdir(), 'hotsheet-hs1-lock-')),
      directory = resolve(parent, '.hotsheet');
    try {
      await mkdir(resolve(directory, 'db'), { recursive: true });
      await writeFile(resolve(directory, 'db/PG_VERSION'), '17');
      await writeFile(resolve(directory, 'hotsheet.lock'), '{"pid":73}');
      await expect(removeHs1LiveData(directory, (pid) => pid === 73)).rejects.toThrow(
        /still running.*73.*no files were removed/i,
      );
      expect((await readdir(directory)).sort()).toEqual(['db', 'hotsheet.lock']);
      await expect(removeHs1LiveData(directory, () => false)).resolves.toEqual(['db', 'hotsheet.lock']);
    } finally {
      await rm(parent, { recursive: true, force: true });
    }
  });
  it('preserves legacy data when its project lock cannot be verified', async () => {
    const parent = await mkdtemp(resolve(tmpdir(), 'hotsheet-hs1-invalid-lock-')),
      directory = resolve(parent, '.hotsheet');
    try {
      await mkdir(resolve(directory, 'db'), { recursive: true });
      await writeFile(resolve(directory, 'db/PG_VERSION'), '17');
      await writeFile(resolve(directory, 'hotsheet.lock'), '{invalid');
      await expect(removeHs1LiveData(directory, () => false)).rejects.toThrow(
        /Cannot verify.*lock.*no files were removed/i,
      );
      expect((await readdir(directory)).sort()).toEqual(['db', 'hotsheet.lock']);
    } finally {
      await rm(parent, { recursive: true, force: true });
    }
  });
  it('removes only matching saved projects and HS1 MCP channels, including on retry', async () => {
    const parent = await mkdtemp(resolve(tmpdir(), 'hotsheet-hs1-registry-')),
      root = resolve(parent, 'legacy'),
      other = resolve(parent, 'other'),
      home = resolve(parent, 'home');
    try {
      await mkdir(resolve(root, '.hotsheet'), { recursive: true });
      await mkdir(home);
      await writeFile(
        resolve(home, 'projects.json'),
        JSON.stringify([resolve(root, '.hotsheet'), resolve(other, '.hotsheet')]),
      );
      await writeFile(resolve(home, 'instance.json'), '{"pid":82}');
      await writeFile(
        resolve(root, '.mcp.json'),
        JSON.stringify({
          otherSetting: true,
          mcpServers: {
            'hotsheet-channel-legacy': { args: ['channel.js', '--data-dir', resolve(root, '.hotsheet')] },
            'hotsheet-channel-other': { args: ['channel.js', '--data-dir', resolve(other, '.hotsheet')] },
            hotsheet: { args: ['--path', resolve(root, 'tickets.hs2')] },
          },
        }),
      );
      if (process.platform !== 'win32') await chmod(resolve(root, '.mcp.json'), 0o600);
      expect(await hasHs1Registrations(root, home)).toBe(true);
      await expect(reconcileHs1Registrations(root, home, (pid) => pid === 82)).rejects.toThrow(
        /still running.*82.*no files were removed/i,
      );
      expect(JSON.parse(await readFile(resolve(home, 'projects.json'), 'utf8'))).toHaveLength(2);
      await reconcileHs1Registrations(root, home, () => false);
      await reconcileHs1Registrations(root, home, () => false);
      expect(await hasHs1Registrations(root, home)).toBe(false);
      expect(JSON.parse(await readFile(resolve(home, 'projects.json'), 'utf8'))).toEqual([resolve(other, '.hotsheet')]);
      expect(JSON.parse(await readFile(resolve(root, '.mcp.json'), 'utf8'))).toEqual({
        otherSetting: true,
        mcpServers: {
          'hotsheet-channel-other': { args: ['channel.js', '--data-dir', resolve(other, '.hotsheet')] },
          hotsheet: { args: ['--path', resolve(root, 'tickets.hs2')] },
        },
      });
      expect((await stat(resolve(root, '.mcp.json'))).mode & 0o777).toBe(privateMode(0o600));
    } finally {
      await rm(parent, { recursive: true, force: true });
    }
  });
  it('keeps registries untouched if either HS1 project list or MCP configuration is malformed', async () => {
    const parent = await mkdtemp(resolve(tmpdir(), 'hotsheet-hs1-registry-invalid-')),
      root = resolve(parent, 'legacy'),
      home = resolve(parent, 'home');
    try {
      await mkdir(resolve(root, '.hotsheet'), { recursive: true });
      await mkdir(home);
      const projects = JSON.stringify([resolve(root, '.hotsheet')]);
      await writeFile(resolve(home, 'projects.json'), projects);
      await writeFile(resolve(root, '.mcp.json'), '{invalid');
      await expect(hasHs1Registrations(root, home)).rejects.toThrow(/MCP configuration/);
      await expect(reconcileHs1Registrations(root, home, () => false)).rejects.toThrow(/MCP configuration/);
      expect(await readFile(resolve(home, 'projects.json'), 'utf8')).toBe(projects);
      await writeFile(resolve(root, '.mcp.json'), '{}');
      await writeFile(resolve(home, 'projects.json'), '{}');
      await expect(hasHs1Registrations(root, home)).rejects.toThrow(/saved project list/);
      await expect(reconcileHs1Registrations(root, home, () => false)).rejects.toThrow(/saved project list/);
      expect(await readFile(resolve(root, '.mcp.json'), 'utf8')).toBe('{}');
    } finally {
      await rm(parent, { recursive: true, force: true });
    }
  });
  it('detects saved-list and channel-only registrations after an older cleanup removed the database', async () => {
    const parent = await mkdtemp(resolve(tmpdir(), 'hotsheet-hs1-repair-detection-')),
      root = resolve(parent, 'legacy'),
      other = resolve(parent, 'other'),
      home = resolve(parent, 'home');
    try {
      await mkdir(resolve(root, '.hotsheet'), { recursive: true });
      await mkdir(home);
      await writeFile(resolve(home, 'projects.json'), JSON.stringify([resolve(other, '.hotsheet')]));
      expect(await hasHs1Registrations(root, home)).toBe(false);
      await writeFile(resolve(home, 'projects.json'), JSON.stringify([resolve(root, '.hotsheet')]));
      expect(await hasHs1Registrations(root, home)).toBe(true);
      await writeFile(resolve(home, 'projects.json'), '[]');
      await writeFile(
        resolve(root, '.mcp.json'),
        JSON.stringify({
          mcpServers: { 'hotsheet-channel-legacy': { args: ['--data-dir', resolve(root, '.hotsheet')] } },
        }),
      );
      expect(await hasHs1Registrations(root, home)).toBe(true);
      await reconcileHs1Registrations(root, home, () => false);
      expect(await hasHs1Registrations(root, home)).toBe(false);
    } finally {
      await rm(parent, { recursive: true, force: true });
    }
  });
  it.skipIf(process.platform === 'win32')(
    'removes symlink aliases and registrations refilled after cleanup',
    async () => {
      const parent = await mkdtemp(resolve(tmpdir(), 'hotsheet-hs1-registry-alias-')),
        root = resolve(parent, 'legacy'),
        alias = resolve(parent, 'shortcut'),
        home = resolve(parent, 'home');
      try {
        await mkdir(resolve(root, '.hotsheet'), { recursive: true });
        await mkdir(home);
        await symlink(root, alias, 'dir');
        const aliasData = resolve(alias, '.hotsheet'),
          projectsPath = resolve(home, 'projects.json'),
          mcpPath = resolve(root, '.mcp.json');
        for (let attempt = 0; attempt < 2; attempt++) {
          await writeFile(projectsPath, JSON.stringify([aliasData]));
          await writeFile(
            mcpPath,
            JSON.stringify({ mcpServers: { 'hotsheet-channel-legacy': { args: ['--data-dir', aliasData] } } }),
          );
          await reconcileHs1Registrations(root, home, () => false);
          expect(JSON.parse(await readFile(projectsPath, 'utf8'))).toEqual([]);
          expect(JSON.parse(await readFile(mcpPath, 'utf8'))).toEqual({ mcpServers: {} });
        }
      } finally {
        await rm(parent, { recursive: true, force: true });
      }
    },
  );
  it('ignores live channel registrations that explicitly belong to another HS1 project', async () => {
    const parent = await mkdtemp(resolve(tmpdir(), 'kerf-hs1-cleanup-')),
      directory = resolve(parent, '.hotsheet'),
      probe = vi.fn(() => true);
    try {
      await mkdir(resolve(directory, 'db'), { recursive: true });
      await writeFile(resolve(directory, 'db/PG_VERSION'), '17');
      await writeFile(resolve(directory, 'settings.json'), '{}');
      await mkdir(resolve(directory, 'channel-ports.d'));
      await writeFile(resolve(directory, 'channel-port'), '{"port":50312,"pid":31807,"slug":"hotsheet"}');
      await writeFile(
        resolve(directory, 'channel-ports.d/31807.json'),
        '{"port":50312,"pid":31807,"slug":"hotsheet","warm":true}',
      );
      await writeFile(
        resolve(directory, 'channel-ports.d/68568.json'),
        '{"port":64567,"pid":68568,"slug":"hotsheet","warm":true}',
      );
      expect(hs1ChannelSlug(directory)).not.toBe('hotsheet');
      await expect(removeHs1LiveData(directory, probe)).resolves.toEqual([
        'channel-port',
        'channel-ports.d',
        'db',
        'settings.json',
      ]);
      expect(probe).not.toHaveBeenCalled();
      expect(await readdir(directory)).toEqual([]);
    } finally {
      await rm(parent, { recursive: true, force: true });
    }
  });
  it('exposes the explicit cleanup action only through the local bridge', async () => {
    const remove = vi.fn().mockResolvedValue(['db', 'settings.json']),
      app = createDevApp(true, undefined, undefined, undefined, undefined, remove);
    // HS2-P1T6BC: HS1 import runs only as a migration job; the synchronous route is gone.
    expect((await app.request('/__hotsheet/projects/migrate-hs1', { method: 'POST' })).status).toBe(404);
    const cleaned = await app.request('/__hotsheet/projects/demo/hs1-data', { method: 'DELETE' });
    expect(await cleaned.json()).toEqual({ removed: ['db', 'settings.json'] });
    expect(remove).toHaveBeenCalledWith('demo');
    const disabled = createDevApp(false, undefined, undefined, undefined, undefined, remove);
    expect((await disabled.request('/__hotsheet/projects/demo/hs1-data', { method: 'DELETE' })).status).toBe(404);
  });
});

describe('Git ticket-store remote setup', () => {
  it('captures the exact stderr from a failed Git subprocess', async () => {
    await expect(
      runGitCommand(process.execPath, ['-e', 'process.stderr.write("fatal: preserved details\\n");process.exit(1)']),
    ).rejects.toThrow('fatal: preserved details');
  });
  it('HS2-ZMAGPB refuses publication from designated and unowned roots before any enclosing Git change', async () => {
    const parent = await realpath(await mkdtemp(resolve(tmpdir(), 'hotsheet-owned-backup-'))),
      repo = resolve(parent, 'code'),
      designated = resolve(repo, 'tickets'),
      unowned = resolve(repo, 'unowned'),
      remote = resolve(parent, 'backup.git');
    try {
      await mkdir(designated, { recursive: true });
      await mkdir(unowned);
      await backupGit(repo, ['init', '-q', '-b', 'main']);
      await backupGit(repo, ['config', 'user.name', 'Hot Sheet test']);
      await backupGit(repo, ['config', 'user.email', 'test@example.invalid']);
      await writeFile(resolve(repo, 'code.txt'), 'unpublished synthetic code\n');
      await backupGit(repo, ['add', 'code.txt']);
      await backupGit(repo, ['commit', '-qm', 'unpublished code']);
      await writeFile(resolve(designated, 'hotsheet-store.json'), '{}');
      await backupGit(repo, ['add', 'tickets/hotsheet-store.json']);
      await backupGit(repo, ['commit', '-qm', 'track designated store']);
      await writeFile(resolve(unowned, 'hotsheet-store.json'), '{}');
      await writeFile(resolve(repo, 'staged.txt'), 'staged synthetic change\n');
      await backupGit(repo, ['add', 'staged.txt']);
      await writeFile(resolve(repo, 'code.txt'), 'unstaged synthetic change\n');
      await backupGit(parent, ['init', '--bare', remote]);
      const snapshot = async () => ({
        head: await backupGit(repo, ['rev-parse', 'HEAD']),
        refs: await backupGit(repo, ['for-each-ref']),
        config: await readFile(resolve(repo, '.git/config'), 'utf8'),
        status: await backupGit(repo, ['status', '--porcelain']),
        index: await backupGit(repo, ['diff', '--cached']),
        worktree: await backupGit(repo, ['diff']),
        remoteRefs: await backupGit(remote, ['for-each-ref']),
      });
      const before = await snapshot();
      for (const store of [designated, unowned]) {
        await expect(connectGitTicketStoreRemote(store, remote)).rejects.toThrow(/enclosing repository/i);
        expect(await snapshot()).toEqual(before);
      }
    } finally {
      await rm(parent, { recursive: true, force: true });
    }
  });
  it('HS2-ZMAGPB accepts the root of a standalone linked worktree', async () => {
    const parent = await realpath(await mkdtemp(resolve(tmpdir(), 'hotsheet-linked-backup-'))),
      repo = resolve(parent, 'tickets'),
      linked = resolve(parent, 'linked'),
      remote = resolve(parent, 'backup.git');
    try {
      await mkdir(repo);
      await backupGit(repo, ['init', '-q', '-b', 'main']);
      await backupGit(repo, ['config', 'user.name', 'Hot Sheet test']);
      await backupGit(repo, ['config', 'user.email', 'test@example.invalid']);
      await writeFile(resolve(repo, 'hotsheet-store.json'), '{}');
      await backupGit(repo, ['add', 'hotsheet-store.json']);
      await backupGit(repo, ['commit', '-qm', 'standalone ticket baseline']);
      await backupGit(repo, ['worktree', 'add', '-b', 'backup-branch', linked]);
      await backupGit(parent, ['init', '--bare', remote]);
      const head = await backupGit(linked, ['rev-parse', 'HEAD']);
      await connectGitTicketStoreRemote(linked, remote);
      expect(await backupGit(remote, ['rev-parse', 'refs/heads/backup-branch'])).toBe(head);
    } finally {
      await rm(parent, { recursive: true, force: true });
    }
  });
  it('HS2-ZMAGPB rechecks the owner after preparation if the original repository moved', async () => {
    const parent = await realpath(await mkdtemp(resolve(tmpdir(), 'hotsheet-backup-owner-change-'))),
      enclosing = resolve(parent, 'code'),
      store = resolve(enclosing, 'tickets'),
      savedGit = resolve(parent, 'original-store-git'),
      remote = resolve(parent, 'backup.git');
    try {
      await mkdir(store, { recursive: true });
      await backupGit(enclosing, ['init', '-q', '-b', 'main']);
      await backupGit(enclosing, ['config', 'user.name', 'Hot Sheet test']);
      await backupGit(enclosing, ['config', 'user.email', 'test@example.invalid']);
      await writeFile(resolve(enclosing, 'code.txt'), 'synthetic enclosing content\n');
      await backupGit(enclosing, ['add', 'code.txt']);
      await backupGit(enclosing, ['commit', '-qm', 'enclosing code']);
      await backupGit(store, ['init', '-q', '-b', 'main']);
      await backupGit(store, ['config', 'user.name', 'Hot Sheet test']);
      await backupGit(store, ['config', 'user.email', 'test@example.invalid']);
      await writeFile(resolve(store, 'hotsheet-store.json'), '{}');
      await backupGit(store, ['add', 'hotsheet-store.json']);
      await backupGit(store, ['commit', '-qm', 'standalone ticket baseline']);
      await backupGit(parent, ['init', '--bare', remote]);
      const outerConfig = await readFile(resolve(enclosing, '.git/config'), 'utf8'),
        outerRefs = await backupGit(enclosing, ['for-each-ref']);
      await expect(
        connectGitTicketStoreRemote(store, remote, undefined, undefined, undefined, async (path) => {
          // The original owner moved after its origin was saved; the remaining store directory
          // is now inside the enclosing work tree. No actual user repository is involved.
          await rename(resolve(path, '.git'), savedGit);
        }),
      ).rejects.toThrow(/enclosing repository/i);
      expect(await readFile(resolve(enclosing, '.git/config'), 'utf8')).toBe(outerConfig);
      expect(await backupGit(enclosing, ['for-each-ref'])).toBe(outerRefs);
      expect(await backupGit(remote, ['for-each-ref'])).toBe('');
      expect(await readFile(resolve(savedGit, 'config'), 'utf8')).toContain('backupOrigin');
    } finally {
      await rm(parent, { recursive: true, force: true });
    }
  });
  it('adds origin and performs the first push with argument arrays', async () => {
    const store = await realpath(await mkdtemp(resolve(tmpdir(), 'hotsheet-remote-'))),
      calls: Array<[string, string[]]> = [],
      runner = async (command: string, args: string[]) => {
        calls.push([command, args]);
      };
    try {
      await writeFile(resolve(store, 'hotsheet-store.json'), '{}');
      await connectGitTicketStoreRemote(store, 'git@example.com:team/tickets.git', runner, async (_store, args) => {
        if (args.join(' ') === 'rev-parse --is-inside-work-tree --show-prefix') return 'true';
        throw new Error('No origin');
      });
      expect(calls).toEqual([
        ['git', ['-C', store, 'remote', 'add', 'origin', 'git@example.com:team/tickets.git']],
        ['git', ['-C', store, 'config', 'hotsheet.backupOrigin', 'git@example.com:team/tickets.git']],
        ['git', ['-C', store, 'push', '-u', 'origin', 'HEAD']],
      ]);
    } finally {
      await rm(store, { recursive: true, force: true });
    }
  });
  it('HS2-8SEWHJ saves the origin before readiness, replaces only an origin Hot Sheet saved, and refuses a user origin', async () => {
    const store = await realpath(await mkdtemp(resolve(tmpdir(), 'hotsheet-remote-'))),
      calls: string[][] = [];
    let origin: string | undefined = 'git@example.com:team/typo.git',
      saved: string | undefined = origin;
    const runner = async (_command: string, args: string[]) => {
        calls.push(args.slice(2));
        if (args[2] === 'remote') origin = args[5];
        if (args[2] === 'config') saved = args[4];
      },
      git = async (_store: string, args: string[]) => {
        if (args.join(' ') === 'rev-parse --is-inside-work-tree --show-prefix') return 'true';
        if (args[0] === 'remote') {
          if (!origin) throw new Error('No origin');
          return origin;
        }
        if (args[0] === 'config') {
          if (!saved) throw new Error('Unset');
          return saved;
        }
        throw new Error(`unexpected git ${args.join(' ')}`);
      };
    try {
      await writeFile(resolve(store, 'hotsheet-store.json'), '{}');
      // A readiness failure after saving keeps the corrected URL and says so.
      await expect(
        connectGitTicketStoreRemote(store, 'git@example.com:team/tickets.git', runner, git, undefined, async () => {
          throw new Error('Commit these ticket-store changes before backup or Hot Sheet 1 cleanup: notes.txt.');
        }),
      ).rejects.toThrow(
        'Saved git@example.com:team/tickets.git as the ticket repository’s origin. Commit these ticket-store changes',
      );
      expect(calls).toEqual([
        ['remote', 'set-url', 'origin', 'git@example.com:team/tickets.git'],
        ['config', 'hotsheet.backupOrigin', 'git@example.com:team/tickets.git'],
      ]);
      expect(origin).toBe('git@example.com:team/tickets.git');
      // An origin the user configured is never replaced.
      saved = undefined;
      calls.length = 0;
      await expect(connectGitTicketStoreRemote(store, 'git@example.com:team/other.git', runner, git)).rejects.toThrow(
        /already has an origin/,
      );
      expect(calls).toEqual([]);
      expect(origin).toBe('git@example.com:team/tickets.git');
    } finally {
      await rm(store, { recursive: true, force: true });
    }
  });
  it('keeps the saved origin and preserves unknown push diagnostics for a retry', async () => {
    const store = await realpath(await mkdtemp(resolve(tmpdir(), 'hotsheet-remote-'))),
      calls: Array<[string, string[]]> = [];
    let origin: string | undefined;
    const runner = async (command: string, args: string[]) => {
      calls.push([command, args]);
      if (args.includes('add')) origin = 'git@example.com:team/tickets.git';
      if (args.includes('push')) throw new Error('remote helper reported an unfamiliar failure');
    };
    try {
      await writeFile(resolve(store, 'hotsheet-store.json'), '{}');
      await expect(
        connectGitTicketStoreRemote(store, 'git@example.com:team/tickets.git', runner, async (_store, args) => {
          if (args.join(' ') === 'rev-parse --is-inside-work-tree --show-prefix') return 'true';
          if (!origin) throw new Error('No origin');
          return origin;
        }),
      ).rejects.toThrow(
        /^Saved git@example\.com:team\/tickets\.git as the ticket repository’s origin\. .*could not push.*Git details: remote helper reported an unfamiliar failure/i,
      );
      expect(calls.at(-1)).toEqual(['git', ['-C', store, 'push', '-u', 'origin', 'HEAD']]);
      expect(origin).toBe('git@example.com:team/tickets.git');
    } finally {
      await rm(store, { recursive: true, force: true });
    }
  });
  it('turns common remote failures into next steps without hiding Git stderr', () => {
    expect(describeGitRemoteFailure(new Error('error: remote origin already exists.'), 'add').message).toMatch(
      /already has an origin.*Git details: error: remote origin already exists/i,
    );
    expect(
      describeGitRemoteFailure(
        new Error('ERROR: Repository not found.\nfatal: Could not read from remote repository.'),
        'push',
      ).message,
    ).toMatch(/not found.*verify the clone URL.*Git details: ERROR: Repository not found/i);
    expect(
      describeGitRemoteFailure(new Error('git@github.com: Permission denied (publickey).'), 'push').message,
    ).toMatch(/authenticate.*SSH key.*Permission denied \(publickey\)/i);
    expect(
      describeGitRemoteFailure(new Error('fatal: unable to access: Could not resolve host: github.com'), 'push')
        .message,
    ).toMatch(/could not reach.*network.*Could not resolve host/i);
    expect(describeGitRemoteFailure(new Error('! [rejected] HEAD -> main (fetch first)'), 'push').message).toMatch(
      /already contains commits.*empty remote.*fetch first/i,
    );
  });
  it('rejects option-like and multiline remote values before running Git', async () => {
    const runner = vi.fn();
    await expect(
      connectGitTicketStoreRemote('/Users/synthetic/Projects/sample.hs2', '--upload-pack=bad', runner),
    ).rejects.toThrow(/valid Git remote URL/);
    await expect(
      connectGitTicketStoreRemote('/Users/synthetic/Projects/sample.hs2', 'good\nbad', runner),
    ).rejects.toThrow(/valid Git remote URL/);
    expect(runner).not.toHaveBeenCalled();
  });
  it('exposes remote connection only through the local bridge', async () => {
    const connect = vi.fn().mockResolvedValue(undefined),
      app = createDevApp(true, undefined, undefined, undefined, connect),
      request = {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: '{"store":"/tickets","remote":"git@example.com:team/tickets.git"}',
      };
    const response = await app.request('/__hotsheet/projects/setup-git-remote', request);
    expect(response.status).toBe(200);
    expect(connect).toHaveBeenCalledWith('/tickets', 'git@example.com:team/tickets.git');
    expect(
      (
        await createDevApp(false, undefined, undefined, undefined, connect).request(
          '/__hotsheet/projects/setup-git-remote',
          request,
        )
      ).status,
    ).toBe(404);
  });
  it('returns the complete actionable Git diagnostic through the local bridge', async () => {
    const message = 'The remote repository was not found. Git details: ERROR: Repository not found.',
      connect = vi.fn().mockRejectedValue(new Error(message)),
      app = createDevApp(true, undefined, undefined, undefined, connect),
      response = await app.request('/__hotsheet/projects/setup-git-remote', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: '{"store":"/tickets","remote":"git@example.com:missing.git"}',
      });
    expect(response.status).toBe(400);
    expect(await response.json()).toEqual({ error: message });
  });
});

describe('remote project checkouts (HS2-QMR41J, HS2-VFNCXG)', () => {
  it('serves the cross-device checkouts endpoint ungated by dev mode, so a remote client can load the list', async () => {
    const checkouts = [{ id: 'demo-checkout', root: '/work/demo', alias: 'demo', stores: ['/work/demo.hs2'] }];
    const list = vi.fn().mockResolvedValue(checkouts);
    // Unlike the local-filesystem endpoints (404 when !dev), this must work for a remote/production client.
    for (const dev of [true, false]) {
      const response = await createDevApp(
        dev,
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
        list,
      ).request('/__hotsheet/checkouts');
      expect(response.status).toBe(200);
      expect(await response.json()).toEqual(checkouts);
    }
    expect(list).toHaveBeenCalledTimes(2);
  });
  it('surfaces a listing failure as a 502 with a message rather than falling through to the SPA', async () => {
    const list = vi.fn().mockRejectedValue(new Error('server unreachable'));
    const response = await createDevApp(
      true,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      list,
    ).request('/__hotsheet/checkouts');
    expect(response.status).toBe(502);
    expect(await response.json()).toEqual({ error: 'server unreachable' });
  });
  it('queries the bootstrap server GET /checkouts through its running instance', async () => {
    const root = await mkdtemp(resolve(tmpdir(), 'hs2-picker-'));
    const ensure = vi.fn().mockResolvedValue({ pid: 1, url: 'http://127.0.0.1:9', secret: 'shh' });
    const request = vi.fn().mockResolvedValue([
      { id: 'x', root, alias: 'x', stores: [] },
      { id: 'gone', root: resolve(root, 'deleted'), alias: 'gone', stores: [] },
    ]);
    const resolveStore = vi.fn().mockResolvedValue('/home/server-bootstrap.hs2');
    try {
      const result = await listServerCheckouts(ensure as never, request as never, resolveStore as never);
      expect(ensure).toHaveBeenCalledWith('/home/server-bootstrap.hs2');
      expect(request).toHaveBeenCalledWith(
        { url: 'http://127.0.0.1:9', secret: 'shh', serverStore: '/home/server-bootstrap.hs2' },
        '/checkouts',
      );
      expect(result).toEqual([{ id: 'x', root, alias: 'x', stores: [] }]);
      await writeFile(resolve(root, 'deleted'), 'not a project directory');
      expect(await listServerCheckouts(ensure as never, request as never, resolveStore as never)).toEqual(result);
    } finally {
      await rm(root, { recursive: true, force: true });
    }
  });
});

describe('requireCompatibleServer', () => {
  const base = { revisionMismatch: false, sourceStale: false, canRestartServer: false };

  it('blocks newer-server and older-server protocol boundaries with explicit upgrade guidance', () => {
    expect(() => {
      requireCompatibleServer({ ...base, kind: 'client_too_old', detail: 'Client protocol 1–1 is older.' });
    }).toThrow(/update required.*cannot be opened.*requires a newer HS2 client/i);
    expect(() => {
      requireCompatibleServer({ ...base, kind: 'server_too_old', detail: 'Server protocol 0–0 is older.' });
    }).toThrow(/server update required.*cannot open/i);
  });

  it('allows intersecting ranges and legacy servers with unknown metadata', () => {
    expect(() => {
      requireCompatibleServer({ ...base, kind: 'compatible' });
    }).not.toThrow();
    expect(() => {
      requireCompatibleServer({ ...base, kind: 'unknown' });
    }).not.toThrow();
  });
});

describe('dev bridge server health probe (HS2-TANE0V)', () => {
  const instance = { pid: 42, url: 'http://127.0.0.1:8787', secret: 'private', started_at: '2026-09-10T01:00:00Z' };
  const setup = (answers: Array<'ok' | 'down' | 'bad'>) => {
    let clock = 1_000;
    const timeouts: number[] = [],
      timeoutSpy = vi.spyOn(AbortSignal, 'timeout').mockImplementation((ms: number) => {
        timeouts.push(ms);
        return new AbortController().signal;
      }),
      request = vi.fn(() => {
        const answer = answers.shift() ?? 'ok';
        if (answer === 'down') return Promise.reject(new Error('connection refused'));
        return Promise.resolve(Response.json({ status: answer === 'ok' ? 'ok' : 'starting' }));
      }),
      verified = new Map<string, { instance: typeof instance; at: number }>(),
      probe = createServerHealthProbe('/store', {
        request: request as unknown as typeof fetch,
        now: () => clock,
        verified,
      });
    return {
      probe,
      request,
      verified,
      timeouts,
      restore: () => {
        timeoutSpy.mockRestore();
      },
      advance: (ms: number) => {
        clock += ms;
      },
    };
  };

  it('is patient on the first probe of a call and short on retries', async () => {
    const { probe, timeouts, restore } = setup(['down', 'down']);
    await expect(probe(instance, 0)).resolves.toBe(false);
    await expect(probe(instance, 1)).resolves.toBe(false);
    expect(timeouts).toEqual([3_000, 750]);
    restore();
  });

  it('reuses a fresh verification of the same instance, then re-probes after expiry, replacement, or forget', async () => {
    const { probe, request, verified, advance, restore } = setup(['ok', 'ok', 'ok', 'down', 'ok']);
    await expect(probe(instance, 0)).resolves.toBe(true);
    expect(request).toHaveBeenCalledTimes(1);
    // A burst of project opens within the window does not re-request /health.
    advance(9_000);
    await expect(probe(instance, 0)).resolves.toBe(true);
    await expect(probe(instance, 0)).resolves.toBe(true);
    expect(request).toHaveBeenCalledTimes(1);
    // Expired: probe again and refresh the verification.
    advance(1_500);
    await expect(probe(instance, 0)).resolves.toBe(true);
    expect(request).toHaveBeenCalledTimes(2);
    // A replacement process (new pid/started_at) is never trusted from the old verification.
    const replacement = { ...instance, pid: 43, started_at: '2026-09-10T02:00:00Z' };
    await expect(probe(replacement, 0)).resolves.toBe(true);
    expect(request).toHaveBeenCalledTimes(3);
    // A failed forward forgets the verification, so a dead instance is re-probed and reported.
    forgetVerifiedServer('/store', verified);
    await expect(probe(replacement, 0)).resolves.toBe(false);
    expect(verified.has('/store')).toBe(false);
    await expect(probe(replacement, 0)).resolves.toBe(true);
    expect(request).toHaveBeenCalledTimes(5);
    restore();
  });

  it('never caches an unhealthy answer', async () => {
    const { probe, request, verified, restore } = setup(['bad', 'ok']);
    await expect(probe(instance, 0)).resolves.toBe(false);
    expect(verified.size).toBe(0);
    await expect(probe(instance, 1)).resolves.toBe(true);
    expect(request).toHaveBeenCalledTimes(2);
    restore();
  });
});

describe('machine server supervision', () => {
  const running = { pid: 42, url: 'http://127.0.0.1:8787', secret: 'private', started_at: '2026-09-10T01:00:00Z' };
  const replacement = { ...running, pid: 43, started_at: '2026-09-10T02:00:00Z' };

  /** A fake clock: each wait advances time by its backoff delay, so deadlines run instantly. */
  function clock() {
    let time = 0;
    return {
      now: () => time,
      wait: vi.fn(async (attempt = 0) => {
        time += serverWaitDelayMs(attempt);
      }),
    };
  }

  /** The distinct phases a supervision call reported, in order (HS2-BMZV1D). */
  function phases() {
    const seen: string[] = [];
    return {
      seen,
      report: (phase: string) => {
        if (seen.at(-1) !== phase) seen.push(phase);
      },
    };
  }

  it('reports the real start phases for the launch screen (HS2-BMZV1D)', async () => {
    // A healthy server: finding, then ready.
    const warm = phases();
    await superviseServer(
      {
        discover: vi.fn().mockResolvedValue(running),
        probe: vi.fn().mockResolvedValue(true),
        launch: vi.fn(),
        wait: vi.fn(),
      },
      { report: warm.report },
    );
    expect(warm.seen).toEqual(['finding', 'ready']);

    // A cold start: launched, registers, slow to answer /health, then healthy.
    const fake = clock(),
      cold = phases();
    let registered = false;
    await superviseServer(
      {
        discover: vi.fn(async () => (registered ? replacement : undefined)),
        probe: vi.fn(async () => fake.now() >= 2_000),
        launch: vi.fn(),
        starting: vi.fn(async () => {
          registered = fake.now() >= 500;
          return true;
        }),
        ...fake,
      },
      { report: cold.report },
    );
    expect(cold.seen).toEqual(['finding', 'starting', 'connecting', 'ready']);

    // Our launch lost the lock to another window's server that is still starting: joining.
    const other = clock(),
      joined = phases();
    await superviseServer(
      {
        discover: vi.fn(async () => (other.now() >= 1_000 ? replacement : undefined)),
        probe: vi.fn(async () => true),
        launch: vi.fn(),
        starting: vi.fn(async () => true),
        launchedExit: () => 'exit code 1',
        ...other,
      },
      { report: joined.report },
    );
    expect(joined.seen).toEqual(['finding', 'starting', 'joining', 'connecting', 'ready']);

    // A failed start ends in failed.
    const dead = clock(),
      failed = phases();
    await expect(
      superviseServer(
        {
          discover: vi.fn(async () => undefined),
          probe: vi.fn(),
          launch: vi.fn(),
          starting: vi.fn(async () => false),
          launchedExit: () => 'exit code 1',
          ...dead,
        },
        { report: failed.report },
      ),
    ).rejects.toThrow(/exited/);
    expect(failed.seen).toEqual(['finding', 'starting', 'failed']);

    // A registered server that is unhealthy at first is connecting, never starting.
    const slow = clock(),
      registeredOnly = phases();
    await superviseServer(
      {
        discover: vi.fn().mockResolvedValue(running),
        probe: vi.fn(async () => slow.now() >= 300),
        launch: vi.fn(),
        ...slow,
      },
      { report: registeredOnly.report },
    );
    expect(registeredOnly.seen).toEqual(['finding', 'connecting', 'ready']);
  });

  it('HS2-EVNG66 joins a lock holder that is slow to bind with one launch and one phase sequence', async () => {
    // Another start holds the store lock and registers only after 150 s; every launch from here
    // exits at once with "another server is already serving this store".
    let time = 0;
    const bindsAt = 150_000,
      tracker = new ServerStartStatus(),
      seen: string[] = [];
    // Every report the shared tracker receives, as distinct changes in order.
    const report = (phase: Parameters<typeof tracker.report>[0]) => {
      tracker.report(phase);
      if (seen.at(-1) !== phase) seen.push(phase);
    };
    let exited: string | undefined;
    const launch = vi.fn(async () => {
      exited = 'exit code 1';
    });
    const platform = {
      discover: vi.fn(async () => (time >= bindsAt ? replacement : undefined)),
      probe: vi.fn(async () => true),
      launch,
      starting: vi.fn(async () => time < bindsAt),
      launchedExit: () => exited,
      now: () => time,
      wait: vi.fn(async (attempt = 0) => {
        time += serverWaitDelayMs(attempt);
      }),
    };
    // Eight bridge requests arrive during the start, as in the reported launch.
    const inFlight = new Map<string, Promise<typeof replacement>>();
    const supervise = () => superviseServer(platform, { report, startDeadlineMs: 300_000 });
    const callers = Array.from({ length: 8 }, () => joinSupervision(inFlight, '/synthetic/store.hs2', supervise));
    for (const caller of callers) await expect(caller).resolves.toEqual(replacement);
    expect(launch).toHaveBeenCalledTimes(1);
    // The tracker saw the waiting phase once and held it, never alternating with `starting`.
    expect(seen).toEqual(['finding', 'starting', 'joining', 'connecting', 'ready']);
    expect(tracker.snapshot()).toEqual({ revision: 5, phase: 'ready' });
    expect(inFlight.size).toBe(0);
    // A settled run is forgotten: the next call supervises afresh.
    const discovered = platform.discover.mock.calls.length;
    await expect(joinSupervision(inFlight, '/synthetic/store.hs2', supervise)).resolves.toEqual(replacement);
    expect(platform.discover.mock.calls.length).toBe(discovered + 1);
    expect(launch).toHaveBeenCalledTimes(1);
    expect(inFlight.size).toBe(0);
  });

  it('HS2-EVNG66 shares a failed supervision with every joined caller, then retries afresh', async () => {
    const inFlight = new Map<string, Promise<string>>();
    let fail = true;
    const supervise = vi.fn(async () => {
      await Promise.resolve();
      if (fail) throw new Error('synthetic start failure');
      return 'ok';
    });
    const first = joinSupervision(inFlight, 'store', supervise),
      second = joinSupervision(inFlight, 'store', supervise),
      other = joinSupervision(inFlight, 'other-store', supervise);
    await expect(first).rejects.toThrow('synthetic start failure');
    await expect(second).rejects.toThrow('synthetic start failure');
    await expect(other).rejects.toThrow('synthetic start failure');
    // One run per store.
    expect(supervise).toHaveBeenCalledTimes(2);
    fail = false;
    await expect(joinSupervision(inFlight, 'store', supervise)).resolves.toBe('ok');
    expect(supervise).toHaveBeenCalledTimes(3);
    expect(inFlight.size).toBe(0);
  });

  it('reuses a healthy discovered server without launching another process', async () => {
    const launch = vi.fn(),
      probe = vi.fn().mockResolvedValue(true);
    await expect(
      superviseServer({ discover: vi.fn().mockResolvedValue(running), probe, launch, wait: vi.fn() }),
    ).resolves.toEqual(running);
    expect(probe).toHaveBeenCalledWith(running, 0);
    expect(launch).not.toHaveBeenCalled();
  });

  it('numbers probe attempts so only the first check of a supervision call is patient (HS2-TANE0V)', async () => {
    const probe = vi.fn().mockResolvedValueOnce(false).mockResolvedValueOnce(false).mockResolvedValueOnce(true);
    await expect(
      superviseServer({ discover: vi.fn().mockResolvedValue(running), probe, launch: vi.fn(), wait: vi.fn() }),
    ).resolves.toEqual(running);
    expect(probe.mock.calls.map((call) => call[1])).toEqual([0, 1, 2]);
  });

  it('restarts after a crash but refuses to duplicate a live unhealthy process', async () => {
    let launched = false;
    const discover = vi.fn().mockImplementation(() => (launched ? replacement : undefined)),
      launch = vi.fn().mockImplementation(() => {
        launched = true;
      });
    await expect(
      superviseServer({ discover, probe: vi.fn().mockResolvedValue(true), launch, wait: vi.fn() }),
    ).resolves.toEqual(replacement);
    expect(launch).toHaveBeenCalledOnce();

    const unsafeLaunch = vi.fn();
    await expect(
      superviseServer(
        {
          discover: vi.fn().mockResolvedValue(running),
          probe: vi.fn().mockResolvedValue(false),
          launch: unsafeLaunch,
          ...clock(),
        },
        { registeredDeadlineMs: 200 },
      ),
    ).rejects.toThrow(/registered but unhealthy.*preserved/i);
    expect(unsafeLaunch).not.toHaveBeenCalled();
  });

  it('waits past the old fixed probe budget for a slow launched server to register (HS2-JC8B2Z)', async () => {
    const fake = clock();
    let registerAt: number | undefined;
    const launch = vi.fn(async () => {
        registerAt = fake.now() + 30_000;
      }),
      // The lock is held from launch until registration: the server is starting.
      starting = vi.fn(async () => registerAt !== undefined && fake.now() < registerAt),
      discover = vi.fn(async () => (registerAt !== undefined && fake.now() >= registerAt ? replacement : undefined)),
      probe = vi.fn(async () => true);
    await expect(superviseServer({ discover, probe, launch, starting, ...fake })).resolves.toEqual(replacement);
    expect(launch).toHaveBeenCalledOnce();
    expect(fake.now()).toBeGreaterThanOrEqual(30_000);
    // Backoff keeps a 30 s start to about one check per second, not 300 checks.
    expect(fake.wait.mock.calls.length).toBeLessThan(45);
  });

  it('keeps probing a registered launched server that is slow to answer /health (HS2-JC8B2Z)', async () => {
    const fake = clock(),
      probe = vi.fn(async () => fake.now() >= 25_000);
    await expect(
      superviseServer({
        discover: vi.fn(async () => (fake.now() > 0 ? replacement : undefined)),
        probe,
        launch: vi.fn(),
        ...fake,
      }),
    ).resolves.toEqual(replacement);
    expect(fake.now()).toBeGreaterThanOrEqual(25_000);
  });

  it('ends the wait when the launched server exits and no other server is starting (HS2-JC8B2Z)', async () => {
    const fake = clock();
    await expect(
      superviseServer({
        discover: vi.fn(async () => undefined),
        probe: vi.fn(),
        launch: vi.fn(),
        starting: vi.fn(async () => false),
        launchedExit: () => (fake.now() >= 300 ? 'exit code 1' : undefined),
        ...fake,
      }),
    ).rejects.toThrow(/exited \(exit code 1\) before it registered, after \d+\.\d s.*server\.log/);
    expect(fake.now()).toBeLessThan(2_000);
  });

  it('keeps waiting when the launched server lost the lock to a server that is still starting (HS2-JC8B2Z)', async () => {
    const fake = clock();
    await expect(
      superviseServer({
        discover: vi.fn(async () => (fake.now() >= 15_000 ? replacement : undefined)),
        probe: vi.fn(async () => true),
        launch: vi.fn(),
        starting: vi.fn(async () => true),
        launchedExit: () => 'exit code 1',
        ...fake,
      }),
    ).resolves.toEqual(replacement);
  });

  it('names the phase and elapsed time when a launched server never becomes ready (HS2-JC8B2Z)', async () => {
    await expect(
      superviseServer(
        {
          discover: vi.fn(async () => undefined),
          probe: vi.fn(),
          launch: vi.fn(),
          starting: vi.fn(async () => true),
          ...clock(),
        },
        { startDeadlineMs: 5_000 },
      ),
    ).rejects.toThrow(/Timed out waiting for a healthy Hot Sheet server after \d+\.\d s \(starting/);
    await expect(
      superviseServer(
        {
          discover: vi.fn().mockResolvedValueOnce(undefined).mockResolvedValue(replacement),
          probe: vi.fn(async () => false),
          launch: vi.fn(),
          ...clock(),
        },
        { startDeadlineMs: 5_000 },
      ),
    ).rejects.toThrow(/after \d+\.\d s \(registered \(pid 43\) but not yet answering \/health\)/);
  });

  it('backs off from 100 ms to at most 1 s between readiness checks (HS2-JC8B2Z)', () => {
    expect([0, 1, 2, 5, 6, 20].map(serverWaitDelayMs)).toEqual([100, 150, 225, 759, 1_000, 1_000]);
  });

  it('waits for an accepted quiescent restart to relinquish discovery before supervising its replacement', async () => {
    const request = vi.fn(),
      supervise = vi.fn().mockResolvedValue(replacement),
      discover = vi.fn().mockResolvedValueOnce(running).mockResolvedValueOnce(undefined);
    await expect(safelyRestartServer(running, { request, discover, supervise, wait: vi.fn() }, 3)).resolves.toEqual(
      replacement,
    );
    expect(request).toHaveBeenCalledOnce();
    expect(supervise).toHaveBeenCalledOnce();
  });

  it('recovers only the expected unhealthy instance and escalates when it ignores graceful termination', async () => {
    let current: typeof running | typeof replacement | undefined = running;
    const signals: string[] = [],
      launch = vi.fn();
    const platform = {
      discover: vi.fn(async () => current),
      probe: vi.fn(async (instance) => instance === replacement),
      launch,
      wait: vi.fn(async () => undefined),
      terminate: vi.fn(async (_instance: typeof running, signal: 'SIGTERM' | 'SIGKILL') => {
        signals.push(signal);
        if (signal === 'SIGKILL') current = undefined;
      }),
    };
    platform.launch.mockImplementation(async () => {
      current = replacement;
    });
    await expect(
      recoverUnhealthyServer(
        { store: '/tickets', expected: { pid: running.pid, url: running.url, started_at: running.started_at } },
        platform,
        2,
        2,
      ),
    ).resolves.toEqual(replacement);
    expect(signals).toEqual(['SIGTERM', 'SIGKILL']);
    expect(launch).toHaveBeenCalledOnce();

    const protectedTerminate = vi.fn();
    await expect(
      recoverUnhealthyServer(
        { store: '/tickets', expected: { pid: running.pid, url: running.url, started_at: running.started_at } },
        {
          ...platform,
          discover: vi.fn().mockResolvedValue(replacement),
          probe: vi.fn().mockResolvedValue(true),
          terminate: protectedTerminate,
        },
        1,
        1,
      ),
    ).resolves.toEqual(replacement);
    expect(protectedTerminate).not.toHaveBeenCalled();
  });

  it('keeps unhealthy-server recovery behind the local bridge', async () => {
    const recover = vi.fn().mockResolvedValue(replacement),
      body = { store: '/tickets', expected: { pid: running.pid, url: running.url, started_at: running.started_at } },
      request = { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) };
    const response = await createDevApp(true, undefined, undefined, undefined, undefined, undefined, recover).request(
      '/__hotsheet/server/recover-unhealthy',
      request,
    );
    expect(response.status).toBe(200);
    expect(await response.json()).toEqual({ recovered: true });
    expect(recover).toHaveBeenCalledWith(body);
    expect(
      (
        await createDevApp(false, undefined, undefined, undefined, undefined, undefined, recover).request(
          '/__hotsheet/server/recover-unhealthy',
          request,
        )
      ).status,
    ).toBe(404);
  });

  it('recognizes a hosted store schema that requires the current server build', () => {
    const server = { generation: 'hs2', protocol: { min: 1, max: 1 }, store_schema: { min: 1, max: 2 } };
    expect(
      storeNeedsServerUpgrade(server, {
        generation: 'hs2',
        store_schema: { min: 1, max: 3, creates: 3 },
        selected_store_schema: 3,
      }),
    ).toBe(true);
    expect(
      storeNeedsServerUpgrade(server, {
        generation: 'hs2',
        store_schema: { min: 1, max: 3, creates: 3 },
        selected_store_schema: 2,
      }),
    ).toBe(false);
  });

  it('recognizes a running server whose revision differs from the locally selected binary', () => {
    const server = { generation: 'hs2', protocol: { min: 1, max: 1 }, build_revision: 'old' };
    expect(serverNeedsSelectedBuild(server, 'current')).toBe(true);
    expect(serverNeedsSelectedBuild(server, 'old')).toBe(false);
    expect(serverNeedsSelectedBuild(server, undefined)).toBe(false);
    expect(serverNeedsSelectedBuild(undefined, 'current')).toBe(true);
    expect(
      serverNeedsSelectedBuild(
        { ...server, build_revision: 'current', source_revision: 'changed', source_stale: true },
        'current',
      ),
    ).toBe(false);
  });
});

describe('serverLauncherLabel (HS2-GWFEAA)', () => {
  it('names the host kind that starts the machine server', () => {
    expect(serverLauncherLabel({})).toBe('dev-bridge');
    expect(serverLauncherLabel({ HOTSHEET_WEB_STABLE_DEV: '1' })).toBe('stable-dev');
    expect(serverLauncherLabel({ HOTSHEET_LOCAL_HOST_SNAPSHOT: '1', HOTSHEET_WEB_STABLE_DEV: '1' })).toBe(
      'local-host-snapshot',
    );
  });
});

describe('openServerLog (HS2-DSYPTN)', () => {
  it('appends server stderr under the machine home and rotates once past the size limit', async () => {
    const home = await mkdtemp(resolve(tmpdir(), 'hs2-server-log-')),
      path = resolve(home, 'logs', 'server.log');
    try {
      const first = openServerLog(home, 16);
      expect(typeof first).toBe('number');
      writeSync(first as number, 'slow API request exceeded its budget\n');
      closeSync(first as number);
      // Under the limit: the next launch keeps appending to the same file.
      const second = openServerLog(home, 1024);
      writeSync(second as number, 'second launch\n');
      closeSync(second as number);
      expect(await readFile(path, 'utf8')).toBe('slow API request exceeded its budget\nsecond launch\n');
      expect((await stat(path)).mode & 0o777).toBe(privateMode(0o600));
      // Over the limit: the old content moves aside and a fresh log starts.
      const third = openServerLog(home, 16);
      closeSync(third as number);
      expect(await readFile(`${path}.old`, 'utf8')).toContain('second launch');
      expect(await readFile(path, 'utf8')).toBe('');
    } finally {
      await rm(home, { recursive: true, force: true });
    }
  });

  it('discards stderr instead of failing the launch when the home cannot hold a log', async () => {
    const home = await mkdtemp(resolve(tmpdir(), 'hs2-server-log-')),
      blocker = resolve(home, 'not-a-directory');
    try {
      await writeFile(blocker, '');
      expect(openServerLog(blocker)).toBe('ignore');
    } finally {
      await rm(home, { recursive: true, force: true });
    }
  });
});

describe('reconcileSelectedServerBuild (HS2-46BKH7)', () => {
  const restartable = { lifecycle_restart: true, lifecycle_quiescence: true },
    running = { pid: 11, url: 'http://127.0.0.1:1', secret: 's', started_at: '2026-10-15T00:00:00Z' },
    replacement = { pid: 12, url: 'http://127.0.0.1:2', secret: 's', started_at: '2026-10-15T00:01:00Z' },
    server = (build_revision: string, capabilities = restartable) => ({
      generation: 'hs2',
      protocol: { min: 1, max: 1 },
      build_revision,
      capabilities,
    });
  const platform = (overrides: Partial<Parameters<typeof reconcileSelectedServerBuild>[3]> = {}) => ({
    restart: vi.fn().mockResolvedValue(replacement),
    refresh: vi.fn().mockResolvedValue(server('selected')),
    attempts: new Map(),
    now: () => 1_000,
    ...overrides,
  });

  it('leaves a matching or unpinned server alone', async () => {
    const matched = platform();
    await expect(
      reconcileSelectedServerBuild('/store', { instance: running, metadata: server('selected') }, 'selected', matched),
    ).resolves.toMatchObject({ outcome: 'matched', instance: running });
    await expect(
      reconcileSelectedServerBuild('/store', { instance: running, metadata: server('other') }, undefined, matched),
    ).resolves.toMatchObject({ outcome: 'matched' });
    expect(matched.restart).not.toHaveBeenCalled();
  });

  it('restarts an idle mismatched server and re-reads the replacement', async () => {
    const idle = platform();
    await expect(
      reconcileSelectedServerBuild('/store', { instance: running, metadata: server('other') }, 'selected', idle),
    ).resolves.toMatchObject({ outcome: 'restarted', instance: replacement, metadata: server('selected') });
    expect(idle.restart).toHaveBeenCalledWith(running);
    expect(idle.refresh).toHaveBeenCalledWith(replacement);
    expect(idle.attempts.size).toBe(0);
  });

  it('defers with a notice instead of failing when the busy server refuses the restart', async () => {
    const busy = platform({ restart: vi.fn().mockRejectedValue(new Error('server is not quiescent')) });
    const result = await reconcileSelectedServerBuild(
      '/store',
      { instance: running, metadata: server('other') },
      'selected',
      busy,
    );
    expect(result).toMatchObject({ outcome: 'deferred', reason: 'busy', instance: running });
    expect(result.outcome === 'deferred' && result.notice).toMatch(/busy with active work/);
    expect(result.outcome === 'deferred' && result.notice).not.toMatch(/server:rebuild/);
  });

  it('does not re-request a refused restart on every open until the cooldown passes or the server changes', async () => {
    let clock = 1_000;
    const busy = platform({
      restart: vi.fn().mockRejectedValue(new Error('busy')),
      now: () => clock,
      retryAfterMs: 30_000,
    });
    const open = (instance = running) =>
      reconcileSelectedServerBuild('/store', { instance, metadata: server('other') }, 'selected', busy);
    await expect(open()).resolves.toMatchObject({ reason: 'busy' });
    await expect(open()).resolves.toMatchObject({ reason: 'recently_attempted' });
    expect(busy.restart).toHaveBeenCalledTimes(1);
    clock += 30_000;
    await expect(open()).resolves.toMatchObject({ reason: 'busy' });
    expect(busy.restart).toHaveBeenCalledTimes(2);
    await expect(open(replacement)).resolves.toMatchObject({ reason: 'busy' });
    expect(busy.restart).toHaveBeenCalledTimes(3);
    await expect(
      reconcileSelectedServerBuild('/other-store', { instance: running, metadata: server('other') }, 'selected', busy),
    ).resolves.toMatchObject({ reason: 'busy' });
  });

  it('defers when the server cannot restart safely or still mismatches after restarting', async () => {
    const unsupported = platform();
    await expect(
      reconcileSelectedServerBuild(
        '/store',
        { instance: running, metadata: server('other', { lifecycle_restart: false, lifecycle_quiescence: true }) },
        'selected',
        unsupported,
      ),
    ).resolves.toMatchObject({ outcome: 'deferred', reason: 'unsupported' });
    expect(unsupported.restart).not.toHaveBeenCalled();
    const stubborn = platform({ refresh: vi.fn().mockResolvedValue(server('other')) });
    await expect(
      reconcileSelectedServerBuild('/store', { instance: running, metadata: server('other') }, 'selected', stubborn),
    ).resolves.toMatchObject({ outcome: 'deferred', reason: 'still_mismatched', instance: replacement });
    // The replacement is remembered, so the next open does not restart the server yet again.
    await expect(
      reconcileSelectedServerBuild(
        '/store',
        { instance: replacement, metadata: server('other') },
        'selected',
        stubborn,
      ),
    ).resolves.toMatchObject({ outcome: 'deferred', reason: 'recently_attempted' });
    expect(stubborn.restart).toHaveBeenCalledTimes(1);
  });
});

describe('pinned server ownership (HS2-9AWEX5)', () => {
  const restartable = { lifecycle_restart: true, lifecycle_quiescence: true },
    running = { pid: 21, url: 'http://127.0.0.1:1', secret: 's', started_at: '2026-10-15T00:00:00Z' },
    replacement = { pid: 22, url: 'http://127.0.0.1:2', secret: 's', started_at: '2026-10-15T00:01:00Z' },
    server = (build_revision: string, launcher?: string | null) => ({
      generation: 'hs2',
      protocol: { min: 1, max: 1 },
      build_revision,
      capabilities: restartable,
      ...(launcher === undefined ? {} : { launcher }),
    });
  const platform = (overrides: Partial<Parameters<typeof reconcileSelectedServerBuild>[3]> = {}) => ({
    restart: vi.fn().mockResolvedValue(replacement),
    refresh: vi.fn().mockResolvedValue(server('selected', PINNED_SERVER_LAUNCHER)),
    attempts: new Map(),
    now: () => 1_000,
    pinnedHostLive: () => true,
    ...overrides,
  });
  const hosts = ['dev-bridge', 'stable-dev', 'cli', PINNED_SERVER_LAUNCHER];

  it('protects only a pinned server, and only from hosts that are not pinned', () => {
    // Transition matrix: host launcher x server launcher (including older servers without one).
    for (const host of hosts)
      for (const serverLauncher of [undefined, null, 'dev-bridge', 'stable-dev', 'cli', 'unspecified']) {
        for (const pinnedHostRunning of [true, false])
          expect(mayReplaceServer(host, serverLauncher, pinnedHostRunning)).toBe(true);
        expect(serverNeedsOwnership(host, server('x', serverLauncher))).toBe(
          host === PINNED_SERVER_LAUNCHER && typeof serverLauncher === 'string',
        );
      }
    for (const host of hosts) {
      expect(mayReplaceServer(host, PINNED_SERVER_LAUNCHER, true)).toBe(host === PINNED_SERVER_LAUNCHER);
      // HS2-FDTZX3: a pinned server whose host is gone is replaceable like any other.
      expect(mayReplaceServer(host, PINNED_SERVER_LAUNCHER, false)).toBe(true);
      expect(serverNeedsOwnership(host, server('x', PINNED_SERVER_LAUNCHER))).toBe(false);
    }
    expect(serverNeedsOwnership(PINNED_SERVER_LAUNCHER, undefined)).toBe(false);
  });

  it('names the owner and the deliberate relaunch when a dev host would need to replace it', () => {
    const error = new ServerOwnedByPinnedHostError(server('source-sha256:abc', PINNED_SERVER_LAUNCHER));
    expect(error.message).toMatch(/pinned production host/);
    expect(error.message).toContain('local-host-snapshot');
    expect(error.message).toContain('source-sha256:abc');
    expect(error.message).toContain('npm run prod:rebuild');
    expect(error.message).not.toMatch(/server:rebuild /);
    expect(new ServerOwnedByPinnedHostError(undefined).message).toContain('build unknown');
  });

  it('never restarts a pinned server from a dev host, even with a mismatched selected build', async () => {
    for (const host of ['dev-bridge', 'stable-dev']) {
      const dev = platform({ hostLauncher: host });
      const result = await reconcileSelectedServerBuild(
        '/store',
        { instance: running, metadata: server('pinned', PINNED_SERVER_LAUNCHER) },
        'selected',
        dev,
      );
      expect(result).toMatchObject({ outcome: 'deferred', reason: 'owned_by_pinned_host', instance: running });
      expect(result.outcome === 'deferred' && result.notice).toMatch(/pinned production host/);
      expect(dev.restart).not.toHaveBeenCalled();
      // Without a selected build (the usual dev host) there is nothing to reconcile at all.
      await expect(
        reconcileSelectedServerBuild(
          '/store',
          { instance: running, metadata: server('pinned', PINNED_SERVER_LAUNCHER) },
          undefined,
          dev,
        ),
      ).resolves.toMatchObject({ outcome: 'matched' });
    }
  });

  it('restarts a pinned server from a dev host once its pinned host is gone (HS2-FDTZX3)', async () => {
    const dev = platform({ hostLauncher: 'dev-bridge', pinnedHostLive: () => false });
    const result = await reconcileSelectedServerBuild(
      '/store',
      { instance: running, metadata: server('pinned', PINNED_SERVER_LAUNCHER) },
      'selected',
      dev,
    );
    expect(dev.restart).toHaveBeenCalledWith(running);
    expect(result.outcome).not.toBe('deferred');
  });

  it('keeps reconciling between two pinned hosts as before', async () => {
    const pinned = platform({ hostLauncher: PINNED_SERVER_LAUNCHER });
    await expect(
      reconcileSelectedServerBuild(
        '/store',
        { instance: running, metadata: server('other', PINNED_SERVER_LAUNCHER) },
        'selected',
        pinned,
      ),
    ).resolves.toMatchObject({ outcome: 'restarted', instance: replacement });
    expect(pinned.restart).toHaveBeenCalledWith(running);
  });

  it('takes ownership of a same-build server a dev host launched, silently when deferred', async () => {
    const adopt = platform({ hostLauncher: PINNED_SERVER_LAUNCHER });
    await expect(
      reconcileSelectedServerBuild(
        '/store',
        { instance: running, metadata: server('selected', 'dev-bridge') },
        'selected',
        adopt,
      ),
    ).resolves.toMatchObject({ outcome: 'restarted', instance: replacement });
    // A pinned server with the selected build is already owned: nothing to do.
    await expect(
      reconcileSelectedServerBuild(
        '/store',
        { instance: replacement, metadata: server('selected', PINNED_SERVER_LAUNCHER) },
        'selected',
        adopt,
      ),
    ).resolves.toMatchObject({ outcome: 'matched' });
    expect(adopt.restart).toHaveBeenCalledTimes(1);

    // Busy: the project opens through the same-build server with no banner, and the cooldown holds.
    const busy = platform({
      hostLauncher: PINNED_SERVER_LAUNCHER,
      restart: vi.fn().mockRejectedValue(new Error('busy')),
    });
    const open = () =>
      reconcileSelectedServerBuild(
        '/store',
        { instance: running, metadata: server('selected', 'stable-dev') },
        'selected',
        busy,
      );
    const deferred = await open();
    expect(deferred).toMatchObject({ outcome: 'deferred', reason: 'busy' });
    expect(deferred.outcome === 'deferred' && deferred.notice).toBeFalsy();
    await expect(open()).resolves.toMatchObject({ reason: 'recently_attempted' });
    expect(busy.restart).toHaveBeenCalledTimes(1);

    // An older server that reports no launcher is never restarted just for ownership.
    const legacy = platform({ hostLauncher: PINNED_SERVER_LAUNCHER });
    await expect(
      reconcileSelectedServerBuild('/store', { instance: running, metadata: server('selected') }, 'selected', legacy),
    ).resolves.toMatchObject({ outcome: 'matched' });
    expect(legacy.restart).not.toHaveBeenCalled();
  });

  it('remembers a relaunch race a dev host won and stays silent when the build matches', async () => {
    const raced = platform({
      hostLauncher: PINNED_SERVER_LAUNCHER,
      refresh: vi.fn().mockResolvedValue(server('selected', 'dev-bridge')),
    });
    const result = await reconcileSelectedServerBuild(
      '/store',
      { instance: running, metadata: server('selected', 'dev-bridge') },
      'selected',
      raced,
    );
    expect(result).toMatchObject({ outcome: 'deferred', reason: 'still_mismatched', instance: replacement });
    expect(result.outcome === 'deferred' && result.notice).toBeFalsy();
    await expect(
      reconcileSelectedServerBuild(
        '/store',
        { instance: replacement, metadata: server('selected', 'dev-bridge') },
        'selected',
        raced,
      ),
    ).resolves.toMatchObject({ reason: 'recently_attempted' });
    expect(raced.restart).toHaveBeenCalledTimes(1);
  });
});
