#!/usr/bin/env node
// HS2-9PHHHS: opt-in local replay of one attributed batch CI test.
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { failureKey, MARKER, validateManifest } from './ci-failure-attribution.mjs';
import { command } from './ci-completion-proposal.mjs';
import { reportCases } from './gate-case-rerun.mjs';
import { playwrightOutcomes } from './test-profile.mjs';

const SCRIPT = fileURLToPath(import.meta.url);
const VITEST_REPORTER = fileURLToPath(new URL('./ci-bisect-vitest-reporter.mjs', import.meta.url));
const SHA = /^[a-f0-9]{40}$/i;
const SLUG = /^[A-Z][A-Z0-9]*-[A-Z0-9]{6}$/;
const REPLAY_PATH = /^[A-Za-z0-9_@%+.,/-]+$/;
const NEXTEST_ID = /^[A-Za-z0-9_:./ -]+$/;
const OPTIONS = {
  manifest: { type: 'string' },
  check: { type: 'string' },
  file: { type: 'string' },
  project: { type: 'string', default: '.' },
  cwd: { type: 'string', default: '.' },
  engine: { type: 'string', default: 'chromium' },
  'timeout-ms': { type: 'string', default: '900000' },
  'follow-up': { type: 'string' },
  'run-id': { type: 'string' },
  store: { type: 'string' },
  cli: { type: 'string' },
  help: { type: 'boolean' },
};

const escapeRegex = (text) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

function relativePath(value) {
  return REPLAY_PATH.test(value) && value.split('/').every((part) => part && part !== '.' && part !== '..');
}

export function parseCheck(text, replayFile) {
  if (!text || text.length > 1024 || /[\r\n\0]/.test(text))
    throw new Error('Provide one explicit test identity in --check');
  const split = text.indexOf(':');
  const framework = text.slice(0, split);
  const test = text.slice(split + 1);
  if (framework === 'nextest') {
    const [binary, ...nameParts] = test.split(' ');
    const name = nameParts.join(' ');
    if (binary && name && !replayFile && NEXTEST_ID.test(binary) && NEXTEST_ID.test(name))
      return { framework, test, binary, name };
  } else if (['node-test', 'vitest', 'playwright'].includes(framework)) {
    const delimiter = framework === 'playwright' ? ' › ' : ' > ';
    const at = test.indexOf(delimiter);
    const reported = test.slice(0, at).replaceAll('\\', '/');
    const file = replayFile ?? reported;
    const name = test.slice(at + delimiter.length);
    if (at > 0 && relativePath(file) && (reported === file || reported.endsWith(`/${file}`)) && name.trim())
      return { framework, test, file, name };
  }
  throw new Error('Use an attributed nextest, node-test, vitest or Playwright test identity with a portable path');
}

function git(cwd, args) {
  const result = spawnSync('git', args, {
    cwd,
    env: { ...withoutGitRepositoryEnv(process.env), GIT_NO_REPLACE_OBJECTS: '1' },
    encoding: 'utf8',
  });
  if (result.status !== 0) throw new Error(`Git ${args[0]} could not verify or open the replay checkout`);
  return result.stdout.trim();
}

/** Match each reviewed shipping commit to a contiguous straight-line range ending at the recorded head. */
export function batchHistory(manifest, project) {
  validateManifest(manifest);
  if (typeof manifest.shipping_sha !== 'string' || !SHA.test(manifest.shipping_sha))
    throw new Error('The batch manifest must name its full shipping_sha');
  const head = manifest.shipping_sha.toLowerCase();
  const owners = new Map();
  for (const { slug, shipping_commits } of manifest.tickets) {
    if (!SLUG.test(slug) || !shipping_commits.length)
      throw new Error('Each batch ticket needs a slug and shipping commits');
    for (const original of shipping_commits) {
      const sha = original.toLowerCase();
      if (owners.has(sha)) throw new Error('Each shipping commit must have one batch owner');
      owners.set(sha, slug);
    }
  }
  const commits = git(project, ['rev-list', '--first-parent', '--parents', `--max-count=${owners.size}`, head])
    .split('\n')
    .map((line) => line.split(' '));
  if (commits.length !== owners.size || commits.some(([sha, parent, extra]) => !owners.has(sha) || !parent || extra))
    throw new Error('Batch shipping commits must be a contiguous, merge-free range ending at shipping_sha');
  const base = commits.at(-1)[1];
  return { base, head, commits: commits.reverse().map(([sha]) => ({ sha, ticket: owners.get(sha) })) };
}

