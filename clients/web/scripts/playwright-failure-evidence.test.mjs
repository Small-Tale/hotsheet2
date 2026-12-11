import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { afterEach, describe, expect, it, vi } from 'vitest';

import {
  caseIdentity,
  collectFailureEvidence,
  findErrorContexts,
  MAX_FILE_BYTES,
  MAX_FILES,
  parseArgs,
} from './playwright-failure-evidence.mjs';

vi.mock('node:fs', async (importOriginal) => {
  const fs = await importOriginal();
  return { ...fs, readFileSync: vi.fn(fs.readFileSync) };
});

const script = fileURLToPath(new URL('./playwright-failure-evidence.mjs', import.meta.url));
// The shape Playwright 1.63 writes (playwright/lib/errorContext.js), with synthetic content.
const context = (name, location) =>
  [
    '# Instructions',
    '',
    '- Following Playwright test failed.',
    '',
    '# Test info',
    '',
    `- Name: ${name}`,
    `- Location: ${location}`,
    '',
    '# Error details',
    '',
    '```',
    'Error: locator.click: Test timeout of 60000ms exceeded.',
    '```',
    '',
    '# Page snapshot',
    '',
    '```yaml',
    '- complementary "Ticket Inspector"',
    '```',
  ].join('\n');

const scratch = [];
function workspace() {
  const root = mkdtempSync(join(tmpdir(), 'hs2-fprqfq-'));
  scratch.push(root);
  return { results: join(root, 'results'), out: join(root, 'evidence') };
}
function failedCase(results, directory, text) {
  mkdirSync(join(results, directory), { recursive: true });
  writeFileSync(join(results, directory, 'error-context.md'), text);
  // Output beside the context that the allowlist must leave behind.
  writeFileSync(join(results, directory, 'trace.zip'), 'synthetic trace');
  writeFileSync(join(results, directory, 'test-failed-1.png'), 'synthetic image');
}
const env = { GITHUB_JOB: 'webkit-popup', GITHUB_RUN_ID: '101', GITHUB_RUN_ATTEMPT: '2', GITHUB_SHA: 'a'.repeat(40) };

afterEach(() => {
  for (const root of scratch.splice(0)) rmSync(root, { recursive: true, force: true });
});

