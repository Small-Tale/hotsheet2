import { execFile } from 'node:child_process';
import { mkdir, mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

import { expect, it } from 'vitest';

import { cargoDebugBinary } from './cargo-debug-binary.mjs';
import { withoutGitRepositoryEnv } from './repository-env.mjs';
import {
  isolateAiToolProbes,
  isolateLaunchedSession,
  isolateMachineHome,
  isolateNativeSecrets,
} from './test-ai-tool-isolation.mjs';

const run = promisify(execFile);
const cli = cargoDebugBinary(fileURLToPath(new URL('../../../', import.meta.url)), 'hotsheet-cli');

function isolatedEnv(home) {
  const env = withoutGitRepositoryEnv(process.env);
  isolateLaunchedSession(env);
  isolateMachineHome(home, env);
  isolateAiToolProbes(env);
  isolateNativeSecrets(env);
  Reflect.deleteProperty(env, 'HOTSHEET_STORE');
  Reflect.deleteProperty(env, 'HOTSHEET_RESOURCE_CLAIM_TOKEN');
  Reflect.deleteProperty(env, 'GIT_TRACE2_EVENT');
  return {
    ...env,
    HOME: home,
    USERPROFILE: home,
    GIT_ALLOW_PROTOCOL: 'file',
    GIT_CONFIG_GLOBAL: join(home, 'gitconfig'),
    GIT_CONFIG_NOSYSTEM: '1',
    GIT_TERMINAL_PROMPT: '0',
    GIT_AUTHOR_NAME: 'Resource claim fixture',
    GIT_AUTHOR_EMAIL: 'fixture@example.invalid',
    GIT_COMMITTER_NAME: 'Resource claim fixture',
    GIT_COMMITTER_EMAIL: 'fixture@example.invalid',
  };
}

async function resource(cwd, env, args) {
  const command = 'resource ' + args.slice(0, 2).join(' ');
  const output = await run(cli, ['resource', ...args], { cwd, env, timeout: 10_000 }).then(
    ({ stdout }) => ({ code: 0, stdout }),
    (error) => {
      if (!Number.isInteger(error.code)) throw new Error(`${command} did not exit normally`);
      return { code: error.code, stdout: error.stdout };
    },
  );
  // The actual CLI returns JSON for both grants and refusals. Keep raw tokens out of diagnostics.
  try {
    return { exit: output.code, answer: JSON.parse(output.stdout) };
  } catch {
    throw new Error(`${command} exited ${output.code} without valid JSON`);
  }
}

async function transportReads(trace) {
  const commands = (await readFile(trace, 'utf8'))
    .trim()
    .split('\n')
    .map((line) => JSON.parse(line))
    .filter(({ event }) => event === 'start');
  return commands.flatMap(({ argv }) => argv.filter((arg) => ['ls-remote', 'fetch', 'push'].includes(arg)));
}

it('HS2-699W50 rejects a held positive Git-ref wait without polling the remote', async () => {
  const root = await mkdtemp(join(tmpdir(), 'hotsheet-git-ref-no-wait-'));
  const bare = join(root, 'remote.git');
  const first = join(root, 'first');
  const second = join(root, 'second');
  const firstHome = join(root, 'first-home');
  const secondHome = join(root, 'second-home');
  const firstEnv = isolatedEnv(firstHome);
  const secondEnv = isolatedEnv(secondHome);
  const target = 'synthetic-vm/instance';
  const marker = `refs/hotsheet/resource-claims/${target}`;
  const git = async (cwd, env, args) => (await run('git', args, { cwd, env, timeout: 10_000 })).stdout.trim();
  const readMarker = () => git(root, firstEnv, ['--git-dir', bare, 'for-each-ref', '--format=%(objectname)', marker]);
  const release = (cwd, env, token) => resource(cwd, { ...env, HOTSHEET_RESOURCE_CLAIM_TOKEN: token }, ['release']);
  let firstToken;
  let secondToken;
  try {
    await mkdir(firstHome);
    await mkdir(secondHome);
    await git(root, firstEnv, ['init', '--bare', '--initial-branch=main', bare]);
    await git(root, firstEnv, ['clone', '--', bare, first]);
    await git(first, firstEnv, ['commit', '--allow-empty', '-m', 'Synthetic resource fixture']);
    await git(first, firstEnv, ['push', 'origin', 'main']);
    await git(root, secondEnv, ['clone', '--', bare, second]);

    for (const [repo, env] of [
      [first, firstEnv],
      [second, secondEnv],
    ]) {
      const add = await resource(repo, env, [
        'backend',
        'add',
        'shared',
        '--kind',
        'git-ref',
        '--setting',
        `repository=${repo}`,
        '--setting',
        'remote=origin',
      ]);
      expect(add.exit).toBe(0);
      const bind = await resource(repo, env, ['namespace', 'bind', 'synthetic-vm', '--backend', 'shared']);
      expect(bind.exit).toBe(0);
    }

    const acquire = ['acquire', target, '--duration', '60s'];
    const claimed = await resource(first, firstEnv, acquire);
    firstToken = claimed.answer.renewal_token;
    expect(claimed.exit).toBe(0);
    expect(claimed.answer.guarantee).toBe('exclusive_with_fencing');
    expect(claimed.answer.claim_id).toEqual(expect.any(String));
    const before = await readMarker();
    expect(before).toMatch(/^[a-f0-9]+$/);

    const now = await resource(second, secondEnv, [...acquire, '--wait', '0s']);
    expect(now.exit).not.toBe(0);
    expect(now.answer.code).toBe('wait_timeout');
    expect(now.answer.holder.claim_id).toBe(claimed.answer.claim_id);

    // Both arms start from the same warm clone. A positive held wait may do the ordinary
    // authoritative read, but must not issue any additional Git checks or change the marker.
    const immediateTrace = join(root, 'immediate-trace.jsonl');
    const positiveTrace = join(root, 'positive-trace.jsonl');
    const immediate = await resource(second, { ...secondEnv, GIT_TRACE2_EVENT: immediateTrace }, acquire);
    expect(immediate.exit).not.toBe(0);
    expect(immediate.answer.code).toBe('held_by');
    expect(immediate.answer.holder.claim_id).toBe(claimed.answer.claim_id);
    const positive = await resource(second, { ...secondEnv, GIT_TRACE2_EVENT: positiveTrace }, [
      ...acquire,
      '--wait',
      '30s',
    ]);
    expect(positive.exit).not.toBe(0);
    expect(positive.answer.code).toBe('unsupported');
    expect(positive.answer.error).toContain('a Git remote cannot signal a release');
    expect(positive.answer.error).toContain('upstash-redis');
    expect(await transportReads(immediateTrace)).toEqual(['ls-remote']);
    expect(await transportReads(positiveTrace)).toEqual(['ls-remote']);
    expect(await readMarker()).toBe(before);

    expect((await release(first, firstEnv, firstToken)).exit).toBe(0);
    firstToken = undefined;
    expect(await readMarker()).toBe('');
    const next = await resource(second, secondEnv, acquire);
    secondToken = next.answer.renewal_token;
    expect(next.exit).toBe(0);
    expect(next.answer.guarantee).toBe('exclusive_with_fencing');
    expect(next.answer.claim_id).not.toBe(claimed.answer.claim_id);
    expect(await readMarker()).toMatch(/^[a-f0-9]+$/);
    expect((await release(second, secondEnv, secondToken)).exit).toBe(0);
    secondToken = undefined;
    expect(await readMarker()).toBe('');
  } finally {
    try {
      if (firstToken) await release(first, firstEnv, firstToken);
      if (secondToken) await release(second, secondEnv, secondToken);
    } finally {
      await rm(root, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
    }
  }
}, 45_000);
