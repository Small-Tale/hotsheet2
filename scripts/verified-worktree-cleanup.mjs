#!/usr/bin/env node
// HS2-HR3ZX4: remove only a closed ticket's verified, idle, preserved checkout.
import { spawnSync } from 'node:child_process';
import { createHash, randomUUID } from 'node:crypto';
import { existsSync, lstatSync, mkdirSync, readFileSync, readdirSync, readlinkSync, realpathSync, renameSync, statfsSync, writeFileSync } from 'node:fs';
import { basename, dirname, isAbsolute, join, parse, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { classifyRuns, parseTicket } from './ci-completion-proposal.mjs';
import { isCovered } from './ci-gate.mjs';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';

const sha = /^[0-9a-f]{40}$/i;
const operationName = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;
const hash = (value) => createHash('sha256').update(value).digest('hex');
const dependencyRoots = [
  ['node_modules'],
  ['clients', 'web', 'node_modules'],
  ['migrator', 'node_modules'],
  ['spikes', 'kerf-webawesome', 'node_modules'],
  ['target'],
  ['clients', 'web', 'src-tauri', 'target'],
];
const pathSeparators = process.platform === 'win32' ? /[\\/]/ : /\//;

export function command(binary, args, cwd, input) {
  const result = spawnSync(binary, args, {
    cwd,
    encoding: 'utf8',
    env: withoutGitRepositoryEnv(process.env),
    maxBuffer: 64 * 1024 * 1024,
    input,
  });
  if (result.error) throw result.error;
  return result;
}

function checked(run, binary, args, cwd, input) {
  const result = run(binary, args, cwd, input);
  if (result.status !== 0) throw new Error(result.stderr?.trim() || `${binary} ${args[0]} failed`);
  return result.stdout.trim();
}

function git(run, cwd, ...args) {
  return checked(run, 'git', args, cwd);
}
function requireProof(condition, reason) {
  if (!condition) throw new Error(reason);
}
function freeBytes(path) {
  const stat = statfsSync(path, { bigint: true });
  return stat.bavail * stat.bsize;
}

function registeredWorktrees(project, run) {
  return git(run, project, 'worktree', 'list', '--porcelain', '-z')
    .split('\0\0')
    .filter(Boolean)
    .map((entry) => {
      const [worktree, ...fields] = entry.split('\0');
      return { path: worktree.slice('worktree '.length), fields };
    });
}

function worktreeEntry(entries, path) {
  const match = entries.find((entry) => existsSync(entry.path) && realpathSync(entry.path) === path);
  requireProof(match, 'worktree is not registered; unknown ownership');
  requireProof(!match.fields.some((field) => /^locked(?: |$)/.test(field)), 'worktree is locked by a worker or agent session');
  requireProof(!match.fields.some((field) => /^prunable(?: |$)/.test(field)), 'worktree registration is interrupted or stale');
  const branch = match.fields.find((field) => field.startsWith('branch refs/heads/'))?.slice('branch refs/heads/'.length);
  requireProof(branch && branch !== 'main', 'worktree has no removable ticket branch');
  const head = match.fields.find((field) => field.startsWith('HEAD '))?.slice('HEAD '.length);
  requireProof(head && sha.test(head), 'worktree has no exact HEAD commit');
  return { branch, head: head.toLowerCase() };
}

// HS2-JBDXTP: realpath alone hides intermediate links into the retiring worktree.
function traversesDirectory(path, directory) {
  let current = parse(path).root;
  let remaining = path.slice(current.length).split(pathSeparators);
  let followed = 0;
  while (remaining.length) {
    const segment = remaining.shift();
    if (!segment || segment === '.') continue;
    if (segment === '..') {
      current = dirname(current);
      continue;
    }
    const next = join(current, segment);
    const entry = lstatSync(next, { bigint: true, throwIfNoEntry: false });
    if (entry?.isDirectory()) {
      if (entry.dev === directory.dev && entry.ino === directory.ino) return true;
      current = next;
      continue;
    }
    // A path with too many links cannot be used as a build root.
    if (!entry?.isSymbolicLink() || ++followed > 40) return false;
    let target = readlinkSync(next);
    if (isAbsolute(target)) {
      current = parse(target).root;
      target = target.slice(current.length);
    }
    remaining = target.split(pathSeparators).concat(remaining);
  }
  return false;
}

function independentDependencyRoots(entries, retiring) {
  const directory = lstatSync(retiring, { bigint: true });
  for (const entry of entries) {
    if (!existsSync(entry.path) || realpathSync(entry.path) === retiring) continue;
    for (const root of dependencyRoots) {
      const consumer = join(entry.path, ...root);
      requireProof(!traversesDirectory(consumer, directory), `another registered worktree depends on this worktree through ${consumer}`);
    }
  }
}

function ticketIdentity(project, store, slug, run) {
  const markdown = checked(run, 'hotsheet-cli', ['-C', store, 'show', slug], project);
  const ticket = parseTicket(markdown);
  requireProof(ticket.slug === slug && ticket.id, 'ticket identity does not match the requested slug');
  requireProof(['completed', 'verified', 'archive'].includes(ticket.status), 'ticket is not completed or verified');
  const checkout = JSON.parse(checked(run, 'hotsheet-cli', ['checkout', 'resolve', project], project));
  const source = checkout.sources?.find((item) => item.provider === 'git' && realpathSync(item.locator) === store);
  requireProof(checkout.id && source?.connection_id, 'checkout does not own this exact ticket store');
  const qualified = `@${checkout.id}/${source.connection_id}:${ticket.id}`;
  return { ticket, qualified, source, markdown };
}

function coordination(project, store, ticket, operation, run) {
  const snapshot = JSON.parse(
    checked(run, 'hotsheet-cli', ['-C', store, 'coordination', '--project', project, 'status'], project),
  );
  const liveClaim = snapshot.live_claims?.some(
    (claim) =>
      claim.ticket?.connection_id === ticket.source.connection_id && claim.ticket?.native_id === ticket.ticket.id,
  );
  requireProof(!liveClaim, 'ticket has an active claim');
  const assignments = Object.values(snapshot.state?.assignments ?? {}).filter(
    (assignment) =>
      assignment.ticket?.connection_id === ticket.source.connection_id &&
      assignment.ticket?.native_id === ticket.ticket.id,
  );
  requireProof(assignments.every((assignment) => assignment.phase === 'done'),
    'handoff, review, build, or CI wait is still active');
  const notes = ticketNotes(ticket.markdown);
  requireProof(assignments.every((assignment) => !assignment.recovery_note ||
    retiredFindingsAssignment(assignment, assignments, operation, ticket.markdown, notes) ||
    retiredCodeAssignment(assignment, assignments, operation, ticket.markdown, notes)),
    'handoff, review, build, or CI wait is still active');
  const relevant = operation ? assignments.find((assignment) => assignment.id === operation) : null;
  if (operation)
    requireProof(relevant?.phase === 'done', 'reviewed code handoff is not done');
  // HS2-AYPN79: a worker may remain registered while working on a later ticket.
  // The exact ticket claim and handoff checks above, plus liveHandles(path) below,
  // establish whether this completed worktree is still in use.
  return { assignment: relevant, assignments };
}

// HS2-X4MM1P: retain review-return audit notes without treating an arbitrary
// recovered or active assignment as safe to clean. The target code handoff is
// independently bound to its shipped commit, green batch, and integration record.
function retiredFindingsAssignment(old, assignments, operation, markdown, notes) {
  if (!operation || old.id === operation || old.handoff?.kind !== 'findings' ||
    !old.recovery_note || !old.handoff.note_id ||
    !markdown.includes(`<!-- hotsheet:note:begin ${old.recovery_note} `) ||
    !markdown.includes(`<!-- hotsheet:note:begin ${old.handoff.note_id} `)) return false;
  const transitions = old.transitions ?? [];
  const reviewed = transitions.findIndex((item) => item.kind === 'review_return' && item.actor?.role === 'integrator');
  const retired = transitions.findIndex((item, index) => index > reviewed &&
    item.kind === 'done' && item.actor?.role === 'integrator');
  if (reviewed < 0 || retired < 0) return false;
  const replacements = assignments.filter((item) => item.id !== old.id && item.phase === 'done' &&
    item.handoff?.kind === 'code' && item.worker === old.worker && !item.recovery_note &&
    (item.transitions ?? []).some((transition) => transition.kind === 'offered' &&
      transition.at > transitions[reviewed].at));
  if (replacements.length !== 1 || replacements[0].id !== operation) return false;
  return notes.some((note) => note.startsWith('## Review return') &&
      note.includes(old.id) && note.includes(old.handoff.note_id)) &&
    notes.some((note) => note.startsWith('## Worker assignment') &&
      note.includes(operation) && note.includes(old.id) && note.includes(old.recovery_note)) &&
    notes.some((note) => note.startsWith('## Coordination retirement') &&
      note.includes(old.id) && note.includes(old.handoff.note_id) && note.includes(old.recovery_note));
}

// HS2-EVHMV3: a reviewed code return can be retired after one later code
// assignment shipped. Its own worktree still needs the exact source-note and
// archive checks in retiredCodeMapping below.
function retiredCodeAssignment(old, assignments, operation, markdown, notes) {
  if (!operation || old.handoff?.kind !== 'code' || !old.recovery_note ||
    !sha.test(old.handoff.commit ?? '') ||
    !markdown.includes(`<!-- hotsheet:note:begin ${old.recovery_note} `)) return false;
  const transitions = old.transitions ?? [];
  const reviewed = transitions.findIndex((item) => item.kind === 'review_return' && item.actor?.role === 'integrator');
  const retired = transitions.findIndex((item, index) => index > reviewed &&
    item.kind === 'done' && item.actor?.role === 'integrator');
  if (reviewed < 0 || retired < 0) return false;
  const review = [...markdown.matchAll(
    /<!-- hotsheet:note:begin (\S+) [^>]*-->\n?([\s\S]*?)<!-- hotsheet:note:end -->/g,
  )].find((match) => match[1] === old.recovery_note)?.[2]?.trimStart();
  if (!review?.startsWith('## Review return') || !review.includes(old.id) ||
    !review.includes(old.handoff.commit)) return false;
  const replacements = assignments.filter((item) => item.id !== old.id && item.phase === 'done' &&
    item.handoff?.kind === 'code' && !item.recovery_note &&
    (item.transitions ?? []).some((transition) => transition.kind === 'offered' &&
      transition.at > transitions[reviewed].at));
  // HS2-EVHMV3: several reviewed returns may precede the same shipped correction. Each
  // retired sibling must have one unique later replacement, even when another
  // retired worktree is the one being cleaned now.
  if (replacements.length !== 1) return false;
  return notes.some((note) => note.startsWith('## Review return') &&
      note.includes(old.id) && note.includes(old.handoff.commit)) &&
    notes.some((note) => note.startsWith('## Coordination retirement') &&
      note.includes(old.id) && note.includes(old.handoff.commit) && note.includes(old.recovery_note));
}

function ticketNotes(markdown) {
  return [...markdown.matchAll(/<!-- hotsheet:note:begin \S+ [^>]*-->\n?([\s\S]*?)<!-- hotsheet:note:end -->/g)]
    .map((match) => match[1].trimStart());
}

// HS2-EA6DWX: patch identity is verbatim. Git's default patch-id strips every whitespace
// character, so a shipped change that differs only inside a string literal, in indentation or
// in tabs would count as the source patch and its branch would be deleted. A Git without
// `--verbatim` fails the command, and the proof refuses.
const PATCH_ID = ['patch-id', '--verbatim'];

function commitPatchId(project, commit, run) {
  requireProof(sha.test(commit), 'replacement source commit is invalid');
  const diff = git(run, project, 'show', '--format=', '--binary', commit);
  requireProof(diff, 'source commit has no patch');
  const output = checked(run, 'git', PATCH_ID, project, `${diff}\n`);
  const patch = /^([0-9a-f]{40})\s+[0-9a-f]{40}$/i.exec(output)?.[1];
  requireProof(patch, 'source patch identity is unavailable');
  return patch;
}

// HS2-HQD4QZ: a superseded operation has no code handoff of its own. Its exact
// source may be removed only when a unique reviewed replay of that patch shipped.
function supersededMapping(project, common, ticket, operation, path, branch, head, shipping, assignment, assignments, remote, ci, run) {
  requireProof(assignment && !assignment.handoff, 'superseded operation has a code handoff');
  const transitions = assignment.transitions ?? [];
  const blocked = transitions.findIndex((item) => item.kind === 'blocked' && item.actor?.role === 'worker');
  const done = transitions.findIndex((item, index) => index > blocked && item.kind === 'done' && item.actor?.role === 'integrator');
  requireProof(blocked >= 0 && done > blocked, 'old operation lacks reviewed supersession');
  const notes = ticketNotes(ticket.markdown);
  requireProof(
    notes.some((note) => note.startsWith('## Integration handoff') && note.includes(operation) && note.includes(head) && note.includes(path)),
    'old source handoff note does not identify this worktree and commit',
  );
  sourceWorktreeIdentity(project, path, branch, ticket.ticket.slug, run);
  const candidates = assignments.filter((item) =>
    item.id !== operation && item.phase === 'done' && item.handoff?.kind === 'code' &&
    item.worker === assignment.worker &&
    (item.transitions ?? []).some((transition) => transition.kind === 'offered' && transition.at > transitions[done].at),
  );
  requireProof(candidates.length === 1, 'superseded operation has ambiguous replacement ancestry');
  const replacement = candidates[0];
  const source = replacement.handoff.commit?.toLowerCase();
  requireProof(sha.test(source ?? '') && source !== head, 'replacement source commit is invalid');
  requireProof(
    notes.some((note) => note.startsWith('## Replacement worker assignment') && note.includes(replacement.id) &&
      note.includes(head) && note.includes('blocked and marked done')) &&
      notes.some((note) => note.startsWith('## Integration handoff') && note.includes(replacement.id) &&
        note.includes(source) && note.includes(head)),
    'ticket notes do not explicitly link reviewed replacement and old source',
  );
  requireProof(commitPatchId(project, head, run) === commitPatchId(project, source, run), 'replacement patch differs from old source');
  requireProof(operationName.test(replacement.id), 'replacement operation is not a safe identifier');
  const recordPath = join(common, 'hotsheet-integrations', hash(ticket.qualified), `${replacement.id}.json`);
  requireProof(existsSync(recordPath), 'replacement integration record is missing');
  const record = JSON.parse(readFileSync(recordPath, 'utf8'));
  requireProof(
    record.version === 1 && record.operation === replacement.id && record.branch === 'main' &&
    record.ticket?.project_id === ticket.qualified.split('/')[0].slice(1) &&
    record.ticket?.connection_id === ticket.source.connection_id && record.ticket?.native_id === ticket.ticket.id &&
    record.source_commits?.includes(source) && record.shipping_commits?.includes(shipping),
    'replacement integration record does not map source and shipping commits',
  );
  const member = batchGate(project, ticket.source.locator, common, ticket, replacement.id, shipping, remote, ci, run);
  requireProof(member?.source_commit === source, 'replacement batch has no exact source commit mapping');
  requireProof(
    git(run, project, 'rev-parse', '--verify', `refs/hotsheet/integration-source/${source}`) === source,
    'replacement source commit is not preserved by its integration archive ref',
  );
  return true;
}

function retiredCodeMapping(project, common, ticket, operation, path, branch, head, shipping, assignment, assignments, remote, ci, run) {
  requireProof(assignment?.handoff?.kind === 'code' && assignment.handoff.commit === head &&
    assignment.recovery_note && retiredCodeAssignment(assignment, assignments, operation,
      ticket.markdown, ticketNotes(ticket.markdown)), 'old code handoff lacks reviewed retirement');
  sourceWorktreeIdentity(project, path, branch, ticket.ticket.slug, run);
  const notes = ticketNotes(ticket.markdown);
  requireProof(notes.some((note) => note.startsWith('## Integration handoff') &&
    note.includes(operation) && note.includes(head) && note.includes(path)),
  'old code handoff note does not identify this worktree and commit');
  const replacements = assignments.filter((item) => item.id !== operation && item.phase === 'done' &&
    item.handoff?.kind === 'code' && !item.recovery_note &&
    (item.transitions ?? []).some((transition) => transition.kind === 'offered' &&
      transition.at > (assignment.transitions ?? []).find((old) => old.kind === 'review_return')?.at));
  requireProof(replacements.length === 1, 'old code handoff has ambiguous replacement ancestry');
  const replacement = replacements[0];
  requireProof(operationName.test(replacement.id) && sha.test(replacement.handoff.commit ?? ''),
    'replacement code handoff is invalid');
  const recordPath = join(common, 'hotsheet-integrations', hash(ticket.qualified), `${replacement.id}.json`);
  requireProof(existsSync(recordPath), 'replacement integration record is missing');
  const record = JSON.parse(readFileSync(recordPath, 'utf8'));
  requireProof(record.version === 1 && record.operation === replacement.id && record.branch === 'main' &&
    record.ticket?.project_id === ticket.qualified.split('/')[0].slice(1) &&
    record.ticket?.connection_id === ticket.source.connection_id && record.ticket?.native_id === ticket.ticket.id &&
    record.source_commits?.includes(replacement.handoff.commit) && record.shipping_commits?.includes(shipping),
  'replacement integration record does not map source and shipping commits');
  const member = batchGate(project, ticket.source.locator, common, ticket, replacement.id, shipping, remote, ci, run);
  requireProof(member?.source_commit === replacement.handoff.commit,
    'replacement batch has no exact source commit mapping');
  requireProof(git(run, project, 'rev-parse', '--verify',
    `refs/hotsheet/integration-source/${replacement.handoff.commit}`) === replacement.handoff.commit,
  'replacement source commit is not preserved by its integration archive ref');
}

function findingsMapping(project, ticket, operation, path, branch, head, shipping, assignment, remote, run) {
  requireProof(assignment?.handoff?.kind === 'findings' && assignment.handoff.note_id &&
    !assignment.recovery_note, 'findings handoff is not reviewed and done');
  sourceWorktreeIdentity(project, path, branch, ticket.ticket.slug, run, { findings: true });
  requireProof(head === shipping &&
    run('git', ['merge-base', '--is-ancestor', head, remote], project).status === 0,
  'findings source HEAD is not the preserved shipping base');
  const entries = [...ticket.markdown.matchAll(
    /<!-- hotsheet:note:begin (\S+) ([^>]*) -->\n?([\s\S]*?)<!-- hotsheet:note:end -->/g,
  )];
  const handoff = entries.find((entry) => entry[1] === assignment.handoff.note_id);
  requireProof(handoff?.[3].trimStart().startsWith('## Findings handoff') && handoff[3].includes(head),
    'findings note does not identify the preserved source base');
  const handoffAt = Date.parse(/created_at: (\S+)/.exec(handoff[2])?.[1] ?? '');
  const captures = [...ticket.markdown.matchAll(/^\s*filename: ([^\n]+\.png)$/gm)].map((match) => match[1]);
  requireProof(captures.length > 0 && captures.some((name) => handoff[3].includes(name)),
    'findings handoff lacks attached visual evidence');
  requireProof(entries.some((entry) => entry[3].trimStart().startsWith('## Review and completion') &&
    Date.parse(/created_at: (\S+)/.exec(entry[2])?.[1] ?? '') > handoffAt &&
    captures.some((name) => handoff[3].includes(name) && entry[3].includes(name))),
  'integrator review does not confirm an attached findings capture');
  requireProof(operationName.test(operation), 'findings operation is not a safe identifier');
}

function handoffMapping(project, common, ticket, operation, path, branch, head, shipping, assignment, batchMember, ciFirstPatch, run) {
  requireProof(operationName.test(operation), 'operation is not a safe identifier');
  const recordPath = join(common, 'hotsheet-integrations', hash(ticket.qualified), `${operation}.json`);
  requireProof(existsSync(recordPath), 'durable integration record is missing');
  const record = JSON.parse(readFileSync(recordPath, 'utf8'));
  requireProof(
    record.version === 1 &&
      record.operation === operation &&
      record.branch === 'main' &&
      record.ticket?.project_id === ticket.qualified.split('/')[0].slice(1) &&
      record.ticket?.connection_id === ticket.source.connection_id &&
      record.ticket?.native_id === ticket.ticket.id &&
      record.source_commits?.includes(head) &&
      record.shipping_commits?.includes(shipping),
    'integration record does not map this exact source and shipping commit',
  );
  const proposalPath = join(common, 'hotsheet-ci-proposals', `${operation}.json`);
  if (existsSync(proposalPath)) {
    const proposal = JSON.parse(readFileSync(proposalPath, 'utf8')).record;
    requireProof(
      proposal?.operation === operation &&
        proposal.slug === ticket.ticket.slug &&
        proposal.sourceWorktree &&
        realpathSync(proposal.sourceWorktree) === path &&
        proposal.sourceBranch === branch &&
        proposal.sourceCommit === head &&
        proposal.integrated === shipping &&
        proposal.ticket?.native_id === ticket.ticket.id &&
        proposal.ticket?.connection_id === ticket.source.connection_id,
      'reviewed handoff does not map this exact ticket, worktree, branch, and commits',
    );
  } else {
    // Dispatcher batches have no legacy proposal. Their frozen source commit is in both
    // the coordinator handoff and batch member; require a canonical ticket worktree too.
    // HS2-KVDCP3: a dispatcher code handoff integrated serially under CI First has no
    // batch member. The coordinator's frozen handoff commit and the integrator's durable
    // record (checked above for this exact operation, ticket, source and shipping
    // commit) are then the two independent writers that name the source commit, as the
    // handoff and ledger are for a batch. The shipped-patch proof and green covering CI
    // replace the batch gate, and the archive ref and canonical worktree still bind it.
    const serialCiFirst = ciFirstPatch && batchMember === false && assignment?.handoff?.kind === 'code';
    requireProof(
      assignment?.handoff?.commit === head && (batchMember?.source_commit === head || serialCiFirst),
      'reviewed batch has no exact source commit mapping',
    );
    sourceWorktreeIdentity(project, path, branch, ticket.ticket.slug, run);
  }
  const archive = `refs/hotsheet/integration-source/${head}`;
  requireProof(
    git(run, project, 'rev-parse', '--verify', archive) === head,
    'source commit is not preserved by its integration archive ref',
  );
}

// HS2-VKGV08: a batch smoke gate writes its exact receipt in the shared Git cache, not a
// root-gate marker in the primary checkout. Bind it to its exact shipped member.
function batchGate(project, store, common, ticket, operation, shipping, remote, ci, run) {
  const ledger = JSON.parse(
    checked(run, 'hotsheet-cli', ['-C', store, 'coordination', '--project', project, 'batch-status'], project),
  );
  const matches = Object.values(ledger.batches ?? {}).filter((batch) =>
    batch.tickets?.some(
      (member) =>
        member.assignment === operation &&
        member.ticket?.connection_id === ticket.source.connection_id &&
        member.ticket?.native_id === ticket.ticket.id,
    ),
  );
  // HS2-8W51AA: an aborted attempt never shipped, so it cannot compete with the
  // one effective batch. Keep every other state in the ambiguity check.
  const effective = matches.filter((batch) => batch.state !== 'aborted');
  requireProof(effective.length <= 1, 'reviewed handoff maps to multiple batches');
  if (!matches.length) return false;
  requireProof(effective.length === 1, 'reviewed batch is not green');
  const batch = effective[0];
  requireProof(
    batch.tickets.some((member) => member.assignment === operation && member.shipping_commits?.includes(shipping)),
    'reviewed batch does not map the exact shipping commit',
  );
  const correctedRed = batch.state === 'red' && batch.attributed === true &&
    /^[0-9]+$/.test(batch.run ?? '') && Array.isArray(batch.failures) && batch.failures.length > 0 &&
    batch.failures.every((failure) => failure.key?.startsWith(`${batch.run}:`) &&
      /^HS2-[A-Z0-9]+$/.test(failure.follow_up ?? '') &&
      failure.follow_up_ticket?.connection_id && failure.follow_up_ticket?.native_id) &&
    ci && ci.headSha !== batch.main_commit && String(ci.id) !== batch.run &&
    Date.parse(ci.updatedAt) > batch.concluded_at * 1000 &&
    run('git', ['merge-base', '--is-ancestor', batch.main_commit, ci.headSha], project).status === 0;
  requireProof((batch.state === 'green' || correctedRed) && sha.test(batch.main_commit ?? ''),
    'reviewed batch is not green or corrected by an attributed covering descendant');
  requireProof(
    run('git', ['merge-base', '--is-ancestor', shipping, batch.main_commit], project).status === 0 &&
      run('git', ['merge-base', '--is-ancestor', batch.main_commit, remote], project).status === 0,
    'reviewed batch does not contain the shipping commit on origin/main',
  );
  const tree = git(run, project, 'rev-parse', `${batch.main_commit}^{tree}`);
  const cache = join(common, 'hotsheet-local-gate');
  const expected = batch.smoke_checks;
  requireProof(Array.isArray(expected) && expected.length > 0, 'reviewed batch has no declared smoke checks');
  // HS2-54M43C: the ledger permits bare or cwd-qualified names, while receipts
  // keep the command and cwd separately. Bind both to the batch commit's manifest.
  const stages = JSON.parse(git(run, project, 'show', `${batch.main_commit}:scripts/gate-smoke.json`)).stages;
  requireProof(Array.isArray(stages) && stages.length === expected.length, 'reviewed batch smoke manifest differs');
  const receipts = existsSync(cache) ? readdirSync(cache).filter((name) => /^[0-9a-f]{64}\.json$/.test(name)) : [];
  const passed = receipts.some((name) => {
    const receipt = JSON.parse(readFileSync(join(cache, name), 'utf8'));
    return (
      receipt.key === name.slice(0, -5) &&
      receipt.tree === tree &&
      receipt.tier === 'smoke' &&
      receipt.profile?.smoke === true &&
      receipt.selected?.length === stages.length &&
      receipt.results?.length === stages.length &&
      stages.every((stage, index) => {
        const result = receipt.results[index];
        const qualified = stage.cwd === '.' ? stage.command : `${stage.cwd} ${stage.command}`;
        return (
          result.cwd === stage.cwd &&
          result.command === stage.command &&
          receipt.selected[index] === stage.command &&
          (expected[index] === stage.command || expected[index] === qualified) &&
          (result.status === 0 || (result.reused === true && result.status == null))
        );
      })
    );
  });
  requireProof(passed, 'reviewed batch has no successful exact-tree smoke receipt in the shared Git gate cache');
  return batch.tickets.find((member) => member.assignment === operation && member.shipping_commits?.includes(shipping));
}

function sourceWorktreeIdentity(project, path, branch, slug, run, { findings = false } = {}) {
  const token = slug.toLowerCase();
  requireProof(branch === token || branch.startsWith(`${token}-`), 'branch does not identify this ticket');
  requireProof(basename(path) === branch, 'worktree path does not identify this branch');
  const expectedRoot = join(project, '.claude', 'worktrees');
  const subpath = relative(expectedRoot, path);
  requireProof(
    subpath && !subpath.startsWith('..') && !subpath.includes('/'),
    'worktree is outside the ticket worktree root',
  );
  if (!findings) requireProof(
    git(run, path, 'log', '-1', '--format=%s').startsWith(`${slug} `),
    'source HEAD subject does not name this ticket',
  );
}

// HS2-EBART6: `remote` is the live `ls-remote` origin/main SHA, already present
// locally. Neither the primary checkout's local `main` nor a possibly stale
// `refs/remotes/origin/main` tracking ref is evidence either way.
function directMapping(project, path, branch, head, slug, remote, run) {
  sourceWorktreeIdentity(project, path, branch, slug, run);
  requireProof(
    run('git', ['merge-base', '--is-ancestor', head, remote], project).status === 0,
    'source commit is not preserved on origin/main',
  );
}

// HS2-9KY275: the CLI resolves strategy precedence, as for push (HS2-RRNZYN). Only the
// ticket's own override is passed; a cleanup session's preference never relaxes proof.
function ticketStrategyOverride(markdown) {
  const frontmatter = /^---\n([\s\S]*?)\n---/.exec(markdown)?.[1] ?? '';
  const lines = frontmatter.split('\n');
  const start = lines.indexOf('tags:');
  const tags = [];
  if (start >= 0)
    for (const line of lines.slice(start + 1)) {
      const tag = /^- (.+)$/.exec(line)?.[1];
      if (!tag) break;
      tags.push(tag.trim().replace(/^['"]|['"]$/g, ''));
    }
  const overrides = tags.filter((tag) => tag.startsWith('development-strategy:'));
  requireProof(overrides.length <= 1, 'ticket has conflicting development strategy tags');
  return overrides[0]?.slice('development-strategy:'.length);
}

function ciFirstStrategy(project, markdown, run) {
  const ticket = ticketStrategyOverride(markdown);
  const result = run('hotsheet-cli',
    ['coordination', '--project', project, 'development-strategy-resolve', ...(ticket ? ['--ticket', ticket] : [])],
    project);
  if (result.status !== 0) return { ciFirst: false, reason: result.stderr?.trim() || 'strategy resolver failed' };
  let selection;
  try {
    selection = JSON.parse(result.stdout);
  } catch {
    return { ciFirst: false, reason: 'strategy resolver returned invalid JSON' };
  }
  return {
    ciFirst: selection?.preset === 'ci-first' && selection.push_without_receipt === true,
    reason: `resolved strategy is ${selection?.preset ?? 'unknown'}`,
  };
}

// HS2-9KY275: every commit on the source branch has a patch-id equivalent on the live
// origin/main, so deleting the branch loses no unique change. Merges are never judged
// by patch identity.
// HS2-EA6DWX: the comparison is `git cherry`'s, but over verbatim patch ids, so a whitespace-only
// difference is a different patch. Any failure, including a Git without `--verbatim`, refuses.
function patchShipped(project, head, remote, run) {
  const merges = run('git', ['rev-list', '--merges', `${remote}..${head}`], project);
  if (merges.status !== 0 || merges.stdout.trim()) return false;
  try {
    const sources = git(run, project, 'rev-list', '--no-merges', `${remote}..${head}`).split('\n').filter(Boolean);
    if (!sources.length) return true;
    const base = git(run, project, 'merge-base', remote, head);
    const upstream = git(run, project, 'log', '--no-merges', '--format=commit %H', '-p', '--binary', `${base}..${remote}`);
    const shipped = new Set(
      (upstream ? checked(run, 'git', PATCH_ID, project, `${upstream}\n`) : '')
        .split('\n')
        .map((line) => /^([0-9a-f]{40})\s/i.exec(line)?.[1])
        .filter(Boolean),
    );
    return sources.every((commit) => shipped.has(commitPatchId(project, commit, run)));
  } catch {
    return false;
  }
}

// HS2-9KY275: CI First ships without an exact-tree receipt, and a restack onto a moving
// main changes the shipped commit and tree. The green covering CI run for the shipping
// commit is the gate; the source HEAD must be that shipped change (ancestor or the same
// stable patch), and no source commit may lack an equivalent on origin/main. A reviewed
// handoff (HS2-77QE0T) also keeps its integration record, proposal and archive proofs.
function ciFirstPatchProof(project, head, shipping, remote, run) {
  requireProof(patchShipped(project, head, remote, run),
    'source branch has commits whose patch is not on origin/main');
  requireProof(
    run('git', ['merge-base', '--is-ancestor', head, shipping], project).status === 0 ||
      commitPatchId(project, head, run) === commitPatchId(project, shipping, run),
    'source HEAD is not the shipped commit or its exact patch',
  );
}

function liveHandles(path, project, run) {
  const result = run('lsof', ['+D', path], project);
  requireProof(
    result.status === 1 && !result.stdout.trim() && !result.stderr.trim(),
    result.status === 0
      ? 'worktree has live process handles (agent or build)'
      : 'cannot prove the worktree has no live process handles',
  );
}

function greenCi(project, shipping, run) {
  const listed = JSON.parse(
    checked(
      run,
      'gh',
      [
        'run',
        'list',
        '--branch',
        'main',
        '--workflow',
        'CI',
        '--event',
        'push',
        '--limit',
        '100',
        '--json',
        'databaseId,headSha,headBranch,event,workflowName,status,conclusion,createdAt,updatedAt,url',
      ],
      project,
    ),
  );
  const result = classifyRuns(listed, shipping, (base, head) =>
    isCovered(base, head, (binary, args) => run(binary, args, project)),
  );
  requireProof(result.state === 'success', `covering main CI is ${result.state}`);
  const passing = result.runs.find(
    (item) => item.status === 'completed' && item.conclusion === 'success' && item.coverage === 'covered',
  );
  return { ...passing, updatedAt: listed.find((item) => item.databaseId === passing.id)?.updatedAt };
}

// HS2-EBART6: prove the exact branch tip is preserved, then compare-and-delete it.
// `git branch -d` judged merge status against the primary checkout's local `main`,
// which can lag a confirmed origin/main; that refused a proven-safe deletion after
// the worktree was already gone. A direct branch must be an ancestor of the live
// origin/main SHA; a reviewed operation keeps its exact archive-ref proof. Any
// failed proof or ref update preserves the branch and reports why.
function removeBranch(project, branch, head, operation, remote, run, ciFirstPatch = false) {
  const ref = `refs/heads/${branch}`;
  if (run('git', ['show-ref', '--verify', '--quiet', ref], project).status !== 0) return { branch: 'absent' };
  const tip = run('git', ['rev-parse', '--verify', ref], project);
  if (tip.status !== 0 || tip.stdout.trim() !== head)
    return { branch: 'preserved', branchReason: 'branch moved after verification' };
  // A findings handoff's source is the shipped base itself, so remote ancestry also
  // preserves a reviewed operation's tip without an archive ref.
  const preserved =
    run('git', ['merge-base', '--is-ancestor', head, remote], project).status === 0 ||
    (ciFirstPatch && patchShipped(project, head, remote, run)) ||
    (Boolean(operation) &&
      run('git', ['rev-parse', '--verify', `refs/hotsheet/integration-source/${head}`], project).stdout?.trim() === head);
  if (!preserved)
    return {
      branch: 'preserved',
      branchReason: operation
        ? 'source commit is neither on the confirmed origin/main nor preserved by its integration archive ref'
        : ciFirstPatch
          ? 'source branch has commits whose patch is not on the confirmed origin/main'
          : 'source commit is not contained in the confirmed origin/main',
    };
  const deleted = run('git', ['update-ref', '-d', ref, head], project);
  if (deleted.status !== 0)
    return { branch: 'preserved', branchReason: deleted.stderr?.trim() || 'branch ref deletion failed' };
  return { branch: 'removed' };
}

export function cleanup(options, { run = command } = {}) {
  const project = realpathSync(options.project),
    store = realpathSync(options.store);
  const requestedPath = resolve(options.worktree);
  const path = existsSync(requestedPath)
    ? realpathSync(requestedPath)
    : join(realpathSync(dirname(requestedPath)), basename(requestedPath));
  const slug = options.ticket,
    shipping = options.shipping?.toLowerCase();
  requireProof(
    /^HS2-[A-Z0-9]+$/.test(slug ?? '') && sha.test(shipping ?? ''),
    'ticket slug and full shipping SHA are required',
  );
  requireProof(path !== project, 'main checkout cannot be cleaned');
  const common = resolve(project, git(run, project, 'rev-parse', '--git-common-dir'));
  const intentPath = join(common, 'hotsheet-worktree-cleanup', `${hash(`${slug}\n${path}`)}.json`);
  const previous = existsSync(intentPath) ? JSON.parse(readFileSync(intentPath, 'utf8')) : null;
  if (previous) {
    requireProof(
      previous.version === 1 &&
        previous.slug === slug &&
        previous.path === path &&
        previous.shipping === shipping &&
        previous.operation === (options.operation ?? null),
      'cleanup intent maps different evidence',
    );
  }
  const identity = ticketIdentity(project, store, slug, run);
  const { assignment, assignments } = coordination(project, store, identity, options.operation, run);
  requireProof(options.operation ? assignment : true, 'operation has no matching assignment');
  const remoteLine = git(run, project, 'ls-remote', '--exit-code', 'origin', 'refs/heads/main');
  const remote = /^([0-9a-f]{40})\s+refs\/heads\/main$/i.exec(remoteLine)?.[1]?.toLowerCase();
  requireProof(
    remote && run('git', ['cat-file', '-e', `${remote}^{commit}`], project).status === 0,
    'origin/main commit is not available locally; fetch it first',
  );
  requireProof(
    run('git', ['merge-base', '--is-ancestor', shipping, remote], project).status === 0,
    'shipping commit is not on origin/main',
  );
  const tree = git(run, project, 'rev-parse', `${shipping}^{tree}`);
  const ci = greenCi(project, shipping, run);
  if (previous && !existsSync(path)) {
    // A direct ticket's receipt lived in this worktree's Git directory,
    // which Git removed with the worktree. The durable intent records that
    // the exact receipt passed earlier.
    const ref = run('git', ['show-ref', '--verify', '--quiet', `refs/heads/${previous.branch}`], project);
    if (ref.status === 0) {
      requireProof(
        git(run, project, 'rev-parse', `refs/heads/${previous.branch}`) === previous.head,
        'interrupted branch moved after cleanup intent',
      );
      if (options.operation) {
        requireProof(
          git(run, project, 'rev-parse', '--verify', `refs/hotsheet/integration-source/${previous.head}`) ===
            previous.head,
          'interrupted source commit lost its archive ref',
        );
      } else
        requireProof(
          run('git', ['merge-base', '--is-ancestor', previous.head, remote], project).status === 0 ||
            (previous.proof === 'ci-first-patch' && patchShipped(project, previous.head, remote, run)),
          'interrupted source commit is not preserved',
        );
    }
    // HS2-EBART6: an idempotent retry finishes only the remaining branch step and
    // never claims it removed the worktree again.
    if (options.dryRun)
      return { state: 'verified_already_removed', mutations: { worktree: 'already_removed',
        branch: ref.status === 0 ? 'verified' : 'absent' }, branch: previous.branch, reclaimedBytes: 0, ciRun: ci.id };
    const outcome = removeBranch(project, previous.branch, previous.head, options.operation, remote, run,
      previous.proof === 'ci-first-patch');
    return { state: outcome.branch === 'preserved' ? 'partial' : 'already_removed',
      mutations: { worktree: 'already_removed', branch: outcome.branch },
      ...(outcome.branchReason ? { branchReason: outcome.branchReason } : {}),
      branch: previous.branch, reclaimedBytes: 0, ciRun: ci.id };
  }
  requireProof(existsSync(path), 'worktree is missing without a cleanup intent');
  const resolved = realpathSync(path);
  requireProof(resolved === path, 'worktree path is a symlink or changed');
  const registered = registeredWorktrees(project, run);
  const { branch, head } = worktreeEntry(registered, path);
  requireProof(
    !git(run, path, 'status', '--porcelain=v1', '--untracked-files=all'),
    'worktree has tracked or non-ignored untracked edits',
  );
  requireProof(git(run, path, 'rev-parse', 'HEAD') === head, 'worktree HEAD changed');
  const findings = assignment?.handoff?.kind === 'findings' && !assignment.recovery_note;
  const retiredCode = assignment?.handoff?.kind === 'code' && Boolean(assignment.recovery_note);
  const superseded = Boolean(options.operation && !assignment.handoff);
  const batchPassed = options.operation && !superseded && !findings && !retiredCode
    ? batchGate(project, store, common, identity, options.operation, shipping, remote, ci, run)
    : false;
  let ciFirstPatch = false;
  if (!batchPassed && !superseded && !findings && !retiredCode) {
    // Direct and nonbatch handoffs still require their existing exact-tree root-gate marker,
    // except a ticket shipped under CI First: a direct worktree (HS2-9KY275) or a reviewed
    // nonbatch code handoff (HS2-77QE0T) then proves its shipped patch instead.
    const gateCheckout = options.operation ? project : path;
    const gateDir = resolve(gateCheckout, git(run, gateCheckout, 'rev-parse', '--git-path', 'hotsheet-root-gate'));
    const gate = join(gateDir, tree);
    if (!(existsSync(gate) && readFileSync(gate, 'utf8').trim() === tree)) {
      const missing = `shipping tree has no successful exact-tree local gate in ${options.operation ? 'the integrator' : 'this worktree'}`;
      const strategy = ciFirstStrategy(project, identity.markdown, run);
      requireProof(strategy.ciFirst, `${missing}; CI First proof unavailable: ${strategy.reason}`);
      ciFirstPatch = true;
    }
  }
  if (ciFirstPatch) ciFirstPatchProof(project, head, shipping, remote, run);
  if (superseded)
    supersededMapping(project, common, identity, options.operation, path, branch, head, shipping, assignment, assignments, remote, ci, run);
  else if (findings)
    findingsMapping(project, identity, options.operation, path, branch, head, shipping, assignment, remote, run);
  else if (retiredCode)
    retiredCodeMapping(project, common, identity, options.operation, path, branch, head, shipping, assignment, assignments, remote, ci, run);
  else if (options.operation)
    handoffMapping(project, common, identity, options.operation, path, branch, head, shipping, assignment, batchPassed,
      ciFirstPatch, run);
  // A CI First direct worktree's shipped patch replaces directMapping's exact ancestry.
  else if (ciFirstPatch) sourceWorktreeIdentity(project, path, branch, slug, run);
  else directMapping(project, path, branch, head, slug, remote, run);
  requireProof(
    run('git', ['merge-base', '--is-ancestor', head, remote], project).status === 0 || options.operation ||
      ciFirstPatch,
    'source commit is not preserved on origin/main or an integration archive ref',
  );
  independentDependencyRoots(registered, path);
  liveHandles(path, project, run);
  const proof = ciFirstPatch ? { proof: 'ci-first-patch' } : {};
  if (options.dryRun) return { state: 'verified', branch, head, shipping, ciRun: ci.id, ...proof };
  if (superseded || retiredCode) {
    const archive = `refs/hotsheet/integration-source/${head}`;
    const existing = run('git', ['rev-parse', '--verify', archive], project);
    if (existing.status === 0) requireProof(existing.stdout.trim() === head, 'old source archive ref differs');
    else git(run, project, 'update-ref', archive, head, '0'.repeat(40));
  }
  const intent = { version: 1, slug, path, branch, head, shipping, operation: options.operation ?? null, ciRun: ci.id,
    ...proof };
  if (previous)
    requireProof(
      JSON.stringify(previous) === JSON.stringify(intent),
      'cleanup intent no longer matches current evidence',
    );
  else {
    mkdirSync(dirname(intentPath), { recursive: true });
    const temporary = `${intentPath}.${randomUUID()}.tmp`;
    writeFileSync(temporary, `${JSON.stringify(intent)}\n`, { flag: 'wx', mode: 0o600 });
    renameSync(temporary, intentPath);
  }
  const before = freeBytes(project);
  git(run, project, 'worktree', 'remove', path);
  // HS2-EBART6: the worktree is gone from here on; report each mutation separately
  // so a preserved branch is a truthful partial success, not an opaque failure.
  const outcome = removeBranch(project, branch, head, options.operation, remote, run, ciFirstPatch);
  const reclaimedBytes = Number(freeBytes(project) - before);
  return {
    state: outcome.branch === 'removed' ? 'removed' : 'partial',
    mutations: { worktree: 'removed', branch: outcome.branch },
    ...(outcome.branchReason ? { branchReason: outcome.branchReason } : {}),
    branch,
    reclaimedBytes: Math.max(0, reclaimedBytes),
    ciRun: ci.id,
  };
}

function args(values) {
  const parsed = {};
  for (let index = 0; index < values.length; index += 2) {
    const key = values[index],
      value = values[index + 1];
    if (key === '--dry-run') {
      if (parsed.dryRun) throw new Error('duplicate --dry-run');
      parsed.dryRun = true;
      index -= 1;
      continue;
    }
    if (
      !['--project', '--store', '--ticket', '--worktree', '--shipping', '--operation'].includes(key) ||
      !value ||
      parsed[key.slice(2)]
    )
      throw new Error(`invalid cleanup option ${key ?? ''}`);
    parsed[key.slice(2)] = value;
  }
  for (const key of ['project', 'store', 'ticket', 'worktree', 'shipping'])
    requireProof(parsed[key], `--${key} is required`);
  return parsed;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const result = cleanup(args(process.argv.slice(2)));
    console.log(JSON.stringify(result));
    if (result.state === 'partial') {
      // HS2-EBART6: distinct exit status; rerun the same command to finish the branch step.
      console.error(`worktree ${result.mutations.worktree}; branch ${result.branch} preserved: ${result.branchReason}`);
      process.exitCode = 2;
    }
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
