import test from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const scripts = dirname(fileURLToPath(import.meta.url));

/** Whether a script test creates temp dirs without ever removing one (HS2-K7W2N0). */
export const leaksTempDirs = (source) => /\bmkdtemp(Sync)?\(/u.test(source) && !/\brm(Sync)?\(/u.test(source);

test('HS2-K7W2N0 the leak check flags mkdtemp without a removal', ROOT_TEST_OPTIONS, () => {
  assert.equal(leaksTempDirs("const root = mkdtempSync(join(tmpdir(), 'x-'));"), true);
  assert.equal(leaksTempDirs("const root = fs.mkdtempSync('x');"), true);
  assert.equal(leaksTempDirs("mkdtempSync('x'); after(() => rmSync(root, { recursive: true }));"), false);
  assert.equal(leaksTempDirs("await mkdtemp('x'); await rm(root, { recursive: true });"), false);
  assert.equal(leaksTempDirs('writeFileSync(path, text);'), false);
});

test('HS2-K7W2N0 every script test that creates temp dirs removes them', ROOT_TEST_OPTIONS, () => {
  const leaking = readdirSync(scripts)
    .filter((name) => name.endsWith('.test.mjs'))
    .filter((name) => leaksTempDirs(readFileSync(join(scripts, name), 'utf8')));
  assert.deepEqual(leaking, [], 'remove each temp root, for example in an after() hook');
});
