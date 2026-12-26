#!/usr/bin/env node
// HS2-4PJNHM: the opt-in real-version AI CLI compatibility matrix.
//
// Runs the installed Claude Code, Codex, OpenCode and Antigravity CLIs through Hot Sheet's
// production entry points and prints one redacted row per tool and capability:
//
// - version, declared_flags: `hotsheet-cli ai-tools --compatibility --json` (offline; the
//   declared launch, model, drive, resume, catalog, usage, sign-in and session-push words
//   against each CLI's own help).
// - model_catalog: `hotsheet-cli ai-tools --catalog-diagnostics --json` (offline).
// - setup: `scripts/verify-installed-ai-setup.py` (offline, macOS, Python 3.11+).
// - drive_native, drive_resume, model_selection, drive_plugin: only with `--live`, the
//   ignored `hotsheet-ai-drive` test `ai_cli_live_matrix`, which spends one tiny model
//   turn per row with the CLI's existing sign-in in a synthetic checkout.
// - terminal_launch, session_push: not automated yet (HS2-M1Y5GV).
//
// Credential-dependent rows never run without `--live`, and no CI workflow passes it.
// The deterministic accepted/incompatible fixtures run in ordinary CI instead
// (`crates/hotsheet-cli/tests/ai_tool_compatibility.rs`). The output holds versions,
// statuses, durations and booleans; machine paths are replaced and raw CLI output is
// never copied. Exit status: 0 when no row failed, 1 otherwise, 2 for a usage error.

import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export const TOOLS = ['claude', 'codex', 'opencode', 'antigravity'];
export const SCHEMA = 'hs2-ai-cli-matrix/1';
const NOT_AUTOMATED_TICKET = 'HS2-M1Y5GV';
const LIVE_CAPABILITIES = ['drive_native', 'drive_resume', 'model_selection', 'drive_plugin'];

const USAGE = `usage: node scripts/ai-cli-matrix.mjs [--tool <id>]... [--live] [--hotsheet-cli <path>]
       [--python <path>] [--skip-setup] [--format json|markdown] [--out <file>]
  --live   also drive real model turns with each CLI's existing sign-in`;

/** Parse argv; throws a usage error string on anything unknown. */
export function parseArgs(argv) {
  const options = {
    tools: [],
    live: false,
    hotsheetCli: null,
    python: null,
    skipSetup: false,
    format: 'markdown',
    out: null,
  };
  const value = (index, flag) => {
    const next = argv[index + 1];
    if (next === undefined || next.startsWith('--')) throw new Error(`${flag} needs a value`);
    return next;
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    switch (arg) {
      case '--tool': {
        const tool = value(index, arg);
        if (!TOOLS.includes(tool)) throw new Error(`unknown tool ${tool}; expected one of ${TOOLS.join(', ')}`);
        if (!options.tools.includes(tool)) options.tools.push(tool);
        index += 1;
        break;
      }
      case '--live':
        options.live = true;
        break;
      case '--skip-setup':
        options.skipSetup = true;
        break;
      case '--hotsheet-cli':
        options.hotsheetCli = value(index, arg);
        index += 1;
        break;
      case '--python':
        options.python = value(index, arg);
        index += 1;
        break;
      case '--out':
        options.out = value(index, arg);
        index += 1;
        break;
      case '--format': {
        const format = value(index, arg);
        if (!['json', 'markdown'].includes(format)) throw new Error(`unknown format ${format}`);
        options.format = format;
        index += 1;
        break;
      }
      default:
        throw new Error(`unknown argument ${arg}`);
    }
  }
  if (options.tools.length === 0) options.tools = [...TOOLS];
  return options;
}

/** Replace machine paths in every string of `value` (deeply) and drop `path` keys. */
export function redact(value, replacements) {
  const ordered = replacements
    .filter(([from]) => typeof from === 'string' && from.length > 1)
    .sort((a, b) => b[0].length - a[0].length);
  const text = (input) => ordered.reduce((out, [from, to]) => out.split(from).join(to), input);
  const walk = (input) => {
    if (typeof input === 'string') return text(input);
    if (Array.isArray(input)) return input.map(walk);
    if (input && typeof input === 'object') {
      return Object.fromEntries(
        Object.entries(input)
          .filter(([key]) => key !== 'path')
          .map(([key, inner]) => [key, walk(inner)]),
      );
    }
    return input;
  };
  return walk(value);
}

