// HS2-BND42N: one local main writer from preflight through gate, push and confirmation.
// HS2-GT57BQ: the same window reserves a ci-staged integrator's push to its integration branch
// (`--staged`) and its fast-forward of main to an exact green staged SHA (`--promote`).
import { randomUUID, createHash } from 'node:crypto';
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, lstatSync, readFileSync, realpathSync, statSync } from 'node:fs';
import { loadavg } from 'node:os';
import { basename, dirname, isAbsolute, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { isDeepStrictEqual } from 'node:util';
import { exactCoveringRun, readCompleteManagedHistory, requireCompleteManagedHistory } from './ci-gate.mjs';
import { completionIntentRecord, completionPublicationMapping } from './integration-record.mjs';
import { parseMainPushArgs, validStagingBranch } from './main-integration-options.mjs';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';

const project = resolve(fileURLToPath(new URL('..', import.meta.url)));
const ref = 'refs/hotsheet/main-integration-window';
const publicationRef = 'refs/hotsheet/integration-owner';
const publicationIdentityRef = 'refs/hotsheet/local-integration-owner';
const completionAcquisitionRefs = 'refs/hotsheet/local-completion-acquisitions';
const mainRef = 'refs/heads/main';
const stagingRef = 'refs/heads/integration';
const zero = '0'.repeat(40);
const legacyOwnerHistoryLimit = 64;
const immutableObjects = ['--no-replace-objects'];
const leaseMs = 120_000;
// HS2-RXYJ6G: tests shorten the renewal interval; production keeps 20 s against the 120 s lease.
const heartbeatMs = Number(process.env.HOTSHEET_MAIN_WINDOW_HEARTBEAT_MS) || 20_000;
const fullSha = /^[0-9a-f]{40}$/i;
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

// HS2-QP2AM2: a Git process that could not start or did not finish within its timeout says nothing
// about the reservation itself. On macOS a host-wide stall in first-launch assessment (syspolicyd)
// has made every exec, even `git rev-parse`, take over a minute.
export class TransientGitError extends Error {}

function transientMessage(args, error, signal) {
  const cause = error?.code === 'ETIMEDOUT' ? 'did not finish within 10 s' : (error?.message ?? `stopped by ${signal}`);
  return (
    `git ${args[0]} ${cause}; the host may be stalling process launches ` +
    '(on macOS, check syspolicyd CPU; see HS2-QP2AM2)'
  );
}

function git(repo, args, input) {
  const result = spawnSync('git', args, {
    cwd: repo,
    env: withoutGitRepositoryEnv(process.env),
    input,
    encoding: 'utf8',
    timeout: 10_000,
    maxBuffer: 1024 * 1024,
  });
  if (result.error || result.signal) throw new TransientGitError(transientMessage(args, result.error, result.signal));
  if (result.status !== 0) throw new Error(`git ${args[0]} failed: ${result.stderr.trim()}`);
  return result.stdout.trim();
}

function gitResult(repo, args) {
  return spawnSync('git', args, {
    cwd: repo,
    env: withoutGitRepositoryEnv(process.env),
    encoding: 'utf8',
    timeout: 10_000,
  });
}

function commonDir(repo) {
  return realpathSync(resolve(repo, git(repo, ['rev-parse', '--git-common-dir'])));
}

function linkedStore(checkout) {
  const link = join(checkout, '.hotsheet2', 'store');
  if (!existsSync(link)) return null;
  const store = readFileSync(link, 'utf8').trim();
  if (!isAbsolute(store)) throw new Error('The .hotsheet2/store link must contain an absolute store path');
  return store;
}

// HS2-67N8SJ: a linked worktree has no `.hotsheet2/store` link of its own, so it uses the
// shipping checkout's (the Git common directory's parent) before falling back to the repo.
export function selectedSourceStore(repo, explicit, shipping = () => dirname(commonDir(repo))) {
  if (explicit) return resolve(explicit);
  const own = linkedStore(repo);
  if (own) return own;
  const root = shipping();
  if (root && realpathSync(root) !== realpathSync(repo)) return linkedStore(root) ?? repo;
  return repo;
}

/** HS2-67N8SJ: the headless recovery named whenever the pool's ids do not match. */
export function identityRepairHint(shipping = '<repo>', sourceStore = '<store>') {
  return (
    `if the checkout or its ticket store moved, run \`hotsheet-cli -C '${sourceStore}' coordination ` +
    `--project '${shipping}' repair-identity --dry-run\`, then without --dry-run to migrate a proven pool`
  );
}

// HS2-GT57BQ: a promotion pushes a recorded SHA, not the checkout, so it needs no clean HEAD.
function promotionSnapshot(repo, sha) {
  if (gitResult(repo, ['cat-file', '-e', `${sha}^{commit}`]).status !== 0)
    throw new Error(`Promotion commit ${sha} is not in this repository; fetch the staging branch first`);
  return { head: sha, tree: git(repo, ['rev-parse', `${sha}^{tree}`]) };
}

function snapshot(repo, requested = 'HEAD') {
  const head = git(repo, ['rev-parse', 'HEAD']);
  const tree = git(repo, ['rev-parse', 'HEAD^{tree}']);
  const selected = git(repo, ['rev-parse', requested]);
  if (head !== selected) throw new Error('Push source is no longer the checked-out HEAD');
  if (git(repo, ['status', '--porcelain', '--untracked-files=normal']))
    throw new Error('Main integration requires a clean checkout');
  return { head, tree };
}

// HS2-BYDMV4: only acquisition may wait for an unresolved, physically present ref.
class UnresolvedWindowError extends Error {}

export function readWindow(repo, query = gitResult) {
  // HS2-W110HQ: release/replacement may follow this lookup; only read its immutable oid.
  const args = ['rev-parse', '--verify', '--quiet', ref];
  let resolved = query(repo, args);
  // HS2-822EVF: a transient Git read failure during a long gate must not discard its
  // reservation. A second read still has to resolve the exact ref and token below.
  if (resolved.error || resolved.signal || (resolved.status !== 0 && (resolved.status !== 1 || resolved.stderr)))
    resolved = query(repo, args);
  if (resolved.error || resolved.signal)
    throw new TransientGitError(
      `Cannot read main integration ref: ${transientMessage(args, resolved.error, resolved.signal)}`,
    );
  if (resolved.status !== 0 && resolved.status !== 1)
    throw new Error(`Cannot read main integration ref: ${resolved.stderr?.trim() ?? `exit ${resolved.status}`}`);
  if (resolved.status === 1) {
    if (resolved.stderr) throw new Error(`Cannot read main integration ref: ${resolved.stderr.trim()}`);
    if (resolved.stdout) throw new Error('Cannot read main integration ref: unexpected lookup output');
    // No OID was captured. Git's typed existence result distinguishes absence from quiet corruption.
    const exists = query(repo, ['show-ref', '--exists', ref]);
    if (exists.error || exists.signal || exists.stdout)
      throw new Error('Cannot determine main integration ref existence');
    // Status 2 has ordinary diagnostic stderr; use the typed status, never its message language.
    if (exists.status === 2) {
      // Git can call a directory at this loose-ref path missing. It still blocks
      // zero-OID acquisition, so reject that physical collision explicitly.
      const path = resolve(repo, git(repo, ['rev-parse', '--git-path', ref]));
      try {
        lstatSync(path);
        throw new Error('Main integration ref path exists although Git reports it missing');
      } catch (error) {
        if (error?.code !== 'ENOENT') throw error;
      }
      return null;
    }
    if (exists.status === 0 && !exists.stderr)
      throw new UnresolvedWindowError('Main integration ref exists but its reservation is unresolved');
    throw new Error(
      'Cannot determine main integration ref existence; Git show-ref --exists support and a readable ref database are required',
    );
  }
  if (resolved.status !== 0) throw new Error('Cannot read main integration ref');
  const oid = resolved.stdout.trim();
  if (!fullSha.test(oid)) throw new Error('Cannot read main integration ref: invalid object id');
  const value = JSON.parse(git(repo, ['cat-file', 'blob', oid]));
  if (
    value.version !== 1 ||
    !value.token ||
    !Number.isInteger(value.pid) ||
    value.pid <= 0 ||
    !Number.isFinite(value.expiresAt) ||
    !['gating', 'ready'].includes(value.phase) ||
    !fullSha.test(value.head) ||
    !fullSha.test(value.tree) ||
    (value.skipTests !== undefined && typeof value.skipTests !== 'boolean') ||
    (value.ciFirst !== undefined && typeof value.ciFirst !== 'boolean') ||
    !/^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(value.remote) ||
    !['main', 'staged', 'promote'].includes(value.mode ?? 'main') ||
    ((value.mode ?? 'main') === 'staged'
      ? !value.target?.startsWith('refs/heads/') || !validStagingBranch(value.target.slice(11))
      : value.target !== 'refs/heads/main') ||
    (value.phase === 'ready' &&
      (!Array.isArray(value.gateArgs) ||
        !value.gateArgs.every((arg) => typeof arg === 'string') ||
        !(value.oldTip === null || fullSha.test(value.oldTip))))
  )
    throw new Error('Invalid main integration record; inspect the Git ref before recovery');
  return { oid, value };
}

function writeWindow(repo, oldOid, value) {
  const blob = git(repo, ['hash-object', '-w', '--stdin'], `${JSON.stringify(value)}\n`);
  const result = gitResult(repo, ['-c', 'core.filesRefLockTimeout=1000', 'update-ref', ref, blob, oldOid ?? zero]);
  if (result.status === 0) return { oid: blob, value };
  if ((readWindow(repo)?.oid ?? null) !== (oldOid ?? null)) return null;
  throw new Error(`Cannot update main integration ref: ${result.stderr?.trim() || 'unknown Git error'}`);
}

function deleteWindow(repo, window) {
  const result = gitResult(repo, ['-c', 'core.filesRefLockTimeout=1000', 'update-ref', '-d', ref, window.oid]);
  if (result.status !== 0 && readWindow(repo)?.oid === window.oid)
    throw new Error('Cannot release main integration ref');
}

/** Whether a heartbeat failure can wait for the next tick: a transient Git launch failure while the
 * last successful renewal still outlasts one more heartbeat interval (HS2-QP2AM2). */
export function heartbeatTolerates(error, expiresAt, now, interval = heartbeatMs) {
  return error instanceof TransientGitError && expiresAt - now > interval;
}

function alive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return error.code === 'EPERM';
  }
}

