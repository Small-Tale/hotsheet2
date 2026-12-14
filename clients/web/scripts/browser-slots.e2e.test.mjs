// HS2-M6TZB5: the browser slot pool across separate processes, through the real debug
// hotsheet-cli and its local resource-claim backend in an isolated machine home. Each holder is a
// disposable Node process that stands in for a browser; no browser starts. Synthetic data only.
import { execFile, spawn } from 'node:child_process';
import { existsSync, mkdtempSync, readdirSync, rmSync, watch, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

import { afterAll, describe, expect, it } from 'vitest';

import { BROWSER_SLOT_NAMESPACE } from './browser-slots.mjs';
import { cargoDebugBinary } from './cargo-debug-binary.mjs';

const cli = cargoDebugBinary(fileURLToPath(new URL('../../../', import.meta.url)), 'hotsheet-cli');
const module = new URL('./browser-slots.mjs', import.meta.url).href;
const home = mkdtempSync(join(tmpdir(), 'hotsheet-browser-slots-'));
const children = [];

afterAll(() => {
  for (const child of children) if (child.exitCode === null) child.kill('SIGKILL');
  rmSync(home, { recursive: true, force: true });
});

/** A holder process: takes a WebKit slot, says which, and releases it when told to on stdin. */
function holder(leaseMs = 120_000) {
  const program = `
import { acquireBrowserSlot } from ${JSON.stringify(module)};
const slot = await acquireBrowserSlot({ engine: 'webkit', leaseMs: ${leaseMs}, purpose: 'e2e' });
console.log('acquired ' + slot.resource + ' ' + Date.now());
process.stdin.setEncoding('utf8');
process.stdin.once('data', async () => { await slot.release(); console.log('released ' + Date.now()); process.exit(0); });
`;
  const child = spawn(process.execPath, ['--input-type=module', '-e', program], {
    env: {
      ...process.env,
      CI: '',
      HOTSHEET_HOME: home,
      HOTSHEET_CLI_BIN: cli,
      HOTSHEET_WEBKIT_SLOTS: '1',
      HOTSHEET_BROWSER_SLOTS: '',
      HOTSHEET_BROWSER_SLOTS_HELD: '',
    },
    stdio: ['pipe', 'pipe', 'pipe'],
  });
  children.push(child);
  let output = '';
  const lines = [];
  const waiters = [];
  child.stdout.setEncoding('utf8');
  child.stdout.on('data', (chunk) => {
    output += chunk;
    for (const line of output.split('\n').slice(0, -1)) lines.push(line);
    output = output.slice(output.lastIndexOf('\n') + 1);
    for (const waiter of waiters.splice(0)) waiter();
  });
  let stderr = '';
  child.stderr.on('data', (chunk) => (stderr += chunk));
  const line = (prefix) =>
    new Promise((done, fail) => {
      const check = () => {
        const found = lines.find((entry) => entry.startsWith(prefix));
        if (found) return done(Number(found.split(' ').at(-1)));
        if (child.exitCode !== null) return fail(new Error(`holder exited without ${prefix}: ${stderr}`));
        waiters.push(check);
      };
      child.once('exit', () => waiters.length && check());
      check();
    });
  return { child, line, has: (prefix) => lines.some((entry) => entry.startsWith(prefix)) };
}

// HS2-SCFX6P: the local backend stages a dotfile, then publishes the waiter atomically.
async function waitForPublishedWaiter(directory, signal) {
  let watcher;
  let abort;
  try {
    await new Promise((resolve, reject) => {
      signal.throwIfAborted();
      abort = () => reject(signal.reason);
      watcher = watch(directory, () => {
        try {
          if (readdirSync(directory).some((name) => !name.startsWith('.'))) resolve();
        } catch (error) {
          reject(error);
        }
      });
      watcher.on('error', reject);
      signal.addEventListener('abort', abort, { once: true });
    });
  } finally {
    watcher?.close();
    if (abort) signal.removeEventListener('abort', abort);
  }
}

describe.skipIf(!existsSync(cli) || process.platform === 'win32')('browser slots across processes (HS2-M6TZB5)', () => {
  it('lets one holder at a time take a one-slot pool and hands it over on release', async ({ signal }) => {
    const first = holder();
    const firstAt = await first.line('acquired webkit-1');
    const waiters = join(home, 'resource-claims', 'namespaces', BROWSER_SLOT_NAMESPACE, 'waiters');
    expect(readdirSync(waiters)).toEqual([]);
    const registered = waitForPublishedWaiter(waiters, signal);
    const second = holder();
    await registered;
    expect(second.has('acquired')).toBe(false);
    first.child.stdin.write('release\n');
    const releasedAt = await first.line('released');
    const secondAt = await second.line('acquired webkit-1');
    expect(secondAt).toBeGreaterThanOrEqual(firstAt);
    expect(secondAt).toBeGreaterThanOrEqual(releasedAt - 50);
    second.child.stdin.write('release\n');
    await second.line('released');
  }, 60_000);

  it('frees the slot of a crashed holder when its lease lapses', async () => {
    const crashed = holder(3_000);
    await crashed.line('acquired webkit-1');
    crashed.child.kill('SIGKILL');
    const killedAt = Date.now();
    const next = holder();
    const nextAt = await next.line('acquired webkit-1');
    // Nothing released the slot: the waiter got it only once the 3 s lease ran out.
    expect(nextAt - killedAt).toBeGreaterThan(500);
    expect(nextAt - killedAt).toBeLessThan(30_000);
    next.child.stdin.write('release\n');
    await next.line('released');
  }, 60_000);
});

it('isolates default and manual WebKit groups in the same one-worker run (HS2-FBHPYH)', async () => {
  const directory = mkdtempSync(join(tmpdir(), 'hotsheet-browser-worker-groups-'));
  const source = (relative) => JSON.stringify(fileURLToPath(new URL(relative, import.meta.url)));
  try {
    writeFileSync(
      join(directory, '01-default.spec.ts'),
      `import { test } from ${source('../node_modules/@playwright/test/index.mjs')};
         test('default group', ({ browserName }, { workerIndex }) => {
           console.log('DEFAULT_WORKER=' + workerIndex + ':' + browserName);
         });`,
    );
    writeFileSync(
      join(directory, '02-manual.spec.ts'),
      `import { manualWebKitTest } from ${source('../tests/browser-slot.ts')};
         manualWebKitTest('manual group', ({ manualWebKit, browserName }, { workerIndex }) => {
           if (typeof manualWebKit.launch !== 'function') throw new Error('missing manual launch');
           console.log('MANUAL_WORKER=' + workerIndex + ':' + browserName);
         });`,
    );
    const runner = fileURLToPath(new URL('../node_modules/playwright/cli.js', import.meta.url));
    const { stdout } = await promisify(execFile)(
      process.execPath,
      [runner, 'test', '--browser=webkit', '--workers=1', '--retries=0', '--reporter=line'],
      { cwd: directory, timeout: 30_000 },
    );
    const defaultWorker = stdout.match(/DEFAULT_WORKER=(\d+):webkit/)?.[1];
    const manualWorker = stdout.match(/MANUAL_WORKER=(\d+):webkit/)?.[1];
    expect(defaultWorker).toBeDefined();
    expect(manualWorker).toBeDefined();
    expect(manualWorker).not.toBe(defaultWorker);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}, 40_000);