const FLAG_FAILURES = new Set(['undocumented', 'help_unavailable']);

/** version and declared_flags rows from `ai-tools --compatibility --json`. */
export function summarizeInventory(rows) {
  if (!Array.isArray(rows)) throw new Error('the compatibility inventory is not an array');
  const out = {};
  for (const row of rows) {
    const executable = (row.executables ?? [])[0] ?? {};
    const installed = executable.probe === 'observed';
    const capabilities = {};
    if (!installed) {
      capabilities.version = {
        status: executable.probe === 'missing' ? 'not_installed' : 'failed',
        probe: executable.probe ?? 'not_declared',
      };
    } else {
      capabilities.version = { status: 'passed', launch_status: row.launch_status };
      const flags = row.declared_flags ?? [];
      const failing = flags.filter((flag) => FLAG_FAILURES.has(flag.status));
      const deprecated = flags.filter((flag) => flag.status === 'deprecated');
      capabilities.declared_flags = {
        status: failing.length > 0 ? 'failed' : deprecated.length > 0 ? 'warning' : 'passed',
        checked: flags.map((flag) => flag.capability),
        flagged: [...failing, ...deprecated].map((flag) => ({
          capability: flag.capability,
          status: flag.status,
          words: flag.flagged ?? [],
        })),
      };
    }
    out[row.tool] = {
      tool: row.tool,
      program: executable.program ?? null,
      version: installed ? executable.version : null,
      nativePath: installed ? (executable.path ?? null) : null,
      next_action: row.next_action ?? null,
      capabilities,
    };
  }
  return out;
}

/** model_catalog rows from `ai-tools --catalog-diagnostics --json`. */
export function summarizeCatalog(report) {
  const out = {};
  if (!report || report.status !== 'measured') return out;
  for (const tool of report.tools ?? []) {
    const failing = (tool.stages ?? []).filter((stage) => stage.outcome !== 'succeeded');
    out[tool.tool] = {
      status: tool.source === 'runtime' ? 'passed' : 'warning',
      source: tool.source,
      ...(failing.length > 0 ? { stages: failing.map((stage) => `${stage.stage}:${stage.outcome}`) } : {}),
    };
  }
  return out;
}

/** The setup row for one `verify-installed-ai-setup.py` exit status and JSON line. */
export function setupStatus(exitCode, report) {
  const status = exitCode === 0 ? 'passed' : exitCode === 3 ? 'warning' : 'failed';
  const row = { status, exit_code: exitCode };
  // Exit 3 is the verifier's documented partial result: Antigravity setup and flags pass
  // while its workspace MCP discovery is unverified.
  if (exitCode === 3) row.reason = 'workspace MCP discovery unverified (HS2-S34DSE)';
  if (report && typeof report === 'object') {
    for (const key of ['native_version', 'native_mcp_verified', 'setup_idempotent', 'probe_error']) {
      if (key in report) row[key] = report[key];
    }
  }
  return row;
}

/** Merge the live test's JSON report into the per-tool matrix. */
export function mergeLive(matrix, live) {
  for (const row of live?.tools ?? []) {
    const entry = matrix[row.tool];
    if (!entry) continue;
    if (row.status !== 'ran') {
      for (const name of LIVE_CAPABILITIES)
        entry.capabilities[name] ??= {
          status: row.status === 'missing' ? 'not_installed' : 'skipped',
          reason: row.status,
        };
      continue;
    }
    for (const [name, value] of Object.entries(row.capabilities ?? {})) {
      // The live test also runs setup for its synthetic checkout; the offline verifier
      // row, when present, is the stronger setup evidence.
      if (name === 'setup' && entry.capabilities.setup) continue;
      entry.capabilities[name] = value;
    }
  }
  return matrix;
}