function assertOwner(repo, token, phase) {
  const current = readWindow(repo);
  // HS2-RXYJ6G: name the failed condition, so a stopped gate says why.
  const reason = !current
    ? 'the reservation ref is missing'
    : current.value.token !== token
      ? 'another owner replaced the reservation'
      : current.value.expiresAt <= Date.now()
        ? `the reservation expired ${Date.now() - current.value.expiresAt} ms ago`
        : !alive(current.value.pid)
          ? `the reserving process ${current.value.pid} is gone`
          : phase && current.value.phase !== phase
            ? `the reservation phase is ${current.value.phase}, not ${phase}`
            : null;
  if (reason) throw new Error(`Main integration reservation was lost or expired: ${reason}`);
  return current;
}

function renew(repo, token) {
  const current = assertOwner(repo, token);
  const updated = writeWindow(repo, current.oid, { ...current.value, expiresAt: Date.now() + leaseMs });
  if (!updated) throw new Error('Main integration reservation changed during renewal');
  return updated;
}

async function acquire(repo, options) {
  const token = randomUUID();
  const started = Date.now();
  let unresolved = false;
  while (Date.now() - started < 10 * 60_000) {
    try {
      const current = readWindow(repo);
      unresolved = false;
      if (!current || current.value.expiresAt <= Date.now()) {
        const selected =
          options.mode === 'promote' ? promotionSnapshot(repo, options.promote) : snapshot(repo, options.source);
        const written = writeWindow(repo, current?.oid, {
          version: 1,
          token,
          pid: process.pid,
          expiresAt: Date.now() + leaseMs,
          phase: 'gating',
          remote: options.remote,
          target: options.target,
          head: selected.head,
          tree: selected.tree,
          gateArgs: options.gateArgs,
          skipTests: options.skipTests,
          ciFirst: options.ciFirst === true,
          identity: options.identity,
          assignment: options.assignment,
          assignments: options.assignments,
          standalone: options.standalone,
          sourceStore: options.sourceStore,
          mode: options.mode,
        });
        if (written) return written;
      }
    } catch (error) {
      if (!(error instanceof UnresolvedWindowError)) throw error;
      unresolved = true;
    }
    await sleep(1000);
  }
  throw new Error(
    unresolved
      ? 'Timed out resolving the main integration reservation ref; inspect the ref for corruption before recovery'
      : 'Timed out waiting for the local main integration window',
  );
}

function assertSnapshot(repo, value) {
  if (value.mode === 'promote') {
    promotionSnapshot(repo, value.head);
    return;
  }
  const current = snapshot(repo, value.head);
  if (current.head !== value.head || current.tree !== value.tree)
    throw new Error('Checked-out main changed during integration');
}

/**
 * HS2-GT57BQ: what a ci-staged integrator may push. `staged` sends the opened batch to the
 * integration branch; `promote` fast-forwards main to a green staged batch's exact SHA; a plain
 * main push is serial fallback, allowed only while the batch circuit breaker is tripped.
 */
function authorizeStaged(state, value, ledger) {
  const mode = value.mode ?? 'main';
  const strategy = state.integrator.strategy;
  if (mode !== 'main' && strategy !== 'ci-staged') throw new Error(`--${mode} needs a ci-staged integrator`);
  if (strategy !== 'ci-staged') return;
  if (mode === 'promote') {
    const green = Object.values(ledger?.batches ?? {}).find(
      (batch) => batch?.state === 'green' && batch.staging?.staged_commit === value.head,
    );
    if (!green) throw new Error(`No green staged batch has staged commit ${value.head}; promotion refused`);
    return;
  }
  if (mode === 'main' && !ledger?.breaker?.tripped)
    throw new Error(
      'A ci-staged integrator reaches main only through --promote of a green staged SHA, or serially while its circuit breaker is tripped',
    );
}

export function authorizeMainState(state, value, projectId, sourceId, now, ledger = null, shipping = '<repo>') {
  if (!state) {
    if (value.identity) throw new Error('No coordinator pool for integrator push');
    if (value.gateArgs?.includes('--smoke')) throw new Error('The --smoke gate is only for a batch integrator push');
    return 'standalone';
  }
  if (
    !Number.isInteger(state.version) ||
    state.version < 3 ||
    // HS2-9G0M3V: schema seven adds next plans and eight integrator strategies; HS2-JBAD2Z:
    // nine adds worker preferences (HS2-6WFCZR); HS2-H1CBM8: ten adds a code handoff's
    // admitted completion operation beside its commit. None changes the fields read here.
    state.version > 10
  )
    throw new Error(`Incompatible coordination pool schema ${state.version}`);
  if (state.project_id !== projectId || state.source_id !== sourceId)
    throw new Error(
      `Incompatible coordination pool or ticket source; ${identityRepairHint(shipping, value.sourceStore ?? '<store>')}`,
    );
  const live = state.integrator && state.integrator.expires_at > now;
  const fence = Object.values(state.assignments ?? {}).filter((item) =>
    ['verifying', 'integrating', 'suspended_integration'].includes(item.phase),
  );
  if (live) {
    if (
      !value.identity ||
      value.standalone ||
      state.integrator.id !== value.identity.id ||
      state.integrator.generation !== value.identity.session
    )
      throw new Error('Live integrator owns main; supply its exact id and session');
    // HS2-SHA5NM: a pr-review integrator merges each ticket's approved pull request through the
    // code host; push.sh never moves main for it, in any mode.
    if (state.integrator.strategy === 'pr-review')
      throw new Error(
        'A pr-review integrator reaches main only by merging an approved pull request: use `hotsheet-cli coordination pr-open` and `coordination pr-merge`, not push.sh',
      );
    // HS2-9G0M3V: the smoke gate replaces the affected gate only for a project-allowed batch
    // (HS2-GT57BQ: or ci-staged) integrator.
    const batchStrategy = ['batch', 'ci-staged'].includes(state.integrator.strategy);
    if (value.gateArgs?.includes('--smoke') && !batchStrategy)
      throw new Error('The --smoke gate is only for a batch integrator push');
    authorizeStaged(state, value, ledger);
    // HS2-GT57BQ: a promotion moves no assignment; the green ledger batch is its authority.
    if (value.mode === 'promote') return 'integrator';
    const batch = value.assignments?.length > 1 ? value.assignments : null;
    if (batch) {
      // HS2-9G0M3V: one push for an opened batch: its members are exactly the integrating set.
      if (!batchStrategy) throw new Error('A multi-assignment push needs a batch integrator');
      const members = new Set(batch);
      if (
        fence.length !== members.size ||
        !fence.every(
          (item) =>
            members.has(item.id) && item.phase === 'integrating' && (item.handoff?.kind === 'code' || item.commit),
        )
      )
        throw new Error('Assignments are not exactly the integrating code handoffs of the open batch');
    } else if (value.assignment) {
      if (
        fence.length !== 1 ||
        fence[0].id !== value.assignment ||
        fence[0].phase !== 'integrating' ||
        !(fence[0].handoff?.kind === 'code' || fence[0].commit)
      )
        throw new Error('Assignment is not the sole integrating code handoff');
    } else if (fence.length) throw new Error('Specify the active integrating code assignment');
    return 'integrator';
  }
  if (value.identity) throw new Error('Integrator session expired or was replaced');
  if ((value.mode ?? 'main') !== 'main') throw new Error(`--${value.mode} needs a live ci-staged integrator`);
  if (value.gateArgs?.includes('--smoke')) throw new Error('The --smoke gate is only for a batch integrator push');
  if (fence.length) throw new Error('An integration/review fence needs recovery before standalone push');
  if (!value.standalone) throw new Error('Existing pool requires explicit --standalone without a live integrator');
  return 'standalone';
}

