#!/usr/bin/env node
// HS2-536K1P: production Rust code that throws a `Result` away must say why or log it. docs/04
// Diagnostics (HS2-PD8NJ6) already requires a reason comment or a log for a deliberately ignored
// failure; this scanner finds the discards that carry neither so a policy test can cap them per
// file. A discard is a `let _ = ...;` statement or an `expr.ok();` statement. It is reasoned when a
// `//` comment sits on its first or last line or on the line directly above it.
//
// A statement that logs its own error (`inspect_err`, `tracing::`, `eprintln!`) is reasoned, and
// `let _ = step?;` propagates its error, so it is no discard.
//
// Scope: tracked `crates/**/*.rs` production sources. Integration tests (`tests/`, `benches/`),
// sibling test modules (`*_tests.rs`, `tests.rs`, `tests/` module directories), fixture programs
// (`src/bin/fake_*.rs`), the `test-support` crate and inline `#[cfg(test)]` module bodies are
// skipped.
//
// `node scripts/swallowed-results.mjs` prints the per-file counts; `--write` lowers
// scripts/swallowed-results-baseline.json to the current counts and refuses to raise any entry.

import { execFileSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { withoutGitRepositoryEnv } from '../clients/web/scripts/repository-env.mjs';

export const BASELINE_PATH = 'scripts/swallowed-results-baseline.json';

/** True for a tracked Rust path whose code ships in a production binary or library. */
export function isProductionRustSource(path) {
  const file = path.replace(/\\/g, '/');
  if (!file.startsWith('crates/') || !file.endsWith('.rs')) return false;
  if (file.startsWith('crates/test-support/')) return false;
  if (/\/(tests|benches|fixtures)\//.test(file)) return false;
  // `src/bin/fake_*.rs` are test fixture programs (for example `hs-fake-agent`).
  if (/\/src\/bin\/fake_[^/]*\.rs$/.test(file)) return false;
  const name = file.slice(file.lastIndexOf('/') + 1);
  return !(name === 'tests.rs' || name.endsWith('_tests.rs') || name === 'test_support.rs');
}

/** `text` with every inline test-module body blanked (line numbers preserved). */
export function blankTestModules(text) {
  const out = text.split('');
  const attribute = /#\[cfg\(([^\]]*)\)\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w+\s*([{;])/g;
  for (const match of text.matchAll(attribute)) {
    if (!/\btest\b/.test(match[1]) || /not\s*\(\s*test\s*\)/.test(match[1]) || match[2] === ';') continue;
    let depth = 0;
    const open = match.index + match[0].length - 1;
    let close = text.length;
    for (let at = open; at < text.length; at += 1) {
      if (text[at] === '{') depth += 1;
      else if (text[at] === '}' && --depth === 0) {
        close = at + 1;
        break;
      }
    }
    for (let at = match.index; at < close; at += 1) if (out[at] !== '\n') out[at] = ' ';
  }
  return out.join('');
}

/** `text` with `//` comments blanked so statement scanning ignores their punctuation. */
function blankLineComments(text) {
  return text.replace(/\/\/[^\n]*/g, (comment) => ' '.repeat(comment.length));
}

/** Start offset of the statement that ends just before `end`. */
function statementStart(code, end) {
  let depth = 0;
  for (let at = end - 1; at >= 0; at -= 1) {
    const ch = code[at];
    if (ch === ')' || ch === ']') depth += 1;
    else if (ch === '(' || ch === '[') depth -= 1;
    else if (depth === 0 && (ch === ';' || ch === '{' || ch === '}')) return at + 1;
  }
  return 0;
}

/** Offset of the `;` that ends the statement continuing at `from` (closures included). */
function statementEnd(code, from) {
  let depth = 0;
  for (let at = from; at < code.length; at += 1) {
    const ch = code[at];
    if (ch === '(' || ch === '[' || ch === '{') depth += 1;
    else if (ch === ')' || ch === ']' || ch === '}') {
      if (--depth < 0) return at;
    } else if (ch === ';' && depth === 0) return at;
  }
  return code.length;
}

/** Every discard in `text` as `{line, reasoned}` (1-based line of the statement start). */
export function swallowedResults(text) {
  const source = blankTestModules(text);
  const code = blankLineComments(source);
  const lines = source.split('\n');
  const lineOf = (offset) => code.slice(0, offset).split('\n').length;
  const hasComment = (line) => line >= 1 && line <= lines.length && lines[line - 1].includes('//');
  const commentOnly = (line) => line >= 1 && /^\s*\/\//.test(lines[line - 1]);
  const found = [];
  const record = (start, end) => {
    const statement = code.slice(start, end);
    // `let _ = step?;` propagates the error; only the success value is dropped.
    if (/\?\s*$/.test(statement)) return;
    const first = lineOf(start);
    const last = lineOf(end);
    // A statement that logs its own error (`inspect_err`, `tracing::`, `eprintln!`) is reasoned.
    const logs = /\binspect_err\s*\(|\btracing::|\beprintln!/.test(statement);
    found.push({
      line: first,
      reasoned: logs || hasComment(first) || hasComment(last) || commentOnly(first - 1),
    });
  };
  for (const match of code.matchAll(/\blet\s+_\s*=/g)) {
    record(match.index, statementEnd(code, match.index + match[0].length));
  }
  for (const match of code.matchAll(/\.ok\(\)\s*;/g)) {
    let start = statementStart(code, match.index);
    while (/\s/.test(code[start] ?? '')) start += 1;
    const statement = code.slice(start, match.index);
    // A bound, returned or assigned `.ok()` keeps the value; only a bare statement discards it.
    if (/^(let|return|break)\b/.test(statement) || /(^|[^=!<>])=($|[^=>])/.test(statement)) continue;
    record(start, match.index);
  }
  return found.sort((a, b) => a.line - b.line);
}

const repositoryRoot = fileURLToPath(new URL('..', import.meta.url));

/** Per-file count of unreasoned discards across tracked production Rust sources. */
export function unreasonedCounts(root = repositoryRoot) {
  const files = execFileSync('git', ['ls-files', '-z', '--', 'crates/*.rs'], {
    cwd: root,
    env: withoutGitRepositoryEnv(process.env),
    encoding: 'utf8',
    maxBuffer: 1 << 28,
  })
    .split('\0')
    .filter(isProductionRustSource);
  const counts = {};
  for (const file of files) {
    let text;
    try {
      text = readFileSync(join(root, file), 'utf8');
    } catch {
      continue; // A tracked file deleted in the working tree has nothing to count.
    }
    const count = swallowedResults(text).filter((entry) => !entry.reasoned).length;
    if (count > 0) counts[file] = count;
  }
  return Object.fromEntries(Object.entries(counts).sort(([a], [b]) => a.localeCompare(b)));
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const sites = process.argv.indexOf('--sites');
  if (sites !== -1) {
    // `--sites <file>...` lists each unreasoned discard with its line.
    for (const file of process.argv.slice(sites + 1)) {
      const text = readFileSync(file, 'utf8');
      const lines = text.split('\n');
      for (const { line, reasoned } of swallowedResults(text)) {
        if (!reasoned) console.log(`${file}:${line}: ${lines[line - 1].trim()}`);
      }
    }
    process.exit(0);
  }
  const counts = unreasonedCounts();
  if (!process.argv.includes('--write')) {
    for (const [file, count] of Object.entries(counts)) console.log(`${count}\t${file}`);
    process.exit(0);
  }
  const baselinePath = join(repositoryRoot, BASELINE_PATH);
  let baseline = null;
  try {
    baseline = JSON.parse(readFileSync(baselinePath, 'utf8'));
  } catch {
    baseline = null; // First write seeds the baseline.
  }
  if (baseline) {
    const raised = Object.entries(counts).filter(([file, count]) => count > (baseline.files[file] ?? 0));
    if (raised.length > 0) {
      console.error('Refusing to raise the cap; log or comment these discards instead:');
      for (const [file, count] of raised) console.error(`  ${file}: ${baseline.files[file] ?? 0} -> ${count}`);
      process.exit(1);
    }
  }
  const comment =
    'HS2-536K1P: per-file cap on unreasoned `let _ =` / `.ok();` discards in production Rust. ' +
    'Counts only decrease; regenerate with `node scripts/swallowed-results.mjs --write`.';
  writeFileSync(baselinePath, `${JSON.stringify({ comment, files: counts }, null, 2)}\n`);
}