/** Fill every capability the run did not reach, so a row is never silently absent. */
export function finalize(matrix, { live }) {
  for (const entry of Object.values(matrix)) {
    const caps = entry.capabilities;
    const installed = caps.version?.status === 'passed';
    for (const name of ['model_catalog', 'setup']) {
      caps[name] ??= installed
        ? { status: 'skipped', reason: 'no runtime probe for this tool' }
        : { status: 'not_installed' };
    }
    for (const name of LIVE_CAPABILITIES) {
      caps[name] ??= !installed
        ? { status: 'not_installed' }
        : { status: 'skipped', reason: live ? 'live run produced no row' : 'needs --live' };
    }
    for (const name of ['terminal_launch', 'session_push']) {
      caps[name] ??= { status: 'not_automated', ticket: NOT_AUTOMATED_TICKET };
    }
    delete entry.nativePath;
  }
  return matrix;
}

export function failures(matrix) {
  return Object.values(matrix).flatMap((entry) =>
    Object.entries(entry.capabilities)
      .filter(([, value]) => value.status === 'failed')
      .map(([name]) => `${entry.tool}.${name}`),
  );
}

const ORDER = [
  'version',
  'declared_flags',
  'model_catalog',
  'setup',
  'drive_native',
  'model_selection',
  'drive_resume',
  'drive_plugin',
  'terminal_launch',
  'session_push',
];

function detail(value) {
  if (value.status === 'passed' && value.turn?.elapsed_ms !== undefined) return `${value.turn.elapsed_ms} ms`;
  if (value.flagged?.length)
    return value.flagged.map((flag) => `${flag.capability} ${flag.status} ${flag.words.join(' ')}`).join('; ');
  if (value.turn?.message) return value.turn.message;
  if (value.turn?.outcome && value.turn.outcome !== 'completed')
    return `${value.turn.outcome}${value.turn.exit_code !== undefined ? ` exit ${value.turn.exit_code}` : ''}`;
  if (value.stages) return value.stages.join(', ');
  if (value.source) return `source ${value.source}`;
  if (value.status === 'not_routed') return `transport ${value.transport} stays native`;
  if (value.reason) return value.reason;
  if (value.ticket) return value.ticket;
  if (value.exit_code !== undefined && value.status !== 'passed') return `exit ${value.exit_code}`;
  return '';
}

/** A Markdown table suitable for a ticket note. */
export function renderMarkdown(report) {
  const lines = [
    `AI CLI matrix (${report.schema}), ${report.recorded_at}, ${report.host.platform}/${report.host.arch}, live: ${report.live ? 'yes' : 'no'}`,
    '',
    '| Tool | Version | Capability | Status | Detail |',
    '| --- | --- | --- | --- | --- |',
  ];
  for (const entry of Object.values(report.tools)) {
    const names = [...ORDER, ...Object.keys(entry.capabilities).filter((name) => !ORDER.includes(name))];
    for (const name of names) {
      const value = entry.capabilities[name];
      if (!value) continue;
      const cell = (text) => String(text ?? '').replaceAll('|', '\\|');
      lines.push(
        `| ${entry.tool} | ${cell(entry.version ?? '-')} | ${name} | ${value.status} | ${cell(detail(value))} |`,
      );
    }
  }
  return `${lines.join('\n')}\n`;
}

// ---- process glue (not unit tested; exercised by the recorded real run) -------------

function run(command, args, options = {}) {
  const result = spawnSync(command, args, { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024, ...options });
  return { status: result.status, stdout: result.stdout ?? '', stderr: result.stderr ?? '', error: result.error };
}

function json(text) {
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
}

function findPython(explicit) {
  const candidates = explicit
    ? [explicit]
    : ['python3.15', 'python3.14', 'python3.13', 'python3.12', 'python3.11', 'python3'];
  for (const candidate of candidates) {
    const probe = run(candidate, ['-c', 'import sys; print(int(sys.version_info >= (3, 11)))']);
    if (probe.status === 0 && probe.stdout.trim() === '1') return candidate;
  }
  return null;
}