function authority(repo, value, batchId) {
  const common = commonDir(repo);
  const directory = join(common, 'hotsheet-coordination');
  if (!existsSync(directory)) return authorizeMainState(null, value);
  const pool = join(directory, 'state.json');
  if (!statSync(directory).isDirectory() || !existsSync(pool))
    throw new Error('Coordination pool is partial; repair it before pushing main');
  const state = JSON.parse(readFileSync(pool, 'utf8'));
  // HS2-GT57BQ: the batch ledger beside the pool decides promotion and serial fallback.
  const ledgerPath = join(directory, 'batches.json');
  const ledger = existsSync(ledgerPath) ? JSON.parse(readFileSync(ledgerPath, 'utf8')) : null;
  const shipping = realpathSync(resolve(common, '..'));
  const slug = basename(shipping)
    .replace(/[^A-Za-z0-9]/g, '-')
    .toLowerCase()
    .replace(/^-+|-+$/g, '');
  const projectId = `${slug}-${createHash('sha256').update(shipping).digest('hex').slice(0, 12)}`;
  const sourceId = createHash('sha256').update(realpathSync(value.sourceStore)).digest('hex');
  const authorized = authorizeMainState(state, value, projectId, sourceId, Math.floor(Date.now() / 1000), ledger, shipping);
  if (batchId === undefined) return authorized;
  if (state.integrator?.strategy !== 'batch' || !Object.hasOwn(ledger?.batches ?? {}, batchId))
    throw new Error('Batch journal requires a live ordinary-batch integrator and an existing batch');
  return { batch: ledger.batches[batchId], coordinator: { project: projectId, source: sourceId } };
}

async function child(
  repo,
  program,
  args,
  { env = withoutGitRepositoryEnv(process.env), signal, output = false, timeoutMs } = {},
) {
  return new Promise((done, reject) => {
    if (signal?.aborted) {
      reject(new Error('Integration command canceled before launch'));
      return;
    }
    const processChild = spawn(program, args, {
      cwd: repo,
      env,
      detached: true,
      stdio: ['inherit', output ? 'pipe' : 'inherit', output ? 'pipe' : 'inherit'],
    });
    let stdout = '';
    let stderr = '';
    let failure;
    let killTimer;
    // HS2-RY0ZMX: why this window signalled the child, so a signalled exit names its cause.
    let stoppedBy;
    const stop = (reason) => {
      stoppedBy ??= typeof reason === 'string' ? reason : String(signal?.reason ?? 'the push was canceled');
      if (processChild.pid && processChild.exitCode === null) {
        try {
          process.kill(-processChild.pid, 'SIGTERM');
        } catch {
          /* already exited */
        }
        killTimer ??= setTimeout(() => {
          if (processChild.exitCode === null)
            try {
              process.kill(-processChild.pid, 'SIGKILL');
            } catch {
              /* already exited */
            }
        }, 5000);
      }
    };
    const deadline =
      timeoutMs &&
      setTimeout(() => {
        failure = new Error(`${program} ${args[0]} exceeded ${timeoutMs} ms`);
        stop(`it exceeded ${timeoutMs} ms`);
      }, timeoutMs);
    if (output) {
      processChild.stdout.on('data', (chunk) => {
        if (stdout.length <= 1024 * 1024) stdout += chunk;
        if (stdout.length > 1024 * 1024 && !failure) {
          failure = new Error('Command output exceeded 1 MiB');
          stop('its output exceeded 1 MiB');
        }
      });
      processChild.stderr.on('data', (chunk) => {
        if (stderr.length <= 1024 * 1024) stderr += chunk;
        if (stderr.length > 1024 * 1024 && !failure) {
          failure = new Error('Command error output exceeded 1 MiB');
          stop('its error output exceeded 1 MiB');
        }
      });
    }
    const onAbort = () => stop();
    signal?.addEventListener('abort', onAbort, { once: true });
    processChild.once('error', reject);
    processChild.once('close', (code, exitSignal) => {
      if (deadline) clearTimeout(deadline);
      if (killTimer) clearTimeout(killTimer);
      signal?.removeEventListener('abort', onAbort);
      if (failure) reject(failure);
      else if (code === 0 && !signal?.aborted) done(stdout.trim());
      else if (exitSignal) {
        // HS2-RY0ZMX: a signalled exit used to read `failed (null)`, which hid whether this window
        // (heartbeat, a signal to the push, a deadline) or something outside it stopped the child.
        const error = new Error(
          `${program} ${args[0]} was stopped by ${exitSignal} ${
            stoppedBy ? `from this window because ${stoppedBy}` : 'from outside this window'
          }${stderr.trim() ? `: ${stderr.trim()}` : ''}`,
        );
        error.exitSignal = exitSignal;
        error.external = !stoppedBy;
        reject(error);
      } else reject(new Error(`${program} ${args[0]} failed (${code}): ${stderr.trim()}`));
    });
  });
}

async function remoteTip(repo, remote, signal, ref = 'refs/heads/main') {
  const line = await child(repo, 'git', ['ls-remote', remote, ref], {
    output: true,
    signal,
    timeoutMs: 120_000,
  });
  const tip = line ? line.split(/\s+/)[0] : null;
  if (tip && !fullSha.test(tip)) throw new Error(`Remote ${ref} returned an invalid SHA`);
  return tip;
}

async function ensureCommit(repo, remote, tip, ref, signal, objectOptions = []) {
  if (gitResult(repo, [...objectOptions, 'cat-file', '-e', `${tip}^{commit}`]).status !== 0)
    await child(repo, 'git', [...objectOptions, 'fetch', '--no-tags', '--no-write-fetch-head', remote, ref], {
      signal,
      timeoutMs: 120_000,
    });
}

function isAncestor(repo, ancestor, descendant, objectOptions = []) {
  const check = () =>
    gitResult(repo, [...objectOptions, 'merge-base', '--is-ancestor', ancestor, descendant]).status === 0;
  return objectOptions.includes('--no-replace-objects') ? readCompleteManagedHistory(repo, check) : check();
}

function requireSingleRemote(repo, remote) {
  const fetchUrls = git(repo, ['remote', 'get-url', '--all', remote]).split('\n');
  const pushUrls = git(repo, ['remote', 'get-url', '--push', '--all', remote]).split('\n');
  if (fetchUrls.length !== 1 || pushUrls.length !== 1 || fetchUrls[0] !== pushUrls[0])
    throw new Error('Main reservation requires one matching fetch/push URL for the named remote');
}

// HS2-BZ36JS: this is an opt-in of cooperating clones, independent of the local writer window.
function managedPublication(repo) {
  const config = gitResult(repo, ['config', '--local', '--type=bool', '--get-all', 'hotsheet.managedPublication']);
  if (config.status === 1 && !config.error && !config.signal && !config.stderr) return false;
  const setting = config.stdout?.trim();
  if (config.status !== 0 || !['true', 'false'].includes(setting))
    throw new Error('Set one valid local hotsheet.managedPublication boolean before publishing');
  return setting === 'true';
}

const ownerIdPattern = /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/;

function publicationOwner(repo, create = false) {
  const read = () => gitResult(repo, ['rev-parse', '--verify', '--quiet', publicationIdentityRef]);
  let resolved = read();
  if (resolved.status === 1 && !resolved.error && !resolved.signal && !resolved.stderr) {
    if (!create) return null;
    const candidate = git(repo, ['hash-object', '-w', '--stdin'], randomUUID());
    // If two linked worktrees initialize at once, they converge on the first clone identity.
    gitResult(repo, ['update-ref', publicationIdentityRef, candidate, zero]);
    resolved = read();
  }
  if (resolved.status !== 0) throw new Error('Cannot read local managed publication identity');
  const identity = git(repo, ['--no-replace-objects', 'cat-file', 'blob', resolved.stdout.trim()]);
  if (!ownerIdPattern.test(identity)) throw new Error('Invalid local managed publication identity');
  return identity;
}

async function inspectedRefs(repo, remote, names, signal) {
  const lines = await child(repo, 'git', ['ls-remote', '--refs', remote, ...names], {
    output: true,
    signal,
    timeoutMs: 120_000,
  });
  const result = Object.fromEntries(names.map((name) => [name, null]));
  for (const line of lines ? lines.split('\n') : []) {
    const [oid, name, extra] = line.split('\t');
    if (!fullSha.test(oid) || !Object.hasOwn(result, name) || result[name] || extra !== undefined)
      throw new Error('Origin returned an invalid managed publication ref listing');
    result[name] = oid;
  }
  return result;
}

function publicationRefs(repo, signal) {
  return inspectedRefs(repo, 'origin', [publicationRef, mainRef, stagingRef], signal);
}

function readPublicationMarker(repo, oid) {
  if (!fullSha.test(oid)) throw new Error('Invalid managed publication marker SHA');
  let value;
  try {
    value = JSON.parse(git(repo, ['--no-replace-objects', 'show', '-s', '--format=%B', `${oid}^{commit}`]));
  } catch (error) {
    throw new Error('Cannot read the managed publication marker; inspect origin before recovery', { cause: error });
  }
  if (
    !value ||
    value.version !== 1 ||
    !ownerIdPattern.test(value.owner) ||
    !ownerIdPattern.test(value.generation) ||
    !(
      value.publication === null ||
      ([mainRef, stagingRef].includes(value.publication?.target) && fullSha.test(value.publication?.head))
    )
  )
    throw new Error('Origin has an invalid or unsupported managed publication marker');
  if (Object.hasOwn(value.publication ?? {}, 'completionIntent')) completionPublicationMapping(value.publication);
  if (Object.hasOwn(value.publication ?? {}, 'acquisition')) {
    const acquisition = value.publication.acquisition;
    if (
      typeof acquisition !== 'string' ||
      !fullSha.test(acquisition) ||
      acquisition !== acquisition.toLowerCase() ||
      acquisition === zero
    )
      throw new Error('Origin has an invalid managed publication acquisition');
  }
  return value;
}

function publicationPredecessor(repo, marker) {
  const parent = readCompleteManagedHistory(repo, () =>
    git(repo, [...immutableObjects, 'show', '-s', '--format=%P', marker]),
  );
  if (parent && !fullSha.test(parent)) throw new Error('A managed owner marker must name zero or one predecessor');
  return parent || null;
}

