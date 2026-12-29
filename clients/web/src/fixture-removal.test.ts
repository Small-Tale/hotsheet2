import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { afterEach, expect, test } from 'vitest';

import { remainingEntries, removeFixtureTree } from '../tests/fixture-removal';

const refusal = (code: string) => Object.assign(new Error(`${code}: refused`), { code });
const roots: string[] = [];

afterEach(async () => {
  for (const root of roots.splice(0)) await rm(root, { recursive: true, force: true });
});

test('HS2-ZPG6YY retries a closing handle and records each refusal with what remained', async () => {
  const outcomes = [refusal('ENOTEMPTY'), refusal('EBUSY'), undefined];
  const sleeps: number[] = [];
  const retries: string[] = [];
  let removals = 0;
  await removeFixtureTree('fixture', {
    remove: async () => {
      const outcome = outcomes[removals++];
      if (outcome) throw outcome;
    },
    list: async () => (removals === 1 ? ['Channel Alpha.hs2/', 'Channel Alpha.hs2/held.json'] : []),
    sleep: async (ms) => {
      sleeps.push(ms);
    },
    onRetry: (description) => retries.push(description),
  });
  expect(removals).toBe(3);
  expect(sleeps).toEqual([100, 200]);
  expect(retries).toEqual([
    'ENOTEMPTY on attempt 1 of 7; remaining: Channel Alpha.hs2/, Channel Alpha.hs2/held.json',
    'EBUSY on attempt 2 of 7; remaining: none',
  ]);
});

test('HS2-ZPG6YY fails with the remaining entries when a handle outlives the bound', async () => {
  let removals = 0;
  const sleeps: number[] = [];
  const failure = removeFixtureTree('fixture', {
    attempts: 3,
    remove: async () => {
      removals++;
      throw refusal('ENOTEMPTY');
    },
    list: async () => ['Channel Alpha.hs2/', 'Channel Alpha.hs2/leaked.lock'],
    sleep: async (ms) => {
      sleeps.push(ms);
    },
  });
  await expect(failure).rejects.toThrow(
    'Fixture removal failed (HS2-ZPG6YY): ENOTEMPTY on attempt 3 of 3; remaining: Channel Alpha.hs2/, Channel Alpha.hs2/leaked.lock',
  );
  expect(removals).toBe(3);
  expect(sleeps).toEqual([100, 200]);
});

test('HS2-ZPG6YY fails at once on an error a closing handle cannot cause', async () => {
  let removals = 0;
  const failure = removeFixtureTree('fixture', {
    remove: async () => {
      removals++;
      throw refusal('EACCES');
    },
    sleep: async () => {
      throw new Error('must not wait');
    },
  });
  await expect(failure).rejects.toThrow('EACCES: refused');
  expect(removals).toBe(1);
  const plain = removeFixtureTree('fixture', {
    remove: async () => {
      throw new Error('no code');
    },
  });
  await expect(plain).rejects.toThrow('no code');
});

test('HS2-ZPG6YY lists remaining entries relative to the root and removes a real tree', async () => {
  const root = await mkdtemp(join(tmpdir(), 'hs2-zpg6yy-'));
  roots.push(root);
  await mkdir(join(root, 'Channel Alpha.hs2', 'tickets'), { recursive: true });
  await writeFile(join(root, 'Channel Alpha.hs2', 'tickets', 'one.md'), 'synthetic');
  expect((await remainingEntries(root)).sort()).toEqual([
    'Channel Alpha.hs2/',
    'Channel Alpha.hs2/tickets/',
    'Channel Alpha.hs2/tickets/one.md',
  ]);
  expect(await remainingEntries(join(root, 'missing'))).toEqual([]);
  await removeFixtureTree(root);
  expect(await remainingEntries(root)).toEqual([]);
});

test('HS2-ZPG6YY lists at most twenty remaining entries', async () => {
  const root = await mkdtemp(join(tmpdir(), 'hs2-zpg6yy-'));
  roots.push(root);
  for (let index = 0; index < 25; index++) await writeFile(join(root, `file-${index}`), 'synthetic');
  expect(await remainingEntries(root)).toHaveLength(20);
});
