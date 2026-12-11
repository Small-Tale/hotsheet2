#!/usr/bin/env node
/**
 * Collect bounded failure evidence from a Playwright run (HS2-FPRQFQ).
 *
 *   node scripts/playwright-failure-evidence.mjs --results <playwright outputDir> --out <dir> [--job <name>]
 *
 * The required `webkit-popup` CI job only logged a runner-local `error-context.md` path when its
 * inspector status trigger never appeared (HS2-SWRKDM, HS2-RSFDP3). Playwright writes that file per
 * failed attempt: the case name and location, every error and the page's ARIA snapshot. This copies
 * only those files (an allowlist, each capped in size and in number) into `--out`, beside a
 * `manifest.json` naming the run, attempt, job and each failed case. Screenshots, traces, videos and
 * any other output stay behind. A run with no error context (a pass, or a failure before any browser
 * case ran) writes nothing. It always exits 0 so the caller's original verdict stands.
 */

import { closeSync, copyFileSync, mkdirSync, openSync, readdirSync, readSync, statSync, writeFileSync } from 'node:fs';
import { join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

export const EVIDENCE_FILE = 'error-context.md';
/** One attempt's context holds the page snapshot; a larger file is truncated, not dropped. */
export const MAX_FILE_BYTES = 512 * 1024;
/** A run that fails this many attempts has a wider problem than one case's context can explain. */
export const MAX_FILES = 20;
const CASE_IDENTITY_BYTES = 64 * 1024;

/**
 * Every `error-context.md` under `results`, sorted by its relative directory.
 *
 * @param {string} results
 * @returns {string[]} paths relative to `results`
 */
export function findErrorContexts(results) {
  const found = [];
  const visit = (directory) => {
    let entries;
    try {
      entries = readdirSync(directory, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      const path = join(directory, entry.name);
      if (entry.isDirectory()) visit(path);
      else if (entry.isFile() && entry.name === EVIDENCE_FILE) found.push(relative(results, path));
    }
  };
  visit(results);
  // Order by directory, so `case` precedes its `case-retry1` attempt.
  const key = (path) => path.split(sep).join('\0');
  return found.sort((left, right) => (key(left) < key(right) ? -1 : key(left) > key(right) ? 1 : 0));
}

/**
 * The case a Playwright error context describes, from its `# Test info` list.
 *
 * @param {string} text
 * @returns {{ name: string | null, location: string | null }}
 */
export function caseIdentity(text) {
  const line = (label) => text.match(new RegExp(`^- ${label}: (.+)$`, 'm'))?.[1]?.trim() ?? null;
  return { name: line('Name'), location: line('Location') };
}

function readEvidencePrefix(source, limit) {
  const prefix = Buffer.alloc(limit);
  const file = openSync(source, 'r');
  try {
    let offset = 0;
    while (offset < prefix.length) {
      const count = readSync(file, prefix, offset, prefix.length - offset, offset);
      if (count === 0) break;
      offset += count;
    }
    return prefix.subarray(0, offset);
  } finally {
    closeSync(file);
  }
}

/**
 * Copy the bounded evidence and write its manifest.
 *
 * @param {{ results: string, out: string, job?: string, env?: Record<string, string | undefined> }} options
 * @returns {{ cases: Array<{ directory: string, name: string | null, location: string | null, bytes: number, truncated: boolean }>, omitted: number } | null}
 *   null when the run left no error context, so nothing was written
 */
export function collectFailureEvidence({ results, out, job, env = process.env }) {
  const contexts = findErrorContexts(results);
  if (contexts.length === 0) return null;
  const kept = contexts.slice(0, MAX_FILES);
  const cases = kept.map((path) => {
    const source = join(results, path),
      bytes = statSync(source).size,
      truncated = bytes > MAX_FILE_BYTES,
      directory = path.split(sep).slice(0, -1).join('/') || '.',
      target = join(out, directory, EVIDENCE_FILE);
    const prefix = readEvidencePrefix(source, Math.min(bytes, truncated ? MAX_FILE_BYTES : CASE_IDENTITY_BYTES));
    mkdirSync(join(out, directory), { recursive: true });
    if (truncated) {
      const text = prefix.toString('utf8');
      writeFileSync(target, `${text}\n\n[truncated at ${MAX_FILE_BYTES} of ${bytes} bytes (HS2-FPRQFQ)]\n`);
    } else copyFileSync(source, target);
    const head = prefix.subarray(0, CASE_IDENTITY_BYTES).toString('utf8');
    return { directory, ...caseIdentity(head), bytes, truncated };
  });
  const manifest = {
    ticket: 'HS2-FPRQFQ',
    job: job ?? env.GITHUB_JOB ?? null,
    runId: env.GITHUB_RUN_ID ?? null,
    runAttempt: env.GITHUB_RUN_ATTEMPT ?? null,
    sha: env.GITHUB_SHA ?? null,
    cases,
    omitted: contexts.length - kept.length,
  };
  writeFileSync(join(out, 'manifest.json'), `${JSON.stringify(manifest, null, 2)}\n`);
  return { cases, omitted: manifest.omitted };
}

/** @param {string[]} argv */
export function parseArgs(argv) {
  const options = {};
  for (let index = 0; index < argv.length; index += 1) {
    const flag = argv[index],
      value = argv[index + 1];
    if (!['--results', '--out', '--job'].includes(flag) || value === undefined)
      throw new Error(`usage: playwright-failure-evidence.mjs --results <dir> --out <dir> [--job <name>]`);
    options[flag.slice(2)] = value;
    index += 1;
  }
  if (!options.results || !options.out) throw new Error('--results and --out are required');
  return options;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  try {
    const collected = collectFailureEvidence(parseArgs(process.argv.slice(2)));
    if (!collected) console.log('No Playwright error context to retain.');
    else {
      for (const item of collected.cases)
        console.log(`Retained ${item.location ?? item.directory}${item.truncated ? ' (truncated)' : ''}`);
      if (collected.omitted) console.log(`Omitted ${collected.omitted} further error contexts (cap ${MAX_FILES}).`);
    }
  } catch (error) {
    // Evidence is best effort: never replace the test step's own verdict.
    console.log(
      `::warning::Playwright failure evidence was not collected: ${error instanceof Error ? error.message : error}`,
    );
  }
}