function publicationAcquisition(repo, marker, owner) {
  let oid = marker;
  let expected = null;
  let readLimit = legacyOwnerHistoryLimit;
  for (let read = 0; read < readLimit; read++) {
    const current = readPublicationMarker(repo, oid);
    if (current.owner !== owner) throw new Error('Managed publication acquisition changed owner');
    const parent = publicationPredecessor(repo, oid);
    if (current.publication === null) {
      if (expected && expected !== oid) throw new Error('Managed publication acquisition does not match its predecessor');
      return oid;
    }
    if (!parent) throw new Error('Managed publication has no acquisition predecessor');
    const candidate = current.publication.acquisition;
    if (candidate) {
      if (expected && expected !== candidate) throw new Error('Managed publication acquisition does not match its predecessor');
      expected = candidate;
      // Permit the first pointer-bearing marker above a legacy chain.
      if (read === 0) readLimit += 1;
      const previous = readPublicationMarker(repo, parent);
      if (previous.owner !== owner) throw new Error('Managed publication acquisition changed owner');
      if (previous.publication?.acquisition === candidate) {
        publicationPredecessor(repo, parent);
        const acquired = readPublicationMarker(repo, candidate);
        if (
          acquired.owner !== owner ||
          acquired.publication !== null ||
          !isAncestor(repo, candidate, parent, immutableObjects)
        )
          throw new Error('Managed publication acquisition is outside its owner history');
        publicationPredecessor(repo, candidate);
        return candidate;
      }
    }
    oid = parent;
  }
  throw new Error('Cannot find the managed acquisition within the legacy owner history limit');
}

/** Read the paired Git evidence using an independently reviewed local source binding.
 * This verifies snapshots and ancestry. It neither admits a claim nor verifies a provider CI run. */
export async function inspectCompletionPublication(repo, marker, selected, reviewed, signal) {
  const { ticketRepository, ticketRemote, ticketBranch } = reviewed;
  if (
    typeof marker !== 'string' || !fullSha.test(marker) ||
    typeof ticketRemote !== 'string' || !/^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(ticketRemote) ||
    typeof ticketBranch !== 'string' || !ticketBranch.startsWith('refs/heads/') ||
    gitResult(ticketRepository, ['check-ref-format', ticketBranch]).status !== 0
  )
    throw new Error('Use an exact code marker and reviewed ticket Git remote and branch');
  requireSingleRemote(repo, 'origin');
  requireSingleRemote(ticketRepository, ticketRemote);

  const codeNames = [publicationRef, mainRef];
  const code = await inspectedRefs(repo, 'origin', codeNames, signal);
  const owner = code[publicationRef];
  const head = code[mainRef];
  if (!owner || !head) throw new Error('Managed completion requires published code and owner refs');
  await ensureCommit(repo, 'origin', owner, publicationRef, signal, immutableObjects);
  await ensureCommit(repo, 'origin', head, mainRef, signal, immutableObjects);
  if (!isAncestor(repo, marker, owner, immutableObjects))
    throw new Error('Completion publication marker is outside current code owner history');
  const { publication } = readPublicationMarker(repo, marker);
  const { intent, mapping } = completionPublicationMapping(publication);
  if (!isAncestor(repo, mapping.shipping_commits[0], head, immutableObjects))
    throw new Error('Completion publication commit is outside current code main');

  const intentRef = `refs/hotsheet/completion-intents/${mapping.operation}`;
  const ticketNames = [ticketBranch, intentRef];
  const tickets = await inspectedRefs(ticketRepository, ticketRemote, ticketNames, signal);
  const ticketHead = tickets[ticketBranch];
  if (!ticketHead || tickets[intentRef] !== intent)
    throw new Error('The exact completion intent is missing from the canonical ticket remote');
  await ensureCommit(ticketRepository, ticketRemote, intent, intentRef, signal, immutableObjects);
  await ensureCommit(ticketRepository, ticketRemote, ticketHead, ticketBranch, signal, immutableObjects);
  const record = JSON.parse(git(ticketRepository, [...immutableObjects, 'show', '-s', '--format=%B', `${intent}^{commit}`]));
  const metadata = JSON.parse(git(ticketRepository, [...immutableObjects, 'show', `${ticketHead}:hotsheet-store.json`]));
  const evidence = completionPublicationMapping(publication, undefined, { selected, reviewed, record, metadata });
  const native = evidence.mapping.ticket.native_id;
  if (gitResult(ticketRepository, [...immutableObjects, 'cat-file', '-e', `${ticketHead}:tickets/${native.slice(-2)}/${native}.md`]).status !== 0)
    throw new Error('The exact completion ticket is missing from the canonical ticket branch');
  const [currentCode, currentTickets] = await Promise.all([
    inspectedRefs(repo, 'origin', codeNames, signal),
    inspectedRefs(ticketRepository, ticketRemote, ticketNames, signal),
  ]);
  if (!isDeepStrictEqual(currentCode, code) || !isDeepStrictEqual(currentTickets, tickets))
    throw new Error('Code or ticket refs changed while checking managed completion evidence');
  return { ...evidence, codeMarker: marker.toLowerCase(), codeMain: head, ticketHead };
}

/** Prepare the exact reviewed evidence for the native serial transaction. */
export async function verifySerialCompletionPublication({ repo, marker, selected, reviewed, runId, run, signal }) {
  if (!managedPublication(repo)) throw new Error('Managed publication is not enabled in the reviewed code clone');
  const evidence = await inspectCompletionPublication(repo, marker, selected, reviewed, signal);
  const published = evidence.mapping.shipping_commits[0];
  const coverage = exactCoveringRun({
    covers: published,
    runId,
    repository: { identity: reviewed.codeRepository, slug: reviewed.codeSlug, checkout: repo },
    run,
  });
  if (coverage.covers !== 'covered' || !isAncestor(repo, coverage.green.headSha, evidence.codeMain, immutableObjects))
    throw new Error('The exact reviewed GitHub run does not cover the publication on current main');
  return {
    version: 1,
    operation: evidence.mapping.operation,
    ticket: evidence.mapping.ticket.native_id,
    storeInstance: reviewed.storeInstance,
    ticketBranch: reviewed.ticketBranch,
    ticketBase: evidence.ticketHead,
    codeRepository: coverage.green.repositoryIdentity,
    codeMarker: evidence.codeMarker,
    codeHead: published,
    intent: evidence.intent,
    gate: { runId: coverage.green.databaseId, attempt: coverage.green.attempt, head: coverage.green.headSha },
  };
}

function metadataCommit(repo, metadata, previous) {
  const tree = git(repo, ['mktree'], '');
  return git(
    repo,
    [
      '-c',
      'user.name=Hot Sheet',
      '-c',
      'user.email=hotsheet@invalid.example',
      'commit-tree',
      tree,
      ...(previous ? ['-p', previous] : []),
    ],
    JSON.stringify(metadata),
  );
}

function newPublicationMarker(repo, owner, previous, publication = null) {
  // The marker is an empty-tree commit, separate from the code history and ticket store.
  return metadataCommit(repo, { version: 1, owner, generation: randomUUID(), publication }, previous);
}

/** Inspect a prepared acquisition for the local clone. It confers no live owner authority. */
export function inspectCompletionEpochCandidate(repo, acquisition) {
  if (!managedPublication(repo)) throw new Error('Managed publication is not enabled in the code checkout');
  const owner = publicationOwner(repo);
  const marker = readPublicationMarker(repo, acquisition);
  if (marker.owner !== owner || marker.publication !== null)
    throw new Error('Completion epoch requires an acquisition marker for the local managed owner');
  const predecessor = publicationPredecessor(repo, acquisition);
  // The ticket authority accepts ULIDs. Preserve all generation bits in the existing ID format.
  // Its timestamp portion is opaque here. The clone owner persists through later acquisitions.
  const alphabet = '0123456789ABCDEFGHJKMNPQRSTVWXYZ';
  let bits = BigInt(`0x${marker.generation.replaceAll('-', '')}`);
  let epoch = '';
  for (let digit = 0; digit < 26; digit++, bits >>= 5n) epoch = alphabet[Number(bits & 31n)] + epoch;
  return { owner, acquisition: acquisition.toLowerCase(), predecessor, epoch };
}

function localAcquisition(repo, ref) {
  const found = gitResult(repo, ['show-ref', '--exists', ref]);
  if (found.status === 2 && !found.error && !found.signal) return null;
  const symbolic = gitResult(repo, ['symbolic-ref', '--quiet', '--no-recurse', ref]);
  if (found.status !== 0 || found.error || found.signal || symbolic.status !== 1 || symbolic.error || symbolic.signal)
    throw new Error('Cannot read the exact local completion acquisition ref');
  return git(repo, ['rev-parse', '--verify', ref]);
}

