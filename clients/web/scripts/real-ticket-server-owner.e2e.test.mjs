import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { readdir, readFile, rm, stat } from 'node:fs/promises';
import { dirname, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

import { expect, it } from 'vitest';

import { openUpstreamSocket, realTicketServer } from '../tests/real-ticket-server';

// HS2-VQ8ZWT: a browser-test runner killed before its teardown must not orphan the real ticket
// server it started. The harness holds the server's stdin pipe; SIGKILL closes it.
const webRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..'),
  harness = pathToFileURL(resolve(webRoot, 'tests/real-ticket-server.ts')).href;

// The binaries are built once by the vitest globalSetup (scripts/vitest-build-binaries.mjs);
// building here relinked them under other test files already running (HS2-A0M8CM).

function alive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

it('stops the real ticket server when its runner is SIGKILLed before teardown', async () => {
  const owner = spawn(
    process.execPath,
    [
      '--experimental-strip-types',
      '--no-warnings',
      '--input-type=module',
      '-e',
      `const { realTicketServer } = await import(${JSON.stringify(harness)});
       const server = await realTicketServer();
       console.log(JSON.stringify({ pid: server.pid, store: server.store, home: server.home }));
       setInterval(() => {}, 1 << 30); // a runner mid-test: never reaches stop()`,
    ],
    { cwd: webRoot, stdio: ['ignore', 'pipe', 'pipe'] },
  );
  let output = '';
  owner.stderr.on('data', (chunk) => (output += chunk.toString()));
  let started;
  try {
    started = await new Promise((resolveStarted, reject) => {
      let line = '';
      owner.stdout.on('data', (chunk) => {
        line += chunk.toString();
        const end = line.indexOf('\n');
        if (end >= 0) resolveStarted(JSON.parse(line.slice(0, end)));
      });
      owner.once('exit', () => reject(new Error(`harness exited early:\n${output}`)));
    });
    expect(alive(started.pid)).toBe(true);

    owner.kill('SIGKILL');
    await once(owner, 'exit');
    const deadline = Date.now() + 10_000;
    while (alive(started.pid) && Date.now() < deadline) await new Promise((r) => setTimeout(r, 50));
    expect(alive(started.pid), 'the orphaned server must stop on its own').toBe(false);
    const instances = resolve(started.home, 'instances');
    const registrationFiles = async () =>
      (await readdir(instances).catch(() => [])).filter((name) => name.endsWith('.json'));
    if (process.platform === 'win32') {
      // HS2-BQ5QK6: libuv starts a non-detached child in its parent's kill-on-close Job, so killing
      // the runner terminates the server in the same instant, before it reads stdin EOF; no cleanup
      // can run in a process ended by TerminateProcess. Its registration stays behind, as after any
      // crash, and names only the dead server, so discovery reads it as stale ("none") and the next
      // start on the store replaces it (lifecycle.rs `find_instance`).
      for (const name of await registrationFiles()) {
        const registration = JSON.parse(await readFile(resolve(instances, name), 'utf8'));
        expect(registration.pid).toBe(started.pid);
        expect(alive(registration.pid)).toBe(false);
      }
      return;
    }
    // The process exit and registry unlink are separate observations. Keep the cleanup assertion,
    // but wait for the bounded unlink instead of racing it.
    const unlinkDeadline = Date.now() + 5_000;
    let registrations;
    do {
      registrations = await registrationFiles();
      if (registrations.length > 0) await new Promise((r) => setTimeout(r, 50));
    } while (registrations.length > 0 && Date.now() < unlinkDeadline);
    expect(registrations).toEqual([]);
  } finally {
    if (owner.exitCode === null && owner.signalCode === null) owner.kill('SIGKILL');
    if (started) {
      if (alive(started.pid)) process.kill(started.pid, 'SIGKILL');
      await rm(dirname(started.store), { recursive: true, force: true });
    }
  }
}, 60_000);

it.each(['open', 'closed', 'unexpected error', 'multiple unexpected errors'])(
  'HS2-65YBWK cleans the real fixture when its route owner is %s',
  async (mode) => {
    const fixture = await realTicketServer({ features: 'defaults' });
    const error =
      mode === 'closed'
        ? new Error('page.unrouteAll: Target page, context or browser has been closed')
        : new Error('fixture route cleanup failed');
    const secondError = new Error('second fixture route cleanup failed');
    try {
      expect(alive(fixture.pid)).toBe(true);
      // HS2-WFNQKA: the tickets channel socket; the legacy change socket is gone.
      const url = new URL('/rt/tickets/ws', fixture.url);
      url.protocol = 'ws:';
      url.searchParams.set('secret', fixture.secret);
      url.searchParams.set('scope', 'checkout');
      url.searchParams.set('checkout', fixture.checkoutId);
      url.searchParams.set('client', 'fixture-owner');
      const socket = openUpstreamSocket({ close: async () => {}, onClose: () => {} }, url);
      expect(socket).toBeDefined();
      await once(socket, 'open');
      const welcome = once(socket, 'message');
      socket.send(JSON.stringify({ type: 'hello', protocol: 1, topics: ['store:*'] }));
      const [frame] = await welcome;
      expect(JSON.parse(String(frame))).toMatchObject({ type: 'welcome' });
      const socketClosed = new Promise((resolveClose) => socket.once('close', resolveClose));
      const removals = [];
      const stopped = fixture.stop(
        {
          unrouteAll: async ({ behavior }) => {
            removals.push(['first', behavior]);
            if (mode !== 'open') throw error;
          },
        },
        {
          unrouteAll: async ({ behavior }) => {
            removals.push(['second', behavior]);
            if (mode === 'multiple unexpected errors') throw secondError;
          },
        },
      );
      if (mode === 'unexpected error') await expect(stopped).rejects.toBe(error);
      else if (mode === 'multiple unexpected errors') {
        await expect(stopped).rejects.toBeInstanceOf(AggregateError);
        await expect(stopped).rejects.toMatchObject({ errors: [error, secondError] });
      } else await expect(stopped).resolves.toBeUndefined();

      expect(removals).toEqual([
        ['first', 'ignoreErrors'],
        ['second', 'ignoreErrors'],
      ]);
      await socketClosed;
      let refused = false;
      expect(
        openUpstreamSocket(
          {
            close: async () => {
              refused = true;
            },
          },
          url,
        ),
      ).toBeUndefined();
      expect(refused).toBe(true);
      expect(alive(fixture.pid)).toBe(false);
      await expect(stat(dirname(fixture.store))).rejects.toMatchObject({ code: 'ENOENT' });
    } finally {
      await fixture.stop();
    }
  },
  60_000,
);
