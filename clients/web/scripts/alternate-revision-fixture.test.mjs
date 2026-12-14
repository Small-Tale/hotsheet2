import { resolve } from 'node:path';

import { describe, expect, it, vi } from 'vitest';

import { alternateRevisionFixture } from './alternate-revision-fixture.mjs';

function harness({ stale = false, failure } = {}) {
  let revision;
  const execute = vi.fn(async (command, args, options) => {
      if (command === 'cargo') {
        if (failure) throw failure;
        revision = options.env.HOT_SHEET_BUILD_REVISION;
        return { stdout: '' };
      }
      return { stdout: JSON.stringify({ build_revision: stale ? 'stale' : revision }) };
    }),
    assertServer = vi.fn(),
    assertCli = vi.fn();
  return { execute, assertServer, assertCli };
}

describe('HS2-GBNYX0 alternate-revision fixture', () => {
  it('keeps ordinary outputs and environment intact and asks Cargo to check freshness on every run', async () => {
    const root = resolve('synthetic-repo'),
      environment = {
        CARGO_TARGET_DIR: 'custom-target',
        CARGO_BUILD_BUILD_DIR: 'ordinary-intermediates',
        HOT_SHEET_BUILD_REVISION: 'inherited',
      },
      calls = harness(),
      first = await alternateRevisionFixture(root, 'source-sha256:normal', { environment, ...calls }),
      second = await alternateRevisionFixture(root, 'source-sha256:normal', { environment, ...calls });
    expect(first).toEqual(second);
    expect(first.revision).not.toBe('source-sha256:normal');
    expect(first.revision).not.toMatch(/^source-sha256:/);
    expect(calls.execute.mock.calls.filter(([command]) => command === 'cargo')).toHaveLength(2);
    expect(calls.execute.mock.calls.filter(([command]) => command !== 'cargo').map(([, args]) => args)).toEqual([
      ['--revision-status'],
      ['--revision-status'],
    ]);
    const [, args, options] = calls.execute.mock.calls[0];
    expect(args).toContain('hotsheet-aitools/test-permission-vault');
    expect(options.env.CARGO_TARGET_DIR).toBe(resolve(root, 'custom-target/alternate-revision'));
    expect(options.env.CARGO_BUILD_BUILD_DIR).toBe(options.env.CARGO_TARGET_DIR);
    expect(environment).toEqual({
      CARGO_TARGET_DIR: 'custom-target',
      CARGO_BUILD_BUILD_DIR: 'ordinary-intermediates',
      HOT_SHEET_BUILD_REVISION: 'inherited',
    });
    expect(calls.assertServer).toHaveBeenCalledWith(first.binaries.HOTSHEET_SERVER_BIN);
    expect(calls.assertCli).toHaveBeenCalledWith(first.binaries.HOTSHEET_CLI_BIN);
    const changed = await alternateRevisionFixture(root, 'source-sha256:changed', { environment, ...calls });
    expect(changed.revision).not.toBe(first.revision);
  });

  it('rejects a stale artifact even when the build command succeeds', async () => {
    await expect(
      alternateRevisionFixture(resolve('synthetic-repo'), 'normal', harness({ stale: true })),
    ).rejects.toThrow(/did not embed/);
  });

  it('does not probe or reuse an old artifact after a failed build', async () => {
    const calls = harness({ failure: new Error('compile failed') });
    await expect(alternateRevisionFixture(resolve('synthetic-repo'), 'normal', calls)).rejects.toThrow(
      'compile failed',
    );
    expect(calls.execute).toHaveBeenCalledTimes(1);
    expect(calls.assertServer).not.toHaveBeenCalled();
  });

  it('refuses an unknown normal revision before starting a build', async () => {
    const calls = harness();
    await expect(alternateRevisionFixture(resolve('synthetic-repo'), '', calls)).rejects.toThrow(/must report/);
    expect(calls.execute).not.toHaveBeenCalled();
  });

  it('rejects a compiled artifact without isolated fixture capabilities', async () => {
    const calls = harness();
    calls.assertServer.mockImplementation(() => {
      throw new Error('fixture isolation missing');
    });
    await expect(alternateRevisionFixture(resolve('synthetic-repo'), 'normal', calls)).rejects.toThrow(
      'fixture isolation missing',
    );
    expect(calls.execute).toHaveBeenCalledTimes(1);
    expect(calls.assertCli).not.toHaveBeenCalled();
  });
});