/** Retain the same offline acquisition across retries. The local ref authorizes no push. */
export function prepareCompletionEpochCandidate(repo, operation, predecessor) {
  if (!managedPublication(repo)) throw new Error('Managed publication is not enabled in the code checkout');
  if (typeof operation !== 'string' || !/^[0-7][0-9A-HJKMNP-TV-Z]{25}$/.test(operation))
    throw new Error('Use an exact completion operation ULID');
  if (predecessor !== null && (typeof predecessor !== 'string' || !fullSha.test(predecessor)))
    throw new Error('Use an inspected code predecessor SHA or null');
  requireCompleteManagedHistory(repo);
  const previous = predecessor?.toLowerCase() ?? null;
  const anchor = `${completionAcquisitionRefs}/${operation}`;
  let retained = localAcquisition(repo, anchor);
  if (!retained) {
    if (previous) readPublicationMarker(repo, previous);
    const owner = publicationOwner(repo, true);
    const candidate = newPublicationMarker(repo, owner, previous);
    // Retain the winning Git commit, including its creation time and generation.
    // On a concurrent first preparation, reread the compare-if-absent winner.
    gitResult(repo, ['-c', 'core.filesRefLockTimeout=1000', 'update-ref', '--no-deref', anchor, candidate, zero]);
    retained = localAcquisition(repo, anchor);
    if (!retained) throw new Error('Cannot retain the local completion acquisition');
  }
  const prepared = inspectCompletionEpochCandidate(repo, retained);
  if (prepared.predecessor !== previous) throw new Error('The local completion operation already has another predecessor');
  return prepared;
}

function assertPublicationMarker(repo, previous, next, publication) {
  const value = readPublicationMarker(repo, next);
  const owner = publicationOwner(repo);
  if (
    value.owner !== owner ||
    (value.publication?.target ?? null) !== (publication?.target ?? null) ||
    (value.publication?.head ?? null) !== (publication?.head ?? null) ||
    !isDeepStrictEqual(value.publication?.completionIntent, publication?.completionIntent) ||
    publicationPredecessor(repo, next) !== (previous === zero ? null : previous) ||
    (publication && value.publication.acquisition !== publicationAcquisition(repo, previous, owner))
  )
    throw new Error('Outgoing marker does not match the managed publication action');
}

async function publicationSnapshot(repo, value, signal) {
  const refs = await publicationRefs(repo, signal);
  const oid = refs[publicationRef];
  if (!oid) throw new Error('No managed publication owner on origin; inspect and claim ownership first');
  await ensureCommit(repo, 'origin', oid, publicationRef, signal);
  const { owner } = readPublicationMarker(repo, oid);
  if (owner !== publicationOwner(repo)) throw new Error('This clone does not own managed publication on origin');
  if (value.mode === 'promote' && refs[stagingRef] !== value.head)
    throw new Error('Managed promotion requires the exact green SHA to remain on origin integration');
  return { refs, owner };
}

function managedPushArgs(previous) {
  return ['--atomic', '--no-follow-tags', `--force-with-lease=${publicationRef}:${previous ?? ''}`];
}

async function publicationCommand(repo, args) {
  if (!managedPublication(repo)) throw new Error('Managed publication is not enabled in this clone');
  const [action, expected, ...extra] = args;
  if (action === 'prepare') {
    if (extra.length !== 1) throw new Error('Use publication prepare <operation ULID> <unowned|inspected marker SHA>');
    const predecessor = extra[0] === 'unowned' ? null : extra[0];
    console.log(JSON.stringify(prepareCompletionEpochCandidate(repo, expected, predecessor)));
    return;
  }
  if (!acceptedHooksPath(repo, git(repo, ['config', '--get', 'core.hooksPath'])))
    throw new Error('Run scripts/install-git-hooks.sh before claiming managed publication');
  requireSingleRemote(repo, 'origin');
  if (
    extra.length ||
    (action === 'status'
      ? expected !== undefined
      : action !== 'claim' || (expected !== 'unowned' && !fullSha.test(expected)))
  )
    throw new Error('Use publication status, claim <unowned|inspected marker SHA>, or prepare <operation ULID> <marker>');
  const refs = await publicationRefs(repo);
  const previous = refs[publicationRef];
  let marker = null;
  if (previous) {
    await ensureCommit(repo, 'origin', previous, publicationRef);
    marker = readPublicationMarker(repo, previous);
  }
  if (action === 'status') {
    console.log(JSON.stringify({ refs, marker, localOwner: publicationOwner(repo) }));
    return;
  }
  requireCompleteManagedHistory(repo);
  // Manual transfer and owner-loss recovery use the exact previously inspected snapshot.
  // Never infer that an offline owner has failed from wall-clock time.
  if ((previous ?? 'unowned') !== expected) throw new Error('Managed publication marker changed; inspect origin again');
  const owner = publicationOwner(repo, true);
  const next = newPublicationMarker(repo, owner, previous);
  await child(repo, 'git', ['push', ...managedPushArgs(previous), 'origin', `${next}:${publicationRef}`], {
    timeoutMs: 120_000,
    env: { ...withoutGitRepositoryEnv(process.env), HOTSHEET_PUBLICATION_CLAIM: `${previous ?? zero}:${next}` },
  });
  if ((await publicationRefs(repo))[publicationRef] !== next)
    throw new Error('Cannot confirm managed ownership on origin; inspect it before another claim');
  console.log(`Managed publication owner recorded at ${next}`);
}

function verifyPublicationClaim(repo, remote, previous, next) {
  if (
    !managedPublication(repo) ||
    remote !== 'origin' ||
    !fullSha.test(previous) ||
    !fullSha.test(next) ||
    process.env.HOTSHEET_PUBLICATION_CLAIM !== `${previous}:${next}`
  )
    throw new Error('Managed owner changes require publication claim and its exact recorded marker');
  assertPublicationMarker(repo, previous, next, null);
}

async function preflight(repo, value, signal, managed) {
  assertSnapshot(repo, value);
  requireSingleRemote(repo, value.remote);
  const objectOptions = managed ? immutableObjects : [];
  const tip = await remoteTip(repo, value.remote, signal);
  if (tip) {
    await ensureCommit(repo, value.remote, tip, 'main', signal, objectOptions);
    if (!isAncestor(repo, tip, value.head, objectOptions)) {
      // HS2-GT57BQ: main is never merged or rewritten into a promotion; the batch re-stages.
      if (value.mode === 'promote')
        throw new Error(
          `Remote main moved and no longer fast-forwards to ${value.head}; re-stage the batch on the new main (coordination batch-restage)`,
        );
      if (value.mode === 'staged')
        throw new Error('Remote main is not an ancestor of the staged commit; rebuild the integration branch on main');
      throw new Error('Remote main is not an ancestor of the checked-out commit; fetch and integrate first');
    }
  }
  if (value.mode !== 'staged') return tip;
  // HS2-GT57BQ: the integration branch is integrator-owned scratch. It moves forward, or is
  // rebuilt over a tip that main does not contain; never over a SHA main already holds.
  const staged = await remoteTip(repo, value.remote, signal, value.target);
  if (staged && !isAncestor(repo, staged, value.head, objectOptions)) {
    await ensureCommit(repo, value.remote, staged, value.target, signal, objectOptions);
    if (!isAncestor(repo, staged, value.head, objectOptions) && tip && isAncestor(repo, staged, tip, objectOptions))
      throw new Error(
        `Remote ${value.target} is ${staged}, which main contains; the staged commit must descend from it`,
      );
  }
  return staged;
}

function ticketCli(repo, args, signal, output = false) {
  // HS2-EBZ0CS: ticket commands never read the OS keychain or wait unbounded.
  return child(repo, process.env.HOTSHEET_MAIN_WINDOW_CLI ?? 'hotsheet-cli', args, {
    signal,
    output,
    timeoutMs: 30_000,
    env: { ...withoutGitRepositoryEnv(process.env), HOTSHEET_NATIVE_SECRETS: 'deny' },
  });
}

async function phaseTicketIds(repo, options, signal) {
  // HS2-9G0M3V: a batch push moves every listed ticket; a serial push its gated ticket.
  if (options.phaseTickets?.length) return options.phaseTickets;
  const index = options.gateArgs.indexOf('--ticket');
  if (index < 0) return [];
  const ref = options.gateArgs[index + 1];
  const split = ref.indexOf(':');
  if (split < 0) return [ref];

  // HS2-TXBXTT: local phase edits require a native ID from this same selected store.
  const connectionId = ref.slice(0, split);
  const selector = ref.slice(split + 1);
  const read = async (...args) => JSON.parse(await ticketCli(repo, ['-C', options.sourceStore, ...args], signal, true));
  const providers = await read('providers', '--json');
  const provider = providers.find((entry) => entry.connection_id === connectionId);
  if (
    provider?.provider !== 'git' ||
    typeof provider.locator !== 'string' ||
    !isAbsolute(provider.locator) ||
    realpathSync(provider.locator) !== realpathSync(options.sourceStore)
  )
    throw new Error(`Cannot record phases for ${ref}: its Git connection does not match the selected ticket store`);

  const ticket = await read('provider-get', connectionId, selector);
  if (
    ticket?.connection_id !== connectionId ||
    typeof ticket.native_id !== 'string' ||
    !ticket.native_id ||
    ticket.qualified_id !== `${connectionId}:${ticket.native_id}` ||
    (ticket.native_id !== selector && ticket.slug !== selector)
  )
    throw new Error(`Cannot record phases for ${ref}: the returned ticket identity does not match`);
  return [ticket.native_id];
}

