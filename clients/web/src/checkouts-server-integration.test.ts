import { mkdir, mkdtemp, readdir, readFile, realpath, rename, rm, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { afterAll, beforeAll, describe, expect, it } from 'vitest';

import { syncAiOpenCodeProgram } from '../tests/fixtures/sync-ai-opencode';
import { realTicketServer } from '../tests/real-ticket-server';
import type { Checkout, ProviderConnection, RepositoryFile, RepositoryPage, SourceDetach } from './api';
import { execFileAsync } from './child-process';
import { createDevApp } from './dev-server';
import { parseGitSetup } from './local-bridge-client';
import { createLocalGitTicketStore, listServerCheckouts, openLocalProject, toolBinary } from './project-bridge';
import { parseRegisteredProjects, REGISTERED_PROJECTS_PATH } from './registered-projects-model';
import { parseProviderAccount } from './server-response-parsers';
import { defined } from './test-defined';

/**
 * Opt-in real-server integration coverage for the cross-device remote project picker
 * (GET /__hotsheet/checkouts), split from HS2-QMR41J / HS2-MTS80S.
 *
 * HS2-VFNCXG shipped the picker with only a *mocked* client E2E, so the bridge endpoint
 * was never actually wired to a running server and the feature failed against a real
 * server until HS2-QMR41J. Per CLAUDE.md ("Mock the exact transport contract" /
 * "for each newly composed real API surface, run at least one integration or opt-in
 * local-browser flow against the actual server"), this drives the whole boundary with
 * zero transport mocking: a real hotsheet-server is booted through the production
 * onboarding path, a checkout is registered, and the list is read back both through the
 * `listServerCheckouts` bridge helper and through the real Hono `/__hotsheet/checkouts`
 * route that a remote client actually hits.
 *
 * It is opt-in (spawns the real `target/debug/hotsheet-server` + `hotsheet-cli` binaries,
 * binds a loopback port, and writes to an isolated `HOTSHEET_HOME`), so it is skipped in
 * the fast unit tier. Run it with the built binaries present:
 *   HOTSHEET_LIVE_SERVER=1 npx vitest run src/checkouts-server-integration.test.ts
 */
const live = process.env.HOTSHEET_LIVE_SERVER === '1';

/** Resolve once a local process has exited; a stuck server is left to the OS after 15 s. */
async function waitForExit(pid: number): Promise<void> {
  const deadline = Date.now() + 15_000;
  while (Date.now() < deadline) {
    try {
      process.kill(pid, 0);
    } catch {
      return;
    }
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
}

/**
 * Take an open project's folder away from the live server at once (HS2-WH4CTZ). The server's
 * coalesced worklist refresh may still write `.hotsheet2/worklist.md` into a folder that
 * exists, so a recursive `rm` racing it could empty `.hotsheet2` and then fail its `rmdir`
 * with ENOTEMPTY. A rename leaves the registered path missing in one step; the moved copy
 * is removed with the workspace after the server has exited.
 */
async function removeOpenProjectFolder(root: string): Promise<void> {
  await rename(root, `${root}.removed`);
}

it('HS2-5E5AG9 refuses to open a tracked file still listed as deleted', async () => {
  const name = 'removed.txt';
  const server = await realTicketServer({
    features: 'defaults',
    seed: async ({ root, env }) => {
      const fixtureEnv = { ...env, GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: join(root, 'unused.gitconfig') };
      const git = (...args: string[]) => execFileAsync('git', args, { cwd: root, env: fixtureEnv });
      const file = join(root, name);
      await git('init', '-q', '--template=');
      await writeFile(file, 'Synthetic tracked file.\n');
      await git('add', '--', name);
      await git('-c', 'commit.gpgsign=false', 'commit', '-qm', 'Synthetic tracked baseline');
      await rm(file);
    },
  });
  try {
    const route = `/checkouts/${encodeURIComponent(server.checkoutId)}/repository/files`;
    const list = () => server.request<RepositoryPage<RepositoryFile>>(`${route}?view=unstaged`);
    const before = await list();
    expect(before.items).toContainEqual(expect.objectContaining({ path: name, unstaged: 'deleted' }));

    const response = await fetch(`${server.url}${route}/action`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', 'X-Hotsheet-Secret': server.secret },
      body: JSON.stringify({ path: name, action: 'open' }),
    });
    expect(response.status).toBe(400);
    expect(await response.json()).toEqual({ error: 'the selected file no longer exists' });
    expect(await list()).toEqual(before);
  } finally {
    await server.stop();
  }
});

// The fixture uses an unprivileged POSIX symlink. Windows symlink creation may require a privilege.
it.skipIf(process.platform === 'win32')(
  'HS2-2QBMKV refuses a listed repository symlink outside the checkout',
  async () => {
    const name = 'linked.txt';
    const sentinel = 'Synthetic owned sentinel.\n';
    const server = await realTicketServer({
      features: 'defaults',
      seed: async ({ root, env }) => {
        const fixtureEnv = { ...env, GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: join(root, 'unused.gitconfig') };
        const git = (...args: string[]) => execFileAsync('git', args, { cwd: root, env: fixtureEnv });
        await git('init', '-q', '--template=');
        await writeFile(join(root, '..', 'sentinel.txt'), sentinel);
        await symlink('../sentinel.txt', join(root, name));
        await git('add', '--', name);
      },
    });
    try {
      const route = `/checkouts/${encodeURIComponent(server.checkoutId)}/repository/files`;
      const list = () => server.request<RepositoryPage<RepositoryFile>>(`${route}?view=staged`);
      const before = await list();
      expect(before.items).toContainEqual(expect.objectContaining({ path: name, staged: 'added' }));

      const response = await fetch(`${server.url}${route}/action`, {
        method: 'POST',
        headers: { 'content-type': 'application/json', 'X-Hotsheet-Secret': server.secret },
        body: JSON.stringify({ path: name, action: 'open' }),
      });
      expect(response.status).toBe(400);
      expect(await response.json()).toEqual({ error: 'the repository path is not safe to open' });
      expect(await list()).toEqual(before);
      expect(await readFile(join(server.root, '..', 'sentinel.txt'), 'utf8')).toBe(sentinel);
    } finally {
      await server.stop();
    }
  },
);

it('HS2-E9R6SS pages unmerged repository files only in the conflicted view', async () => {
  const conflicts = ['alpha-conflict.txt', 'beta-conflict.txt'];
  const staged = 'ordinary-staged.txt';
  const unstaged = 'ordinary-unstaged.txt';
  const server = await realTicketServer({
    features: 'defaults',
    seed: async ({ root, env }) => {
      const fixtureEnv = { ...env, GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: join(root, 'unused.gitconfig') };
      const git = (...args: string[]) =>
        execFileAsync('git', ['-c', 'commit.gpgsign=false', ...args], { cwd: root, env: fixtureEnv });
      const writeConflicts = (text: string) => Promise.all(conflicts.map((name) => writeFile(join(root, name), text)));
      await git('init', '-q', '--initial-branch=main', '--template=');
      await writeConflicts('Synthetic original.\n');
      await writeFile(join(root, unstaged), 'Synthetic unchanged baseline.\n');
      await git('add', '--', ...conflicts, unstaged);
      await git('commit', '-qm', 'Synthetic baseline');

      await git('checkout', '-qb', 'side');
      await writeConflicts('Synthetic side branch.\n');
      await git('commit', '-qam', 'Synthetic side change');
      await git('checkout', '-q', 'main');
      await writeConflicts('Synthetic main branch.\n');
      await git('commit', '-qam', 'Synthetic main change');
      await expect(git('merge', '--no-edit', 'side')).rejects.toHaveProperty('code', 1);

      await writeFile(join(root, staged), 'Synthetic staged addition.\n');
      await git('add', '--', staged);
      await writeFile(join(root, unstaged), 'Synthetic unstaged edit.\n');
    },
  });
  try {
    const route = `/checkouts/${encodeURIComponent(server.checkoutId)}/repository/files`;
    const first = await server.request<RepositoryPage<RepositoryFile>>(`${route}?view=conflicted&limit=1`);
    expect(first.items).toHaveLength(1);
    expect(first.next_cursor).toBe(1);
    const second = await server.request<RepositoryPage<RepositoryFile>>(
      `${route}?view=conflicted&limit=1&cursor=${first.next_cursor}`,
    );
    expect(second.items).toHaveLength(1);
    expect(second.next_cursor).toBeNull();
    expect([...first.items, ...second.items].sort((a, b) => a.path.localeCompare(b.path))).toEqual(
      conflicts.map((path) => ({ path, staged: 'unmerged', unstaged: 'unmerged', untracked: false, conflicted: true })),
    );

    const stagedPage = await server.request<RepositoryPage<RepositoryFile>>(`${route}?view=staged`);
    expect(stagedPage).toEqual({
      items: [{ path: staged, staged: 'added', untracked: false, conflicted: false }],
      next_cursor: null,
    });
    const unstagedPage = await server.request<RepositoryPage<RepositoryFile>>(`${route}?view=unstaged`);
    expect(unstagedPage).toEqual({
      items: [{ path: unstaged, unstaged: 'modified', untracked: false, conflicted: false }],
      next_cursor: null,
    });
  } finally {
    await server.stop();
  }
});

// HS2-H438BK: on a busy host the conflict pass below finished up to about 3 s after its kick,
// past Vitest's 1 s `expect.poll` default. The binaries project raises that bound.
it('HS2-H438BK polls a live state past the 1 s expect.poll default', async () => {
  const ready = Date.now() + 1500;
  await expect.poll(() => Date.now() >= ready).toBe(true);
});

// The synthetic adapter is an executable Node script with a POSIX shebang.
it.skipIf(process.platform === 'win32')(
  'HS2-WH9GD9 a real sync conflict prompts its existing primary session only once',
  async () => {
    const primary = 'fixture-sync-older';
    const backup = 'fixture-sync-younger';
    const storeFile = 'shared.txt';
    const fixture = await realTicketServer({
      autoCommit: true,
      canonicalRoot: true,
      features: 'defaults',
      env: {
        GIT_CONFIG_NOSYSTEM: '1',
        GIT_CONFIG_GLOBAL: '/dev/null',
        HOTSHEET_SYNC_AI_ALLOWED_TOOLS: `${primary},${backup}`,
      },
      seed: async ({ root, store, cli, env }) => {
        const git = (cwd: string, ...args: string[]) => execFileAsync('git', args, { cwd, env });
        await git(root, 'init', '-q', '--template=');
        await git(root, 'commit', '-qm', 'Synthetic project', '--allow-empty');
        const remote = join(root, '..', 'remote.git');
        await git(root, 'init', '-q', '--bare', '--template=', remote);
        await git(store, 'branch', '-M', 'main');
        await git(remote, 'symbolic-ref', 'HEAD', 'refs/heads/main');
        await git(store, 'remote', 'add', 'origin', remote);
        await writeFile(join(store, storeFile), 'Synthetic baseline.\n');
        await git(store, 'add', '--', storeFile);
        await git(store, 'commit', '-qm', 'Synthetic baseline');
        await git(store, 'push', '-qu', 'origin', 'main');

        for (const [setting, value] of [
          ['ticket_store_sync.ask_ai', 'session'],
          ['ai.defaults.tool', JSON.stringify([primary])],
        ]) {
          await execFileAsync(
            cli,
            ['-C', store, 'settings', 'set', defined(setting), defined(value), '--scope', 'shared'],
            {
              cwd: root,
              env,
            },
          );
        }

        const home = env.HOTSHEET_HOME;
        if (!home) throw new Error('Missing private fixture home');
        const records = join(root, '..', 'adapter');
        const launcher = join(records, 'fixture-opencode');
        await mkdir(records);
        await writeFile(launcher, syncAiOpenCodeProgram, {
          mode: 0o700,
        });
        for (const [id, role] of [
          [primary, 'older'],
          [backup, 'younger'],
        ]) {
          const plugin = join(home, 'plugins', defined(id));
          await mkdir(plugin, { recursive: true });
          await writeFile(join(plugin, 'instructions.md'), 'Synthetic sync fixture\n');
          await writeFile(
            join(plugin, 'manifest.toml'),
            `id = "${id}"
display_name = "${id}"
product_name = "Synthetic sync fixture"
tier = "cli-agent"
[instructions]
target = "AGENTS.md"
section = "instructions.md"
[mcp]
target = ".mcp.json"
format = "claude-json"
server_name = "hotsheet"
command = "hotsheet-mcp"
args = ["--path", "{{store}}"]
[launch]
program = ${JSON.stringify(launcher)}
args = ${JSON.stringify([role, records])}
[session_push]
mechanism = "opencode-http"
port_args = ["--port", "{port}"]
password_env = "OPENCODE_SERVER_PASSWORD"
[drive]
transport = "spawn"
program = ${JSON.stringify(launcher)}
args = ${JSON.stringify(['unexpected', records])}
content = "arg"
interrupt = false
`,
          );
        }
      },
    });
    try {
      const records = join(fixture.root, '..', 'adapter');
      const readOptional = async (path: string) => {
        try {
          return await readFile(path, 'utf8');
        } catch (error) {
          if ((error as NodeJS.ErrnoException).code === 'ENOENT') return '';
          throw error;
        }
      };
      type Health = {
        outcome?: string;
        attempt_started_at?: string;
        last_attempt_at?: string;
        conflict_heads?: [string, string];
      };
      type Repair = { mode?: string; outcome?: string; session?: string; state?: string; ticket?: string };
      const readJson = async <T>(path: string): Promise<T | undefined> => {
        const value = await readOptional(path);
        return value ? (JSON.parse(value) as T) : undefined;
      };
      const health = () => readJson<Health>(join(fixture.store, '.git', 'hotsheet-sync-health.json'));
      const repair = () => readJson<Repair>(join(fixture.store, '.git', 'hotsheet-sync-ai.json'));
      // HS2-H438BK: a kick that arrives while a pass runs is queued for the next pass, so the outcome
      // a kick produced is the one recorded by a pass that started after it. The record's
      // `attempt_started_at` is later than `last_attempt_at` while a pass runs, so this also waits
      // until no pass is running before the test changes the store's Git state by hand.
      const kick = async () => {
        const kickedAt = Date.now();
        await fixture.request('/sync/kick', 'POST', { store: fixture.store });
        return async () => {
          const value = await health();
          const started = Date.parse(value?.attempt_started_at ?? '');
          const finished = Date.parse(value?.last_attempt_at ?? '');
          return started >= kickedAt && finished >= started ? value?.outcome : undefined;
        };
      };
      const terminalIds = async () =>
        (await fixture.request<{ id: string }[]>('/terminals')).map(({ id }) => id).sort();
      const git = async (cwd: string, ...args: string[]) =>
        (await execFileAsync('git', args, { cwd, env: fixture.env })).stdout.trim();

      for (const [id, tool, role] of [
        ['synthetic-older', primary, 'older'],
        ['synthetic-younger', backup, 'younger'],
      ]) {
        await fixture.request('/terminals', 'POST', { id, connect: tool, cwd: fixture.root, launch_within_ms: 5000 });
        await expect.poll(() => readOptional(join(records, `${role}.ready`))).toBe('ready');
      }
      const started = await terminalIds();
      expect(started).toEqual(['synthetic-older', 'synthetic-younger']);
      expect(await repair()).toBeUndefined();
      expect(await readOptional(join(records, 'older.jsonl'))).toBe('');
      expect(await readOptional(join(records, 'younger.jsonl'))).toBe('');

      await expect.poll(await kick()).toMatch(/^(synced|up_to_date)$/u);
      const healthy = await health();
      const remote = join(fixture.root, '..', 'remote.git');
      const peer = join(fixture.root, '..', 'peer');
      await git(fixture.root, 'clone', '-q', remote, peer);
      expect(await git(peer, 'rev-parse', 'HEAD')).toBe(await git(fixture.store, 'rev-parse', 'HEAD'));
      await writeFile(join(peer, storeFile), 'Synthetic peer edit.\n');
      await git(peer, 'commit', '-qam', 'Synthetic peer edit');
      const upstream = await git(peer, 'rev-parse', 'HEAD');
      await git(peer, 'push', '-q', 'origin', 'main');
      await writeFile(join(fixture.store, storeFile), 'Synthetic local edit.\n');
      await git(fixture.store, 'commit', '-qam', 'Synthetic local edit');

      await expect.poll(await kick()).toBe('conflict');
      await expect.poll(repair).toMatchObject({
        mode: 'session',
        outcome: 'session_asked',
        state: 'conflict',
        session: 'synthetic-older',
      });
      const conflict = await health();
      expect(conflict?.last_attempt_at).toBeTruthy();
      expect(conflict?.last_attempt_at).not.toBe(healthy?.last_attempt_at);
      expect(conflict?.conflict_heads?.[1]).toBe(upstream);
      const ask = await repair();
      expect(ask?.ticket).toBeTruthy();

      // The next pass cannot start until the preceding pass finishes its synchronous adapter check.
      for (let retry = 0; retry < 2; retry += 1) {
        await expect.poll(await kick()).toBe('conflict');
        expect((await health())?.conflict_heads?.[1]).toBe(upstream);
      }
      expect(await repair()).toEqual(ask);
      const adapterLog = (await readOptional(join(records, 'older.jsonl')))
        .trim()
        .split('\n')
        .map((line) => JSON.parse(line) as object);
      expect(adapterLog).toEqual([
        { method: 'GET', route: '/session', authenticated: true, projectMatches: true, body: '' },
        {
          method: 'POST',
          route: '/session/synthetic-older/prompt_async',
          authenticated: true,
          projectMatches: true,
          body: { parts: [{ type: 'text', text: expect.stringContaining(`Ticket: ${ask?.ticket}`) }] },
        },
      ]);
      expect(await readOptional(join(records, 'younger.jsonl'))).toBe('');
      expect(await readOptional(join(records, 'launches'))).toBe('older\nyounger\n');
      await expect(readFile(join(records, 'unexpected'))).rejects.toHaveProperty('code', 'ENOENT');
      expect(await terminalIds()).toEqual(started);
    } finally {
      await fixture.stop();
    }
  },
  // Five polls of sequential server passes, each bounded by the binaries project (HS2-H438BK).
  120_000,
);

describe.skipIf(!live)('remote project picker against a real server (HS2-MTS80S)', () => {
  let home = '';
  let workspace = '';
  let previousHome: string | undefined;

  beforeAll(async () => {
    // Isolate every machine-local file the Node bridge and the Rust server touch
    // (bootstrap store, server instance registry, checkouts.json) into a temp home so
    // the test never reads or mutates the developer's real ~/.hotsheet2.
    previousHome = process.env.HOTSHEET_HOME;
    home = await mkdtemp(join(tmpdir(), 'hs2-checkouts-home-'));
    workspace = await mkdtemp(join(tmpdir(), 'hs2-checkouts-work-'));
    process.env.HOTSHEET_HOME = home;
  }, 120_000);

  afterAll(async () => {
    // Stop the detached server the onboarding path spawned (superviseServer records each
    // instance under $HOTSHEET_HOME/instances/<id>.json), then remove the temp trees.
    const stopping: number[] = [];
    try {
      const dir = join(home, 'instances');
      for (const name of await readdir(dir).catch(() => [] as string[])) {
        if (!name.endsWith('.json')) continue;
        // A stopping server may remove its record while this loop runs.
        const text = await readFile(join(dir, name), 'utf8').catch(() => '{}'),
          info = JSON.parse(text) as { pid?: number };
        if (typeof info.pid === 'number') {
          try {
            process.kill(info.pid, 'SIGTERM');
            stopping.push(info.pid);
          } catch {
            // Already gone — nothing to stop.
          }
        }
      }
    } finally {
      if (previousHome === undefined) delete process.env.HOTSHEET_HOME;
      else process.env.HOTSHEET_HOME = previousHome;
      // HS2-4YEA4M: a terminating server still removes its instance record and flushes
      // state, so removing the home at once raced it with ENOTEMPTY. Wait for each exit.
      await Promise.all(stopping.map(async (pid) => waitForExit(pid)));
      await rm(home, { recursive: true, force: true, maxRetries: 5 });
      await rm(workspace, { recursive: true, force: true, maxRetries: 5 });
    }
  }, 120_000);

  it('registers a checkout and lists it through the bridge helper and the real HTTP route', async () => {
    const projectRoot = await mkdtemp(join(workspace, 'project-'));
    // Real onboarding: bootstrap a git-backed ticket store, then open the project, which
    // boots a real server and registers the checkout via POST /projects/open.
    const store = await createLocalGitTicketStore(projectRoot);
    const session = await openLocalProject(projectRoot, store);
    // The server canonicalizes roots (on macOS /var/... resolves to /private/var/...),
    // so compare against the real path rather than the raw temp path.
    const expectedRoot = await realpath(projectRoot);

    // The bridge helper reads the running server's real GET /checkouts (no mocked request).
    const listed = await listServerCheckouts();
    const mine = listed.find((checkout) => checkout.id === session.id);
    expect(mine, `checkout ${session.id} missing from ${JSON.stringify(listed)}`).toBeDefined();
    expect(await realpath(mine!.root)).toBe(expectedRoot);
    expect(mine!.stores).toContain(store);

    // The real Hono route a remote client hits, end to end, with no transport stub.
    const response = await createDevApp().request('/__hotsheet/checkouts');
    expect(response.status).toBe(200);
    const payload = (await response.json()) as Checkout[];
    expect(payload.some((checkout) => checkout.id === session.id)).toBe(true);
    // The route must forward the server's real wire shape, not a reshaped convenience body.
    expect(payload).toEqual(listed);

    // Deleting a registered folder must remove it from the phone picker on the next open,
    // while the server may retain its registration for history and recovery.
    await removeOpenProjectFolder(projectRoot);
    const afterDeletion = await createDevApp().request('/__hotsheet/checkouts');
    expect(afterDeletion.status).toBe(200);
    expect((await afterDeletion.json()) as Checkout[]).not.toContainEqual(expect.objectContaining({ id: session.id }));
  }, 120_000);

  it('HS2-86ES0B reopens a relocated checkout from the root a restored tab remembered', async () => {
    const app = createDevApp(),
      headers = { 'content-type': 'application/json' },
      parent = await realpath(await mkdtemp(join(workspace, 'relocate-'))),
      original = join(parent, 'app'),
      moved = join(parent, 'moved');
    await mkdir(original);
    const store = await createLocalGitTicketStore(original);
    const opened = await openLocalProject(original, store);
    // The client restores a tab by posting the root it remembered to the real bridge route.
    const restore = () =>
      app.request('/__hotsheet/projects/open', {
        method: 'POST',
        headers,
        body: JSON.stringify({ root: opened.root }),
      });

    await rename(original, moved);
    const untold = await restore();
    expect(untold.status, 'a move the registry was not told about stays unavailable').toBe(400);
    expect(((await untold.json()) as { error: string }).error).toContain('ENOENT');

    // The supported headless relocate path.
    await execFileAsync(toolBinary(), ['checkout', 'relocate', opened.id, moved], {
      cwd: parent,
      env: process.env,
    });
    const restored = await restore();
    expect(restored.status).toBe(201);
    expect(await restored.json()).toMatchObject({ id: opened.id, root: moved, stores: [store] });
    expect((await listServerCheckouts()).filter((checkout) => checkout.id === opened.id)).toHaveLength(1);
  }, 120_000);

  it('HS2-7VB81E leaves a checked-out ticket repository untouched until source admission', async () => {
    const app = createDevApp();
    const project = await openLocalProject(await mkdtemp(join(workspace, 'link-target-')));
    const owner = await mkdtemp(join(workspace, 'link-store-owner-'));
    const store = await createLocalGitTicketStore(owner, `${project.root}.hs2`);
    const config = join(store, '.git', 'config');
    const originalConfig = await readFile(config, 'utf8');
    const headers = { 'content-type': 'application/json' };

    const inspected = await app.request('/__hotsheet/projects/setup-git', {
      method: 'POST',
      headers,
      body: JSON.stringify({ root: project.root }),
    });
    expect(inspected.status).toBe(200);
    const candidate = parseGitSetup(await inspected.json());
    expect(candidate).toMatchObject({ ticketStore: store, existing: true });
    expect(candidate.connectionId).toBeTruthy();
    expect((await listServerCheckouts()).find((checkout) => checkout.id === project.id)?.stores).toEqual([]);
    expect(await readFile(config, 'utf8')).toBe(originalConfig);

    const linked = await app.request(
      `${project.apiPath}/checkouts/${encodeURIComponent(project.id)}/sources/${encodeURIComponent(candidate.connectionId!)}`,
      {
        method: 'PUT',
        headers,
        body: JSON.stringify({ provider: 'git', locator: candidate.ticketStore, make_default: true }),
      },
    );
    expect(linked.status).toBe(200);
    expect(await linked.json()).toMatchObject({ id: project.id, stores: [store] });
    expect(await readFile(config, 'utf8')).toBe(originalConfig);
  }, 120_000);

  it('lists registered projects with missing folders and removes one through the real server (HS2-R806FZ)', async () => {
    const projectRoot = await mkdtemp(join(workspace, 'registered-'));
    const session = await openLocalProject(projectRoot, await createLocalGitTicketStore(projectRoot));
    const app = createDevApp();
    const listed = async () => {
      const response = await app.request(REGISTERED_PROJECTS_PATH);
      expect(response.status).toBe(200);
      return parseRegisteredProjects(await response.json());
    };
    expect((await listed()).find((project) => project.id === session.id)).toMatchObject({ available: true });

    // A deleted folder stays listed here, marked missing, unlike the picker route.
    await removeOpenProjectFolder(projectRoot);
    expect((await listed()).find((project) => project.id === session.id)).toMatchObject({ available: false });
    const picker = (await (await app.request('/__hotsheet/checkouts')).json()) as Checkout[];
    expect(picker.some((checkout) => checkout.id === session.id)).toBe(false);

    const removed = await app.request(`${REGISTERED_PROJECTS_PATH}/${encodeURIComponent(session.id)}`, {
      method: 'DELETE',
    });
    expect(removed.status).toBe(200);
    expect((await listed()).some((project) => project.id === session.id)).toBe(false);
    // Removing again is the server's idempotent no-op.
    const again = await app.request(`${REGISTERED_PROJECTS_PATH}/${encodeURIComponent(session.id)}`, {
      method: 'DELETE',
    });
    expect(again.status).toBe(200);
  }, 120_000);

  it('keeps ticket sources with their project and lists machine-wide accounts (HS2-SM9PM8)', async () => {
    const app = createDevApp(),
      roots = [await mkdtemp(join(workspace, 'owner-')), await mkdtemp(join(workspace, 'other-'))],
      [owner, other] = await Promise.all(
        roots.map(async (root) => openLocalProject(root, await createLocalGitTicketStore(root))),
      ),
      api = (project: string, path: string, init?: RequestInit) =>
        app.request(`/__hotsheet/project-api/${encodeURIComponent(project)}${path}`, init);
    // HS2-4YEA4M: a github.com device-flow sign-in records its site beside the keychain entry.
    // Since HS2-6H8ZY6 a managed `github-app-*` credential without one is refused with 409.
    await writeFile(
      join(home, 'keys.json'),
      JSON.stringify({
        'github-app-01live': {
          provider: 'github-app-01live',
          env: 'HOTSHEET_API_KEY_GITHUB_APP_01LIVE',
          site: 'https://github.com',
        },
      }),
    );
    // The bridge scopes the project's create to its checkout: record and link in one request.
    const created = await api(defined(owner).id, '/provider-connections', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({
        id: '',
        provider: 'github',
        locator: 'acme/procurement',
        name: 'Procurement issues',
        default: false,
        settings: { credential: { secret: 'github-app-01live' } },
        make_default: true,
      }),
    });
    expect(created.status).toBe(201);
    const connection = (await created.json()) as ProviderConnection;
    expect(connection.id).toBe('github-acme-procurement');
    expect(connection.projects?.map((project) => project.id)).toEqual([defined(owner).id]);
    // The same client bridge path runs when a remembered project opens after a restart.
    const reopened = await openLocalProject(defined(owner).root, defined(owner).stores[0]);
    expect(reopened.id).toBe(defined(owner).id);
    const reopenedSources = (await (
      await api(defined(owner).id, '/provider-connections')
    ).json()) as ProviderConnection[];
    expect(reopenedSources.map((item) => item.id)).toEqual([connection.id]);
    // Only the owner sees it; the other project gets neither the record nor a catalog to attach from.
    const own = (await (await api(defined(owner).id, '/provider-connections')).json()) as ProviderConnection[];
    expect(own.map((item) => item.id)).toEqual([connection.id]);
    expect(await (await api(defined(other).id, '/provider-connections')).json()).toEqual([]);
    const hijack = await api(defined(other).id, `/provider-connections/${connection.id}/disabled`, {
      method: 'PUT',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ disabled: true }),
    });
    expect(hijack.status).toBe(404);
    // Accounts are machine-wide and name the owning project.
    // HS2-FE0HBN: the client parser accepts the real response (base_url and identity omitted).
    const accounts = parseProviderAccount.list(await (await api(defined(other).id, '/accounts')).json());
    expect(accounts[0]).not.toHaveProperty('base_url');
    expect(accounts[0]).not.toHaveProperty('identity');
    expect(accounts).toEqual([
      expect.objectContaining({
        id: 'github-app-01live',
        host: 'github.com',
        managed: true,
        projects: [expect.objectContaining({ id: defined(owner).id })],
      }),
    ]);
    const refused = await api(defined(other).id, '/accounts/github-app-01live', { method: 'DELETE' });
    expect(refused.status).toBe(409);
    // Removing it from its only project deletes the connection; the account outlives it.
    const removed = await api(defined(owner).id, `/checkouts/${defined(owner).id}/sources/${connection.id}`, {
      method: 'DELETE',
    });
    expect(removed.status).toBe(200);
    expect(((await removed.json()) as SourceDetach).removed_connection).toBe(true);
    expect(await (await api(defined(owner).id, '/provider-connections')).json()).toEqual([]);
    // The recorded sign-in stays listed as an unused account (HS2-16MYXN).
    expect(parseProviderAccount.list(await (await api(defined(owner).id, '/accounts')).json())).toEqual([
      expect.objectContaining({ id: 'github-app-01live', host: 'github.com', sources: [], projects: [] }),
    ]);
    await writeFile(join(home, 'keys.json'), '{}');
  }, 120_000);

  it('reports the host of an unused Enterprise sign-in and seeds a reusing source (HS2-16MYXN)', async () => {
    const app = createDevApp(),
      root = await mkdtemp(join(workspace, 'enterprise-')),
      opened = await openLocalProject(root, await createLocalGitTicketStore(root)),
      api = (path: string, init?: RequestInit) =>
        app.request(`/__hotsheet/project-api/${encodeURIComponent(opened.id)}${path}`, init);
    // What the device flow records beside the keychain entry: the name and its non-secret site.
    await writeFile(
      join(home, 'keys.json'),
      JSON.stringify({
        'github-app-01ghe': {
          provider: 'github-app-01ghe',
          env: 'HOTSHEET_API_KEY_GITHUB_APP_01GHE',
          site: 'https://ghe.corp.test',
        },
      }),
    );
    const accounts = parseProviderAccount.list(await (await api('/accounts')).json());
    expect(accounts).toEqual([
      expect.objectContaining({
        id: 'github-app-01ghe',
        host: 'ghe.corp.test',
        base_url: 'https://ghe.corp.test/api/v3',
        sources: [],
      }),
    ]);
    // An older client that omits api_base still gets the Enterprise server's.
    const created = await api('/provider-connections', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({
        id: '',
        provider: 'github',
        locator: 'corp/app',
        name: 'Corp issues',
        default: false,
        settings: { credential: { secret: 'github-app-01ghe' } },
      }),
    });
    expect(created.status).toBe(201);
    expect(((await created.json()) as ProviderConnection).settings.api_base).toBe('https://ghe.corp.test/api/v3');
    await writeFile(join(home, 'keys.json'), '{}');
  }, 120_000);

  it('reports what a reusing GitLab or Jira source needs (HS2-F5HNJN)', async () => {
    const app = createDevApp(),
      root = await mkdtemp(join(workspace, 'jira-')),
      opened = await openLocalProject(root, await createLocalGitTicketStore(root)),
      api = (path: string, init?: RequestInit) =>
        app.request(`/__hotsheet/project-api/${encodeURIComponent(opened.id)}${path}`, init),
      create = (connection: Record<string, unknown>) =>
        api('/provider-connections', {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify({ id: '', name: null, default: false, ...connection }),
        });
    expect(
      (
        await create({
          provider: 'jira',
          locator: 'ENG',
          settings: {
            credential: { secret: 'jira-live-token' },
            email: 'dev@acme.test',
            base_url: 'https://acme.atlassian.net',
          },
        })
      ).status,
    ).toBe(201);
    expect(
      (
        await create({
          provider: 'gitlab',
          locator: 'team/app',
          settings: { credential: { secret: 'gitlab-live-token' }, api_base: 'https://gitlab.corp.test/api/v4' },
        })
      ).status,
    ).toBe(201);
    const accounts = parseProviderAccount.list(await (await api('/accounts')).json());
    expect(accounts).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          id: 'gitlab-live-token',
          provider: 'gitlab',
          host: 'gitlab.corp.test',
          base_url: 'https://gitlab.corp.test/api/v4',
        }),
        expect.objectContaining({
          id: 'jira-live-token',
          provider: 'jira',
          host: 'acme.atlassian.net',
          base_url: 'https://acme.atlassian.net',
          identity: 'dev@acme.test',
        }),
      ]),
    );
  }, 120_000);

  it("multiplexes two real projects' change long-polls over one bridge request (HS2-6W1NNF)", async () => {
    const app = createDevApp(),
      roots = [await mkdtemp(join(workspace, 'mux-a-')), await mkdtemp(join(workspace, 'mux-b-'))],
      [first, second] = await Promise.all(
        roots.map(async (root) => openLocalProject(root, await createLocalGitTicketStore(root))),
      );
    expect(first?.changeMuxPath).toBe('/__hotsheet/change-mux/poll');
    const mux = async (polls: Array<{ project: string; since?: number; timeout_ms: number }>) => {
      const response = await app.request('/__hotsheet/change-mux/poll', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ version: 1, client: 'integration-tab', polls }),
      });
      expect(response.status).toBe(200);
      return (await response.json()) as {
        version: number;
        results: Array<{ project: string; status: number; body: { cursor: number; events: unknown[] } }>;
      };
    };
    // Handshakes return at once with each project's replay cursor.
    const handshake = await mux([
      { project: defined(first).id, timeout_ms: 0 },
      { project: defined(second).id, timeout_ms: 0 },
    ]);
    expect(handshake.results.map((result) => [result.project, result.status]).sort()).toEqual(
      [
        [defined(first).id, 200],
        [defined(second).id, 200],
      ].sort(),
    );
    const cursorOf = (id: string) => handshake.results.find((result) => result.project === id)!.body.cursor;
    // A held poll for both wakes on a real write instead of waiting out its timeout.
    const started = Date.now();
    const held = mux([
      { project: defined(first).id, since: cursorOf(defined(first).id), timeout_ms: 20_000 },
      { project: defined(second).id, since: cursorOf(defined(second).id), timeout_ms: 20_000 },
    ]);
    await new Promise((resolve) => setTimeout(resolve, 300));
    const created = await app.request(
      `/__hotsheet/project-api/${encodeURIComponent(defined(first).id)}/checkouts/${encodeURIComponent(defined(first).id)}/tickets`,
      {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ title: 'Multiplexed change' }),
      },
    );
    expect(created.status).toBeLessThan(300);
    const woke = await held;
    expect(Date.now() - started).toBeLessThan(15_000);
    expect(woke.results.some((result) => result.status === 200 && result.body.events.length > 0)).toBe(true);
    // An unknown project is that project's error, not the whole request's.
    const unknown = await mux([{ project: 'not-open', timeout_ms: 0 }]);
    expect(unknown.results).toEqual([expect.objectContaining({ project: 'not-open', status: 404 })]);
  }, 120_000);

  // HS2-PWNPM2: the bridge forwarded launch records unscoped, so a sidebar shell or AI command's run
  // never reached its project's history and the long-press dialog said Never run.
  it("records shell and AI launches in the project's run history through the bridge (HS2-PWNPM2)", async () => {
    const app = createDevApp(),
      roots = [await mkdtemp(join(workspace, 'launches-')), await mkdtemp(join(workspace, 'launches-other-'))];
    for (const root of roots) {
      await mkdir(join(root, '.hotsheet2'), { recursive: true });
      await writeFile(
        join(root, '.hotsheet2', 'settings.json'),
        JSON.stringify({
          commands: [
            { id: 'git-status', title: 'Git Status', kind: 'shell', command: 'git status' },
            { id: 'everything', title: 'Everything', kind: 'ai', prompt: 'Do everything.' },
          ],
        }),
      );
    }
    const [owner, other] = await Promise.all(
        roots.map(async (root) => openLocalProject(root, await createLocalGitTicketStore(root))),
      ),
      api = (project: string, path: string, init?: RequestInit) =>
        app.request(`/__hotsheet/project-api/${encodeURIComponent(project)}${path}`, init),
      launch = (project: string, command: string, body: Record<string, unknown>) =>
        api(project, `/commands/${command}/launches`, {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify(body),
        });
    // The client reads the project's commands before running one.
    expect(
      ((await (await api(defined(owner).id, '/commands')).json()) as Array<{ id: string }>).map((item) => item.id),
    ).toEqual(['git-status', 'everything']);
    const shell = await launch(defined(owner).id, 'git-status', {
        kind: 'shell',
        terminal_id: 'terminal-1',
        terminal_label: 'Git Status',
      }),
      ai = await launch(defined(owner).id, 'everything', {
        kind: 'ai',
        ticket_id: 'ticket-1',
        ticket_slug: 'HS2-AAAAAA',
      });
    expect([shell.status, ai.status]).toEqual([201, 201]);
    // The history the long-press dialog reads lists both launches, newest first.
    const runs = (await (await api(defined(owner).id, '/command-runs')).json()) as Array<{
      command_id: string;
      launch?: { kind: string };
    }>;
    expect(runs.map((run) => `${run.command_id}:${run.launch?.kind}`)).toEqual(['everything:ai', 'git-status:shell']);
    // Another open project's history stays its own.
    expect(await (await api(defined(other).id, '/command-runs')).json()).toEqual([]);
  }, 120_000);
});
