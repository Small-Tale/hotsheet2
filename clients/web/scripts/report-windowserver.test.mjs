import { execFileSync, spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

import { expect, it } from 'vitest';

import { parseReportArguments, reportWindowServer } from './report-windowserver.mjs';

const time = (seconds) => new Date(Date.UTC(2026, 0, 1, 0, 0, seconds)).toISOString();
const lines = (...rows) => rows.map((row) => JSON.stringify(row)).join('\n') + '\n';
const sample = (seconds, iosurfaces, { pid = 100, alert = false } = {}) => ({
  event: 'sample',
  timestamp: time(seconds),
  iosurfaces,
  alert,
  processes: {
    windowServerPid: pid,
    browserCount: 2,
    browsers: [
      { engine: 'chromium', pid: 102 },
      { engine: 'webkit', pid: 103 },
    ],
  },
});
const start = (seconds, file = 'tests/synthetic.spec.ts', id = 'synthetic-attempt') => ({
  event: 'attempt-start',
  id,
  file,
  line: 12,
  retry: 0,
  startedAt: time(seconds),
});
const end = (attempt, durationMs, status) => ({ ...attempt, event: 'attempt-end', durationMs, status });

it('HS2-V5AJV9 reports sampled alert and restart intervals with independently scoped timelines', () => {
  const recording = lines(sample(0, 31758), sample(5, 34776, { alert: true }), sample(10, 32000, { pid: 200 }));
  const first = start(0);
  const later = start(6, 'tests/later.spec.ts', 'later-attempt');
  const separate = start(1, 'tests/separate.spec.ts');
  const report = reportWindowServer(recording + '{"event":', [
    lines({ event: 'run-start' }, first, end(first, 8_000, 'failed'), later) + '{"event":',
    lines(separate, end(separate, 2_000.5, 'passed'), { event: 'run-end' }),
  ]);

  expect(report).toMatchObject({
    samples: 3,
    recordingHasEnd: false,
    skippedRecordingLines: 1,
    timelines: [
      { timeline: 1, attempts: 2, skippedLines: 1 },
      { timeline: 2, attempts: 1, skippedLines: 0 },
    ],
  });
  expect(report.events).toHaveLength(2);
  expect(report.events[0]).toMatchObject({
    alert: true,
    windowServerPidChanged: false,
    before: { timestamp: time(0), iosurfaces: 31758, browserCount: 2 },
    after: { timestamp: time(5), iosurfaces: 34776, browsersByEngine: { chromium: 1, webkit: 1, firefox: 0 } },
    iosurfaceDelta: 3018,
    iosurfaceReleased: false,
    overlappingAttempts: [
      { timeline: 1, file: first.file, line: first.line, startedAt: time(0), endedAt: time(8), status: 'failed' },
      { timeline: 2, file: separate.file, line: separate.line, startedAt: time(1), endedAt: time(3), status: 'passed' },
    ],
  });
  expect(report.events[1]).toMatchObject({
    alert: false,
    windowServerPidChanged: true,
    iosurfaceReleased: true,
    before: { timestamp: time(5), windowServerPid: 100 },
    after: { timestamp: time(10), windowServerPid: 200 },
    overlappingAttempts: [
      { timeline: 1, file: first.file, status: 'failed' },
      { timeline: 1, file: later.file, endedAt: null, status: 'no end record' },
    ],
  });
  expect(JSON.stringify(report)).not.toContain(first.id);
});

it('HS2-GFRQ7B reports only significant same-PID releases and their overlapping attempts', () => {
  const recording = lines(
    sample(0, 34838),
    sample(5, 8706),
    sample(10, 6207),
    sample(15, null),
    sample(20, 5000),
    sample(25, 2500),
    sample(30, 2499),
  );
  const during = start(4);
  const later = start(6, 'tests/later.spec.ts', 'later-attempt');
  const report = reportWindowServer(recording, [lines(during, end(during, 1000, 'passed'), later)]);

  expect(report.events).toHaveLength(2);
  expect(report.events[0]).toMatchObject({
    alert: false,
    windowServerPidChanged: false,
    before: { timestamp: time(0), iosurfaces: 34838 },
    after: { timestamp: time(5), iosurfaces: 8706 },
    iosurfaceDelta: -26132,
    iosurfaceReleased: true,
    overlappingAttempts: [{ file: during.file, status: 'passed' }],
  });
  expect(report.events[1]).toMatchObject({
    iosurfaceDelta: -2500,
    iosurfaceReleased: true,
    overlappingAttempts: [{ file: later.file, status: 'no end record' }],
  });
});

it('HS2-HTSFNF preserves display counts on both sides of the same-PID release', () => {
  const recording = lines(
    { ...sample(0, 34838), displayState: { online: 2, asleep: 2, name: 'synthetic-private-display' } },
    { ...sample(5, 8706), displayState: { online: 2, asleep: 0 } },
    { ...sample(10, 8704, { pid: 103 }), displayState: { online: 2, asleep: 9 } },
  );
  const { events } = reportWindowServer(recording);
  expect(events).toHaveLength(2);
  expect(events[0]).toMatchObject({
    before: { displayState: { online: 2, asleep: 2 } },
    after: { displayState: { online: 2, asleep: 0 } },
    iosurfaceReleased: true,
  });
  expect(events[1].after.displayState).toBeNull();
  expect(JSON.stringify(events)).not.toContain('synthetic-private-display');
});

it('HS2-93325Y preserves only numeric GPU allocation bytes at incident boundaries', () => {
  const recording = lines(
    sample(0, 6000),
    { ...sample(5, 3500), gpuAllocatedSystemBytes: 6250000000 },
    { ...sample(10, 1000), gpuAllocatedSystemBytes: 0 },
    { ...sample(15, 1000, { pid: 200 }), gpuAllocatedSystemBytes: 'synthetic-private' },
  );
  const { events } = reportWindowServer(recording);
  expect(events).toHaveLength(3);
  expect(events[0].before).not.toHaveProperty('gpuAllocatedSystemBytes');
  expect(events[0].after.gpuAllocatedSystemBytes).toBe(6250000000);
  expect(events[1].after.gpuAllocatedSystemBytes).toBe(0);
  expect(events[2].after.gpuAllocatedSystemBytes).toBeNull();
  expect(JSON.stringify(events)).not.toContain('synthetic-private');
});

it('HS2-XSYJAC reports bounded WebKit exits in their own incident interval', () => {
  const recording = lines(
    { ...sample(0, 6500), browserTransitions: { exited: [{ pid: 201, engine: 'webkit', webkitRole: 'gpu' }] } },
    {
      ...sample(5, 4000),
      browserTransitions: {
        exited: [
          { pid: 203, engine: 'webkit', webkitRole: 'gpu', path: '/synthetic/private app' },
          { pid: 204, engine: 'webkit', webkitRole: 'synthetic-private' },
          { pid: 205, engine: 'webkit' },
          { pid: 208, engine: 'webkit', webkitRole: 'web-content' },
          { pid: 209, engine: 'chromium', webkitRole: 'gpu' },
          { pid: -1, engine: 'webkit', webkitRole: 'gpu' },
        ],
      },
    },
    { ...sample(10, 4000, { pid: 110 }), browserTransitions: null },
    sample(15, 4000, { pid: 120 }),
    {
      ...sample(20, 4000, { pid: 130 }),
      browserTransitions: {
        exited: Array.from({ length: 280 }, (_, index) => ({
          pid: 300 + index,
          engine: 'webkit',
          webkitRole: 'networking',
        })),
      },
    },
  );
  const { events } = reportWindowServer(recording);
  expect(events).toHaveLength(4);
  expect(events[0].webkitExits).toEqual([
    { pid: 203, role: 'gpu' },
    { pid: 204, role: null },
    { pid: 205, role: null },
    { pid: 208, role: 'web-content' },
  ]);
  expect(events[1].webkitExits).toBeNull();
  expect(events[2]).not.toHaveProperty('webkitExits');
  expect(events[3].webkitExits).toHaveLength(256);
  expect(events[3].webkitExits[255]).toEqual({ pid: 555, role: 'networking' });
  expect(JSON.stringify(events)).not.toContain('synthetic-private');
  expect(JSON.stringify(events)).not.toContain('private app');
});

it('HS2-V5AJV9 keeps missing counter and PID data distinct from a recorded zero', () => {
  const recording = lines(sample(0, null, { pid: null }), sample(5, 0, { alert: true }), sample(10, 0), {
    event: 'end',
  });
  const report = reportWindowServer(recording, [
    lines(
      start(1, 'C:/synthetic/private.spec.ts'),
      start(2, '/synthetic/private.spec.ts'),
      start(3, '../synthetic/private.spec.ts'),
    ),
  ]);
  expect(report.recordingHasEnd).toBe(true);
  expect(report.events).toHaveLength(1);
  expect(report.events[0]).toMatchObject({
    before: { iosurfaces: null, windowServerPid: null },
    after: { iosurfaces: 0, windowServerPid: 100 },
    windowServerPidChanged: false,
    iosurfaceDelta: null,
    overlappingAttempts: [],
  });
});

it('HS2-Z1R5GP reports a PID change across missing samples with the full observation window', () => {
  const recording = lines(
    sample(0, 6_015, { pid: null }),
    sample(5, 6_020, { pid: 441 }),
    { ...sample(10, 6_030), processes: null },
    sample(15, 6_040, { pid: 0 }),
    sample(20, 6_050, { pid: 552 }),
    sample(25, 6_058, { pid: 552 }),
  );
  const older = start(2, 'tests/older.spec.ts', 'older');
  const duringGap = start(7, 'tests/during-gap.spec.ts');
  const later = start(22, 'tests/later.spec.ts', 'later');
  const { samples, events } = reportWindowServer(recording, [
    lines(older, end(older, 2_000, 'passed'), duringGap, end(duringGap, 2_000, 'passed'), later),
  ]);

  expect(samples).toBe(6);
  expect(events).toHaveLength(1);
  expect(events[0]).toMatchObject({
    before: { timestamp: time(15), windowServerPid: null },
    after: { timestamp: time(20), windowServerPid: 552 },
    iosurfaceDelta: 10,
    iosurfaceReleased: false,
    windowServerPidChanged: true,
    windowServerPidGap: { previousPid: 441, previousObservedAt: time(5), missingSamples: 2 },
    overlappingAttempts: [{ file: duringGap.file, startedAt: time(7), endedAt: time(9) }],
  });
});

it('HS2-Z1R5GP keeps unchanged PIDs and separate captures out of restart results', () => {
  const recording = lines(
    sample(0, 6_000, { pid: 441 }),
    sample(5, 6_000, { pid: null }),
    sample(10, 6_000, { pid: 441, alert: true }),
    { event: 'end' },
    sample(15, 6_000, { pid: 552 }),
    { event: 'start' },
    sample(20, 6_000, { pid: null }),
    sample(25, 6_000, { pid: 663 }),
  );
  const older = start(1);
  const { events } = reportWindowServer(recording, [lines(older, end(older, 2_000, 'passed'))]);

  expect(events).toHaveLength(1);
  expect(events[0]).toMatchObject({ windowServerPidChanged: false, overlappingAttempts: [] });
  expect(events[0]).not.toHaveProperty('windowServerPidGap');
});

it('HS2-V5AJV9 and HS2-5NJVQM document and accept one progress flag per offline timeline', () => {
  const directory = mkdtempSync(join(tmpdir(), 'hotsheet-offline-incident-report-'));
  try {
    const fixture = join(directory, 'synthetic.jsonl');
    writeFileSync(fixture, lines(sample(0, 60), sample(5, 61), { event: 'end' }));
    const cli = fileURLToPath(new URL('./report-windowserver.mjs', import.meta.url));
    const args = [cli, '--recording', fixture];
    const report = JSON.parse(execFileSync(process.execPath, args, { encoding: 'utf8' }));
    expect(report).toEqual({
      samples: 2,
      recordingHasEnd: true,
      skippedRecordingLines: 0,
      timelines: [],
      events: [],
    });

    const first = join(directory, 'first progress.jsonl');
    const second = join(directory, 'second progress.jsonl');
    writeFileSync(first, lines(start(0)));
    writeFileSync(second, lines(start(1), start(2, 'tests/second.spec.ts', 'another-attempt')));
    const withProgress = JSON.parse(
      execFileSync(process.execPath, [...args, '--progress', first, '--progress', second], { encoding: 'utf8' }),
    );
    expect(withProgress.timelines).toEqual([
      { timeline: 1, attempts: 1, skippedLines: 0 },
      { timeline: 2, attempts: 2, skippedLines: 0 },
    ]);
    const help = execFileSync(process.execPath, [cli, '--help'], { encoding: 'utf8' });
    expect(help).toContain('[--progress FILE]...');
    expect(help).toContain('Repeat --progress for each Playwright progress file.');
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

// HS2-1ZR1VY: release selection and argument validation run in process; the CLI is spawned only to
// prove its wiring (one selection, one rejection), so the case does not scale with machine load.
it('HS2-N8XBY7 lets the offline CLI select smaller releases and preserves other incidents', () => {
  const recording = lines(
    sample(0, 8_000),
    sample(5, 7_501),
    sample(10, 7_001),
    sample(15, 7_801, { alert: true }),
    sample(20, 7_751, { pid: 101 }),
    sample(25, 4_751, { pid: 101 }),
  );
  const events = (minRelease) => reportWindowServer(recording, [], minRelease).events;
  const defaults = reportWindowServer(recording).events;
  expect(defaults.map(({ iosurfaceDelta }) => iosurfaceDelta)).toEqual([800, -50, -3_000]);
  expect(parseReportArguments(['--recording', 'synthetic.jsonl']).minRelease).toBe(2_500);
  expect(parseReportArguments(['--recording', 'synthetic.jsonl', '--min-release', '501']).minRelease).toBe(501);
  expect(events(501)).toEqual(defaults);
  const selected = events(500);
  const [release, ...remaining] = selected;
  expect(release).toMatchObject({
    before: { timestamp: time(5) },
    after: { timestamp: time(10) },
    iosurfaceDelta: -500,
    iosurfaceReleased: true,
    alert: false,
    windowServerPidChanged: false,
  });
  expect(remaining).toEqual(defaults);
  for (const value of ['0', '-1', '2.5', '1e3', '9007199254740993'])
    expect(() => parseReportArguments(['--recording', 'synthetic.jsonl', `--min-release=${value}`])).toThrow(
      '--min-release must be a positive integer.',
    );

  const directory = mkdtempSync(join(tmpdir(), 'hotsheet-offline-release-threshold-'));
  try {
    const fixture = join(directory, 'synthetic.jsonl');
    writeFileSync(fixture, recording);
    const cli = fileURLToPath(new URL('./report-windowserver.mjs', import.meta.url));
    const args = [cli, '--recording', fixture];
    const report = JSON.parse(execFileSync(process.execPath, [...args, '--min-release', '500'], { encoding: 'utf8' }));
    expect(report.events).toEqual(selected);
    const rejected = spawnSync(process.execPath, [...args, '--min-release=0'], { encoding: 'utf8' });
    expect(rejected.status).toBe(2);
    expect(rejected.stderr).toContain('--min-release must be a positive integer.');
    expect(rejected.stdout).toBe('');
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});
