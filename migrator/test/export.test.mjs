import { describe, it, expect, beforeAll, afterAll, vi } from 'vitest';
import { PGlite } from '@electric-sql/pglite';
import { PGlite as PGliteOld } from 'pglite-old';
import { execFileSync, spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdtempSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  renameSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join, dirname, win32 } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

import { cargoDebugBinary } from '../../clients/web/scripts/cargo-debug-binary.mjs';
import { launchOnce } from '../../clients/web/scripts/first-launch.mjs';
import {
  exportFromDb,
  exportDatadir,
  isDirectEntry,
  iso,
  resolveAttachmentSource,
  resolveCustomCommands,
  stageAttachments,
} from '../src/export.mjs';
import * as nodeFs from 'node:fs';
import * as nodePath from 'node:path';

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = join(HERE, '..', '..');

describe('direct entry detection (HS2-WE1AW4)', () => {
  const exporter = join(HERE, '..', 'src', 'export.mjs');

  it('recognizes a native Windows entry path that the old file:// concatenation missed', () => {
    const argv1 = 'C:\\Users\\RUNNER~1\\work\\migrator\\src\\export.mjs';
    const moduleUrl = pathToFileURL(argv1, { windows: true }).href;
    const windows = { realpath: (file) => file, toPath: (url) => fileURLToPath(url, { windows: true }) };
    expect(moduleUrl).not.toBe(`file://${argv1}`);
    expect(isDirectEntry(moduleUrl, argv1, windows)).toBe(true);
    expect(isDirectEntry(moduleUrl, 'C:\\Users\\RUNNER~1\\work\\other.mjs', windows)).toBe(false);
  });

  // Symlink creation needs extra rights on Windows; progress.test.mjs covers the native
  // Windows entry there through the real standalone migrator.
  it.skipIf(process.platform === 'win32')('matches the real module, an npm-style bin symlink, and spaces', () => {
    const root = mkdtempSync(join(tmpdir(), 'hs2-entry with space-'));
    try {
      const url = pathToFileURL(exporter).href;
      expect(isDirectEntry(url, exporter)).toBe(true);
      const link = join(root, 'hotsheet-export');
      symlinkSync(exporter, link);
      expect(isDirectEntry(url, link)).toBe(true);
      const spaced = join(root, 'export.mjs');
      writeFileSync(spaced, '');
      expect(isDirectEntry(pathToFileURL(spaced).href, spaced)).toBe(true);
      expect(isDirectEntry(url, spaced)).toBe(false);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });

  it('is false without an entry script and for a path that does not exist', () => {
    const url = pathToFileURL(exporter).href;
    expect(isDirectEntry(url, undefined)).toBe(false);
    expect(isDirectEntry(url, '')).toBe(false);
    expect(isDirectEntry(url, join(tmpdir(), 'hs2-missing-entry', 'export.mjs'))).toBe(false);
  });

  it.skipIf(process.platform === 'win32')('runs main when started through a bin symlink with spaces', () => {
    const root = mkdtempSync(join(tmpdir(), 'hs2-entry run-'));
    try {
      const link = join(root, 'hotsheet export');
      symlinkSync(exporter, link);
      const result = spawnSync(process.execPath, [link, join(root, 'no such .hotsheet')], { encoding: 'utf8' });
      // main() ran: it reports the missing datadir with a failing exit code. The old check
      // compared `file://${argv1}` and exited 0 silently, which the HS1 import saw on Windows.
      expect(result.status).not.toBe(0);
      expect(result.stderr.trim()).not.toBe('');
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });
});

// A minimal stand-in for the HS1 schema (columns observed from the live API).
async function makeHs1Db() {
  const db = new PGlite();
  await db.exec(`
    create table tickets (
      id serial primary key,
      ticket_number text,
      title text not null,
      details text,
      category text,
      priority text,
      status text,
      up_next boolean default false,
      tags jsonb default '[]',
      notes jsonb default '[]',
      created_at timestamptz,
      updated_at timestamptz,
      completed_at timestamptz,
      verified_at timestamptz,
      deleted_at timestamptz
    );
    -- Real HS1 column names (src/db/connection.ts): ticket_id + blocks_on_ticket_id.
    create table ticket_blocked_by (ticket_id int, blocks_on_ticket_id int);

    insert into tickets
      (ticket_number, title, details, category, priority, status, up_next, tags, notes,
       created_at, updated_at, completed_at)
    values
      ('HS2-1', 'Root cause', 'the body', 'bug', 'high', 'completed', false,
       '["ui"]',
       '[{"id":"n_abc","text":"fixed","created_at":"2026-08-01T00:00:00Z"}]',
       '2026-08-01T00:00:00Z', '2026-08-02T00:00:00Z', '2026-08-02T00:00:00Z'),
      ('HS2-2', 'Blocked feature', null, 'feature', 'default', 'started', true,
       '[]', '[]', '2026-08-03T00:00:00Z', '2026-08-03T00:00:00Z', null);

    insert into tickets (ticket_number, title, status, deleted_at, created_at, updated_at)
    values ('HS2-3', 'Trashed', 'started', '2026-08-04T00:00:00Z',
            '2026-08-04T00:00:00Z', '2026-08-04T00:00:00Z');

    -- HS2-2 is blocked by HS2-1 (ids 1 and 2 from the serial).
    insert into ticket_blocked_by (ticket_id, blocks_on_ticket_id) values (2, 1);
  `);
  return db;
}

describe('exportFromDb', () => {
  let db;
  beforeAll(async () => {
    db = await makeHs1Db();
  });
  afterAll(async () => {
    await db.close();
  });

  it('produces the docs/07 export shape', async () => {
    const out = await exportFromDb(db, { name: 'Hot Sheet 2', ticketPrefix: 'HS2' });
    expect(out.exportVersion).toBe(1);
    expect(out.project).toEqual({ name: 'Hot Sheet 2', ticketPrefix: 'HS2' });
    expect(out.tickets).toHaveLength(3);
  });

  it('preserves the complete HS1 settings object for the importer', async () => {
    const settings = { appName: 'Hot Sheet 2', ticketPrefix: 'HS2', categories: ['bug', 'chore'] };
    const out = await exportFromDb(db, { name: 'Hot Sheet 2', ticketPrefix: 'HS2' }, settings);
    expect(out.settings).toEqual(settings);
  });

  it('maps fields, notes, tags, and timestamps', async () => {
    const out = await exportFromDb(db, { ticketPrefix: 'HS2' });
    const root = out.tickets.find((t) => t.ticket_number === 'HS2-1');
    expect(root.status).toBe('completed');
    expect(root.priority).toBe('high');
    expect(root.tags).toEqual(['ui']);
    // Note timestamps come from the JSON column, so they pass through verbatim.
    expect(root.notes).toEqual([{ id: 'n_abc', text: 'fixed', created_at: '2026-08-01T00:00:00Z' }]);
    expect(root.created_at).toBe('2026-08-01T00:00:00.000Z');
    expect(root.completed_at).toBe('2026-08-02T00:00:00.000Z');
    expect(root.verified_at).toBeNull();
  });

  it('resolves blocked_by edges to ticket numbers', async () => {
    const out = await exportFromDb(db, {});
    const dep = out.tickets.find((t) => t.ticket_number === 'HS2-2');
    expect(dep.blocked_by).toEqual(['HS2-1']);
    expect(dep.up_next).toBe(true);
  });

  it('migrates a soft-deleted ticket as status deleted', async () => {
    const out = await exportFromDb(db, {});
    const trashed = out.tickets.find((t) => t.ticket_number === 'HS2-3');
    expect(trashed.status).toBe('deleted');
  });

  it('degrades gracefully when the blocked_by table is absent', async () => {
    const bare = new PGlite();
    await bare.exec(`create table tickets (
      id serial primary key, ticket_number text, title text not null,
      details text, category text, priority text, status text, up_next boolean,
      tags jsonb, notes jsonb, created_at timestamptz, updated_at timestamptz,
      completed_at timestamptz, verified_at timestamptz, deleted_at timestamptz
    );
    insert into tickets (ticket_number, title) values ('HS2-9', 'lonely');`);
    const out = await exportFromDb(bare, {});
    expect(out.tickets[0].blocked_by).toEqual([]);
    await bare.close();
  });

  // HS2-K7JG39: the importer derives a creation time when this is null, so the
  // exporter must emit JSON null (never "" or "null") for a null or absent column.
  it('exports a null or absent created_at as JSON null', async () => {
    const nullable = new PGlite();
    await nullable.exec(`create table tickets (
      id serial primary key, ticket_number text, title text not null,
      created_at timestamptz, updated_at timestamptz
    );
    insert into tickets (ticket_number, title, updated_at)
      values ('HS2-8', 'no creation time', '2026-08-05T00:00:00Z');`);
    const columnless = new PGlite();
    await columnless.exec(`create table tickets (
      id serial primary key, ticket_number text, title text not null
    );
    insert into tickets (ticket_number, title) values ('HS2-9', 'no timestamp columns');`);
    try {
      const [withNull] = (await exportFromDb(nullable, {})).tickets;
      expect(withNull.created_at).toBeNull();
      expect(withNull.updated_at).toBe('2026-08-05T00:00:00.000Z');
      const [withoutColumn] = (await exportFromDb(columnless, {})).tickets;
      expect(withoutColumn.created_at).toBeNull();
      expect(withoutColumn.updated_at).toBeNull();
    } finally {
      await nullable.close();
      await columnless.close();
    }
  });
});

describe('HS1 row and timestamp shape checks (HS2-D0V2NB)', () => {
  /** A stand-in db answering the column probe and the ticket select with `rows`. */
  function fakeDb(rows) {
    const columns = ['id', 'ticket_number', 'title', 'details', 'status', 'notes', 'created_at', 'completed_at'];
    return {
      query: async (sql) => {
        if (sql.includes('information_schema.columns') && sql.includes("'tickets'")) {
          return { rows: columns.map((column_name) => ({ column_name })) };
        }
        if (sql.startsWith('select id')) return { rows };
        return { rows: [] };
      },
    };
  }
  const row = (overrides) => ({
    id: 1,
    ticket_number: 'HS-1',
    title: 'synthetic',
    details: null,
    status: 'started',
    notes: [],
    created_at: new Date('2026-08-01T00:00:00Z'),
    completed_at: null,
    ...overrides,
  });

  it('normalizes Dates, keeps RFC 3339 text, and converts Postgres timestamptz text', () => {
    expect(iso(null)).toBeNull();
    expect(iso(undefined)).toBeNull();
    expect(iso(new Date('2026-08-01T00:00:00Z'))).toBe('2026-08-01T00:00:00.000Z');
    expect(iso('2026-08-01T00:00:00Z')).toBe('2026-08-01T00:00:00Z');
    expect(iso('2026-08-01T00:00:00.123456+05:30')).toBe('2026-08-01T00:00:00.123456+05:30');
    expect(iso(' 2026-08-01T00:00:00Z ')).toBe('2026-08-01T00:00:00Z');
    expect(iso('2026-08-01 00:00:00+00')).toBe('2026-08-01T00:00:00.000Z');
    expect(iso('2026-08-01 05:30:00.25+05:30')).toBe('2026-08-01T00:00:00.250Z');
    expect(iso('2026-08-01t00:00:00z')).toBe('2026-08-01T00:00:00.000Z');
    expect(iso('2024-02-29 12:00:00-0700')).toBe('2024-02-29T19:00:00.000Z');
  });

  it.each([
    ['an invalid Date', new Date('nonsense'), /invalid date/],
    ['zone-less text', '2026-08-01 00:00:00', /not an RFC 3339/],
    ['a calendar-invalid day', '2026-02-30T00:00:00Z', /not an RFC 3339/],
    ['a non-leap Feb 29', '2026-02-29T00:00:00Z', /not an RFC 3339/],
    ['hour 24', '2026-08-01T24:00:00Z', /not an RFC 3339/],
    ['month 13', '2026-13-01T00:00:00Z', /not an RFC 3339/],
    ['an out-of-range zone', '2026-08-01T00:00:00+24:00', /not an RFC 3339/],
    ['free text', 'yesterday', /not an RFC 3339/],
    ['empty text', '', /not an RFC 3339/],
    ['an epoch number', 1785542400000, /must be a timestamp, got number/],
    ['an object', { at: 'x' }, /must be a timestamp, got object/],
  ])('rejects %s', (_name, value, message) => {
    expect(() => iso(value, 'HS1 ticket HS-1: created_at')).toThrow(message);
  });

  it('exports a valid synthetic row with Postgres-text and RFC 3339 timestamps', async () => {
    const out = await exportFromDb(
      fakeDb([
        row({
          completed_at: '2026-08-02 00:00:00+00',
          notes: [{ id: 'n_1', text: 'synthetic note', created_at: '2026-08-01T01:00:00Z' }, { id: 'n_2' }],
        }),
      ]),
    );
    expect(out.tickets[0]).toMatchObject({
      ticket_number: 'HS-1',
      title: 'synthetic',
      created_at: '2026-08-01T00:00:00.000Z',
      completed_at: '2026-08-02T00:00:00.000Z',
      notes: [
        { id: 'n_1', text: 'synthetic note', created_at: '2026-08-01T01:00:00Z' },
        { id: 'n_2', text: '', created_at: null },
      ],
    });
  });

  it.each([
    ['a null ticket_number', { ticket_number: null }, /row id 1: ticket_number must be non-empty text, got null/],
    ['a blank ticket_number', { ticket_number: '  ' }, /row id 1: ticket_number must be non-empty text/],
    ['a numeric ticket_number', { ticket_number: 7 }, /ticket_number must be non-empty text, got number/],
    ['a null title', { title: null }, /HS1 ticket HS-1: title must be text, got null/],
    ['a missing title', { title: undefined }, /title must be text, got undefined/],
    ['a non-text details', { details: { body: 'x' } }, /details must be text or null, got object/],
    ['a non-text status', { status: 3 }, /status must be text or null, got number/],
    ['an unparseable created_at', { created_at: 'soon' }, /HS1 ticket HS-1: created_at is not an RFC 3339/],
    ['a zone-less completed_at', { completed_at: '2026-08-02 00:00:00' }, /HS-1: completed_at is not an RFC 3339/],
    ['a non-object note', { notes: ['plain text note'] }, /HS-1: note 1 must be an object, got string/],
    ['a null note', { notes: [{ text: 'ok' }, null] }, /HS-1: note 2 must be an object, got null/],
    ['a non-text note text', { notes: [{ text: 42 }] }, /HS-1: note 1 text must be text, got number/],
    ['a bad note timestamp', { notes: [{ text: 'ok', created_at: 5 }] }, /note 1 created_at must be a timestamp/],
  ])('rejects a row with %s, naming the row but not its content', async (_name, overrides, message) => {
    const rejected = exportFromDb(fakeDb([row(overrides)]));
    await expect(rejected).rejects.toThrow(message);
    await expect(rejected).rejects.not.toThrow(/synthetic|plain text note/);
  });

  it('accepts an empty title and absent optional columns', async () => {
    const out = await exportFromDb(fakeDb([row({ title: '', details: undefined, status: undefined })]));
    expect(out.tickets[0]).toMatchObject({ title: '', details: null, status: null });
  });
});

describe('HS1 custom command settings', () => {
  it('resolves shared/local tree deltas including overrides, additions, and orphan groups', () => {
    const shared = [
      { id: 'hidden', name: 'Hidden', prompt: 'old' },
      { id: 'kept', name: 'Kept', prompt: 'old' },
      {
        type: 'group',
        id: 'build',
        name: 'Build',
        children: [{ id: 'test', name: 'Test', prompt: 'npm test', target: 'shell' }],
      },
    ];
    const local = {
      hidden: ['hidden'],
      overrides: { kept: { prompt: 'new' }, test: { name: 'Test all' } },
      childAdded: {
        build: {
          group: { id: 'build', name: 'Build' },
          children: [{ id: 'lint', name: 'Lint', prompt: 'npm run lint', target: 'shell' }],
        },
        removed: {
          group: { id: 'removed', name: 'Local survivors' },
          children: [{ id: 'fix', name: 'Fix', prompt: 'Fix the queue' }],
        },
      },
      added: [{ id: 'review', name: 'Review', prompt: 'Review the diff' }],
    };

    expect(resolveCustomCommands(shared, local)).toEqual([
      { id: 'kept', name: 'Kept', prompt: 'new' },
      {
        type: 'group',
        id: 'build',
        name: 'Build',
        children: [
          { id: 'test', name: 'Test all', prompt: 'npm test', target: 'shell' },
          { id: 'lint', name: 'Lint', prompt: 'npm run lint', target: 'shell' },
        ],
      },
      { id: 'review', name: 'Review', prompt: 'Review the diff' },
      {
        type: 'group',
        id: 'removed',
        name: 'Local survivors',
        children: [{ id: 'fix', name: 'Fix', prompt: 'Fix the queue' }],
      },
    ]);
  });

  it('treats a local array as a whole replacement and an empty delta as shared', () => {
    const shared = JSON.stringify([{ id: 'shared', name: 'Shared', prompt: 'one' }]);
    expect(resolveCustomCommands(shared, {})).toEqual([{ id: 'shared', name: 'Shared', prompt: 'one' }]);
    expect(resolveCustomCommands(shared, [{ id: 'local', name: 'Local', prompt: 'two' }])).toEqual([
      { id: 'local', name: 'Local', prompt: 'two' },
    ]);
  });
});

// Cross-language conformance (docs/07 §7.2.1, docs/12 §12.7): the real Rust importer
// must ingest what the exporter produced. Skips when the CLI hasn't been built.
describe('conformance: Rust hotsheet import parses the export', () => {
  const bin = cargoDebugBinary(REPO_ROOT, 'hotsheet-cli');
  const run = existsSync(bin) ? it : it.skip;

  run('imports the exported JSON without drift', async () => {
    const db = await makeHs1Db();
    const out = await exportFromDb(db, { name: 'Hot Sheet 2', ticketPrefix: 'HS2' });
    await db.close();

    const work = mkdtempSync(join(tmpdir(), 'hs2-conformance-'));
    const exportFile = join(work, 'export.json');
    const store = join(work, 'store');
    writeFileSync(exportFile, JSON.stringify(out));

    try {
      const stdout = execFileSync(bin, ['-C', store, 'import', exportFile], { encoding: 'utf8' });
      expect(stdout).toContain('Imported 3 ticket(s)');

      // The Rust side can list what it wrote (proves every file parses).
      const listed = execFileSync(bin, ['-C', store, 'ls'], { encoding: 'utf8' });
      expect(listed).toContain('Root cause');
      expect(listed).toContain('Blocked feature');
    } finally {
      rmSync(work, { recursive: true, force: true });
    }
  });
});

// The standalone `hotsheet-migrate` tool spawns this exporter against a copy of a
// datadir, then imports — the whole "open a copy of a HS1 database" goal. The live
// ticket CLI (`hotsheet`) then operates on the store.
describe('one-command migrate via hotsheet-migrate', () => {
  const migrateBin = cargoDebugBinary(REPO_ROOT, 'hotsheet-migrate');
  const hotsheetBin = cargoDebugBinary(REPO_ROOT, 'hotsheet-cli');
  const hasBinaries = existsSync(migrateBin) && existsSync(hotsheetBin);
  const run = hasBinaries ? it : it.skip;

  if (hasBinaries && process.platform === 'darwin') {
    // HS2-QEWE82: Let macOS assess fresh binaries before the round-trip deadline.
    beforeAll(() => {
      launchOnce(migrateBin);
      launchOnce(hotsheetBin);
    }, 0);
  }

  run(
    '`hotsheet-migrate` exports + imports in one step',
    async () => {
      const generatedHs = await makeDatadir(
        PGlite,
        OLD_TICKETS_DDL,
        `insert into tickets (ticket_number, title, status)
         values ('HS-1', 'one-step migrate', 'started');`,
      );
      const project = mkdtempSync(join(tmpdir(), 'hs1-project-'));
      const hs = join(project, '.hotsheet');
      renameSync(generatedHs, hs);
      const work = mkdtempSync(join(tmpdir(), 'hs2-migrate-'));
      const store = join(work, 'store');
      const exporter = join(REPO_ROOT, 'migrator', 'src', 'export.mjs');
      try {
        writeFileSync(
          join(hs, 'settings.json'),
          JSON.stringify({
            appName: 'HS',
            ticketPrefix: 'HS',
            ai_tool: 'claude',
            custom_commands: [
              { id: 'review', name: 'Review', prompt: 'Review this project', icon: 'send', color: '#3b82f6' },
              {
                type: 'group',
                id: 'checks',
                name: 'Checks',
                children: [{ id: 'test', name: 'Test', prompt: 'npm test', target: 'shell' }],
              },
            ],
          }),
        );
        writeFileSync(
          join(hs, 'settings.local.json'),
          JSON.stringify({
            custom_commands: {
              hidden: ['test'],
              overrides: { review: { prompt: 'Review the local tree' } },
              childAdded: {
                checks: {
                  group: { id: 'checks', name: 'Checks' },
                  children: [{ id: 'lint', name: 'Lint', prompt: 'npm run lint', target: 'shell' }],
                },
              },
            },
          }),
        );
        const out = execFileSync(migrateBin, [hs, '-C', store, '--migrator', exporter], {
          encoding: 'utf8',
        });
        expect(out).toContain('Imported 1 ticket');
        // The live CLI then lists what landed.
        const listed = execFileSync(hotsheetBin, ['-C', store, 'ls'], { encoding: 'utf8' });
        expect(listed).toContain('one-step migrate');
        // The importer writes HS2 settings into the project's `.hotsheet2/`
        // tree (leaving the legacy `.hotsheet/` files untouched), so the
        // migrated typed `commands` land in `.hotsheet2/settings.local.json`.
        const localSettings = JSON.parse(readFileSync(join(project, '.hotsheet2', 'settings.local.json'), 'utf8'));
        expect(localSettings.commands).toHaveLength(2);
        expect(localSettings.commands[0]).toMatchObject({
          title: 'Review',
          kind: 'ai',
          prompt: 'Review the local tree',
          tool: 'claude',
          icon: 'send',
          color: '#3b82f6',
        });
        expect(localSettings.commands[0]).not.toHaveProperty('program');
        expect(localSettings.commands[0]).not.toHaveProperty('args');
        expect(localSettings.commands[0]).not.toHaveProperty('cwd');
        expect(localSettings.commands[1]).toMatchObject({
          title: 'Lint',
          kind: 'shell',
          command: 'npm run lint',
          group: 'Checks',
        });
        expect(localSettings.commands[1]).not.toHaveProperty('program');
        expect(localSettings.commands[1]).not.toHaveProperty('cwd');
        // The legacy `.hotsheet/` tree is a read-only source: migration must
        // leave the original HS1 `settings.local.json` (its `custom_commands`
        // delta) untouched rather than rewriting it in place.
        const legacyLocal = JSON.parse(readFileSync(join(hs, 'settings.local.json'), 'utf8'));
        expect(legacyLocal).toHaveProperty('custom_commands');
        expect(legacyLocal).not.toHaveProperty('commands');
      } finally {
        rmSync(project, { recursive: true, force: true });
        rmSync(work, { recursive: true, force: true });
      }
    },
    60000,
  );

  run('HS2-GEYY7H verifies a designated root only after its enclosing branch publishes the import', async () => {
    const source = await makeDatadir(
      PGlite,
      `${OLD_TICKETS_DDL}
       create table attachments (
         id serial primary key, ticket_id int, original_filename text, stored_path text
       );`,
      `insert into tickets (ticket_number, title) values ('HS-1', 'Designated import');
       insert into attachments (ticket_id, original_filename, stored_path)
         values (1, 'proof.txt', 'attachments/proof.txt');`,
    );
    const work = mkdtempSync(join(tmpdir(), 'hs2-designated-import-'));
    try {
      const attachment = join(source, 'attachments', 'proof.txt');
      mkdirSync(dirname(attachment));
      writeFileSync(attachment, 'synthetic attachment proof\n');

      const code = join(work, 'code');
      const store = join(code, 'ticket-data');
      const remote = join(work, 'origin.git');
      const template = join(work, 'ticket-template');
      const env = {
        ...process.env,
        GIT_CONFIG_GLOBAL: join(work, 'empty.gitconfig'),
        GIT_CONFIG_NOSYSTEM: '1',
        GIT_ALLOW_PROTOCOL: 'file',
        GIT_AUTHOR_NAME: 'Migration test',
        GIT_AUTHOR_EMAIL: 'migration@example.invalid',
        GIT_COMMITTER_NAME: 'Migration test',
        GIT_COMMITTER_EMAIL: 'migration@example.invalid',
      };
      mkdirSync(store, { recursive: true });
      execFileSync(
        hotsheetBin,
        ['--test-fixture-credentials', 'init', '--standalone', '--at', template, '--prefix', 'HS'],
        { cwd: work, env },
      );
      writeFileSync(join(store, 'hotsheet-store.json'), readFileSync(join(template, 'hotsheet-store.json')));

      const git = (...args) => execFileSync('git', args, { cwd: code, env, encoding: 'utf8' }).trim();
      git('init', '--quiet', '--initial-branch=main');
      git('init', '--quiet', '--bare', '--initial-branch=main', remote);
      writeFileSync(join(code, 'code.txt'), 'original code\n');
      git('add', '--', 'code.txt', 'ticket-data/hotsheet-store.json');
      git('commit', '--quiet', '-m', 'Track designated ticket store');
      git('remote', 'add', 'origin', remote);
      git('push', '--quiet', 'origin', 'HEAD:refs/heads/main');
      const initial = git('rev-parse', 'HEAD');
      writeFileSync(join(code, 'staged.txt'), 'unpublished staged code\n');
      git('add', '--', 'staged.txt');
      const stagedBefore = git('diff', '--cached', '--binary');
      const remoteHead = () => git('--git-dir', remote, 'rev-parse', 'refs/heads/main');
      const migrate = (...args) => spawnSync(migrateBin, ['-C', store, ...args], { cwd: work, env, encoding: 'utf8' });

      const imported = migrate('--migrator', join(REPO_ROOT, 'migrator', 'src', 'export.mjs'), source);
      expect(imported.error).toBeUndefined();
      expect(imported.status, imported.stderr).toBe(0);
      expect(imported.stdout).toContain('Imported 1 ticket(s) (1 attachment file(s))');
      const revision = git('rev-parse', 'HEAD');
      expect(revision).not.toBe(initial);
      const changed = git('diff', '--name-only', initial, revision).split('\n');
      expect(changed.every((file) => file.startsWith('ticket-data/'))).toBe(true);
      const importedAttachment = changed.find((file) => file.endsWith('/proof.txt'));
      expect(importedAttachment).toBeDefined();
      expect(git('show', `${revision}:${importedAttachment}`)).toBe('synthetic attachment proof');
      expect(existsSync(join(store, '.git'))).toBe(false);

      const proofPath = join(code, '.git/hotsheet-hs1-backup.json');
      const unpublished = migrate('--verify-backup');
      expect(unpublished.error).toBeUndefined();
      expect(unpublished.status).toBe(1);
      expect(unpublished.stderr).toContain('verifying HS1 import commit');
      expect(existsSync(proofPath)).toBe(false);
      expect(remoteHead()).toBe(initial);

      git('push', '--quiet', 'origin', 'HEAD:refs/heads/main');
      const verified = migrate('--verify-backup');
      expect(verified.error).toBeUndefined();
      expect(verified.status, verified.stderr).toBe(0);
      expect(verified.stdout).toContain('Verified Hot Sheet 1 backup');
      expect(JSON.parse(readFileSync(proofPath, 'utf8'))).toMatchObject({
        revision,
        ref: 'refs/heads/main',
        remote: git('remote', 'get-url', 'origin'),
        remoteRevision: revision,
      });
      expect(remoteHead()).toBe(revision);
      expect(git('diff', '--cached', '--binary')).toBe(stagedBefore);
      expect(readFileSync(join(code, 'code.txt'), 'utf8')).toBe('original code\n');
      expect(readFileSync(attachment, 'utf8')).toBe('synthetic attachment proof\n');
    } finally {
      rmSync(work, { recursive: true, force: true });
      rmSync(source, { recursive: true, force: true });
    }
  });
});

// Cross-version support: the migrator must open every datadir across the 5 latest
// production releases + the current beta. Those use PGLite 0.3.x (v0.17.x) and 0.4.x
// (v0.18.0+) — both Postgres 17. The bundled 0.4.x engine reads *both* (a newer
// PGLite reads older datadirs), so we create a REAL on-disk cluster with the old
// engine and with the bundled engine and export each through the normal path.

// The pre-v0.18 tickets schema: no claim columns, no ticket_blocked_by table.
const OLD_TICKETS_DDL = `
  create table tickets (
    id serial primary key, ticket_number text unique not null,
    title text not null default '', details text not null default '',
    category text not null default 'issue', priority text not null default 'default',
    status text not null default 'not_started', up_next boolean not null default false,
    created_at timestamptz not null default now(), updated_at timestamptz not null default now(),
    completed_at timestamptz, deleted_at timestamptz,
    notes text not null default '', verified_at timestamptz, tags text not null default '[]'
  );`;

async function makeDatadir(EngineClass, ddl, seed) {
  const hs = mkdtempSync(join(tmpdir(), 'hs1-cluster-'));
  const db = new EngineClass(join(hs, 'db'));
  await db.exec(ddl);
  await db.exec(seed);
  await db.close();
  writeFileSync(join(hs, 'settings.json'), JSON.stringify({ appName: 'HS', ticketPrefix: 'HS' }));
  return hs;
}

describe('cross-version export', () => {
  it('HS2-FA37RS reports malformed settings files without printing their contents', async () => {
    const hs = await makeDatadir(
      PGlite,
      `${OLD_TICKETS_DDL}
       create table ticket_blocked_by (ticket_id int, blocks_on_ticket_id int);`,
      "insert into tickets (ticket_number, title, status) values ('HS-1', 'Synthetic ticket', 'not_started');",
    );
    const warning = vi.spyOn(console, 'warn').mockImplementation(() => {});
    try {
      writeFileSync(join(hs, 'settings.json'), 'SYNTHETIC-MALFORMED-SHARED');
      writeFileSync(join(hs, 'settings.local.json'), 'SYNTHETIC-MALFORMED-LOCAL');
      const observed = [];
      const result = await exportDatadir(hs, null, (event) => observed.push(event));
      expect(result.settings).toEqual({});
      const reported = observed.filter((event) => event.phase === 'warning').map((event) => event.warning);
      expect(reported).toEqual([
        'warning: could not read settings.json',
        'warning: could not read settings.local.json',
      ]);
      expect(warning.mock.calls).toEqual(reported.map((message) => [message]));
    } finally {
      warning.mockRestore();
      rmSync(hs, { recursive: true, force: true });
    }
  });

  it('bundled engine reads an OLD (0.3.x / v0.17.x) datadir — older schema, tables in template1', async () => {
    // Written by the old PGLite (0.3.x, which defaults its working DB to template1
    // and predates ticket_blocked_by). The bundled 0.4.x engine opens it directly.
    const hs = await makeDatadir(
      PGliteOld,
      OLD_TICKETS_DDL,
      `insert into tickets (ticket_number, title, status, notes)
         values ('HS-1', 'old one', 'completed',
                 '[{"id":"n_1","text":"hi","created_at":"2026-01-01T00:00:00Z"}]'),
                ('HS-2', 'old two', 'not_started', '');`,
    );
    try {
      const out = await exportDatadir(hs, null);
      expect(out.tickets).toHaveLength(2);
      const t1 = out.tickets.find((t) => t.ticket_number === 'HS-1');
      expect(t1.status).toBe('completed');
      expect(t1.notes[0].text).toBe('hi');
      // No ticket_blocked_by table in this era → degrades to empty, no throw.
      expect(t1.blocked_by).toEqual([]);
    } finally {
      rmSync(hs, { recursive: true, force: true });
    }
  });

  it('reads a CURRENT (0.4.x / v0.18.0+) datadir end-to-end — tables in postgres, with edges', async () => {
    const hs = await makeDatadir(
      PGlite,
      `${OLD_TICKETS_DDL}
         create table ticket_blocked_by (ticket_id int, blocks_on_ticket_id int);`,
      `insert into tickets (ticket_number, title, status)
         values ('HS-1', 'blocker', 'completed'), ('HS-2', 'blocked', 'started');
         insert into ticket_blocked_by (ticket_id, blocks_on_ticket_id) values (2, 1);`,
    );
    try {
      const out = await exportDatadir(hs, null);
      expect(out.tickets).toHaveLength(2);
      const dep = out.tickets.find((t) => t.ticket_number === 'HS-2');
      expect(dep.blocked_by).toEqual(['HS-1']);
    } finally {
      rmSync(hs, { recursive: true, force: true });
    }
  });
});

describe('attachments', () => {
  it('serializes a portable path while copying through native Windows paths (HS2-2MEZPW)', () => {
    const source = 'C:\\hs1\\attachments\\stored-abc.png';
    const destination = 'D:\\export\\attachments\\0\\shot.png';
    const copied = [];
    const files = new Set([source]);
    const fs = {
      existsSync: (file) => files.has(file),
      statSync: (file) => ({ isFile: () => files.has(file), size: 7 }),
      mkdirSync: () => {},
      copyFileSync: (from, to) => {
        copied.push([from, to]);
        files.add(to);
      },
    };
    const exportObj = {
      tickets: [{ attachments: [{ original_filename: 'shot.png', stored_path: source }] }],
    };

    stageAttachments(fs, win32, 'C:\\hs1', 'D:\\export\\export.json', exportObj);

    expect(copied).toEqual([[source, destination]]);
    expect(exportObj.tickets[0].attachments[0].stored_path).toBe('attachments/0/shot.png');
  });

  it('stages a recorded HS1 path only inside <hotsheetDir>/attachments (HS2-N250VD)', () => {
    const root = mkdtempSync(join(tmpdir(), 'hs1-contain-'));
    try {
      const hs = join(root, '.hotsheet');
      const outside = join(root, 'outside');
      mkdirSync(join(hs, 'attachments', 'nested'), { recursive: true });
      mkdirSync(outside);
      writeFileSync(join(outside, 'secret.txt'), 'SYNTHETIC-SECRET');
      writeFileSync(join(hs, 'attachments', 'nested', 'inside.png'), 'INSIDE');
      writeFileSync(join(hs, 'settings.json'), 'SYNTHETIC-SETTINGS');
      symlinkSync(join(outside, 'secret.txt'), join(hs, 'attachments', 'link.png'));
      const resolve = (stored) => resolveAttachmentSource(nodeFs, nodePath, hs, stored);

      // Absolute and traversal paths that leave the attachment directory are refused.
      expect(resolve(join(outside, 'secret.txt'))).toEqual({ outside: true });
      expect(resolve('../settings.json')).toEqual({ outside: true });
      expect(resolve(join(hs, 'settings.json'))).toEqual({ outside: true });
      // A symlink inside attachments that points elsewhere is refused too.
      expect(resolve('/elsewhere/link.png')).toEqual({ outside: true });
      // Recorded paths under the attachment directory still resolve.
      expect(resolve(join(hs, 'attachments', 'nested', 'inside.png')).src).toBe(
        join(hs, 'attachments', 'nested', 'inside.png'),
      );
      expect(resolve('nested/inside.png').src).toBe(join(hs, 'attachments', 'nested', 'inside.png'));
      expect(resolve('/old/machine/.hotsheet/attachments/inside.png')).toEqual({});

      const exportObj = {
        tickets: [{ attachments: [{ original_filename: 'leak.txt', stored_path: join(outside, 'secret.txt') }] }],
      };
      const original = JSON.parse(JSON.stringify(exportObj));
      expect(() => stageAttachments(nodeFs, nodePath, hs, join(root, 'out', 'export.json'), exportObj)).toThrow(
        /Referenced HS1 attachment is outside/,
      );
      expect(exportObj).toEqual(original);
      expect(existsSync(join(root, 'out'))).toBe(false);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  });

  it('exports promoted attachments and filters out drafts', async () => {
    const db = new PGlite();
    await db.exec(`
      create table tickets (id serial primary key, ticket_number text, title text not null default '');
      create table attachments (
        id serial primary key, ticket_id int, original_filename text,
        stored_path text, draft_id text
      );
      insert into tickets (ticket_number, title) values ('HS-1', 't');
      insert into attachments (ticket_id, original_filename, stored_path, draft_id) values
        (1, 'a.png', '/abs/.hotsheet/attachments/x.png', null),
        (1, 'draft.png', '/abs/.hotsheet/attachments/y.png', 'draft-123');
    `);
    const out = await exportFromDb(db, {});
    expect(out.tickets[0].attachments).toEqual([
      { original_filename: 'a.png', stored_path: '/abs/.hotsheet/attachments/x.png' },
    ]);
    await db.close();
  });

  it('stages files beside the export and rewrites stored_path', async () => {
    const hs = mkdtempSync(join(tmpdir(), 'hs1-att-'));
    const outDir = mkdtempSync(join(tmpdir(), 'hs1-out-'));
    try {
      const db = new PGlite(join(hs, 'db'));
      await db.exec(`
        create table tickets (id serial primary key, ticket_number text, title text not null default '');
        create table attachments (
          id serial primary key, ticket_id int, original_filename text,
          stored_path text, draft_id text
        );
        insert into tickets (ticket_number, title) values ('HS-1', 't');
        insert into attachments (ticket_id, original_filename, stored_path, draft_id)
          values (1, 'shot.png', '/original/machine/.hotsheet/attachments/stored-abc.png', null);
      `);
      await db.close();
      writeFileSync(join(hs, 'settings.json'), JSON.stringify({ ticketPrefix: 'HS' }));
      // The real file lives under <hs>/attachments/<basename of stored_path>.
      mkdirSync(join(hs, 'attachments'), { recursive: true });
      writeFileSync(join(hs, 'attachments', 'stored-abc.png'), Buffer.from('PNGDATA'));

      const outPath = join(outDir, 'export.json');
      const out = await exportDatadir(hs, outPath);
      const att = out.tickets[0].attachments[0];
      expect(att.original_filename).toBe('shot.png');
      expect(att.stored_path).toBe('attachments/0/shot.png');
      expect(existsSync(join(outDir, att.stored_path))).toBe(true);
      const cli = cargoDebugBinary(REPO_ROOT, 'hotsheet-cli');
      if (existsSync(cli)) {
        const importedStore = join(outDir, 'imported.hs2');
        const imported = execFileSync(cli, ['-C', importedStore, 'import', outPath], {
          encoding: 'utf8',
        });
        expect(imported).toContain('Imported 1 ticket(s) (1 attachment file(s))');
        const [ticketId] = readdirSync(join(importedStore, 'attachments'));
        const [attachmentId] = readdirSync(join(importedStore, 'attachments', ticketId));
        expect(readFileSync(join(importedStore, 'attachments', ticketId, attachmentId, 'shot.png'))).toEqual(
          Buffer.from('PNGDATA'),
        );
      }
    } finally {
      rmSync(hs, { recursive: true, force: true });
      rmSync(outDir, { recursive: true, force: true });
    }
  });
});

describe('column tolerance', () => {
  it('exports even when optional columns are absent', async () => {
    const db = new PGlite();
    await db.exec(`create table tickets (
      id serial primary key, ticket_number text, title text not null default ''
    );
    insert into tickets (ticket_number, title) values ('HS-1', 'minimal');`);
    const out = await exportFromDb(db, {});
    expect(out.tickets).toHaveLength(1);
    expect(out.tickets[0].verified_at).toBeNull();
    expect(out.tickets[0].status).toBeNull();
    expect(out.tickets[0].tags).toEqual([]);
    await db.close();
  });
});