async function prepareCompletionIntent(repo, options, head, signal) {
  const requested = JSON.parse(readFileSync(resolve(repo, options.completionIntent), 'utf8'));
  const record = completionIntentRecord(requested, head);
  if (!isDeepStrictEqual(requested, record))
    throw new Error('Reviewed completion intent must name the exact reserved code HEAD and canonical fields');
  const [projectId, qualified] = record.ticket.slice(1).split('/');
  const [connection, native] = qualified.split(':');
  if (options.gateArgs[options.gateArgs.indexOf('--ticket') + 1] !== qualified)
    throw new Error('Reviewed completion intent must match the exact gated Git ticket');
  const store = realpathSync(options.sourceStore);
  const checkout = JSON.parse(await ticketCli(repo, ['checkout', 'resolve', projectId], signal, true));
  const linked = checkout?.sources?.find((source) => source.connection_id === connection);
  if (
    checkout?.id !== projectId ||
    typeof checkout.root !== 'string' ||
    !isAbsolute(checkout.root) ||
    realpathSync(checkout.root) !== dirname(commonDir(repo)) ||
    linked?.provider !== 'git' ||
    typeof linked.locator !== 'string' ||
    !isAbsolute(linked.locator) ||
    realpathSync(linked.locator) !== store ||
    checkout.store_instance_ids?.[connection] !== record.storeInstance ||
    Object.hasOwn(checkout.unverified_store_sources ?? {}, connection) ||
    realpathSync(git(store, ['rev-parse', '--show-toplevel'])) !== store ||
    gitResult(store, ['check-ref-format', record.ticketBranch]).status !== 0
  )
    throw new Error('Completion intent does not match the reviewed local Git checkout and store');
  for (const source of record.source) git(repo, [...immutableObjects, 'cat-file', '-e', `${source}^{commit}`]);
  requireSingleRemote(store, 'origin');
  const refs = [record.ticketBranch, `refs/hotsheet/completion-intents/${record.operation}`];
  const observed = await inspectedRefs(store, 'origin', refs, signal);
  const ticketHead = observed[record.ticketBranch];
  if (!ticketHead) throw new Error('The reviewed canonical ticket branch is missing from origin');
  await ensureCommit(store, 'origin', ticketHead, record.ticketBranch, signal, immutableObjects);
  const metadata = JSON.parse(git(store, [...immutableObjects, 'show', `${ticketHead}:hotsheet-store.json`]));
  if (metadata?.managedCompletion !== 'cooperativeGit' || metadata.instanceId !== record.storeInstance)
    throw new Error('The canonical ticket branch does not match the reviewed managed Git store');
  if (gitResult(store, [...immutableObjects, 'cat-file', '-e', `${ticketHead}:tickets/${native.slice(-2)}/${native}.md`]).status !== 0)
    throw new Error('The exact completion ticket is missing from the canonical ticket branch');
  return { record, store, refs, observed };
}

async function publishCompletionIntent({ record, store, refs, observed }, signal) {
  const [branch, ref] = refs;
  const previous = observed[ref];
  let pushError;
  if (!previous) {
    const candidate = metadataCommit(store, record);
    try {
      await child(
        store,
        'git',
        ['push', '--atomic', '--no-follow-tags', `--force-with-lease=${ref}:`, 'origin', `${candidate}:${ref}`],
        { signal, output: true, timeoutMs: 120_000 },
      );
    } catch (error) {
      // Another exact writer or a lost transport acknowledgement can leave the intended ref present.
      if (signal.aborted) throw error;
      pushError = error;
    }
  }
  const current = await inspectedRefs(store, 'origin', refs, signal);
  const intent = current[ref];
  if (!intent) throw new Error('Cannot confirm immutable ticket completion intent on origin', { cause: pushError });
  if (current[branch] !== observed[branch] || (previous && intent !== previous))
    throw new Error('Canonical ticket refs changed while preparing the completion intent');
  await ensureCommit(store, 'origin', intent, ref, signal, immutableObjects);
  const existing = JSON.parse(git(store, [...immutableObjects, 'show', '-s', '--format=%B', `${intent}^{commit}`]));
  if (!isDeepStrictEqual(existing, record))
    throw new Error('The operation already has a different immutable ticket completion intent');
  return { intent, operation: record.operation, ticket: record.ticket, source: record.source };
}

async function editPhase(repo, options, ticket, phase, signal) {
  await ticketCli(
    repo,
    [
      'edit',
      ticket,
      '-C',
      options.sourceStore,
      '--started-phase',
      phase,
      '--actor-role',
      'ai',
      '--actor-id',
      process.env.HOTSHEET_WORKER_ID ?? options.identity?.id ?? 'hotsheet-main-window',
    ],
    signal,
  );
}

export function verifyMainPush(repo, token, remote, target, localSha, remoteSha, marker = null) {
  const current = assertOwner(repo, token, 'ready');
  const value = current.value;
  if (
    value.remote !== remote ||
    value.target !== target ||
    value.head !== localSha ||
    (value.oldTip ?? zero) !== remoteSha
  )
    throw new Error(
      `Push ref update does not match the reserved main integration: ${JSON.stringify({
        expected: [value.remote, value.target, value.head, value.oldTip ?? zero],
        received: [remote, target, localSha, remoteSha],
      })}`,
    );
  // The hook sees the remote-advertised old OIDs and exact proposed replacements.
  // Never accept a protected code update without its paired marker from this window.
  if (managedPublication(repo)) {
    if (
      !value.publication ||
      !marker ||
      remote !== 'origin' ||
      ![mainRef, stagingRef].includes(target) ||
      value.publication.previous !== marker.previous ||
      value.publication.next !== marker.next
    )
      throw new Error('Managed push must include the exact owner marker paired with the reserved code update');
    assertPublicationMarker(repo, marker.previous, marker.next, {
      target,
      head: localSha,
      completionIntent: value.publication.completionIntent,
    });
  } else if (marker || value.publication) {
    throw new Error('Managed publication configuration changed during the reservation');
  }
  assertSnapshot(repo, value);
  authority(repo, value);
  return value;
}

/**
 * Whether `hooks` (the shared `core.hooksPath`) names this repository's own tracked `.githooks`
 * (HS2-Z333GJ). Linked worktrees share one config, and creating one can leave an absolute path to
 * the main checkout's `.githooks`; that is still the repository's hooks, so it is accepted from the
 * main checkout and from any of its worktrees. Any other location is refused.
 */
export function acceptedHooksPath(repo, hooks) {
  const real = (path) => {
    try {
      return realpathSync(path);
    } catch {
      return undefined;
    }
  };
  const configured = real(resolve(repo, hooks));
  if (configured === undefined) return false;
  const commonDir = real(resolve(repo, git(repo, ['rev-parse', '--git-common-dir'])));
  const owners = [resolve(repo, '.githooks')];
  if (commonDir && basename(commonDir) === '.git') owners.push(resolve(dirname(commonDir), '.githooks'));
  return owners.some((owner) => real(owner) === configured);
}

/**
 * HS2-RY0ZMX: what else was running when a gate was signalled, for attributing the next stop. It
 * lists other local gates and integration windows, which may run from any worktree of this
 * repository, and the load average. Read-only; it never signals anything.
 */
export function gateDiagnostics(list = () => spawnSync('ps', ['-axo', 'pid=,etime=,command='], { encoding: 'utf8' })) {
  const result = list();
  const lines =
    result.status === 0
      ? result.stdout
          .split('\n')
          .map((line) => line.trim())
          .filter((line) => /local-gate\.mjs|scripts\/check\.sh|main-integration-window\.mjs/.test(line))
          .filter((line) => Number(line.split(/\s+/, 1)[0]) !== process.pid)
          .map((line) => `  ${line.length > 200 ? `${line.slice(0, 199)}…` : line}`)
      : ['  (process list unavailable)'];
  const load = loadavg()
    .map((value) => value.toFixed(2))
    .join(' ');
  return [
    'Gate processes running when it stopped:',
    ...(lines.length ? lines : ['  none']),
    `load average (1, 5, 15 min): ${load}`,
  ].join('\n');
}

// HS2-CV0JC8: an ordinary main push only verifies the exact-tree receipt that `scripts/check.sh`
// recorded before it; it never runs the gate inside the reservation. The batch smoke push and the
// ci-staged push keep their in-window gate, a promotion is gated by its green CI run, and the
// explicit standalone override skips local verification.
export function requiresPrecomputedReceipt(options) {
  return options.mode === 'main' && !options.skipTests && !options.ciFirst && !options.gateArgs.includes('--smoke');
}

/**
 * HS2-ZGS7JP: the effective development strategy for this push, resolved exactly as the local
 * gate resolves it (ticket over session over project). Unset projects never load the resolver.
 */
export async function effectiveStrategy(repo, options) {
  const settingsPath = join(repo, '.hotsheet2/settings.json');
  const configured =
    existsSync(settingsPath) && JSON.parse(readFileSync(settingsPath, 'utf8')).development_strategy !== undefined;
  if (!configured && !process.env.HOTSHEET_DEVELOPMENT_STRATEGY) return null;
  const { readTicketProfile } = await import('./gate-ticket-profile.mjs');
  const index = options.gateArgs.indexOf('--ticket');
  const ticket = index < 0 ? undefined : options.gateArgs[index + 1];
  const profile = readTicketProfile(repo, { ticket });
  const selection = profile.developmentStrategy;
  return selection ? {
    ...selection,
    ciFirstRecovery: profile.ciFirstRecovery,
    ciFirstObservedMain: profile.ciFirstObservedMain,
  } : null;
}

/**
 * HS2-ZGS7JP: CI First pushes an ordinary main update without a full-gate receipt; the covering
 * main CI run is the gate. Every other strategy, and a strategy that cannot be resolved, keeps
 * the receipt requirement. Clean-checkout, fast-forward, main-writer and remote-confirmation
 * checks are unchanged.
 */
