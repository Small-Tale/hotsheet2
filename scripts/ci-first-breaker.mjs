import { createHash } from 'node:crypto';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';
import { command, GATE_EVENTS, readCompleteManagedHistory } from './ci-gate.mjs';

const sha = /^[a-f0-9]{40}$/;
const repositorySlug = '[A-Za-z0-9][A-Za-z0-9-]*/[A-Za-z0-9_.-]+?';
const githubOrigin = new RegExp(
  `^(?:https://github\\.com/|ssh://git@github\\.com/|git@github\\.com:)(${repositorySlug})(?:\\.git)?$`,
  'i',
);
const red = new Set(['failure', 'timed_out', 'startup_failure', 'action_required']);
const workflowLimit = 100;
const historyLimit = 20_000;
const zero = '0'.repeat(40);

/** HS2-EBZ0CS: public CI needs no credential. An explicit environment token never consults the keychain. */
async function fetchRuns(origin) {
  if (!new RegExp(`^${repositorySlug}$`).test(origin)) throw new Error('Invalid GitHub repository.');
  const endpoint = new URL(`https://api.github.com/repos/${origin}/actions/workflows/ci.yml/runs`);
  endpoint.search = new URLSearchParams({ branch: 'main', per_page: String(workflowLimit) });
  const headers = { accept: 'application/vnd.github+json', 'x-github-api-version': '2026-03-10' };
  if (process.env.GH_TOKEN) headers.authorization = `Bearer ${process.env.GH_TOKEN}`;
  const response = await fetch(endpoint, { headers, redirect: 'error', signal: AbortSignal.timeout(10_000) });
  if (!response.ok) throw new Error('GitHub could not provide full main CI history.');
  const { workflow_runs: runs } = await response.json();
  if (!Array.isArray(runs)) throw new Error('Invalid GitHub workflow run list.');
  return runs.map((run) => ({
    databaseId: run.id,
    workflowName: run.name,
    event: run.event,
    headBranch: run.head_branch,
    headSha: run.head_sha,
    status: run.status,
    conclusion: run.conclusion,
    updatedAt: run.updated_at,
  }));
}

export function validateCiFirstBreaker(value) {
  if (
    !value ||
    typeof value !== 'object' ||
    Object.keys(value).length !== 2 ||
    !Number.isInteger(value.max_red_batches) ||
    value.max_red_batches < 1 ||
    value.max_red_batches > 100 ||
    !Number.isInteger(value.max_red_minutes) ||
    value.max_red_minutes < 1 ||
    value.max_red_minutes > 10_080
  )
    throw new Error('Invalid CI First circuit breaker thresholds (HS2-KW2R9T).');
}

/**
 * CI First protects only the first-parent main history. A newer green commit
 * covers older red commits. A rerun of one SHA contributes its latest verdict.
 */
export function ciFirstBreakerState(runs, firstParents, limits, now, recorded = null) {
  if (!Array.isArray(runs) || !firstParents.length || firstParents.some((head) => !sha.test(head)))
    throw new Error('Full main CI history is unavailable.');
  const positions = new Map(firstParents.map((head, index) => [head, index]));
  const remembered = new Map(recorded?.failures.map((entry) => [entry.head, entry.firstRed]));
  const latch = recorded?.held ?? null;
  const completed = [];
  for (const run of runs) {
    if (
      !run ||
      typeof run.workflowName !== 'string' ||
      typeof run.headBranch !== 'string' ||
      typeof run.event !== 'string' ||
      typeof run.status !== 'string'
    )
      throw new Error('A full CI run has incomplete workflow identity.');
    if (
      run?.workflowName !== 'CI' ||
      run.headBranch !== 'main' ||
      !GATE_EVENTS.has(run.event) ||
      run.status !== 'completed' ||
      (run.conclusion !== 'success' && !red.has(run.conclusion))
    )
      continue;
    const finished = Date.parse(run.updatedAt);
    if (!positions.has(run.headSha) || !Number.isFinite(finished) || !Number.isSafeInteger(run.databaseId))
      throw new Error('A full main CI result has no confirmed local main ancestry or completion time.');
    completed.push({
      head: run.headSha,
      position: positions.get(run.headSha),
      passed: run.conclusion === 'success',
      id: run.databaseId,
      finished,
    });
  }
  if (!completed.length) throw new Error('No completed qualifying full main CI result is available.');
  const byCommit = new Map();
  const compare = (left, right) => left.finished - right.finished || left.id - right.id;
  for (const entry of completed.sort(compare)) {
    const previous = byCommit.get(entry.head);
    const lastGreen = entry.passed ? entry.finished : previous?.lastGreen;
    const carried = remembered.get(entry.head);
    const firstRed = previous && !previous.passed && !entry.passed ? previous.firstRed : entry.finished;
    byCommit.set(entry.head, {
      ...entry,
      lastGreen,
      firstRed:
        carried !== undefined && (lastGreen === undefined || lastGreen < carried)
          ? Math.min(firstRed, carried)
          : firstRed,
    });
  }
  const ordered = [...byCommit.values()].sort((left, right) => left.position - right.position);
  const firstGreen = ordered.findIndex((run) => run.passed);
  const failures = firstGreen === -1 ? ordered : ordered.slice(0, firstGreen);
  const green = ordered[firstGreen];
  if (
    recorded?.failures.some(
      ({ head }) =>
        !byCommit.has(head) && (!green || positions.get(head) === undefined || green.position > positions.get(head)),
    )
  )
    throw new Error('An earlier red main CI result is missing without a covering green run.');
  const observed = failures.map(({ head, firstRed }) => ({ head, firstRed }));
  const trip = (reason) => {
    const latest = failures[0];
    const latchedPosition = latch && positions.get(latch.head);
    const boundary =
      latest &&
      (!latch ||
        latest.position < latchedPosition ||
        (latest.position === latchedPosition && compare(latest, latch) >= 0))
        ? { head: latest.head, id: latest.id, finished: latest.finished }
        : latch;
    return { status: 'tripped', reason, record: { version: 1, failures: observed, held: boundary } };
  };
  if (latch) {
    const latchedPosition = positions.get(latch.head);
    if (latchedPosition === undefined) throw new Error('The CI First recovery commit is outside known main history.');
    const covers =
      green && (green.position < latchedPosition || (green.position === latchedPosition && compare(green, latch) > 0));
    if (!covers || failures.length) return trip('A covering full main CI success is still required.');
    return { status: 'clear', record: null };
  }
  if (failures.length >= limits.max_red_batches) return trip('Too many distinct main commits have failed full CI.');
  const firstFailure = Math.min(...failures.map((run) => run.firstRed));
  if (now - firstFailure >= limits.max_red_minutes * 60_000)
    return trip('Full main CI has remained red beyond the configured time limit.');
  if (firstGreen === -1 && runs.length >= workflowLimit)
    throw new Error('The bounded CI history does not contain a covering green run.');
  return { status: 'clear', record: observed.length ? { version: 1, failures: observed, held: null } : null };
}

