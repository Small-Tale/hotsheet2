#!/usr/bin/env node
// HS2-H21PJS: qualify the shipping range of a red full main run for the existing attribution filer.
import { mkdtempSync, realpathSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';
import { GATE_EVENTS, latestGreenRun, readCompleteManagedHistory } from './ci-gate.mjs';
import { command, parseTicket } from './ci-completion-proposal.mjs';
import {
  attribute,
  changedFiles,
  fetchRun,
  fileAll,
  parseLcov,
  repoView,
  storeConnection,
} from './ci-failure-attribution.mjs';

const SHA = /^[a-f0-9]{40}$/i;
const SLUG = /^[A-Z][A-Z0-9]*-[A-Z0-9]{6}$/;
const SUBJECT_SLUG = /^([A-Z][A-Z0-9]*-[A-Z0-9]{6})(?:\s|$)/;
const CI_FIELDS = 'databaseId,attempt,workflowName,headBranch,event,status,conclusion,headSha,createdAt,url';
const RED = new Set(['failure', 'timed_out', 'startup_failure', 'action_required']);
const OPTIONS = {
  run: { type: 'string' },
  'green-run': { type: 'string' },
  project: { type: 'string', default: '.' },
  store: { type: 'string' },
  'report-to': { type: 'string' },
  'actor-role': { type: 'string' },
  'actor-id': { type: 'string' },
  'dry-run': { type: 'boolean' },
  cli: { type: 'string' },
  help: { type: 'boolean' },
};

function runId(value) {
  if (!/^[1-9][0-9]*$/.test(value ?? '') || !Number.isSafeInteger(Number(value)))
    throw new Error('Use a positive numeric GitHub Actions run id');
  return Number(value);
}

function redMainRun(value, expected) {
  if (
    value?.databaseId !== expected ||
    value.workflowName !== 'CI' ||
    value.headBranch !== 'main' ||
    !GATE_EVENTS.has(value.event) ||
    value.status !== 'completed' ||
    !RED.has(value.conclusion) ||
    typeof value.headSha !== 'string' ||
    !SHA.test(value.headSha) ||
    !Number.isSafeInteger(value.attempt) ||
    value.attempt < 1
  )
    throw new Error('The selected run must be a completed red full CI run on main');
  return { ...value, headSha: value.headSha.toLowerCase() };
}

export function greenPredecessor(history, candidates) {
  if (!Array.isArray(candidates)) throw new Error('GitHub did not return a list of candidate CI runs');
  const bySha = new Map();
  for (const candidate of candidates) {
    const green = latestGreenRun([candidate]);
    if (!green) continue;
    const sha = green.headSha.toLowerCase();
    const previous = bySha.get(sha);
    if (!previous || Date.parse(green.createdAt) > Date.parse(previous.createdAt)) bySha.set(sha, green);
  }
  if (bySha.has(history[0]))
    throw new Error('The red source also has a green full CI run and gives no new shipping range');
  const predecessor = history.slice(1).find((sha) => bySha.has(sha));
  if (!predecessor) throw new Error('No green full CI run covers an earlier first-parent revision of the red main run');
  return { ...bySha.get(predecessor), headSha: predecessor };
}

export function rangeManifest({ red, green, commits, projectId, connection, resolveTicket }) {
  const tickets = new Map();
  const skipped = [];
  for (const { sha, subject } of commits) {
    const slug = SUBJECT_SLUG.exec(subject)?.[1];
    if (!slug) {
      skipped.push({ sha, reason: 'no-slug-first-subject' });
      continue;
    }
    if (!tickets.has(slug)) {
      const record = resolveTicket(slug);
      tickets.set(
        slug,
        record
          ? {
              slug,
              ticket: { project_id: projectId, connection_id: connection, native_id: record.id },
              source_commits: [],
              shipping_commits: [],
            }
          : null,
      );
    }
    const entry = tickets.get(slug);
    if (entry) entry.shipping_commits.push(sha);
    else skipped.push({ sha, slug, reason: 'ticket-not-found-in-linked-store' });
  }
  return {
    range: {
      green: green.headSha,
      greenRun: green.databaseId,
      red: red.headSha,
      redRun: red.databaseId,
      attempt: red.attempt,
    },
    manifest: {
      version: 1,
      batch_id: `ci-first-${red.databaseId}`,
      project_id: projectId,
      shipping_sha: red.headSha,
      tickets: [...tickets.values()].filter(Boolean),
    },
    skipped,
  };
}

function repositorySlug(url) {
  const match =
    /^(?:https:\/\/github\.com\/|ssh:\/\/git@github\.com\/|git@github\.com:)([A-Za-z0-9-]+\/[A-Za-z0-9_.-]+)$/.exec(
      url,
    );
  if (!match) throw new Error('The project origin must name a GitHub repository');
  return match[1].replace(/\.git$/, '');
}

function commandContext(run, options) {
  const project = realpathSync(resolve(options.project));
  const store = realpathSync(resolve(options.store));
  const binary = options.cli ?? process.env.HOTSHEET_CLI ?? 'hotsheet-cli';
  const checked = (program, args, cwd, description, input) => {
    const result = run(program, args, cwd, input);
    if (result.status !== 0) throw new Error(`Could not ${description}`);
    return result.stdout.trimEnd();
  };
  const git = (args, cwd = project) =>
    checked('git', ['--no-replace-objects', ...args], cwd, `read or prepare Git history (${args[0]})`);
  if (realpathSync(git(['rev-parse', '--show-toplevel'])) !== project) throw new Error('Select the project’s Git root');
  const repository = repositorySlug(git(['remote', 'get-url', 'origin']));
  const wrapped = (program, args, cwd, input) => {
    if (program === 'gh') return run('gh', [...args, '--repo', repository], project, input);
    if (program === 'git') return run('git', ['--no-replace-objects', ...args], cwd, input);
    return run(program === 'hotsheet-cli' ? binary : program, args, cwd, input);
  };
  const storeArgs = (args) => ['-C', store, ...args];
  const cli = (args, description, input) => checked(binary, storeArgs(args), project, description, input);
  const checkout = JSON.parse(cli(['checkout', 'resolve', project], 'resolve the registered project checkout'));
  const connection = storeConnection(store);
  if (
    !checkout.id ||
    !checkout.root ||
    realpathSync(checkout.root) !== project ||
    !connection ||
    !checkout.sources?.some((source) => source.provider === 'git' && source.connection_id === connection)
  )
    throw new Error('The selected Git ticket store must be linked to this registered project');
  const strategy = JSON.parse(
    cli(['coordination', '--project', project, 'development-strategy-resolve'], 'read the development strategy'),
  );
  if (strategy.preset !== 'ci-first' || strategy.push_without_receipt !== true)
    throw new Error('This project must resolve CI First to use its range attribution');
  const gh = (args) =>
    JSON.parse(checked('gh', [...args, '--repo', repository], project, 'read the selected repository CI evidence'));
  const readRun = (id) => gh(['run', 'view', String(id), '--json', CI_FIELDS]);
  const resolveTicket = (slug) => {
    const result = run(binary, storeArgs(['show', slug]), project);
    if (result.status !== 0) {
      if (/not found|does not exist|unknown (?:ticket|slug)/i.test(result.stderr ?? '')) return null;
      throw new Error(`Could not read ticket ${slug} from the linked store`);
    }
    const ticket = parseTicket(result.stdout);
    if (!ticket.id || ticket.slug !== slug) throw new Error(`Could not verify the identity of ticket ${slug}`);
    return ticket;
  };
  return { project, store, checkout, connection, repository, git, wrapped, cli, gh, readRun, resolveTicket };
}

function persistSummary(ctx, options, result, target) {
  const { range, manifest, skipped, filed } = result;
  const marker = `ci-first-attribution: ${range.redRun}:${range.attempt}:${range.red}`;
  const shown = ctx.cli(['show', target.id], 'read the report ticket');
  if (parseTicket(shown).id !== target.id) throw new Error('The report ticket identity changed during attribution');
  const notes = shown.split('<!-- hotsheet:notes:begin -->')[1] ?? '';
  if (notes.split('\n').includes(marker)) return 'existing';
  const followUps = [...new Set(filed.map((entry) => entry.slug))];
  const note = [
    '## CI First attribution',
    '',
    `Full main CI run ${range.redRun} attempt ${range.attempt} was red at \`${range.red}\`. [GitHub Actions run](https://github.com/${ctx.repository}/actions/runs/${range.redRun})`,
    `The last green source for this range was \`${range.green}\` (run ${range.greenRun}).`,
    `The manifest qualified ${manifest.tickets.length} ticket(s) and left ${skipped.length} commit(s) unattributed.`,
    ...(followUps.length
      ? [`Follow-ups for the observed failures: ${followUps.join(', ')}.`]
      : ['The selected run yielded no attribution follow-up.']),
    '',
    marker,
  ].join('\n');
  const args = ['edit', target.id, '--note-file', '-'];
  if (options['actor-role']) args.push('--actor-role', options['actor-role']);
  if (options['actor-id']) args.push('--actor-id', options['actor-id']);
  ctx.cli(args, 'record the CI First summary note', note);
  return 'recorded';
}

export function main(args = process.argv.slice(2), { run = command, log = console.log } = {}) {
  const { values: options } = parseArgs({ args, options: OPTIONS, strict: true });
  if (options.help) {
    log(
      'Usage: node scripts/ci-first-attribution.mjs --run <red-run> --store <linked-store> [--project <checkout>] [--green-run <earlier-green>] [--dry-run] [--report-to <ticket-slug>]',
    );
    return;
  }
  if (!options.store) throw new Error('--store must select the registered project’s linked Git ticket store');
  if ((options['report-to'] || !options['dry-run']) && !SLUG.test(options['report-to'] ?? ''))
    throw new Error('Provide a valid --report-to <ticket-slug> when applying or previewing a designated report');
  const redId = runId(options.run);
  const ctx = commandContext(run, options);
  const red = redMainRun(ctx.readRun(redId), redId);
  const greenId = options['green-run'] ? runId(options['green-run']) : null;
  const selected =
    greenId === null
      ? ctx.gh([
          'run',
          'list',
          '--workflow',
          'CI',
          '--branch',
          'main',
          '--status',
          'success',
          '--limit',
          '100',
          '--json',
          CI_FIELDS,
        ])
      : [ctx.readRun(greenId)];
  if (greenId !== null && selected[0]?.databaseId !== greenId)
    throw new Error('GitHub did not return the designated green run');
  const target = options['report-to'] && ctx.resolveTicket(options['report-to']);
  if (options['report-to'] && !target)
    throw new Error('The designated report ticket was not found in the selected store');
  const { green, commits } = readCompleteManagedHistory(ctx.project, () => {
    const history = ctx.git(['rev-list', '--first-parent', 'refs/remotes/origin/main']).split('\n');
    const start = history.indexOf(red.headSha);
    if (start < 0) throw new Error('Fetch origin/main so local Git can prove the red run’s first-parent history');
    const green = greenPredecessor(history.slice(start), selected);
    const lines = ctx.git([
      'log',
      '--first-parent',
      '--reverse',
      '--format=%H%x09%s',
      `${green.headSha}..${red.headSha}`,
    ]);
    const commits = lines
      .split('\n')
      .filter(Boolean)
      .map((line) => {
        const [sha, ...subject] = line.split('\t');
        if (!SHA.test(sha)) throw new Error('Git returned a malformed shipping commit');
        return { sha, subject: subject.join('\t') };
      });
    return { green, commits };
  });
  const result = rangeManifest({
    red,
    green,
    commits,
    projectId: ctx.checkout.id,
    connection: ctx.connection,
    resolveTicket: ctx.resolveTicket,
  });
  if (!options['dry-run'] && result.skipped.some((entry) => entry.slug))
    throw new Error(
      'A slug-first commit could not be qualified in the linked source; review its identity with --dry-run',
    );
  result.proposals = [];
  if (result.manifest.tickets.length) {
    const scratch = mkdtempSync(join(tmpdir(), 'hotsheet-ci-first-'));
    try {
      const checkout = join(scratch, 'checkout');
      ctx.git(['clone', '--shared', '--no-checkout', '--quiet', '--', ctx.project, checkout], scratch);
      ctx.git(['remote', 'remove', 'origin'], checkout);
      ctx.git(['checkout', '--detach', '--quiet', red.headSha], checkout);
      const input = fetchRun(redId, { project: checkout, run: ctx.wrapped });
      if (
        input.run.headSha?.toLowerCase() !== red.headSha ||
        input.run.attempt !== red.attempt ||
        input.run.conclusion !== red.conclusion
      )
        throw new Error('The red CI attempt changed while collecting attribution evidence');
      const repo = repoView(checkout, { run: ctx.wrapped });
      const coverage = new Map();
      for (const text of input.coverage ?? []) parseLcov(text, repo.files, coverage);
      const manifest = {
        ...result.manifest,
        tickets: result.manifest.tickets.map((ticket) => ({
          ...ticket,
          changes: changedFiles(ticket, { project: checkout, run: ctx.wrapped }),
        })),
      };
      result.proposals = attribute({ manifest, parsed: input.parsed, run: input.run, repo, coverage }).proposals;
    } finally {
      rmSync(scratch, { recursive: true, force: true });
    }
  }
  if (options['dry-run']) result.dryRun = true;
  else {
    const current = redMainRun(ctx.readRun(redId), redId);
    if (current.attempt !== red.attempt || current.headSha !== red.headSha || current.conclusion !== red.conclusion)
      throw new Error('The red CI attempt changed before recording');
    result.filed = fileAll(result, {
      store: ctx.store,
      projectId: ctx.checkout.id,
      run: ctx.wrapped,
      actor: { role: options['actor-role'], id: options['actor-id'] },
    });
    result.reportNote = persistSummary(ctx, options, result, target);
  }
  log(JSON.stringify(result, null, 2));
  return result;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === resolve(process.argv[1])) {
  try {
    main();
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