/** Establish both endpoints before bisecting. Missing or interrupted tests produce no boundary. */
export async function bisectBatch(history, trial) {
  const { base, head, commits } = history;
  const checked = [];
  const probe = async (sha) => {
    const { outcome, reason } = await trial(sha);
    checked.push({ sha, outcome, ...(reason ? { reason } : {}) });
    return outcome;
  };
  if ((await probe(base)) !== 'pass')
    return { status: 'inconclusive', reason: 'base did not pass the selected case', checked };
  if ((await probe(head)) !== 'fail')
    return { status: 'inconclusive', reason: 'head did not reproduce the selected case failure', checked };
  let good = -1;
  let bad = commits.length - 1;
  while (bad - good > 1) {
    const middle = Math.floor((good + bad) / 2);
    const outcome = await probe(commits[middle].sha);
    if (outcome === 'pass') good = middle;
    else if (outcome === 'fail') bad = middle;
    else
      return {
        status: 'inconclusive',
        reason: 'an intermediate revision did not yield a complete case outcome',
        checked,
      };
  }
  return { status: 'first-bad', ...commits[bad], previous: good < 0 ? base : commits[good].sha, checked };
}

/** A test-only Node reporter keeps exact case identity separate from file-level runner errors. */
export default async function* nodeReporter(source) {
  for await (const { type, data } of source) {
    if (!['test:pass', 'test:fail'].includes(type) || data.details?.type !== 'test') continue;
    yield `${JSON.stringify({ name: data.name, file: data.file, outcome: data.skip || data.todo ? 'skip' : type === 'test:pass' ? 'pass' : 'fail' })}\n`;
  }
}

function isolatedEnv(scratch) {
  const env = withoutGitRepositoryEnv(process.env);
  for (const key of Object.keys(env)) {
    if (/^(HOTSHEET_|PLAYWRIGHT_|NEXTEST_)|^(CI|CARGO_TARGET_DIR|CARGO_BUILD_BUILD_DIR)$/.test(key)) delete env[key];
  }
  return {
    ...env,
    CARGO_TARGET_DIR: join(scratch, 'checkout', 'target'),
    FORCE_COLOR: '0',
    HOTSHEET_HOME: join(scratch, 'home'),
    HOTSHEET_NATIVE_SECRETS: 'deny',
  };
}

/** Limit each invocation and stop only its own process group when canceled. */
function runChild(file, args, { cwd, env, signal, timeout }) {
  if (signal.aborted) return Promise.resolve({ interrupted: true });
  return new Promise((done) => {
    const child = spawn(file, args, { cwd, env, detached: true, stdio: ['ignore', 'pipe', 'ignore'] });
    const chunks = [];
    let size = 0;
    let interrupted = false;
    const stop = () => {
      if (interrupted) return;
      interrupted = true;
      if (!child.pid) return;
      if (process.platform === 'win32') {
        spawnSync('taskkill', ['/pid', String(child.pid), '/t', '/f'], { stdio: 'ignore', timeout: 5000 });
      } else {
        try {
          process.kill(-child.pid, 'SIGKILL');
        } catch (error) {
          if (error.code !== 'ESRCH') child.kill('SIGKILL');
        }
      }
    };
    const timer = setTimeout(stop, timeout);
    signal.addEventListener('abort', stop, { once: true });
    child.on('error', stop);
    child.stdout.on('data', (chunk) => {
      size += chunk.length;
      if (size > 8 * 1024 * 1024) stop();
      else chunks.push(chunk);
    });
    child.on('close', (status, killed) => {
      clearTimeout(timer);
      signal.removeEventListener('abort', stop);
      done({ status, interrupted: interrupted || Boolean(killed), output: Buffer.concat(chunks).toString('utf8') });
    });
  });
}

