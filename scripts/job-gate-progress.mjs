import { createHash } from 'node:crypto';
import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { spawnSync } from 'node:child_process';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { JobProgress } from './job-progress.mjs';

const identity = (stage) => `${stage.cwd}::${stage.command}`;
export const gateJobKey = (checks) =>
  `check.sh@${createHash('sha256')
    .update(JSON.stringify(checks.map(identity)))
    .digest('hex')}`;

/** HS2-E6Z4TE: spawn errors can carry arguments and machine-local paths. */
function jobLaunchError(error) {
  const basename = typeof error?.path === 'string' ? error.path.split(/[/\\]/).at(-1) : '';
  const executable = /^[A-Za-z0-9._+-]{1,80}$/.test(basename) ? basename : 'CLI executable';
  const code =
    typeof error?.code === 'string' && /^[A-Z][A-Z0-9_]{0,31}$/.test(error.code) ? error.code : 'unknown error';
  return new Error(`Could not launch the check Job using ${executable} (${code}).`);
}

export function launchGateJob(repo, checks, args, { env = process.env, spawn = spawnSync } = {}) {
  const local = join(repo, 'target', 'debug', process.platform === 'win32' ? 'hotsheet-cli.exe' : 'hotsheet-cli');
  const cli = env.HOTSHEET_CLI ?? (existsSync(local) ? local : 'hotsheet-cli');
  const key = gateJobKey(checks);
  const ticketIndex = args.indexOf('--ticket');
  const ticket = ticketIndex >= 0 ? args[ticketIndex + 1] : undefined;
  const childArgs = [
    'job',
    'run',
    '--title',
    'Repository checks',
    '--kind',
    'check',
    '--job-key',
    key,
    '--checkout',
    repo,
    ...(ticket ? ['--ticket', ticket] : []),
    '--',
    process.execPath,
    join(repo, 'scripts', 'local-gate.mjs'),
    ...args.filter((arg) => arg !== '--job'),
    '--job-plan-key',
    key,
  ];
  const options = { cwd: repo, env: withoutGitRepositoryEnv(env), stdio: 'inherit' };
  let result;
  try {
    result = spawn(cli, childArgs, options);
  } catch (error) {
    throw jobLaunchError(error);
  }
  if (result.error) throw jobLaunchError(result.error);
  return result.status ?? 1;
}

export function gateJobProgress(checks, expectedKey, write, now = Date.now()) {
  if (expectedKey !== gateJobKey(checks))
    throw new Error('Job check plan changed before launch; refusing a different plan.');
  const progress = new JobProgress(write);
  const known = checks.every((stage) => Number.isFinite(stage.estimateMs) && stage.estimateMs >= 0);
  const eta_ms = known ? now + checks.reduce((sum, stage) => sum + stage.estimateMs, 0) : undefined;
  const report = (stage, status) =>
    progress.suite(identity(stage), `${stage.cwd}: ${stage.command}`, {
      status,
      total: 1,
      passed: status === 'succeeded' ? 1 : 0,
      failed: status === 'failed' ? 1 : 0,
      skipped: status === 'skipped' ? 1 : 0,
      eta_ms,
      unit: 'checks',
    });
  for (const stage of checks) report(stage, 'pending');
  return { report };
}
