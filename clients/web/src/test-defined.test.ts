import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import { defined } from './test-defined';

describe('HS2-SZ8J5G defined', () => {
  it('returns present values unchanged, including falsy ones and null', () => {
    const row = { id: 'a' };
    expect(defined([row][0])).toBe(row);
    expect(defined(0)).toBe(0);
    expect(defined('')).toBe('');
    expect(defined(false)).toBe(false);
    expect(defined(null)).toBeNull();
  });

  it('fails with a readable message when an indexed read is missing', () => {
    const rows: string[] = [];
    expect(() => defined(rows[0])).toThrow('Expected value to be defined');
    expect(() => defined(rows[3], 'the fourth row')).toThrow('Expected the fourth row to be defined');
  });
});

describe('HS2-SZ8J5G TypeScript strictness policy', () => {
  it.each(['../tsconfig.json', '../../../spikes/kerf-webawesome/tsconfig.json'])(
    '%s keeps strict and noUncheckedIndexedAccess',
    (path) => {
      const config = JSON.parse(readFileSync(new URL(path, import.meta.url), 'utf8')) as {
        compilerOptions: Record<string, unknown>;
      };
      expect(config.compilerOptions).toMatchObject({ strict: true, noUncheckedIndexedAccess: true });
    },
  );
});