function npm(args, options) {
  // Only fixed install and fixture-build arguments reach the Windows command shim.
  return process.platform === 'win32'
    ? runChild(options.env.ComSpec || 'cmd.exe', ['/d', '/s', '/c', `npm.cmd ${args.join(' ')}`], options)
    : runChild('npm', args, options);
}

export function outcomeFromRun(check, run, cwd, report) {
  const unknown = (reason) => ({ outcome: 'unknown', reason });
  if (run.interrupted) return unknown('runner was interrupted or exceeded its output or time limit');
  let cases;
  try {
    if (check.framework === 'node-test') {
      cases = run.output
        .trim()
        .split('\n')
        .filter(Boolean)
        .map((line) => JSON.parse(line));
      cases = cases.filter(
        (entry) =>
          typeof entry.file === 'string' &&
          relative(cwd, entry.file).replaceAll('\\', '/') === check.file &&
          entry.name === check.name,
      );
    } else if (check.framework === 'vitest') {
      const result = JSON.parse(readFileSync(report, 'utf8'));
      if (!result.complete) return unknown('Vitest reported an interrupted run or unhandled error');
      cases = result.cases.filter((entry) => entry.outcome !== 'skip');
      if (cases[0]?.name !== check.name || relative(cwd, cases[0].file).replaceAll('\\', '/') !== check.file)
        cases = [];
      if (cases.some((entry) => entry.outcome === 'unknown'))
        return unknown('Vitest did not report one finished attempt');
    } else {
      const body = readFileSync(report, 'utf8');
      if (check.framework === 'nextest') {
        if (!/<\/testsuites>\s*$/.test(body)) return unknown('Nextest report was incomplete');
        if (/<(?:flakyFailure|flakyError|rerunFailure)\b/.test(body)) return unknown('Nextest reported a retry');
      } else {
        const result = JSON.parse(body);
        if (result.errors?.length) return unknown('Playwright reported a runner error');
        if (result.stats?.flaky || playwrightOutcomes(result).filter((entry) => entry.outcome !== 'skip').length !== 1)
          return unknown('Playwright did not report one finished attempt');
      }
      cases = reportCases(check.framework, body, cwd);
      cases = cases?.filter((entry) => entry.outcome !== 'skip');
      cases = cases?.length === 1 && cases[0].selector ? cases : [];
      if (check.framework === 'nextest' && cases[0]?.key !== check.test) cases = [];
      if (
        check.framework === 'playwright' &&
        !cases[0]?.key?.match(new RegExp(`^[^|]*\\|${escapeRegex(check.file)}:[0-9]+\\|${escapeRegex(check.name)}$`))
      )
        cases = [];
    }
  } catch {
    return unknown('fresh runner report could not be read');
  }
  if (cases.length !== 1) return unknown('the report did not identify one matching case');
  if (cases[0].outcome === 'pass' && run.status === 0) return { outcome: 'pass' };
  const failedStatus = check.framework === 'nextest' ? 100 : 1;
  if (cases[0].outcome === 'fail' && run.status === failedStatus) return { outcome: 'fail' };
  return unknown('selected case was skipped, interrupted, or disagreed with the runner exit');
}

