import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath, URL } from 'node:url';

import { PGlite } from '@electric-sql/pglite';
import { expect, it } from 'vitest';

import { cargoDebugBinary } from '../../clients/web/scripts/cargo-debug-binary.mjs';
import { withoutGitRepositoryEnv } from '../../clients/web/scripts/repository-env.mjs';

const root = fileURLToPath(new URL('../../', import.meta.url));
const migrateBin = cargoDebugBinary(root, 'hotsheet-migrate');
const hotsheetBin = cargoDebugBinary(root, 'hotsheet-cli');

it.skipIf(!existsSync(migrateBin) || !existsSync(hotsheetBin))(
  'HS2-GEYY7H verifies a designated root only after its enclosing branch publishes the import',
  async () => {
    const work = mkdtempSync(join(tmpdir(), 'hs2-designated-import-'));
    const source = join(work, 'legacy', '.hotsheet');
    try {
      const attachment = join(source, 'attachments', 'proof.txt');
      mkdirSync(dirname(attachment), { recursive: true });
      writeFileSync(attachment, 'synthetic attachment proof\n');
      const db = new PGlite(join(source, 'db'));
      try {
        await db.exec(`
          create table tickets (id serial primary key, ticket_number text, title text);
          create table attachments (
            id serial primary key, ticket_id int, original_filename text, stored_path text
          );
          insert into tickets (ticket_number, title) values ('HS-1', 'Designated import');
          insert into attachments (ticket_id, original_filename, stored_path)
            values (1, 'proof.txt', 'attachments/proof.txt');
        `);
      } finally {
        await db.close();
      }

      const code = join(work, 'code');
      const store = join(code, 'ticket-data');
      const remote = join(work, 'origin.git');
      const template = join(work, 'ticket-template');
      const env = {
        ...withoutGitRepositoryEnv(process.env),
        GIT_CONFIG_GLOBAL: join(work, 'empty.gitconfig'),
        GIT_CONFIG_NOSYSTEM: '1',
        GIT_ALLOW_PROTOCOL: 'file',
        GIT_AUTHOR_NAME: 'Migration test',
        GIT_AUTHOR_EMAIL: 'migration@example.invalid',
        GIT_COMMITTER_NAME: 'Migration test',
        GIT_COMMITTER_EMAIL: 'migration@example.invalid',
      };
      mkdirSync(store, { recursive: true });
      execFileSync(
        hotsheetBin,
        ['--test-fixture-credentials', 'init', '--standalone', '--at', template, '--prefix', 'HS'],
        { cwd: work, env },
      );
      writeFileSync(join(store, 'hotsheet-store.json'), readFileSync(join(template, 'hotsheet-store.json')));

      const git = (...args) => execFileSync('git', args, { cwd: code, env, encoding: 'utf8' }).trim();
      git('init', '--quiet', '--initial-branch=main');
      git('init', '--quiet', '--bare', '--initial-branch=main', remote);
      writeFileSync(join(code, 'code.txt'), 'original code\n');
      git('add', '--', 'code.txt', 'ticket-data/hotsheet-store.json');
      git('commit', '--quiet', '-m', 'Track designated ticket store');
      git('remote', 'add', 'origin', remote);
      git('push', '--quiet', 'origin', 'HEAD:refs/heads/main');
      const initial = git('rev-parse', 'HEAD');
      writeFileSync(join(code, 'staged.txt'), 'unpublished staged code\n');
      git('add', '--', 'staged.txt');
      const stagedBefore = git('diff', '--cached', '--binary');
      const remoteHead = () => git('--git-dir', remote, 'rev-parse', 'refs/heads/main');
      const migrate = (...args) => spawnSync(migrateBin, ['-C', store, ...args], { cwd: work, env, encoding: 'utf8' });

      const imported = migrate('--migrator', join(root, 'migrator', 'src', 'export.mjs'), source);
      expect(imported.error).toBeUndefined();
      expect(imported.status, imported.stderr).toBe(0);
      expect(imported.stdout).toContain('Imported 1 ticket(s) (1 attachment file(s))');
      const revision = git('rev-parse', 'HEAD');
      expect(revision).not.toBe(initial);
      const changed = git('diff', '--name-only', initial, revision).split('\n');
      expect(changed.every((file) => file.startsWith('ticket-data/'))).toBe(true);
      const importedAttachment = changed.find((file) => file.endsWith('/proof.txt'));
      expect(importedAttachment).toBeDefined();
      expect(git('show', `${revision}:${importedAttachment}`)).toBe('synthetic attachment proof');
      expect(existsSync(join(store, '.git'))).toBe(false);

      const proofPath = join(code, '.git/hotsheet-hs1-backup.json');
      const unpublished = migrate('--verify-backup');
      expect(unpublished.error).toBeUndefined();
      expect(unpublished.status).toBe(1);
      expect(unpublished.stderr).toContain('verifying HS1 import commit');
      expect(existsSync(proofPath)).toBe(false);
      expect(remoteHead()).toBe(initial);

      git('push', '--quiet', 'origin', 'HEAD:refs/heads/main');
      const verified = migrate('--verify-backup');
      expect(verified.error).toBeUndefined();
      expect(verified.status, verified.stderr).toBe(0);
      expect(verified.stdout).toContain('Verified Hot Sheet 1 backup');
      expect(JSON.parse(readFileSync(proofPath, 'utf8'))).toMatchObject({
        revision,
        ref: 'refs/heads/main',
        remote: git('remote', 'get-url', 'origin'),
        remoteRevision: revision,
      });
      expect(remoteHead()).toBe(revision);
      expect(git('diff', '--cached', '--binary')).toBe(stagedBefore);
      expect(readFileSync(join(code, 'code.txt'), 'utf8')).toBe('original code\n');
      expect(readFileSync(attachment, 'utf8')).toBe('synthetic attachment proof\n');
    } finally {
      rmSync(work, { recursive: true, force: true });
    }
  },
);