function main(argv) {
  let options;
  try {
    options = parseArgs(argv);
  } catch (error) {
    process.stderr.write(`${error.message}\n${USAGE}\n`);
    return 2;
  }
  const root = resolve(fileURLToPath(new URL('..', import.meta.url)));
  const built = join(root, 'target', 'debug', process.platform === 'win32' ? 'hotsheet-cli.exe' : 'hotsheet-cli');
  const cli = options.hotsheetCli ?? (existsSync(built) ? built : 'hotsheet-cli');

  const inventory = run(cli, ['ai-tools', '--compatibility', '--json']);
  const rows = json(inventory.stdout);
  if (inventory.status !== 0 || !Array.isArray(rows)) {
    process.stderr.write(
      `hotsheet-cli ai-tools --compatibility failed (exit ${inventory.status}); build it with cargo build -p hotsheet-cli or pass --hotsheet-cli\n`,
    );
    return 1;
  }
  const all = summarizeInventory(rows);
  const matrix = Object.fromEntries(options.tools.filter((tool) => all[tool]).map((tool) => [tool, all[tool]]));

  const catalog = summarizeCatalog(json(run(cli, ['ai-tools', '--catalog-diagnostics', '--json']).stdout));
  for (const [tool, row] of Object.entries(catalog)) if (matrix[tool]) matrix[tool].capabilities.model_catalog = row;

  if (!options.skipSetup) {
    const python = process.platform === 'darwin' ? findPython(options.python) : null;
    for (const entry of Object.values(matrix)) {
      if (!entry.nativePath) continue;
      if (!python) {
        entry.capabilities.setup = { status: 'skipped', reason: 'needs macOS and Python 3.11+ (--python)' };
        continue;
      }
      const setup = run(
        python,
        [
          join(root, 'scripts', 'verify-installed-ai-setup.py'),
          '--tool',
          entry.tool,
          '--hotsheet-cli',
          cli,
          '--native',
          entry.nativePath,
        ],
        { timeout: 300_000 },
      );
      entry.capabilities.setup = setupStatus(setup.status, json(setup.stdout.trim().split('\n').at(-1) ?? ''));
    }
  }

  if (options.live) {
    const scratch = mkdtempSync(join(tmpdir(), 'hs2-ai-cli-matrix-'));
    const reportPath = join(scratch, 'live.json');
    try {
      const installed = Object.values(matrix)
        .filter((entry) => entry.nativePath)
        .map((entry) => entry.tool);
      if (installed.length > 0) {
        const live = run(
          'cargo',
          [
            'nextest',
            'run',
            '--all-features',
            '-p',
            'hotsheet-ai-drive',
            '--test',
            'ai_cli_live_matrix',
            '--run-ignored',
            'ignored-only',
            '--no-fail-fast',
          ],
          {
            cwd: root,
            timeout: 3_600_000,
            env: {
              ...process.env,
              CARGO_INCREMENTAL: '0',
              HOTSHEET_AI_CLI_MATRIX_LIVE: '1',
              HOTSHEET_AI_CLI_MATRIX_TOOLS: installed.join(','),
              HOTSHEET_AI_CLI_MATRIX_REPORT: reportPath,
            },
          },
        );
        if (existsSync(reportPath)) mergeLive(matrix, json(readFileSync(reportPath, 'utf8')));
        else
          process.stderr.write(
            `the live matrix test wrote no report (exit ${live.status}); rerun it with cargo nextest to see the build error\n`,
          );
      }
    } finally {
      rmSync(scratch, { recursive: true, force: true });
    }
  }

  finalize(matrix, { live: options.live });
  const report = redact(
    {
      schema: SCHEMA,
      recorded_at: new Date().toISOString(),
      host: { platform: process.platform, arch: process.arch },
      live: options.live,
      tools: matrix,
    },
    [
      [root, '<repo-root>'],
      [homedir(), '~'],
      [tmpdir(), '<tmp>'],
    ],
  );
  const text = options.format === 'json' ? `${JSON.stringify(report, null, 2)}\n` : renderMarkdown(report);
  if (options.out) writeFileSync(options.out, text);
  else process.stdout.write(text);
  const failed = failures(report.tools);
  if (failed.length > 0) process.stderr.write(`failed: ${failed.join(', ')}\n`);
  return failed.length > 0 ? 1 : 0;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  process.exitCode = main(process.argv.slice(2));
}
