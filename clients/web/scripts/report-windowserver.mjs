// HS2-V5AJV9: align existing recorder and Playwright metadata without starting a browser.
import { readFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

import { browserProcessLimit, normalizeDisplayState, normalizeWebKitRole } from './record-windowserver.mjs';

const usage = `node scripts/report-windowserver.mjs --recording FILE [--progress FILE]... [--min-release COUNT]
Repeat --progress for each Playwright progress file.`;
const defaultMinRelease = 2_500;
const engines = ['chromium', 'firefox', 'webkit'];
const statuses = new Set(['passed', 'failed', 'timedOut', 'skipped', 'interrupted']);

function readLines(text) {
  const records = [];
  let skippedLines = 0;
  for (const line of text.split('\n')) {
    if (!line.trim()) continue;
    try {
      const record = JSON.parse(line);
      if (typeof record?.event === 'string') records.push(record);
      else skippedLines++;
    } catch {
      skippedLines++;
    }
  }
  return { records, skippedLines };
}

function timestamp(value) {
  const time = typeof value === 'string' ? Date.parse(value) : NaN;
  return Number.isFinite(time) ? time : null;
}

function relativeFile(file) {
  return (
    typeof file === 'string' &&
    !file.includes('\\') &&
    !file.includes(':') &&
    file.split('/').every((part) => part && part !== '.' && part !== '..') &&
    Array.from(file).every((character) => character.codePointAt(0) >= 32)
  );
}

function nonnegativeInteger(value) {
  return Number.isSafeInteger(value) && value >= 0 ? value : null;
}

function timeline(text, index) {
  const { records, skippedLines } = readLines(text);
  const attempts = new Map();
  for (const row of records) {
    const startedAt = timestamp(row.startedAt);
    const retry = nonnegativeInteger(row.retry);
    const line = nonnegativeInteger(row.line);
    if (startedAt === null || retry === null || !line || !relativeFile(row.file) || typeof row.id !== 'string')
      continue;
    const key = JSON.stringify([row.id, retry]);
    if (row.event === 'attempt-start') {
      attempts.set(key, { timeline: index + 1, file: row.file, line, retry, startedAt, endedAt: null });
    } else if (row.event === 'attempt-end' && attempts.has(key) && statuses.has(row.status)) {
      const { durationMs } = row;
      const attempt = attempts.get(key);
      if (
        Number.isFinite(durationMs) &&
        durationMs >= 0 &&
        startedAt === attempt.startedAt &&
        attempt.file === row.file &&
        attempt.line === line
      ) {
        const endedAt = startedAt + durationMs;
        if (Number.isFinite(new Date(endedAt).getTime())) Object.assign(attempt, { endedAt, status: row.status });
      }
    }
  }
  return { attempts: [...attempts.values()], skippedLines };
}

function describeSample(row, time) {
  const processes = row.processes;
  const browsersByEngine = Array.isArray(processes?.browsers)
    ? Object.fromEntries(
        engines.map((engine) => [engine, processes.browsers.filter((item) => item?.engine === engine).length]),
      )
    : null;
  return {
    timestamp: new Date(time).toISOString(),
    iosurfaces: nonnegativeInteger(row.iosurfaces),
    windowServerPid: nonnegativeInteger(processes?.windowServerPid) || null,
    browserCount: nonnegativeInteger(processes?.browserCount),
    browsersByEngine,
    ...(Object.hasOwn(row, 'displayState') ? { displayState: normalizeDisplayState(row.displayState) } : {}),
    ...(Object.hasOwn(row, 'gpuAllocatedSystemBytes')
      ? { gpuAllocatedSystemBytes: nonnegativeInteger(row.gpuAllocatedSystemBytes) }
      : {}),
  };
}

function describeAttempt({ startedAt, endedAt, status, ...source }) {
  return {
    ...source,
    startedAt: new Date(startedAt).toISOString(),
    endedAt: endedAt === null ? null : new Date(endedAt).toISOString(),
    status: status ?? 'no end record',
  };
}

function describeWebKitExits(transitions) {
  if (!Array.isArray(transitions?.exited)) return null;
  return transitions.exited.slice(0, browserProcessLimit).flatMap((process) => {
    const pid = nonnegativeInteger(process?.pid);
    if (process?.engine !== 'webkit' || !pid) return [];
    return [{ pid, role: normalizeWebKitRole(process.webkitRole) }];
  });
}

export function reportWindowServer(recording, progress = [], minRelease = defaultMinRelease) {
  const { records, skippedLines } = readLines(recording);
  const timelines = progress.map(timeline);
  const attempts = timelines.flatMap((entry) => entry.attempts).sort((a, b) => a.startedAt - b.startedAt);
  const events = [];
  let samples = 0;
  let previous;
  let lastWindowServer;
  for (const row of records) {
    if (row.event === 'start' || row.event === 'end') {
      previous = undefined;
      lastWindowServer = undefined;
    }
    if (row.event !== 'sample') continue;
    const time = timestamp(row.timestamp);
    if (time === null || (previous && time < previous.time)) continue;
    samples++;
    const after = describeSample(row, time);
    const before = previous?.sample ?? null;
    const restarted =
      lastWindowServer !== undefined &&
      after.windowServerPid !== null &&
      lastWindowServer.pid !== after.windowServerPid;
    const iosurfaceDelta =
      before?.iosurfaces != null && after.iosurfaces !== null ? after.iosurfaces - before.iosurfaces : null;
    const iosurfaceReleased = iosurfaceDelta !== null && iosurfaceDelta <= -minRelease;
    if (row.alert === true || restarted || iosurfaceReleased) {
      const missingSamples = restarted ? samples - lastWindowServer.sampleNumber - 1 : 0;
      const start = restarted ? lastWindowServer.time : (previous?.time ?? time);
      events.push({
        alert: row.alert === true,
        windowServerPidChanged: restarted,
        before,
        after,
        iosurfaceDelta,
        iosurfaceReleased,
        ...(missingSamples > 0
          ? {
              windowServerPidGap: {
                previousPid: lastWindowServer.pid,
                previousObservedAt: new Date(lastWindowServer.time).toISOString(),
                missingSamples,
              },
            }
          : {}),
        ...(Object.hasOwn(row, 'browserTransitions')
          ? { webkitExits: describeWebKitExits(row.browserTransitions) }
          : {}),
        overlappingAttempts: attempts
          .filter((attempt) => attempt.startedAt <= time && (attempt.endedAt === null || attempt.endedAt >= start))
          .map(describeAttempt),
      });
    }
    previous = { time, sample: after };
    if (after.windowServerPid !== null) {
      lastWindowServer = { pid: after.windowServerPid, time, sampleNumber: samples };
    }
  }
  return {
    samples,
    recordingHasEnd: records.some((row) => row.event === 'end'),
    skippedRecordingLines: skippedLines,
    timelines: timelines.map((entry, index) => ({
      timeline: index + 1,
      attempts: entry.attempts.length,
      skippedLines: entry.skippedLines,
    })),
    events,
  };
}

/**
 * Parse the offline CLI's arguments, throwing the message the CLI prints with exit status 2.
 * Exported so tests check every rejected value in process (HS2-1ZR1VY).
 */
export function parseReportArguments(args) {
  const { values } = parseArgs({
    args,
    options: {
      help: { type: 'boolean' },
      recording: { type: 'string' },
      progress: { type: 'string', multiple: true, default: [] },
      'min-release': { type: 'string', default: String(defaultMinRelease) },
    },
  });
  if (!values.help && !values.recording?.trim()) throw new Error('--recording must name a JSON Lines file.');
  const minRelease = Number(values['min-release']);
  if (!/^\d+$/.test(values['min-release']) || !Number.isSafeInteger(minRelease) || minRelease < 1) {
    throw new Error('--min-release must be a positive integer.');
  }
  return { values, minRelease };
}

async function main(args) {
  let values;
  let minRelease;
  try {
    ({ values, minRelease } = parseReportArguments(args));
  } catch (error) {
    console.error(error.message);
    return 2;
  }
  if (values.help) {
    console.log(usage);
    return 0;
  }
  try {
    const [recording, ...progress] = await Promise.all(
      [values.recording, ...values.progress].map((path) => readFile(path, 'utf8')),
    );
    console.log(JSON.stringify(reportWindowServer(recording, progress, minRelease), null, 2));
    return 0;
  } catch (error) {
    console.error(`Unable to read incident metadata (${error.code ?? error.name}).`);
    return 1;
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === resolve(process.argv[1])) {
  process.exitCode = await main(process.argv.slice(2));
}
