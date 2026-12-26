import assert from 'node:assert/strict';
import test from 'node:test';
import { authorizeMainState, identityRepairHint } from './main-integration-window.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

const project = 'checkout-123456789abc';
const source = 'a'.repeat(64);
const now = 1000;
const value = { identity: null, assignment: null, standalone: false };
const state = () => ({
  version: 6,
  project_id: project,
  source_id: source,
  stopped: null,
  integrator: null,
  assignments: {},
});
const authorize = (pool, request = value) => authorizeMainState(pool, request, project, source, now);

test('HS2-BND42N absent and retained pools have explicit standalone rules', ROOT_TEST_OPTIONS, () => {
  assert.equal(authorize(null), 'standalone');
  assert.throws(() => authorize(null, { ...value, identity: { id: 'i', session: 'g' } }));
  assert.throws(() => authorize(state()), /explicit --standalone/);
  assert.equal(authorize(state(), { ...value, standalone: true }), 'standalone');
  assert.throws(() => authorize({ ...state(), stopped: 'drained' }), /explicit --standalone/);
  assert.equal(authorize({ ...state(), stopped: 'drained' }, { ...value, standalone: true }), 'standalone');
});

test('HS2-BND42N exact live integrator generation and code handoff fence push', ROOT_TEST_OPTIONS, () => {
  const pool = state();
  pool.integrator = { id: 'i', generation: 'g', expires_at: now + 1 };
  const owner = { ...value, identity: { id: 'i', session: 'g' } };
  assert.equal(authorize(pool, owner), 'integrator');
  assert.throws(() => authorize(pool, value), /Live integrator/);
  assert.throws(() => authorize(pool, { ...owner, identity: { id: 'i', session: 'old' } }), /Live integrator/);
  pool.assignments.handoff = { id: 'handoff', phase: 'integrating', handoff: { kind: 'code', commit: 'b'.repeat(40) } };
  assert.throws(() => authorize(pool, owner), /Specify the active/);
  assert.equal(authorize(pool, { ...owner, assignment: 'handoff' }), 'integrator');
  assert.throws(() => authorize(pool, { ...owner, assignment: 'wrong' }), /sole integrating code/);
  pool.assignments.handoff.phase = 'verifying';
  assert.throws(() => authorize(pool, { ...owner, assignment: 'handoff' }), /sole integrating code/);
});

test('HS2-BND42N expired review fence and incompatible source fail closed', ROOT_TEST_OPTIONS, () => {
  const pool = state();
  pool.integrator = { id: 'i', generation: 'g', expires_at: now - 1 };
  pool.assignments.handoff = { id: 'handoff', phase: 'integrating', commit: 'b'.repeat(40) };
  assert.throws(() => authorize(pool, { ...value, standalone: true }), /needs recovery/);
  assert.throws(() => authorize(pool, { ...value, identity: { id: 'i', session: 'g' } }), /expired/);
  pool.assignments = {};
  assert.equal(authorize(pool, { ...value, standalone: true }), 'standalone');
  pool.source_id = 'wrong';
  assert.throws(() => authorize(pool, { ...value, standalone: true }), /Incompatible/);
  pool.source_id = source;
  pool.version = 2;
  assert.throws(() => authorize(pool, { ...value, standalone: true }), /Incompatible/);
});

