import { mkdir, mkdtemp, readFile, realpath, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';

import { describe, expect, it, vi } from 'vitest';

import { createDevApp } from './dev-server';
import {
  type BackupGit,
  backupGit,
  hasCompletedHs1Import,
  hasHs1Backup,
  porcelainPaths,
  readImportCompletion,
  recordHs1Backup,
  requireHs1Backup,
  uncommittedMessage,
} from './hs1-backup';
import {
  connectGitTicketStoreRemote,
  developmentSetupAssetsFingerprint,
  hs1BackupPreparationArgs,
  migrateBinary,
  migrateHs1Project,
  projectSessionRegistry,
  runGitCommand,
  toolBinary,
} from './project-bridge';

const migrateBin = migrateBinary();

const revision = 'a'.repeat(40),
  olderRevision = 'b'.repeat(40);

async function unitFixture() {
  const store = await realpath(await mkdtemp(resolve(tmpdir(), 'hs1-backup-unit-'))),
    root = '/work/legacy';
  await mkdir(resolve(store, '.git'));
  await writeFile(resolve(store, 'hotsheet-hs1-import.json'), JSON.stringify({ sourceProject: root }));
  await writeFile(
    resolve(store, '.git/hotsheet-hs1-import-completed.json'),
    JSON.stringify({ version: 1, sourceProject: root, revision }),
  );
  const git: BackupGit = vi.fn(async (_store: string, args: string[]) => {
    if (args[0] === 'rev-parse') return `.git/${args[2]}`;
    if (args[0] === 'remote') return '/backup.git';
    if (args[0] === 'symbolic-ref') return 'refs/heads/main';
    if (args[0] === 'ls-remote') return `${revision}\trefs/heads/main`;
    return '';
  });
  return { store, root, git };
}

describe('HS2-HSHT2G uncommitted-file naming', () => {
  it('names each porcelain path once, including a trimmed first entry and a rename', () => {
    expect(porcelainPaths('')).toEqual([]);
    expect(porcelainPaths('M .gitignore\0?? notes with space.txt\0R  new.md\0old.md\0 D gone.md\0')).toEqual([
      '.gitignore',
      'notes with space.txt',
      'new.md',
      'gone.md',
    ]);
  });

  it('lists at most five paths and counts the rest', () => {
    expect(uncommittedMessage(['.gitignore'])).toBe(
      'Commit these ticket-store changes before backup or Hot Sheet 1 cleanup: .gitignore.',
    );
    expect(uncommittedMessage(['a', 'b', 'c', 'd', 'e', 'f', 'g'])).toMatch(/: a, b, c, d, e and 2 more\.$/);
  });
});

describe('HS1 backup proof transitions', () => {
  it('requires completed import and successful remote proof rather than origin existence', async () => {
    const { store, root, git } = await unitFixture();
    try {
      await expect(requireHs1Backup(store, root, git)).rejects.toThrow(/verified backup/);
      const completion = await readImportCompletion(store, git);
      expect(completion).toBeDefined();
      await recordHs1Backup(store, completion!, git);
      const offlineGit: BackupGit = async (path, args) => {
        if (args[0] === 'ls-remote') throw new Error('Startup must not contact origin');
        return git(path, args);
      };
      expect(await hasHs1Backup(store, root, offlineGit)).toBe(true);
      await expect(requireHs1Backup(store, root, git)).resolves.toBeUndefined();
      expect(git).toHaveBeenCalledWith(store, ['merge-base', '--is-ancestor', revision, revision]);
      await expect(requireHs1Backup(store, '/work/other', git)).rejects.toThrow(/verified backup/);
      await writeFile(
        resolve(store, '.git/hotsheet-hs1-import-completed.json'),
        JSON.stringify({ version: 1, sourceProject: root, revision: olderRevision }),
      );
      await expect(requireHs1Backup(store, root, git)).rejects.toThrow(/stale/);
    } finally {
      await rm(store, { recursive: true, force: true });
    }
  });

  it('rejects dirty files, pending copies, an old HEAD, and invalidation during remote verification', async () => {
    const { store, root, git } = await unitFixture();
    try {
      const completion = await readImportCompletion(store, git);
      await recordHs1Backup(store, completion!, git);
      await expect(
        readImportCompletion(store, async (path, args) =>
          args[0] === 'status' ? 'M tickets/partial.md\0?? .gitignore\0' : git(path, args),
        ),
      ).rejects.toThrow(
        'Commit these ticket-store changes before backup or Hot Sheet 1 cleanup: tickets/partial.md, .gitignore.',
      );
      await mkdir(resolve(store, 'hotsheet-hs1-import-pending'));
      await writeFile(resolve(store, 'hotsheet-hs1-import-pending/ticket.json'), '{}');
      await expect(requireHs1Backup(store, root, git)).rejects.toThrow(/pending/);
      await rm(resolve(store, 'hotsheet-hs1-import-pending'), { recursive: true });
      await expect(
        requireHs1Backup(store, root, async (path, args) => {
          if (args[0] === 'merge-base' && args.at(-1) === 'HEAD') throw new Error('Not an ancestor of old HEAD');
          return git(path, args);
        }),
      ).rejects.toThrow(/old HEAD/);
      for (const verify of [
        (probe: BackupGit) => recordHs1Backup(store, completion!, probe),
        (probe: BackupGit) => requireHs1Backup(store, root, probe),
      ]) {
        let remoteChecked = false;
        await expect(
          verify(async (path, args) => {
            if (args[0] === 'ls-remote') remoteChecked = true;
            if (remoteChecked && args[0] === 'remote') return '/replacement.git';
            return git(path, args);
          }),
        ).rejects.toThrow(/changed during.*verification/);
        remoteChecked = false;
        await expect(
          verify(async (path, args) => {
            if (args[0] === 'ls-remote') remoteChecked = true;
            if (remoteChecked && args[0] === 'status') return ' M tickets/changed-during-backup.md';
            return git(path, args);
          }),
        ).rejects.toThrow(/Commit these ticket-store changes/);
      }
      await expect(
        requireHs1Backup(store, root, async (path, args) => {
          if (args[0] === 'ls-remote') await rm(resolve(store, '.git/hotsheet-hs1-backup.json'));
          return git(path, args);
        }),
      ).rejects.toThrow(/changed during verification/);
    } finally {
      await rm(store, { recursive: true, force: true });
    }
  });
});

async function realFixture() {
  const parent = await realpath(await mkdtemp(resolve(tmpdir(), 'hs1-backup-git-'))),
    root = resolve(parent, 'project'),
    store = resolve(parent, 'tickets.hs2'),
    remote = resolve(parent, 'backup.git');
  await mkdir(resolve(root, '.hotsheet/db'), { recursive: true });
  await writeFile(resolve(root, '.hotsheet/db/PG_VERSION'), '17');
  await mkdir(store);
  await backupGit(store, ['init', '-b', 'main']);
  await backupGit(store, ['config', 'user.name', 'Hot Sheet test']);
  await backupGit(store, ['config', 'user.email', 'hotsheet@example.invalid']);
  await backupGit(store, ['commit', '--allow-empty', '-m', 'Before import']);
  const beforeImport = await backupGit(store, ['rev-parse', 'HEAD']);
  // The importer creates a supported store before recording completion.
  await writeFile(
    resolve(store, 'hotsheet-store.json'),
    JSON.stringify({
      schemaVersion: 'hotsheet/v3-random-suffix-shards',
      ticketPrefix: 'HS',
      idStrategy: 'ulid',
      shard: 'id-suffix-2',
      instanceId: '01ARZ3NDEKTSV4RRFFQ69G5FAV',
    }),
  );
  await writeFile(resolve(store, 'hotsheet-hs1-import.json'), JSON.stringify({ sourceProject: root }));
  await mkdir(resolve(store, 'attachments'));
  await writeFile(resolve(store, 'attachments/proof.png'), 'Imported payload');
  await backupGit(store, ['add', '-A']);
  await backupGit(store, ['commit', '-m', 'Imported tickets and payloads']);
  const revision = await backupGit(store, ['rev-parse', 'HEAD']);
  await writeFile(
    resolve(store, '.git/hotsheet-hs1-import-completed.json'),
    JSON.stringify({ version: 1, sourceProject: root, revision }),
  );
  await backupGit(parent, ['init', '--bare', remote]);
  return { parent, root, store, remote, beforeImport, revision };
}

it('HS2-8EWSPQ refuses an uncommitted standalone backup and keeps its origin for a clean retry', async () => {
  const parent = await realpath(await mkdtemp(resolve(tmpdir(), 'hotsheet-standalone-backup-'))),
    root = resolve(parent, 'project'),
    store = resolve(parent, 'tickets.hs2'),
    remote = resolve(parent, 'backup.git'),
    config = resolve(parent, 'gitconfig'),
    pending = 'uncommitted-ticket.txt';
  try {
    await mkdir(root);
    await writeFile(config, '[user]\n  name = Hot Sheet fixture\n  email = backup@example.invalid\n');
    vi.stubEnv('GIT_CONFIG_GLOBAL', config);
    vi.stubEnv('GIT_CONFIG_NOSYSTEM', '1');
    vi.stubEnv('GIT_ALLOW_PROTOCOL', 'file');
    await runGitCommand(toolBinary(), ['bootstrap', '--project', root, '--store', store]);
    await backupGit(parent, ['init', '--bare', remote]);
    await writeFile(resolve(store, pending), 'Synthetic pending bytes');
    const app = createDevApp('local-host'),
      connect = () =>
        app.request('/__hotsheet/projects/setup-git-remote', {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify({ store, remote }),
        });

    const refused = await connect();
    expect(refused.status).toBe(400);
    expect(await refused.json()).toEqual({
      error: expect.stringMatching(/Saved .* as the ticket repository’s origin\..*uncommitted-ticket\.txt/s),
    });
    expect(await backupGit(store, ['remote', 'get-url', 'origin'])).toBe(remote);
    expect(await backupGit(store, ['config', '--get', 'hotsheet.backupOrigin'])).toBe(remote);
    expect(await backupGit(remote, ['for-each-ref', '--format=%(objectname)', 'refs/heads'])).toBe('');
    expect(await readFile(resolve(store, pending), 'utf8')).toBe('Synthetic pending bytes');
    expect(await backupGit(store, ['status', '--porcelain=v1', '--untracked-files=all'])).toContain(pending);

    await backupGit(store, ['add', '--', pending]);
    await backupGit(store, ['commit', '-m', 'Commit the synthetic pending change']);
    const retried = await connect(),
      head = await backupGit(store, ['rev-parse', 'HEAD']);
    expect(retried.status).toBe(200);
    expect(await retried.json()).toEqual({ connected: true });
    expect(await backupGit(remote, ['for-each-ref', '--format=%(objectname)', 'refs/heads'])).toBe(head);
    expect(await backupGit(remote, ['show', `${head}:${pending}`])).toBe('Synthetic pending bytes');
    expect(await backupGit(store, ['remote', 'get-url', 'origin'])).toBe(remote);
    expect(await backupGit(store, ['config', '--get', 'hotsheet.backupOrigin'])).toBe(remote);
    expect(await backupGit(store, ['status', '--porcelain=v1', '--untracked-files=all'])).toBe('');
    const trackedConfig = await readFile(resolve(store, '.git/config'));
    expect((await connect()).status).toBe(200);
    expect(await readFile(resolve(store, '.git/config'))).toEqual(trackedConfig);
  } finally {
    vi.unstubAllEnvs();
    await rm(parent, { recursive: true, force: true });
  }
});

// HS2-K5CWDT: these cases run real Git and HTTP round trips (about 1 s on CI); one exceeded a 20 s
// budget at a gate load average near 80. The budget is a hang guard, not a retry.
describe('HS1 backup and cleanup through real Git and the local HTTP endpoint', { timeout: 60_000 }, () => {
  it('binds a completed custom-destination import to only its owning open session', async () => {
    const { parent, root, store } = await realFixture(),
      sessions = projectSessionRegistry(),
      fingerprint = await developmentSetupAssetsFingerprint();
    sessions.set('new-import-owner', { root, url: 'http://127.0.0.1:1', secret: 'test' });
    sessions.set('other-import-owner', {
      root: '/work/other',
      url: 'http://127.0.0.1:1',
      secret: 'test',
      ticketStore: '/tickets/other',
    });
    try {
      const runner = async (_command: string, args: string[]) =>
        args.includes('compatibility')
          ? JSON.stringify({
              generation: 'hs2',
              setup_assets_fingerprint: fingerprint,
              store_schema: { min: 1, max: 3, creates: 3 },
            })
          : 'Imported 1 ticket(s) (1 attachment file(s)), skipped 0 already present.';
      await expect(migrateHs1Project(root, store, runner)).resolves.toMatchObject({ ticketStore: store });
      expect(sessions.get('new-import-owner')?.ticketStore).toBe(store);
      expect(sessions.get('other-import-owner')?.ticketStore).toBe('/tickets/other');
    } finally {
      sessions.delete('new-import-owner');
      sessions.delete('other-import-owner');
      await rm(parent, { recursive: true, force: true });
    }
  });

  it('blocks reopening and DELETE during push, rechecks stale remote state, then permits a verified retry', async () => {
    const fixture = await realFixture(),
      { parent, root, store, remote, beforeImport } = fixture;
    let releasePush = () => {},
      enteredPush = () => {};
    const paused = new Promise<void>((resolve) => {
        releasePush = resolve;
      }),
      entered = new Promise<void>((resolve) => {
        enteredPush = resolve;
      });
    projectSessionRegistry().set('backup-gate', {
      root,
      ticketStore: store,
      url: 'http://127.0.0.1:1',
      secret: 'test',
    });
    try {
      const app = createDevApp(),
        deleting = () => app.request('/__hotsheet/projects/backup-gate/hs1-data', { method: 'DELETE' }),
        connecting = connectGitTicketStoreRemote(store, remote, async (command, args) => {
          if (args.includes('push')) {
            enteredPush();
            await paused;
          }
          await runGitCommand(command, args);
        });
      await entered;
      expect(await hasCompletedHs1Import(store, root)).toBe(true);
      expect(await hasHs1Backup(store, root)).toBe(false);
      expect((await deleting()).status).toBe(400);
      expect(await readFile(resolve(root, '.hotsheet/db/PG_VERSION'), 'utf8')).toBe('17');
      releasePush();
      await connecting;
      expect(await hasHs1Backup(store, root)).toBe(true);
      await writeFile(resolve(store, 'uncommitted.txt'), 'Pending changes');
      expect((await deleting()).status).toBe(400);
      await rm(resolve(store, 'uncommitted.txt'));
      await backupGit(remote, ['update-ref', 'refs/heads/main', beforeImport]);
      // Reopen uses local proof; the destructive endpoint always rechecks origin.
      expect(await hasHs1Backup(store, root)).toBe(true);
      expect((await deleting()).status).toBe(400);
      await connectGitTicketStoreRemote(store, remote);
      expect(await hasHs1Backup(store, root)).toBe(true);
      const response = await deleting();
      expect(response.status).toBe(200);
      expect(await response.json()).toEqual({ removed: ['db'] });
      await expect(readFile(resolve(root, '.hotsheet/db/PG_VERSION'))).rejects.toMatchObject({ code: 'ENOENT' });
    } finally {
      releasePush();
      projectSessionRegistry().delete('backup-gate');
      await rm(parent, { recursive: true, force: true });
    }
  });

  it('HS2-HSHT2G commits Hot Sheet’s own ignore rules before backup and ignores a stat-only rewrite', async () => {
    const { parent, root, store, remote } = await realFixture();
    const prepare = async (path: string) => {
      await runGitCommand(migrateBin, hs1BackupPreparationArgs(path));
    };
    try {
      // A server wrote the store's ignore rules after the import commit.
      await writeFile(resolve(store, '.gitignore'), 'metrics/local/\n');
      await expect(connectGitTicketStoreRemote(store, remote)).rejects.toThrow(
        'Commit these ticket-store changes before backup or Hot Sheet 1 cleanup: .gitignore.',
      );
      // A stat-only rewrite of a committed file is not uncommitted work.
      await writeFile(resolve(store, 'attachments/proof.png'), await readFile(resolve(store, 'attachments/proof.png')));
      await connectGitTicketStoreRemote(store, remote, undefined, undefined, undefined, prepare);
      expect(await backupGit(store, ['status', '--porcelain=v1', '--untracked-files=all'])).toBe('');
      expect(await backupGit(store, ['log', '-1', '--format=%s'])).toBe('Update Hot Sheet store ignore rules');
      expect(await hasHs1Backup(store, root)).toBe(true);
      // A real uncommitted file is named and still blocks backup.
      await writeFile(resolve(store, 'notes.txt'), 'user edit');
      await expect(
        connectGitTicketStoreRemote(store, remote, undefined, undefined, undefined, prepare),
      ).rejects.toThrow(/notes\.txt/);
    } finally {
      await rm(parent, { recursive: true, force: true });
    }
  });

  it('HS2-8SEWHJ keeps the saved origin on failure, replaces only its own origin, and rejects legacy receipt-only evidence', async () => {
    const { parent, root, store, remote } = await realFixture();
    const origin = () => backupGit(store, ['remote', 'get-url', 'origin']);
    const failPush = async (command: string, args: string[]) => {
      if (args.includes('push')) throw new Error('Simulated push failure');
      await runGitCommand(command, args);
    };
    try {
      await expect(connectGitTicketStoreRemote(store, remote, failPush)).rejects.toThrow(
        /^Saved .* as the ticket repository’s origin\. .*Simulated push failure/,
      );
      expect(await origin()).toBe(remote);
      expect(await hasHs1Backup(store, root)).toBe(false);
      // Retry reuses the saved origin.
      await connectGitTicketStoreRemote(store, remote);
      expect(await hasHs1Backup(store, root)).toBe(true);
      // The headless verifier writes the same proof that the HTTP cleanup gate reads.
      await rm(resolve(store, '.git/hotsheet-hs1-backup.json'));
      await runGitCommand(migrateBin, ['-C', store, '--verify-backup']);
      await expect(requireHs1Backup(store, root)).resolves.toBeUndefined();
      // Change backup: a mistyped URL replaces the origin Hot Sheet saved and stays after
      // its push fails; the corrected URL replaces it again.
      await expect(connectGitTicketStoreRemote(store, `${remote}.typo`)).rejects.toThrow(/^Saved .*\.typo/);
      expect(await origin()).toBe(`${remote}.typo`);
      expect(await hasHs1Backup(store, root)).toBe(false);
      await connectGitTicketStoreRemote(store, remote);
      expect(await origin()).toBe(remote);
      expect(await hasHs1Backup(store, root)).toBe(true);
      // An origin the user configured is never replaced.
      await backupGit(store, ['config', '--unset', 'hotsheet.backupOrigin']);
      await backupGit(store, ['remote', 'set-url', 'origin', `${remote}.user`]);
      await expect(connectGitTicketStoreRemote(store, remote)).rejects.toThrow(/already has an origin/);
      expect(await origin()).toBe(`${remote}.user`);
      await backupGit(store, ['remote', 'set-url', 'origin', remote]);
      await connectGitTicketStoreRemote(store, remote);
      await rm(resolve(store, '.git/hotsheet-hs1-import-completed.json'));
      expect(await hasCompletedHs1Import(store, root)).toBe(false);
      expect(await hasHs1Backup(store, root)).toBe(false);
      await expect(connectGitTicketStoreRemote(store, remote)).rejects.toThrow(/Retry the Hot Sheet 1 import/);
    } finally {
      await rm(parent, { recursive: true, force: true });
    }
  });
});
