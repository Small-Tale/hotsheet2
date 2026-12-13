#!/usr/bin/env node
// HS2-WKEN4X: decide whether a `CI quick` run dispatches the full `CI` workflow on main.
//
// - push: dispatch a full run when no full `CI` run on main started in the last window
//   (120 minutes), and then skip the cheap jobs because the full run covers them; otherwise
//   run only the cheap jobs.
// - schedule: follow the same window and dispatch only when main's head has had no full run.
//   A scheduled check never runs cheap jobs (HS2-8MQ8WH).
//
// A full run "started" when it is queued, running or completed other than cancelled or skipped:
// a failed full run still counts, so a red run is repaired by a push, not rerun on a timer.

import { spawnSync } from 'node:child_process';
import { appendFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { GATE_EVENTS } from './ci-gate.mjs';

export const WINDOW_MINUTES = 120;
const SHA = /^[0-9a-f]{40}$/i;
const NOT_STARTED = new Set(['cancelled', 'skipped']);

/** Full `CI` runs on main that count as started, from `gh run list --json` output. */
export function startedFullRuns(runs) {
  if (!Array.isArray(runs)) throw new Error('gh returned a non-array CI run list');
  return runs.filter(
    (run) =>
      run &&
      run.workflowName === 'CI' &&
      run.headBranch === 'main' &&
      GATE_EVENTS.has(run.event) &&
      typeof run.headSha === 'string' &&
      SHA.test(run.headSha) &&
      Number.isFinite(Date.parse(run.createdAt)) &&
      !(run.status === 'completed' && NOT_STARTED.has(run.conclusion)),
  );
}

/**
 * @param {{ event: string, headSha: string, now: number, runs: unknown, windowMinutes?: number }} input
 * @returns {{ dispatch: boolean, quick: boolean, reason: string }}
 */
export function decide({ event, headSha, now, runs, windowMinutes = WINDOW_MINUTES }) {
  if (typeof headSha !== 'string' || !SHA.test(headSha)) throw new Error('Use a full head commit SHA');
  if (!Number.isFinite(now)) throw new Error('Use a finite current time');
  const started = startedFullRuns(runs);
  const push = event === 'push';
  if (!push && event !== 'schedule') throw new Error(`CI quick does not decide for the ${JSON.stringify(event)} event`);
  if (event === 'schedule') {
    const covering = started.find((run) => run.headSha.toLowerCase() === headSha.toLowerCase());
    if (covering)
      return { dispatch: false, quick: false, reason: `main head already has full CI run ${covering.databaseId}` };
  }
  const since = now - windowMinutes * 60_000;
  const recent = started.find((run) => Date.parse(run.createdAt) >= since);
  if (recent)
    return {
      dispatch: false,
      quick: push,
      reason: `full CI run ${recent.databaseId} started within ${windowMinutes} minutes; ${push ? 'running the cheap jobs only' : 'skipping the scheduled dispatch'}`,
    };
  return {
    dispatch: true,
    quick: false,
    reason: push
      ? `no full CI run on main in ${windowMinutes} minutes; dispatching one, which covers the cheap jobs`
      : `main head has no full CI run and none started in ${windowMinutes} minutes; dispatching one`,
  };
}

function gh(args) {
  return spawnSync('gh', args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
}

function main() {
  const event = process.env.GITHUB_EVENT_NAME ?? '';
  const headSha = process.env.GITHUB_SHA ?? '';
  const output = (key, value) => {
    if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `${key}=${value}\n`);
    console.log(`${key}=${value}`);
  };
  const listed = gh([
    'run',
    'list',
    '--workflow',
    'CI',
    '--branch',
    'main',
    '--limit',
    '30',
    '--json',
    'databaseId,event,status,conclusion,headSha,headBranch,workflowName,createdAt',
  ]);
  let decision;
  try {
    if (listed.status !== 0) throw new Error(listed.stderr.trim() || 'gh run list failed');
    decision = decide({ event, headSha, now: Date.now(), runs: JSON.parse(listed.stdout) });
  } catch (error) {
    // Fail open toward the cheap jobs: a push still gets checked, and the schedule retries.
    console.log(`::warning::CI cadence could not decide (${error.message}); running the cheap jobs only`);
    decision = { dispatch: false, quick: event === 'push', reason: 'cadence unavailable' };
  }
  console.log(decision.reason);
  if (decision.dispatch) {
    const dispatched = gh(['workflow', 'run', 'ci.yml', '--ref', 'main']);
    if (dispatched.status !== 0) {
      console.log(`::warning::Could not dispatch CI (${dispatched.stderr.trim()}); running the cheap jobs only`);
      decision = { dispatch: false, quick: event === 'push', reason: 'dispatch failed' };
    }
  }
  output('dispatched', String(decision.dispatch));
  output('quick', String(decision.quick));
  if (process.env.GITHUB_STEP_SUMMARY)
    appendFileSync(process.env.GITHUB_STEP_SUMMARY, `CI cadence (HS2-WKEN4X): ${decision.reason}\n`);
}

if (process.argv[1] && fileURLToPath(import.meta.url) === resolve(process.argv[1])) main();
