import { execFile, spawn } from 'node:child_process';
import { mkdir, mkdtemp, readdir, readFile, realpath, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

import { expect, it } from 'vitest';

import { cargoDebugBinary } from './cargo-debug-binary.mjs';
import { withoutGitRepositoryEnv } from './repository-env.mjs';
import { isolateMachineHome } from './test-ai-tool-isolation.mjs';

const run = promisify(execFile);
const repo = fileURLToPath(new URL('../../../', import.meta.url));
const cli = cargoDebugBinary(repo, 'hotsheet-cli');
const server = cargoDebugBinary(repo, 'hotsheet-server');
const secret = 'fixture-feedback-server';

async function runServer(primary, env, check) {
  const child = spawn(
    server,
    ['-C', primary, '--bind', '127.0.0.1:0', '--secret', secret, '--no-terminal-broker', '--exit-on-stdin-eof'],
    { cwd: primary, env, stdio: ['pipe', 'pipe', 'pipe'] },
  );
  const closed = new Promise((resolve) => child.once('close', (code) => resolve(code)));
  child.stderr.resume();
  child.stdin.on('error', () => {});
  const lines = createInterface({ input: child.stdout });
  try {
    const url = await new Promise((resolve, reject) => {
      const limit = setTimeout(() => reject(new Error('Feedback fixture server readiness timed out')), 8000);
      child.once('error', (error) => {
        clearTimeout(limit);
        reject(error);
      });
      lines.once('close', () => {
        clearTimeout(limit);
        reject(new Error('Feedback fixture server closed before readiness'));
      });
      lines.on('line', (line) => {
        const address = line.match(/^hotsheet-server listening on (http:\/\/127\.0\.0\.1:\d+)/)?.[1];
        if (address) {
          clearTimeout(limit);
          resolve(address);
        }
      });
    });
    const request = async (path, method = 'GET', body) => {
      const response = await fetch(`${url}${path}`, {
        method,
        headers: { 'X-Hotsheet-Secret': secret, 'Content-Type': 'application/json' },
        body: JSON.stringify(body),
        signal: AbortSignal.timeout(3000),
      });
      if (!response.ok) throw new Error(`Synthetic ${method} ${path} failed with ${response.status}`);
      return response.json();
    };
    await check(request, child.pid);
  } finally {
    child.stdin.end();
    const deadline = setTimeout(() => child.kill('SIGKILL'), 5000);
    try {
      expect(await closed, 'fixture server must exit normally on stdin EOF').toBe(0);
    } finally {
      clearTimeout(deadline);
      lines.close();
    }
  }
}

it('HS2-5C5SDB reconciles hosted feedback journals once across real server restarts', async () => {
  const scratch = await realpath(await mkdtemp(join(tmpdir(), 'hotsheet-feedback-restart-')));
  const env = withoutGitRepositoryEnv(process.env);
  isolateMachineHome(scratch, env);
  Object.assign(env, {
    HOME: scratch,
    USERPROFILE: scratch,
    CODEX_HOME: join(scratch, 'codex-home'),
    GIT_ALLOW_PROTOCOL: 'file',
    GIT_CONFIG_GLOBAL: join(scratch, 'gitconfig'),
    GIT_CONFIG_NOSYSTEM: '1',
    GIT_AUTHOR_NAME: 'Feedback fixture',
    GIT_AUTHOR_EMAIL: 'fixture@example.invalid',
    GIT_COMMITTER_NAME: 'Feedback fixture',
    GIT_COMMITTER_EMAIL: 'fixture@example.invalid',
    HOTSHEET_NO_AUTOCOMMIT: '1',
  });
  const home = env.HOTSHEET_HOME;
  const primary = join(scratch, 'primary');
  const configured = join(scratch, 'configured');
  const unhosted = join(scratch, 'unhosted');
  const settings = join(home, 'stores.json');
  const journal = join(home, 'feedback-deliveries');
  const configure = (stores) => writeFile(settings, JSON.stringify({ stores }));
  const notes = new Map();
  const activity = (ticket) => ticket.notes.filter(({ kind }) => kind === 'activity');
  try {
    await mkdir(home);
    for (const [path, prefix] of [
      [primary, 'HP'],
      [configured, 'HC'],
      [unhosted, 'HU'],
    ]) {
      await run(cli, ['--test-fixture-credentials', 'init', '--standalone', '--at', path, '--prefix', prefix], {
        cwd: scratch,
        env,
        timeout: 8000,
      });
    }
    await configure([configured, unhosted]);
    let originalPid;
    await runServer(primary, env, async (request, pid) => {
      originalPid = pid;
      const stores = await request('/stores');
      expect(stores.map(({ root }) => root).sort()).toEqual([primary, configured, unhosted].sort());
      for (const { id, root } of stores) {
        const route = `/stores/${id}/tickets`;
        const ticket = await request(route, 'POST', { title: 'Synthetic feedback ticket' });
        const path = `${route}/${ticket.id}`;
        const edited = await request(path, 'PATCH', {
          note: 'Synthetic feedback',
          note_kind: 'regular',
          actor_role: 'human',
        });
        const note = edited.notes.find(({ text }) => text === 'Synthetic feedback');
        expect(note?.id).toBeDefined();
        expect(activity(edited)).toEqual([]);
        notes.set(root, { path, ticketId: ticket.id, noteId: note.id });
      }
    });

    await configure([configured]);
    await mkdir(journal);
    const journalName = (store) => `${notes.get(store).noteId}.json`;
    const writeJournal = (store, state) =>
      writeFile(
        join(journal, journalName(store)),
        JSON.stringify({
          note_id: notes.get(store).noteId,
          ticket_id: notes.get(store).ticketId,
          store_root: store,
          connection_id: 'synthetic-drive',
          state,
        }),
      );
    await writeJournal(primary, 'sent');
    await writeJournal(configured, 'sending');
    await writeJournal(unhosted, 'sent');
    const control = journalName(unhosted);
    const unhostedBytes = await readFile(join(journal, control));
    const exactActivities = new Map();
    let recoveredPid;
    await runServer(primary, env, async (request, pid) => {
      recoveredPid = pid;
      expect(pid).not.toBe(originalPid);
      expect((await request('/stores')).map(({ root }) => root).sort()).toEqual([primary, configured].sort());
      for (const root of [primary, configured]) {
        const { path, noteId } = notes.get(root);
        const expected =
          root === primary
            ? `HS2-25TP3N notified note ${noteId} through session synthetic-drive.`
            : `HS2-25TP3N may have notified note ${noteId} through session synthetic-drive; the server stopped before confirming the send, so the note was not resent (HS2-WKRFD5).`;
        await expect
          .poll(async () => activity(await request(path)), { timeout: 4000 })
          .toEqual([expect.objectContaining({ text: expected })]);
        exactActivities.set(root, activity(await request(path)));
      }
      await expect.poll(() => readdir(journal), { timeout: 2000 }).toEqual([control]);
      expect(await readFile(join(journal, control))).toEqual(unhostedBytes);
    });

    // A crash after the activity write but before journal removal leaves a stale entry.
    await writeJournal(primary, 'sent');
    await runServer(primary, env, async (request, pid) => {
      expect(pid).not.toBe(recoveredPid);
      await expect.poll(() => readdir(journal), { timeout: 4000 }).toEqual([control]);
      for (const root of [primary, configured]) {
        expect(activity(await request(notes.get(root).path))).toEqual(exactActivities.get(root));
      }
      expect(await readFile(join(journal, control))).toEqual(unhostedBytes);
    });
  } finally {
    await rm(scratch, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
  }
}, 45_000);
