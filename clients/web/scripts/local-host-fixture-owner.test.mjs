import { spawn } from 'node:child_process';
import { lstat, mkdir, mkdtemp, readFile, rm, stat, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as delay } from 'node:timers/promises';

import { expect, test } from 'vitest';

import { publishInterruptedSummary } from './local-host-fixture-owner.mjs';

const windows = process.platform === 'win32';
const ownerModule = new URL('./local-host-fixture-owner.mjs', import.meta.url).href;
const childProgram = 'process.on("SIGTERM", () => {}); console.log("ready"); setInterval(() => {}, 60000);';
const fixtureWorker = `
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, symlink, writeFile } from 'node:fs/promises';
import { dirname, join } from 'node:path';
const [module, buildParent, mode] = process.argv.slice(1);
const { startLocalHostFixture } = await import(module);
const fixture = await startLocalHostFixture(buildParent);
for (const path of [
  join(fixture.data, 'home', 'candidate-bin', 'first'),
  join(fixture.data, 'owner', 'dev-bin', 'second'),
  join(fixture.data, 'home', 'app.hs2', 'diagnostic'),
  join(fixture.build, 'client', 'bundle'),
]) {
  await mkdir(dirname(path), { recursive: true });
  await writeFile(path, Buffer.alloc(65536, 7));
}
if (mode === 'normal') {
  await fixture.finish();
  console.log(JSON.stringify({data:fixture.data, build:fixture.build}));
} else if (mode === 'redirect') {
  await symlink(join(buildParent, 'unrelated'), join(fixture.data, 'owner', 'pinned-bin'), 'junction');
  const refusal = await fixture.finish().then(() => null, (error) => error.message);
  console.log(JSON.stringify({data:fixture.data, refusal}));
} else {
  const cases = await Promise.all(['home', 'owner'].map(async (name) => {
    const child = spawn(process.execPath, ['-e', ${JSON.stringify(childProgram)}, name], { detached: true, stdio: ['ignore', 'pipe', 'ignore'] });
    await once(child.stdout, 'data');
    await fixture.watch(child);
    child.unref();
    return child.pid;
  }));
  console.log(JSON.stringify({data:fixture.data, build:fixture.build, cases}));
  setInterval(() => {}, 60000);
}
`;