function trialRunner(scratch, check, { cwd: subdirectory, engine, timeout, signal }) {
  const repo = join(scratch, 'checkout');
  const prepared = new Map();
  const env = isolatedEnv(scratch);
  return async (sha) => {
    if (signal.aborted) return { outcome: 'unknown', reason: 'replay canceled' };
    const unknown = (reason) => ({ outcome: 'unknown', reason });
    try {
      git(repo, ['checkout', '--detach', '--quiet', sha]);
      const cwd = join(repo, subdirectory);
      if (realpathSync(cwd) !== cwd) return unknown('runner working directory is redirected');
      if (check.file && realpathSync(join(cwd, check.file)) !== join(cwd, check.file))
        return unknown('selected test file is redirected');
      const common = { cwd, env, signal, timeout };
      const exactName = `^${escapeRegex(check.name)}$`;
      if (check.framework === 'node-test') {
        const preload = join(repo, 'scripts/root-test-reads-preload.mjs');
        const rootReadTracking = subdirectory === '.' && existsSync(preload) ? ['--import', preload] : [];
        const result = await runChild(
          process.execPath,
          [
            '--test',
            ...rootReadTracking,
            `--test-reporter=${SCRIPT}`,
            `--test-name-pattern=${exactName}`,
            '--',
            check.file,
          ],
          common,
        );
        return outcomeFromRun(check, result, cwd);
      }
      if (check.framework === 'nextest') {
        const report = join(env.CARGO_TARGET_DIR, 'nextest/default/junit.xml');
        rmSync(report, { force: true });
        const result = await runChild(
          'cargo',
          [
            'nextest',
            'run',
            '--all-features',
            '--profile',
            'default',
            '--test-threads',
            '1',
            '--retries',
            '0',
            '-E',
            `binary_id(=${check.binary}) & test(=${check.name})`,
          ],
          common,
        );
        return outcomeFromRun(check, result, cwd, report);
      }
      // A private package install stays reusable only while its package metadata and lockfile match.
      for (const packageRoot of new Set([repo, cwd])) {
        const lockfile = join(packageRoot, 'package-lock.json');
        if (!existsSync(lockfile)) {
          if (prepared.has(packageRoot)) return unknown('the package lock changed from present to absent');
          continue;
        }
        const key = `${readFileSync(join(packageRoot, 'package.json'), 'utf8')}\0${readFileSync(lockfile, 'utf8')}`;
        if (prepared.get(packageRoot) === key) continue;
        const installed = await npm(['ci', '--prefer-offline', '--no-audit', '--no-fund'], {
          ...common,
          cwd: packageRoot,
        });
        if (installed.interrupted || installed.status !== 0)
          return unknown('locked package dependencies could not be installed');
        prepared.set(packageRoot, key);
      }
      if (!prepared.size) return unknown('no package lock was available to prepare the runner');
      const report = join(scratch, 'case.json');
      rmSync(report, { force: true });
      if (check.framework === 'vitest') {
        const result = await runChild(
          process.execPath,
          [
            'node_modules/vitest/vitest.mjs',
            'run',
            `--reporter=${VITEST_REPORTER}`,
            '--retry=0',
            `--testNamePattern=${exactName}`,
            '--',
            check.file,
          ],
          { ...common, env: { ...env, HOTSHEET_BISECT_VITEST_REPORT: report } },
        );
        return outcomeFromRun(check, result, cwd, report);
      }
      const config = JSON.parse(readFileSync(join(cwd, 'package.json'), 'utf8'));
      if (config.scripts?.['test:fixtures']) {
        const fixtures = await npm(['run', 'test:fixtures'], common);
        if (fixtures.interrupted || fixtures.status !== 0) return unknown('browser fixture build did not complete');
      }
      const titleSuffix = new RegExp(`(?:^| )${escapeRegex(check.name.replaceAll(' › ', ' '))}$`).source;
      const result = await runChild(
        process.execPath,
        [
          'node_modules/@playwright/test/cli.js',
          'test',
          `(?:^|/)${escapeRegex(check.file)}$`,
          '--grep',
          titleSuffix,
          '--browser',
          engine,
          '--workers=1',
          '--retries=0',
          '--reporter=json',
        ],
        { ...common, env: { ...env, PLAYWRIGHT_JSON_OUTPUT_NAME: report } },
      );
      return outcomeFromRun(check, result, cwd, report);
    } catch {
      return unknown('checkout or runner inputs were unavailable');
    }
  };
}