test('HS2-67N8SJ an id mismatch names the exact repair-identity command; a schema mismatch does not', ROOT_TEST_OPTIONS, () => {
  const request = { ...value, standalone: true, sourceStore: '/stores/tickets' };
  const stale = (pool) => () => authorizeMainState(pool, request, project, source, now, null, '/checkouts/hotsheet2');
  const repair =
    /Incompatible coordination pool or ticket source; .*`hotsheet-cli -C '\/stores\/tickets' coordination --project '\/checkouts\/hotsheet2' repair-identity --dry-run`/;
  assert.throws(stale({ ...state(), project_id: 'hotsheet2-56cb7cbc08b0' }), repair);
  assert.throws(stale({ ...state(), source_id: 'b'.repeat(64) }), repair);
  assert.throws(stale({ ...state(), version: 11 }), (error) => {
    assert.match(error.message, /Incompatible coordination pool schema 11/);
    assert.doesNotMatch(error.message, /repair-identity/);
    return true;
  });
  // Without a shipping path the hint still names the command with placeholders.
  assert.throws(
    () => authorize({ ...state(), source_id: 'b'.repeat(64) }, { ...value, standalone: true }),
    /--project '<repo>' repair-identity --dry-run/,
  );
  assert.match(
    identityRepairHint('/r', '/s'),
    /^if the checkout or its ticket store moved, run `hotsheet-cli -C '\/s'/,
  );
});

test('HS2-9G0M3V a batch push needs a batch integrator and exactly the integrating members', ROOT_TEST_OPTIONS, () => {
  const pool = { ...state(), version: 8 };
  pool.integrator = { id: 'i', generation: 'g', expires_at: now + 1, strategy: 'batch' };
  const code = (id) => ({ id, phase: 'integrating', handoff: { kind: 'code', commit: 'b'.repeat(40) } });
  pool.assignments = { 'op-1': code('op-1'), 'op-2': code('op-2') };
  const owner = { ...value, identity: { id: 'i', session: 'g' }, gateArgs: ['--smoke'] };
  const batch = { ...owner, assignment: 'op-1', assignments: ['op-1', 'op-2'] };
  assert.equal(authorize(pool, batch), 'integrator');
  assert.throws(() => authorize(pool, { ...batch, assignments: ['op-1', 'op-3'] }), /exactly the integrating/);
  pool.assignments['op-3'] = code('op-3');
  assert.throws(() => authorize(pool, batch), /exactly the integrating/);
  delete pool.assignments['op-3'];
  pool.assignments['op-2'].phase = 'ci';
  assert.throws(() => authorize(pool, batch), /exactly the integrating/);
  pool.assignments['op-2'].phase = 'integrating';
  // Schemas seven through ten are read; eleven is not.
  pool.version = 11;
  assert.throws(() => authorize(pool, batch), /Incompatible/);
  pool.version = 7;
  pool.integrator.strategy = undefined;
  assert.throws(() => authorize(pool, batch), /only for a batch integrator/);
  assert.throws(() => authorize(pool, { ...batch, gateArgs: [] }), /needs a batch integrator/);
  // The smoke gate never applies to a standalone push.
  assert.throws(() => authorize(null, { ...value, gateArgs: ['--smoke'] }), /only for a batch/);
  assert.throws(
    () => authorize({ ...state(), version: 8 }, { ...value, standalone: true, gateArgs: ['--smoke'] }),
    /only for a batch/,
  );
});

test('HS2-JBAD2Z the push wrapper reads a schema-nine pool with worker preferences', ROOT_TEST_OPTIONS, () => {
  // HS2-6WFCZR persists schema nine for worker preferences; they live on worker sessions,
  // which the wrapper does not read, so a schema-nine batch pool authorizes unchanged.
  const pool = { ...state(), version: 9 };
  pool.integrator = { id: 'i', generation: 'g', expires_at: now + 1, strategy: 'batch' };
  pool.workers = {
    w: { id: 'w', generation: 'wg', expires_at: now + 1, preferences: { only: ['tag:glance'], request: 'HS2-AAAAAA' } },
  };
  const code = (id) => ({ id, phase: 'integrating', handoff: { kind: 'code', commit: 'b'.repeat(40) } });
  pool.assignments = { 'op-1': code('op-1'), 'op-2': code('op-2') };
  const batch = {
    ...value,
    identity: { id: 'i', session: 'g' },
    gateArgs: ['--smoke'],
    assignment: 'op-1',
    assignments: ['op-1', 'op-2'],
  };
  assert.equal(authorize(pool, batch), 'integrator');
  pool.integrator = { id: 'i', generation: 'g', expires_at: now + 1 };
  pool.assignments = { 'op-1': code('op-1') };
  assert.equal(authorize(pool, { ...value, identity: { id: 'i', session: 'g' }, assignment: 'op-1' }), 'integrator');
  pool.version = 11;
  assert.throws(() => authorize(pool, batch), /Incompatible/);
});

test('HS2-H1CBM8 the push wrapper reads a schema-ten pool with admitted completion handoffs', ROOT_TEST_OPTIONS, () => {
  // Schema ten adds `completion_operation` beside a code handoff's commit; the wrapper reads
  // only the handoff kind, so an admitted batch authorizes unchanged.
  const pool = { ...state(), version: 10 };
  pool.integrator = { id: 'i', generation: 'g', expires_at: now + 1, strategy: 'batch' };
  const code = (id) => ({
    id,
    phase: 'integrating',
    handoff: { kind: 'code', commit: 'b'.repeat(40), completion_operation: '01MA58V598J21WQDF6W877NB3N' },
  });
  pool.assignments = { 'op-1': code('op-1'), 'op-2': code('op-2') };
  const batch = {
    ...value,
    identity: { id: 'i', session: 'g' },
    gateArgs: ['--smoke'],
    assignment: 'op-1',
    assignments: ['op-1', 'op-2'],
  };
  assert.equal(authorize(pool, batch), 'integrator');
  pool.version = 11;
  assert.throws(() => authorize(pool, batch), /Incompatible coordination pool schema 11/);
});

test('HS2-GT57BQ a ci-staged integrator stages, promotes only a green staged SHA and reaches main serially only when tripped', ROOT_TEST_OPTIONS, () => {
  const pool = { ...state(), version: 8 };
  pool.integrator = { id: 'i', generation: 'g', expires_at: now + 1, strategy: 'ci-staged' };
  const code = (id) => ({ id, phase: 'integrating', handoff: { kind: 'code', commit: 'b'.repeat(40) } });
  pool.assignments = { 'op-1': code('op-1'), 'op-2': code('op-2') };
  const owner = { ...value, identity: { id: 'i', session: 'g' }, gateArgs: ['--smoke'] };
  const staged = { ...owner, mode: 'staged', assignment: 'op-1', assignments: ['op-1', 'op-2'] };
  const green = 'c'.repeat(40);
  const ledger = (state, tripped = false) => ({
    version: 2,
    batches: { 'batch-1': { id: 'batch-1', state, staging: { branch: 'integration', staged_commit: green } } },
    breaker: tripped ? { consecutive_red: 2, tripped: { at: 1, reason: 'x' } } : { consecutive_red: 0 },
  });
  const auth = (request, book = null) => authorizeMainState(pool, request, project, source, now, book);
  assert.equal(auth(staged), 'integrator');
  assert.throws(() => auth({ ...staged, assignments: ['op-1'] }), /exactly the integrating|sole integrating/);
  // A plain main push is serial fallback only while the breaker is tripped.
  pool.assignments = { 'op-1': code('op-1') };
  const serial = { ...owner, gateArgs: ['--ticket', 'HS2-X'], assignment: 'op-1', assignments: ['op-1'] };
  assert.throws(() => auth(serial, ledger('ci')), /only through --promote/);
  assert.equal(auth(serial, ledger('ci', true)), 'integrator');
  // Promotion needs the exact green staged commit, moves no assignment and ignores the fence.
  const promote = { ...value, identity: { id: 'i', session: 'g' }, mode: 'promote', head: green, gateArgs: [] };
  assert.equal(auth(promote, ledger('green')), 'integrator');
  assert.throws(() => auth(promote, ledger('ci')), /No green staged batch/);
  assert.throws(() => auth({ ...promote, head: 'd'.repeat(40) }, ledger('green')), /No green staged batch/);
  assert.throws(() => auth(promote, null), /No green staged batch/);
  // Neither mode belongs to another strategy or to a standalone push.
  pool.integrator.strategy = 'batch';
  assert.throws(() => auth(promote, ledger('green')), /needs a ci-staged integrator/);
  assert.throws(() => auth({ ...staged, assignments: ['op-1'] }), /needs a ci-staged integrator/);
  pool.integrator.expires_at = now - 1;
  assert.throws(() => auth(promote, ledger('green')), /expired/);
  assert.throws(
    () =>
      authorizeMainState(
        { ...state(), version: 8 },
        { ...value, standalone: true, mode: 'staged' },
        project,
        source,
        now,
      ),
    /needs a live ci-staged integrator/,
  );
});

test('HS2-SHA5NM a live pr-review integrator never pushes main through push.sh', ROOT_TEST_OPTIONS, () => {
  const pool = { ...state(), version: 9 };
  pool.integrator = { id: 'i', generation: 'g', expires_at: now + 1, strategy: 'pr-review' };
  pool.assignments = { 'op-1': { id: 'op-1', phase: 'integrating', handoff: { kind: 'code', commit: 'b'.repeat(40) } } };
  const owner = { ...value, identity: { id: 'i', session: 'g' }, assignment: 'op-1', gateArgs: ['--ticket', 'HS2-X'] };
  const auth = (request) => authorizeMainState(pool, request, project, source, now);
  for (const request of [owner, { ...owner, mode: 'promote', head: 'c'.repeat(40) }, { ...owner, mode: 'staged' }])
    assert.throws(() => auth(request), /pr-review integrator reaches main only by merging an approved pull request/);
  // A wrong session is still the ownership error, not the strategy refusal.
  assert.throws(() => auth({ ...owner, identity: { id: 'i', session: 'old' } }), /Live integrator owns main/);
  // The same request ships under a serial or batch integrator, unchanged.
  for (const strategy of [undefined, 'serial', 'batch']) {
    pool.integrator.strategy = strategy;
    assert.equal(auth(owner), 'integrator');
  }
  // Once the pr-review integrator is gone, an explicit standalone push follows the ordinary rules.
  pool.integrator = { id: 'i', generation: 'g', expires_at: now - 1, strategy: 'pr-review' };
  pool.assignments = {};
  assert.equal(auth({ ...value, standalone: true }), 'standalone');
});
