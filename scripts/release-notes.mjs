// HS2-7MGYJQ: adapted from Kerf's update-release-changelog.mjs and release.sh.
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';

/** Carry the whole curated section forward, then append only a distinct reviewed draft. */
export function releaseChangelog(source, version, notes, date) {
  if (!/^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$/.test(version) || !/^\d{4}-\d{2}-\d{2}$/.test(date)) throw new Error('Expected stable version and YYYY-MM-DD date.');
  if (new RegExp(`^## (?:\\[${version.replaceAll('.', '\\.')}\\]|${version.replaceAll('.', '\\.')}(?: |$))`, 'm').test(source)) throw new Error(`CHANGELOG.md already contains ${version}.`);
  const heading = /^## (?:\[Unreleased\]|Unreleased)[ \t]*$/m.exec(source);
  if (!heading) throw new Error('CHANGELOG.md must contain an Unreleased heading.');
  const start = heading.index + heading[0].length;
  const next = /^## (?:\[)?\d+\./m.exec(source.slice(start));
  const end = next ? start + next.index : source.length;
  const curated = source.slice(start, end).trim();
  const draft = notes.trim();
  if (!draft) throw new Error('Reviewed release notes must not be empty.');
  const body = [curated, draft === curated ? '' : draft].filter(Boolean).join('\n\n');
  const tail = source.slice(end).trim();
  return `${source.slice(0, heading.index).trimEnd()}\n\n## [Unreleased]\n\n## [${version}] - ${date}\n\n${body}\n${tail ? `\n${tail}\n` : ''}`;
}

/** The dependency/config owns provider selection. A failed provider never blocks drafting. */
export function draftReleaseNotes(root, anchor, { command = execFileSync } = {}) {
  const range = anchor ? `${anchor}..HEAD` : 'HEAD';
  const options = { cwd: root, env: withoutGitRepositoryEnv(process.env), encoding: 'utf8', maxBuffer: 8 * 1024 * 1024, timeout: 120_000, stdio: ['ignore', 'pipe', 'pipe'] };
  let binary;
  try {
    const manifest = JSON.parse(readFileSync(resolve(root, 'node_modules/gitgist/package.json'), 'utf8'));
    binary = resolve(root, 'node_modules/gitgist', typeof manifest.bin === 'string' ? manifest.bin : manifest.bin.gitgist);
  } catch { /* The deterministic Git floor also works when the installed notes tool is unavailable. */ }
  if (binary) for (const extra of [['--template', 'docs/release-notes-template.md'], ['--no-ai']]) {
    try {
      const text = command(process.execPath, [binary, range, ...extra], options).trim();
      if (text) return text;
    } catch { /* Preserve no raw provider output in release state or notes. */ }
  }
  const entries = command('git', ['log', '--format=- %s (%h)', range], options).trim();
  return `## Changes\n\n${entries || `Review the source history for ${range}.`}\n\nReview this deterministic draft against the diff before tagging.\n`;
}