function openFollowUp(options, manifest, check) {
  if (!options['follow-up'] && !options.store && !options['run-id']) return null;
  if (!SLUG.test(options['follow-up'] ?? '') || !options.store || !/^[0-9]+$/.test(options['run-id'] ?? ''))
    throw new Error('Recording requires --follow-up <slug>, --store <directory> and --run-id <CI run>');
  const store = realpathSync(resolve(options.store));
  const cli = options.cli ?? process.env.HOTSHEET_CLI ?? 'hotsheet-cli';
  const run = (args, note) => {
    const result = command(cli, ['-C', store, ...args], store, note);
    if (result.status !== 0) throw new Error(`Hot Sheet could not ${args[0]} the selected attribution follow-up`);
    return result.stdout;
  };
  const show = () => run(['show', options['follow-up']]);
  const attribution = failureKey(options['run-id'], { ...check, kind: 'test' });
  const validate = (text) => {
    const body = text.split('<!-- hotsheet:body:begin -->')[1]?.split('<!-- hotsheet:body:end -->')[0];
    if (!body?.includes(`\n${MARKER} ${attribution}\n`) || !body.includes(`**Batch:** \`${manifest.batch_id}\``))
      throw new Error('The selected follow-up does not match this batch, run and case');
  };
  validate(show());
  return (result) => {
    const text = show();
    validate(text);
    const marker = `ci-bisect: ${attribution} ${manifest.shipping_sha.toLowerCase()} ${result.sha}`;
    const notes = text.split('<!-- hotsheet:notes:begin -->')[1] ?? '';
    if (notes.split('\n').includes(marker)) return 'existing';
    const note = [
      '## On-demand CI bisect',
      '',
      `The first observed failing shipping commit was \`${result.sha}\` (${result.ticket}).`,
      `Its immediately preceding commit \`${result.previous}\` passed the same selected case locally.`,
      'This result leads the attribution for the selected case. It assumes a stable pass-to-fail transition across the batch.',
      '',
      marker,
    ].join('\n');
    run(['edit', options['follow-up'], '--note-file', '-'], note);
    return 'recorded';
  };
}

export async function main(args = process.argv.slice(2)) {
  const { values: options } = parseArgs({ args, options: OPTIONS, strict: true });
  if (options.help) {
    console.log(
      'Usage: node scripts/ci-bisect.mjs --manifest <batch.json> --check <attributed-test-id> [--project <checkout>] [--cwd <package>] [--file <package-relative file>] [--engine chromium|firefox|webkit] [--timeout-ms <duration>] [--follow-up <slug> --store <store> --run-id <run>]',
    );
    return 0;
  }
  if (!options.manifest) throw new Error('--manifest is required');
  if (options.cwd !== '.' && !relativePath(options.cwd)) throw new Error('--cwd must be inside the replay checkout');
  if (!['chromium', 'firefox', 'webkit'].includes(options.engine)) throw new Error('Choose one Playwright engine');
  const timeout = Number(options['timeout-ms']);
  if (!Number.isInteger(timeout) || timeout < 1 || timeout > 2_147_483_647)
    throw new Error('Choose a positive timeout in milliseconds');
  const manifest = JSON.parse(readFileSync(options.manifest, 'utf8'));
  const check = parseCheck(options.check, options.file);
  const project = realpathSync(resolve(options.project));
  const history = batchHistory(manifest, project);
  const record = openFollowUp(options, manifest, check);
  const scratch = realpathSync(mkdtempSync(join(tmpdir(), 'hotsheet-ci-bisect-')));
  const control = new AbortController();
  const stop = () => control.abort();
  process.on('SIGINT', stop);
  process.on('SIGTERM', stop);
  try {
    mkdirSync(join(scratch, 'home'));
    git(scratch, ['clone', '--shared', '--no-checkout', '--quiet', '--', project, join(scratch, 'checkout')]);
    git(join(scratch, 'checkout'), ['remote', 'remove', 'origin']);
    const result = await bisectBatch(
      history,
      trialRunner(scratch, check, { ...options, timeout, signal: control.signal }),
    );
    const recorded = record && result.status === 'first-bad' && !control.signal.aborted ? record(result) : null;
    console.log(
      JSON.stringify(
        { batch: manifest.batch_id, base: history.base, head: history.head, check: options.check, ...result, recorded },
        null,
        2,
      ),
    );
    return control.signal.aborted ? 130 : result.status === 'first-bad' ? 0 : 2;
  } finally {
    process.removeListener('SIGINT', stop);
    process.removeListener('SIGTERM', stop);
    rmSync(scratch, { recursive: true, force: true });
  }
}

if (process.argv[1] && resolve(process.argv[1]) === SCRIPT) {
  main()
    .then((code) => {
      process.exitCode = code;
    })
    .catch((error) => {
      console.error(error.message);
      process.exitCode = 1;
    });
}