export async function ciFirstPush(repo, options, resolveStrategy = effectiveStrategy) {
  if (options.mode !== 'main' || options.skipTests || options.gateArgs.includes('--smoke')) return false;
  // HS2-XAPR6V: an explicit outage push requires its native receipt even under CI First.
  if (options.gateArgs.includes('--host-only')) return false;
  let selection;
  try {
    selection = await resolveStrategy(repo, options);
  } catch (error) {
    // HS2-Y183ZJ: say why, here and in any missing-receipt refusal, instead of falling back silently.
    options.strategyError = error.message;
    console.warn(`Development strategy unavailable; a full-gate receipt is required: ${error.message}`);
    return false;
  }
  if (selection?.ciFirstRecovery)
    console.warn(`CI First recovery (HS2-KW2R9T): ${selection.ciFirstRecovery} An exact-tree receipt is required.`);
  if (selection?.ci_first_circuit_breaker && selection.push_without_receipt === true) {
    if (options.remote !== 'origin' || !selection.ciFirstObservedMain) {
      console.warn('CI First recovery (HS2-KW2R9T) requires the observed origin main tip for receipt-free publication.');
      return false;
    }
    options.ciFirstObservedMain = selection.ciFirstObservedMain;
  }
  return selection?.preset === 'ci-first' && selection.push_without_receipt === true;
}

const shellWord = (word) => (/^[A-Za-z0-9_./:=@%+-]+$/.test(word) ? word : `'${word.replaceAll("'", "'\\''")}'`);

export function missingReceiptMessage(gateArgs, strategyError) {
  const command = ['scripts/check.sh', ...gateArgs, '--test-plan', '<reviewed.json>'].map((word, index, all) =>
    index === all.length - 1 ? word : shellWord(word),
  );
  return [
    'No exact-tree gate receipt for this commit. Push verifies a receipt and never runs the gate (HS2-CV0JC8).',
    `Run the gate on this committed tree first, then push again: ${command.join(' ')}`,
    'A reviewed test plan already recorded for this exact tree lets you omit --test-plan.',
    ...(strategyError ? [`The configured development strategy could not be resolved: ${strategyError}`] : []),
  ].join('\n');
}

async function verifyReceipt(repo, options, signal) {
  try {
    await child(repo, 'bash', ['scripts/check.sh', '--verify-receipt', ...options.gateArgs], { signal });
  } catch (error) {
    if (error?.exitSignal || signal?.aborted || !requiresPrecomputedReceipt(options)) throw error;
    throw new Error(missingReceiptMessage(options.gateArgs, options.strategyError), { cause: error });
  }
}

/**
 * HS2-RCKZSE: whether the committed development strategy declares any release train. Only then
 * does a promotion ask the CLI for the effective train, so projects without one never load it.
 */
export function declaresReleaseTrain(repo) {
  const settingsPath = join(repo, '.hotsheet2/settings.json');
  if (!existsSync(settingsPath)) return false;
  const custom = JSON.parse(readFileSync(settingsPath, 'utf8')).development_strategy?.custom ?? {};
  return Object.values(custom).some((strategy) => strategy?.release_train != null);
}

/** The effective release train's status from `coordination train-status`, or null without one. */
export async function readTrainStatus(repo, options, signal) {
  const out = await ticketCli(
    repo,
    ['-C', options.sourceStore, 'coordination', '--project', repo, 'train-status'],
    signal,
    true,
  );
  return JSON.parse(out).release_train ?? null;
}

/**
 * HS2-RCKZSE: why a release train refuses this promotion, or null when it may go ahead. Main
 * moves only while a departure is open, and only from the checked-out train tip whose exact tree
 * passed the full local gate.
 */
export function trainRefusal(status, promote, head) {
  if (!status) return null;
  if (!status.open_departure) {
    const when = status.next_departure_at
      ? `at its next scheduled departure (${new Date(status.next_departure_at * 1000).toISOString()})`
      : 'only on command';
    return `Release train (HS2-RCKZSE): no departure is open, so main stays where it is. The train leaves ${when}, or now with \`hotsheet-cli coordination train-depart\`.`;
  }
  if (head !== promote)
    return `Release train (HS2-RCKZSE): check out the train tip ${promote} and run scripts/check.sh --full on it before promoting.`;
  return null;
}

async function verifyFullReceipt(repo, signal) {
  try {
    await child(repo, 'bash', ['scripts/check.sh', '--verify-receipt', '--full'], { signal });
  } catch (error) {
    if (error?.exitSignal || signal?.aborted) throw error;
    throw new Error(
      'Release train (HS2-RCKZSE): no full-gate receipt for the train tip. Run scripts/check.sh --full on the checked-out tip, then promote again.',
      { cause: error },
    );
  }
}

/**
 * HS2-RCKZSE: the release train fence for `--promote`. Without a declared train it does nothing,
 * so plain ci-staged promotion is unchanged.
 */
export async function releaseTrainGate(repo, options, overrides = {}) {
  const {
    declared = declaresReleaseTrain,
    read = readTrainStatus,
    verify = verifyFullReceipt,
    head = () => git(repo, ['rev-parse', 'HEAD']),
  } = overrides;
  if (options.mode !== 'promote' || !declared(repo)) return null;
  const status = await read(repo, options);
  const refusal = trainRefusal(status, options.promote, status ? head() : null);
  if (refusal) throw new Error(refusal);
  if (status) await verify(repo);
  return status;
}