describe('Playwright failure evidence (HS2-FPRQFQ)', () => {
  it('names the failed case from its error context', () => {
    expect(
      caseIdentity(context('[webkit] › providers.spec.ts › opens a popup', 'tests/providers.spec.ts:10:1')),
    ).toEqual({ name: '[webkit] › providers.spec.ts › opens a popup', location: 'tests/providers.spec.ts:10:1' });
    expect(caseIdentity('no test info')).toEqual({ name: null, location: null });
  });

  it('retains only each failed attempt’s error context and a manifest naming the run and case', () => {
    const { results, out } = workspace();
    failedCase(results, 'providers-opens-a-popup-webkit', context('opens a popup', 'tests/providers.spec.ts:10:1'));
    failedCase(
      results,
      'providers-opens-a-popup-webkit-retry1',
      context('opens a popup', 'tests/providers.spec.ts:10:1'),
    );
    mkdirSync(join(results, 'providers-passes-webkit'), { recursive: true });
    writeFileSync(join(results, 'providers-passes-webkit', 'trace.zip'), 'synthetic trace');

    const collected = collectFailureEvidence({ results, out, env });
    expect(collected?.cases.map((item) => item.directory)).toEqual([
      'providers-opens-a-popup-webkit',
      'providers-opens-a-popup-webkit-retry1',
    ]);
    expect(readdirSync(out).sort()).toEqual([
      'manifest.json',
      'providers-opens-a-popup-webkit',
      'providers-opens-a-popup-webkit-retry1',
    ]);
    expect(readdirSync(join(out, 'providers-opens-a-popup-webkit'))).toEqual(['error-context.md']);
    expect(readFileSync(join(out, 'providers-opens-a-popup-webkit', 'error-context.md'), 'utf8')).toContain(
      '- complementary "Ticket Inspector"',
    );
    const manifest = JSON.parse(readFileSync(join(out, 'manifest.json'), 'utf8'));
    expect(manifest).toMatchObject({
      ticket: 'HS2-FPRQFQ',
      job: 'webkit-popup',
      runId: '101',
      runAttempt: '2',
      omitted: 0,
    });
    expect(manifest.sha).toBe('a'.repeat(40));
    expect(manifest.cases[0]).toEqual({
      directory: 'providers-opens-a-popup-webkit',
      name: 'opens a popup',
      location: 'tests/providers.spec.ts:10:1',
      bytes: Buffer.byteLength(context('opens a popup', 'tests/providers.spec.ts:10:1')),
      truncated: false,
    });
  });

  it('writes nothing for a passing run or a failure before any browser case', () => {
    const { results, out } = workspace();
    expect(collectFailureEvidence({ results, out, env })).toBeNull();
    expect(existsSync(out)).toBe(false);
    mkdirSync(join(results, 'passed-case'), { recursive: true });
    writeFileSync(join(results, 'passed-case', 'trace.zip'), 'synthetic trace');
    expect(findErrorContexts(results)).toEqual([]);
    expect(collectFailureEvidence({ results, out, env })).toBeNull();
    expect(existsSync(out)).toBe(false);
  });

  it('bounds each file and the number of files', () => {
    const { results, out } = workspace();
    const large = `${context('large', 'tests/a.spec.ts:1:1')}\n${'x'.repeat(MAX_FILE_BYTES)}`;
    failedCase(results, 'a-large', large);
    for (let index = 0; index < MAX_FILES + 2; index += 1)
      failedCase(
        results,
        `b-case-${String(index).padStart(2, '0')}`,
        context(`case ${index}`, `tests/b.spec.ts:${index}:1`),
      );

    const collected = collectFailureEvidence({ results, out, env });
    expect(collected?.cases).toHaveLength(MAX_FILES);
    expect(collected?.omitted).toBe(3);
    expect(collected?.cases[0]).toMatchObject({ directory: 'a-large', name: 'large', truncated: true });
    const kept = readFileSync(join(out, 'a-large', 'error-context.md'), 'utf8');
    expect(kept.length).toBeLessThan(MAX_FILE_BYTES + 200);
    expect(kept).toMatch(/\[truncated at \d+ of \d+ bytes \(HS2-FPRQFQ\)\]\n$/);
  });

  it('retains an oversized context without reading the whole source (HS2-YK07TA)', () => {
    const { results, out } = workspace();
    const large = `${context('oversized', 'tests/a.spec.ts:1:1')}\n${'x'.repeat(MAX_FILE_BYTES)}`;
    failedCase(results, 'a-large', large);
    failedCase(results, 'b-normal', context('normal', 'tests/b.spec.ts:2:1'));

    const collected = collectFailureEvidence({ results, out, env });
    expect(vi.mocked(readFileSync).mock.calls.map(([path]) => path)).not.toContain(
      join(results, 'a-large', 'error-context.md'),
    );
    expect(collected?.cases).toMatchObject([
      { name: 'oversized', location: 'tests/a.spec.ts:1:1', bytes: Buffer.byteLength(large), truncated: true },
      { name: 'normal', location: 'tests/b.spec.ts:2:1', truncated: false },
    ]);
  });

  it('rejects incomplete arguments and keeps the caller’s verdict from the command line', () => {
    expect(() => parseArgs(['--results', 'r'])).toThrow(/required/);
    expect(() => parseArgs(['--bogus', 'x'])).toThrow(/usage/);
    expect(parseArgs(['--results', 'r', '--out', 'o', '--job', 'j'])).toEqual({ results: 'r', out: 'o', job: 'j' });
    const { results, out } = workspace();
    failedCase(results, 'case', context('fails', 'tests/a.spec.ts:2:1'));
    const ran = spawnSync(process.execPath, [script, '--results', results, '--out', out], {
      encoding: 'utf8',
      env: {},
    });
    expect(ran.status).toBe(0);
    expect(ran.stdout).toContain('Retained tests/a.spec.ts:2:1');
    const empty = spawnSync(process.execPath, [script, '--results', join(results, 'missing'), '--out', out], {
      encoding: 'utf8',
      env: {},
    });
    expect(empty.status).toBe(0);
    expect(empty.stdout).toContain('No Playwright error context to retain.');
    const misuse = spawnSync(process.execPath, [script], { encoding: 'utf8', env: {} });
    expect(misuse.status).toBe(0);
    expect(misuse.stdout).toContain('::warning::');
  });
});