function recoveryRecord(git, readGit, origin) {
  const ref = 'refs/hotsheet/ci-first-breaker/' + createHash('sha256').update(origin.toLowerCase()).digest('hex');
  const found = git(['show-ref', '--exists', ref]);
  if (found.status === 2) return { ref, oid: zero, value: null };
  if (found.status !== 0) throw new Error('The local CI First recovery record is unavailable.');
  if (git(['symbolic-ref', '--quiet', ref]).status !== 1)
    throw new Error('The local CI First recovery record must be a direct ref.');
  const oid = readGit(['rev-parse', '--verify', ref]);
  if (!sha.test(oid)) throw new Error('The local CI First recovery record is invalid.');
  const value = JSON.parse(readGit(['cat-file', 'blob', oid]));
  const validHold = (hold) =>
    hold === null || (hold && sha.test(hold.head) && Number.isSafeInteger(hold.id) && Number.isFinite(hold.finished));
  if (
    value?.version !== 1 ||
    !validHold(value.held) ||
    !Array.isArray(value.failures) ||
    value.failures.length > workflowLimit ||
    value.failures.some((entry) => !entry || !sha.test(entry.head) || !Number.isFinite(entry.firstRed))
  )
    throw new Error('The local CI First recovery record is invalid.');
  return { ref, oid, value };
}

export function observeCiFirstBreaker(repo, limits, { run = command, now = Date.now(), persist = true } = {}) {
  validateCiFirstBreaker(limits);
  try {
    const invoke = (binary, args, options) =>
      run(binary, args, { cwd: repo, timeout: 12_000, maxBuffer: 2 * 1024 * 1024, ...options });
    const read = (result) => {
      if (result.status !== 0) throw new Error('Git or GitHub could not provide full main CI history.');
      return result.stdout.trim();
    };
    const localEnv = { ...withoutGitRepositoryEnv(process.env), GIT_NO_LAZY_FETCH: '1', GIT_ALLOW_PROTOCOL: '' };
    const git = (args, input) => invoke('git', ['--no-replace-objects', ...args], { env: localEnv, input });
    const readGit = (args, input) => read(git(args, input));
    const origin = githubOrigin.exec(readGit(['remote', 'get-url', '--all', 'origin']))?.[1];
    const pushOrigin = githubOrigin.exec(readGit(['remote', 'get-url', '--all', '--push', 'origin']))?.[1];
    if (!origin || origin.toLowerCase() !== pushOrigin?.toLowerCase())
      throw new Error('The effective origin fetch and push URLs must name the same GitHub repository.');
    // The dedicated Node process uses its bundled trust roots. Do not inherit
    // NODE_OPTIONS, OS trust flags, proxy configuration, or credential helpers.
    const env = {
      GH_TOKEN: process.env.GH_TOKEN || process.env.GITHUB_TOKEN || '',
      ...(process.env.SystemRoot ? { SystemRoot: process.env.SystemRoot } : {}),
    };
    const runs = JSON.parse(
      read(invoke(process.execPath, ['--use-bundled-ca', fileURLToPath(import.meta.url), origin], { env })),
    );
    const history = readCompleteManagedHistory(repo, () =>
      readGit(['rev-list', '--first-parent', '--max-count=' + historyLimit, 'refs/remotes/origin/main']).split('\n'),
    );
    const stored = recoveryRecord(git, readGit, origin);
    const verdict = ciFirstBreakerState(runs, history, limits, now, stored.value);
    if (persist && JSON.stringify(verdict.record) !== JSON.stringify(stored.value)) {
      if (verdict.record) {
        const oid = readGit(['hash-object', '-w', '--stdin'], JSON.stringify(verdict.record));
        if (!sha.test(oid)) throw new Error('Could not write the CI First recovery record.');
        readGit(['update-ref', '--no-deref', stored.ref, oid, stored.oid]);
      } else {
        readGit(['update-ref', '--no-deref', '-d', stored.ref, stored.oid]);
      }
    }
    return { ...verdict, main: history[0] };
  } catch (error) {
    return {
      status: 'unavailable',
      reason: error instanceof SyntaxError ? 'GitHub returned invalid full CI evidence.' : error.message,
    };
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    console.log(JSON.stringify(await fetchRuns(process.argv[2])));
  } catch {
    // Request errors can include credentials supplied by the caller. Keep the child output generic.
    console.error('Could not read the configured GitHub full CI workflow.');
    process.exitCode = 1;
  }
}