export async function pushMain(repo, args) {
  const options = parseMainPushArgs(args);
  const batchJournal = options.batchJournal && await import('./batch-publication-journal.mjs');
  options.sourceStore = selectedSourceStore(repo, options.sourceStore);
  const managed = managedPublication(repo);
  if (options.completionIntent && !managed)
    throw new Error('--completion-intent requires managed publication in the code checkout');
  if (managed && (options.remote !== 'origin' || ![mainRef, stagingRef].includes(options.target)))
    throw new Error('Managed publication supports only origin main and origin integration');
  if (managed) requireCompleteManagedHistory(repo);
  if (!acceptedHooksPath(repo, git(repo, ['config', '--get', 'core.hooksPath'])))
    throw new Error('Run scripts/install-git-hooks.sh before main push');
  options.ciFirst = await ciFirstPush(repo, options);
  if (options.ciFirst)
    console.error(
      'CI First (HS2-ZGS7JP): pushing main without a full-gate receipt; the covering main CI run is the gate.',
    );
  const receiptOnly = requiresPrecomputedReceipt(options);
  // Fail at once, before reserving main, when the gate has not passed on this tree.
  if (receiptOnly) await verifyReceipt(repo, options);
  const train = await releaseTrainGate(repo, options);
  if (train)
    console.error(`Release train (HS2-RCKZSE): departure ${train.open_departure.id} promotes ${options.promote}.`);
  let window = await acquire(repo, options);
  const token = window.value.token;
  const control = new AbortController();
  // HS2-RY0ZMX: an agent tool that ends a long foreground command at its timeout, or an interrupt,
  // signals this push; record it so the stopped gate is not mistaken for a heartbeat failure.
  let receivedSignal;
  const onSignal = (name) => {
    receivedSignal ??= name;
    control.abort(`the push received ${name}`);
  };
  process.once('SIGINT', onSignal);
  process.once('SIGTERM', onSignal);
  let heartbeatError;
  const heartbeat = setInterval(() => {
    try {
      window = renew(repo, token);
      authority(repo, window.value);
    } catch (error) {
      // HS2-QP2AM2: a stalled Git launch skips this renewal while the last one still covers the next
      // tick; only a lease that could lapse before then, or a lost reservation, stops the push.
      if (heartbeatTolerates(error, window.value.expiresAt, Date.now())) {
        console.warn(`Main integration heartbeat skipped one renewal: ${error.message}`);
        return;
      }
      heartbeatError = error;
      control.abort(`the heartbeat failed: ${error.message}`);
    }
  }, heartbeatMs);
  const check = () => {
    if (heartbeatError) throw heartbeatError;
    return assertOwner(repo, token);
  };
  try {
    authority(repo, window.value);
    const before = await preflight(repo, window.value, control.signal, managed);
    if (options.ciFirstObservedMain && options.ciFirstObservedMain !== before)
      throw new Error('Origin main changed after CI First observed it (HS2-KW2R9T). Fetch main and retry.');
    const journalBase = options.gateArgs[options.gateArgs.indexOf('--base') + 1];
    if (batchJournal && (before !== journalBase || before === window.value.head))
      throw new Error('Batch journal requires the exact previous origin/main before publishing');
    const publication = managed ? await publicationSnapshot(repo, window.value, control.signal) : null;
    check();
    // HS2-GT57BQ: a promotion's gate is the green CI run on the exact SHA, not a local receipt.
    if (options.mode === 'promote' && before === window.value.head) return window.value.head;
    if (options.mode !== 'promote' && !options.skipTests && !options.ciFirst) {
      if (!receiptOnly) {
        await child(repo, 'bash', ['scripts/check.sh', ...options.gateArgs], { signal: control.signal });
        check();
      }
      // The reserved HEAD is verified again: the tree checked before the reservation may have moved.
      await verifyReceipt(repo, options, control.signal);
      check();
    }
    authority(repo, window.value);
    const oldTip = await preflight(repo, window.value, control.signal, managed);
    if (options.ciFirstObservedMain && options.ciFirstObservedMain !== oldTip)
      throw new Error('Origin main changed after CI First observed it (HS2-KW2R9T). Fetch main and retry.');
    check();
    if (options.ciFirstObservedMain) {
      // The writer reservation can wait on another integration. Confirm recovery
      // again before any publication work trusts the reserved receipt-free bit.
      if (!(await ciFirstPush(repo, options)) || options.ciFirstObservedMain !== oldTip)
        throw new Error('CI First publication evidence changed during reservation (HS2-KW2R9T). Replan before pushing.');
      check();
    }
    let journal;
    if (batchJournal) {
      if (oldTip !== journalBase) throw new Error('Origin/main moved while the batch smoke gate ran');
      let request;
      try {
        request = JSON.parse(readFileSync(resolve(repo, options.batchJournal), 'utf8'));
      } catch {
        throw new Error('Could not read the reviewed batch publication input');
      }
      if (typeof request?.batch !== 'string' || !request.batch)
        throw new Error('Batch journal review must name a batch and its shipping mapping');
      const plan = JSON.parse(await child(repo, 'bash', ['scripts/check.sh', '--plan', ...options.gateArgs], {
        signal: control.signal,
        output: true,
        timeoutMs: 120_000,
      }));
      check();
      journal = batchJournal.sealBatchJournal(repo, {
        ...authority(repo, window.value, request.batch),
        identity: options.identity,
        assignments: options.assignments,
        request,
        base: oldTip,
        head: window.value.head,
        plan,
      });
    }
    let phaseTickets;
    let preparedIntent;
    if (options.completionIntent) {
      if (oldTip === window.value.head)
        throw new Error('Code HEAD is already on origin main; inspect its existing publication before retrying');
      phaseTickets = await phaseTicketIds(repo, options, control.signal);
      preparedIntent = await prepareCompletionIntent(repo, options, window.value.head, control.signal);
    }
    let marker = null;
    if (publication) {
      const current = await publicationSnapshot(repo, window.value, control.signal);
      if (
        Object.entries(publication.refs).some(([ref, oid]) => current.refs[ref] !== oid) ||
        current.refs[options.target] !== oldTip
      )
        throw new Error('Managed publication origin refs changed while gating; inspect the new base before publishing');
      if (oldTip === window.value.head) return window.value.head;
      const previous = current.refs[publicationRef];
      const acquisition = publicationAcquisition(repo, previous, current.owner);
      let completion = {};
      if (preparedIntent) {
        check();
        authority(repo, window.value);
        assertSnapshot(repo, window.value);
        completion = { completionIntent: await publishCompletionIntent(preparedIntent, control.signal) };
      }
      marker = {
        previous,
        ...completion,
        next: newPublicationMarker(repo, current.owner, previous, {
          target: options.target,
          head: window.value.head,
          acquisition,
          ...completion,
        }),
      };
    }
    check();
    phaseTickets ??= await phaseTicketIds(repo, options, control.signal);
    check();
    for (const ticket of phaseTickets) await editPhase(repo, options, ticket, 'integrating', control.signal);
    check();
    if (journal) {
      const { batch, coordinator } = authority(repo, window.value, journal.batch);
      batchJournal.verifyJournalMembers(journal, batch, options.identity, coordinator);
    }
    const ready = writeWindow(repo, readWindow(repo).oid, {
      ...window.value,
      phase: 'ready',
      oldTip,
      ...(marker ? { publication: marker } : {}),
    });
    if (!ready) throw new Error('Main reservation changed before push');
    window = ready;
    const expected = oldTip ?? zero;
    verifyMainPush(repo, token, options.remote, options.target, window.value.head, expected, marker);
    // HS2-GT57BQ: a rebuilt integration tip replaces exactly the old one it was checked against.
    const lease =
      options.mode === 'staged' && (marker || (oldTip && !isAncestor(repo, oldTip, window.value.head)))
        ? [`--force-with-lease=${options.target}:${oldTip ?? ''}`]
        : [];
    const gitFlags = marker ? [...options.gitFlags, ...managedPushArgs(marker.previous)] : options.gitFlags;
    const refspecs = [`${window.value.head}:${options.target}`];
    if (marker) refspecs.push(`${marker.next}:${publicationRef}`);
    if (journal) {
      if (JSON.stringify(batchJournal.readBatchJournal(repo, journal.batch)) !== JSON.stringify(journal))
        throw new Error('The immutable batch journal changed before publication');
      batchJournal.requireJournalOrigin(repo, journal);
    }
    await child(repo, 'git', ['push', ...gitFlags, ...lease, options.remote, ...refspecs], {
      signal: control.signal,
      timeoutMs: 10 * 60_000,
      env: { ...withoutGitRepositoryEnv(process.env), HOTSHEET_MAIN_WINDOW_TOKEN: token },
    });
    check();
    const confirmedRefs = marker ? await publicationRefs(repo, control.signal) : null;
    const confirmed = confirmedRefs
      ? confirmedRefs[options.target]
      : await remoteTip(repo, options.remote, control.signal, options.target);
    if (confirmedRefs && (confirmedRefs[publicationRef] !== marker.next || confirmed !== window.value.head))
      throw new Error('Cannot confirm the paired managed publication; inspect origin before recording ticket phases');
    if (options.mode === 'staged' && confirmed !== window.value.head)
      throw new Error(`Push returned, but remote ${options.target} is not the reserved commit`);
    if (confirmed !== window.value.head) {
      if (!confirmed) throw new Error('Remote main disappeared after push');
      if (gitResult(repo, ['cat-file', '-e', `${confirmed}^{commit}`]).status !== 0)
        await child(repo, 'git', ['fetch', '--no-tags', '--no-write-fetch-head', options.remote, 'main'], {
          signal: control.signal,
          timeoutMs: 120_000,
        });
      if (gitResult(repo, ['merge-base', '--is-ancestor', window.value.head, confirmed]).status !== 0)
        throw new Error('Push returned, but remote main does not contain the reserved commit');
    }
    try {
      for (const ticket of phaseTickets) await editPhase(repo, options, ticket, 'final_testing', control.signal);
    } catch (error) {
      console.error(
        `Remote main contains ${window.value.head}; set the ticket to final_testing manually: ${error.message}`,
      );
    }
    if (options.ciFirst)
      console.error(
        `CI First: CI is the gate. Keep the ticket in final_testing until node scripts/ci-gate.mjs status --covers ${window.value.head} is green; attribute and report any red run.`,
      );
    return window.value.head;
  } catch (error) {
    // HS2-RXYJ6G: a heartbeat failure aborts the gate, whose own exit (often a null code) would
    // otherwise hide the reason the reservation stopped.
    const diagnostics = error?.exitSignal ? `\n${gateDiagnostics()}` : '';
    if (heartbeatError && error !== heartbeatError)
      throw new Error(
        `Main integration heartbeat stopped the push: ${heartbeatError.message}\n${error.message}${diagnostics}`,
        {
          cause: error,
        },
      );
    if (receivedSignal)
      throw new Error(
        `Main integration push received ${receivedSignal} and stopped its gate. A tool timeout or interrupt ends a ` +
          'foreground push: run scripts/check.sh first, then the push (it reuses the exact receipt), or run the push ' +
          `as a background command (docs/12-code-organization-and-testing.md, local push gate).\n${error.message}${diagnostics}`,
        { cause: error },
      );
    if (diagnostics) throw new Error(`${error.message}${diagnostics}`, { cause: error });
    throw error;
  } finally {
    clearInterval(heartbeat);
    control.abort();
    process.removeListener('SIGINT', onSignal);
    process.removeListener('SIGTERM', onSignal);
    const current = readWindow(repo);
    if (current?.value.token === token) deleteWindow(repo, current);
  }
}

async function main() {
  const [command, ...args] = process.argv.slice(2);
  if (command === 'verify') {
    const [remote, target, localSha, remoteSha, previous, next] = args;
    if (![4, 6].includes(args.length))
      throw new Error('verify needs remote, target, code SHAs and optional marker SHAs');
    const marker = previous === undefined ? null : { previous, next };
    const value = verifyMainPush(
      project,
      process.env.HOTSHEET_MAIN_WINDOW_TOKEN,
      remote,
      target,
      localSha,
      remoteSha,
      marker,
    );
    // HS2-GT57BQ: a promotion was gated by its green CI run, which authority() re-read.
    // HS2-ZGS7JP: a CI First reservation recorded that its covering main CI run is the gate.
    if (value.mode !== 'promote' && !value.skipTests && !value.ciFirst)
      await child(project, 'bash', ['scripts/check.sh', '--verify-receipt', ...value.gateArgs]);
    verifyMainPush(project, process.env.HOTSHEET_MAIN_WINDOW_TOKEN, remote, target, localSha, remoteSha, marker);
  } else if (command === 'publication') {
    await publicationCommand(project, args);
  } else if (command === 'verify-publication-claim') {
    if (args.length !== 3) throw new Error('verify-publication-claim needs remote and old/new marker SHAs');
    verifyPublicationClaim(project, ...args);
  } else if (command === 'push') {
    const sha = await pushMain(project, args);
    const options = parseMainPushArgs(args);
    console.log(`Confirmed remote ${options.target.slice(11)} contains ${sha}`);
  } else throw new Error('Expected push or verify');
}

if (process.argv[1] && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url)))
  main().catch((error) => {
    console.error(error.message);
    process.exitCode = 1;
  });