function startWorker(root, mode) {
  const worker = spawn(process.execPath, ['--input-type=module', '-e', fixtureWorker, ownerModule, root, mode], {
    detached: true,
    env: { ...process.env, TMPDIR: root, TMP: root, TEMP: root },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let stderr = '';
  worker.stderr.on('data', (chunk) => (stderr += chunk));
  const ready = new Promise((resolveReady, reject) => {
    const timeout = setTimeout(() => finish(new Error(`Fixture worker did not report readiness: ${stderr}`)), 24_000);
    const lines = createInterface({ input: worker.stdout });
    const onExit = (code) => finish(new Error(`Fixture worker exited (${code}): ${stderr}`));
    const onLine = (line) => {
      try {
        finish(undefined, JSON.parse(line));
      } catch (error) {
        finish(error);
      }
    };
    const finish = (error, details) => {
      clearTimeout(timeout);
      lines.close();
      worker.off('error', finish);
      worker.off('exit', onExit);
      if (error) reject(error);
      else resolveReady(details);
    };
    lines.once('line', onLine);
    worker.once('error', finish);
    worker.once('exit', onExit);
  });
  const done = new Promise((resolveDone) => worker.once('exit', resolveDone));
  return { worker, ready, done };
}

async function readSummary(path) {
  const deadline = Date.now() + 15_000;
  do {
    try {
      return JSON.parse(await readFile(path, 'utf8'));
    } catch (error) {
      if (error.code !== 'ENOENT') throw error;
      await delay(50);
    }
  } while (Date.now() < deadline);
  throw new Error('The detached cleanup owner did not report interruption');
}

test('HS2-CKS05J exposes the cleanup summary only after its write completes', async () => {
  const root = await mkdtemp(join(tmpdir(), 'hs2-cleanup-summary-'));
  const path = join(root, 'interrupted-summary.json');
  const { promise: opened, resolve: markOpened } = Promise.withResolvers();
  const { promise: resume, resolve: releaseWrite } = Promise.withResolvers();
  const summary = { normal: false, exited: [42] };
  const published = publishInterruptedSummary(root, summary, async (pending, data, options) => {
    await writeFile(pending, '', options);
    markOpened();
    await resume;
    await writeFile(pending, data);
  });
  try {
    await Promise.race([opened, published]);
    await expect(stat(path)).rejects.toMatchObject({ code: 'ENOENT' });
    releaseWrite();
    await published;
    expect(await readSummary(path)).toEqual(summary);
  } finally {
    releaseWrite();
    try {
      await published;
    } finally {
      await rm(root, { recursive: true, force: true });
    }
  }
});

test.each(['SIGTERM', 'SIGKILL'])(
  'HS2-NDAWVQ cleans only the cancelled fixture after %s',
  async (signal) => {
    const root = await mkdtemp(join(tmpdir(), 'hs2-ndawvq-owner-test-'));
    const { worker, ready, done } = startWorker(root, 'cancel');
    const sibling = spawn(process.execPath, ['-e', childProgram], { detached: true, stdio: 'ignore' });
    const siblingDone = new Promise((resolveDone) => sibling.once('exit', resolveDone));
    let cleaned = false;
    try {
      await writeFile(join(root, 'unrelated'), 'sentinel');
      const { data, build, cases } = await ready;
      if (windows) worker.kill(signal);
      else process.kill(-worker.pid, signal);
      await done;
      const record = await readSummary(join(data, 'interrupted-summary.json'));
      cleaned = true;
      expect(record.normal).toBe(false);
      expect(record.exited.sort()).toEqual(cases.sort());
      expect(record.signaled.SIGTERM.sort()).toEqual(cases);
      if (!windows) expect(record.signaled.SIGKILL.sort()).toEqual(cases);
      expect(record.allocatedBefore).toBeGreaterThan(0);
      expect(record.allocatedAfter).toBe(0);
      expect(record.elapsedMs).toBeLessThan(15_000);
      await expect(stat(join(data, 'owner', 'dev-bin'))).rejects.toMatchObject({ code: 'ENOENT' });
      await expect(stat(join(build, 'client'))).rejects.toMatchObject({ code: 'ENOENT' });
      expect((await stat(join(data, 'home', 'app.hs2', 'diagnostic'))).size).toBe(65536);
      expect(await readFile(join(root, 'unrelated'), 'utf8')).toBe('sentinel');
      expect(sibling.exitCode).toBeNull();
      expect(sibling.signalCode).toBeNull();
    } finally {
      if (worker.exitCode === null && worker.signalCode === null) worker.kill('SIGKILL');
      await done;
      sibling.kill('SIGKILL');
      await siblingDone;
      // Keep diagnostic output if the owner could not prove cleanup.
      if (cleaned) await rm(root, { recursive: true, force: true });
    }
  },
  45_000,
);

test('HS2-NDAWVQ normal cleanup preserves diagnostic data and removes generated output', async () => {
  const root = await mkdtemp(join(tmpdir(), 'hs2-ndawvq-owner-normal-'));
  const { worker, ready, done } = startWorker(root, 'normal');
  let cleaned = false;
  try {
    const { data, build } = await ready;
    expect(await done).toBe(0);
    cleaned = true;
    await expect(stat(build)).rejects.toMatchObject({ code: 'ENOENT' });
    await expect(stat(join(data, 'home', 'candidate-bin'))).rejects.toMatchObject({ code: 'ENOENT' });
    expect((await stat(join(data, 'home', 'app.hs2', 'diagnostic'))).size).toBe(65536);
  } finally {
    if (worker.exitCode === null && worker.signalCode === null) worker.kill('SIGKILL');
    await done;
    if (cleaned) await rm(root, { recursive: true, force: true });
  }
}, 45_000);

test('HS2-RRVHJE refuses the whole cleanup when a generated directory redirects elsewhere', async () => {
  const root = await mkdtemp(join(tmpdir(), 'hs2-rrvhje-redirect-'));
  const outside = join(root, 'unrelated');
  await mkdir(outside);
  await writeFile(join(outside, 'sentinel'), 'outside the generated roots');
  const { worker, ready, done } = startWorker(root, 'redirect');
  try {
    const { data, refusal } = await ready;
    expect(await done).toBe(0);
    expect(refusal).toBe('Fixture cleanup failed; see its private cleanup report');
    expect(await readFile(join(data, 'cleanup-failed.txt'), 'utf8')).toBe(
      'A generated fixture path was replaced or redirected\n',
    );
    expect((await lstat(join(data, 'owner', 'pinned-bin'))).isSymbolicLink()).toBe(true);
    expect(await readFile(join(data, 'home', 'candidate-bin', 'first'))).toEqual(Buffer.alloc(65536, 7));
    expect(await readFile(join(outside, 'sentinel'), 'utf8')).toBe('outside the generated roots');
  } finally {
    if (worker.exitCode === null && worker.signalCode === null) worker.kill('SIGKILL');
    await done;
    await rm(root, { recursive: true, force: true });
  }
}, 45_000);
