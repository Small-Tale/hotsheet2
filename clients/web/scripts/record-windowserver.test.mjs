import assert from 'node:assert/strict';

import { test } from 'vitest';

import { browserTransitions, parseBrowserProcesses, parseRecorderArgs, parseSensor } from './record-windowserver.mjs';

test('HS2-WQSFQ0 bounds the recording and validates structured workload labels', () => {
  const defaults = parseRecorderArgs(['--output', 'recording.jsonl']);
  assert.equal(defaults.seconds, 3600);
  assert.equal(defaults.interval, 5);
  assert.deepEqual(defaults.context, { ticket: null, engine: null, workers: null, reportedSlot: null });
  const options = parseRecorderArgs([
    '--output',
    'recording.jsonl',
    '--seconds',
    '720',
    '--interval',
    '2',
    '--ticket',
    'HS2-6ABXQJ',
    '--engine',
    'webkit',
    '--workers',
    '1',
    '--reported-slot',
    'webkit-2',
  ]);
  assert.equal(options.seconds, 720);
  assert.deepEqual(options.context, { ticket: 'HS2-6ABXQJ', engine: 'webkit', workers: 1, reportedSlot: 'webkit-2' });
  assert.throws(() => parseRecorderArgs([]), /--output/);
  for (const [key, value] of [
    ['seconds', '86401'],
    ['interval', '0'],
    ['interval', '2.5'],
    ['workers', '0'],
    ['ticket', 'unstructured label'],
    ['engine', 'private data'],
    ['reported-slot', 'webkit-17'],
  ]) {
    assert.throws(() => parseRecorderArgs(['--output', 'recording.jsonl', '--' + key, value]));
  }
});

test('HS2-WQSFQ0 retains numeric sensor values and distinguishes unavailable data from zero', () => {
  assert.equal(parseSensor('IOSurface = 28780\n', /^IOSurface = (\d+)\s*$/m), 28780);
  assert.equal(parseSensor('IOSurface = 0\n', /^IOSurface = (\d+)\s*$/m), 0);
  assert.equal(parseSensor('', /^IOSurface = (\d+)\s*$/m), null);
  assert.equal(parseSensor('IOSurface = 9999999999999999999999', /^IOSurface = (\d+)\s*$/m), null);
});

test('HS2-WQSFQ0 retains exact WindowServer identity and redacted browser PID transitions', () => {
  const previous = parseBrowserProcesses(
    [
      '  301 1 /synthetic/WindowServer',
      '  312 1 /synthetic/com.apple.WebKit.WebContent',
      '  322 1 /synthetic/chrome-headless-shell',
      '  333 1 /synthetic/ignored-process',
    ].join('\n'),
  );
  const current = parseBrowserProcesses(
    [
      '  302 1 /synthetic/WindowServer',
      '  312 301 /synthetic/com.apple.WebKit.WebContent',
      '  323 1 /synthetic/firefox',
    ].join('\n'),
  );
  assert.equal(previous.windowServerPid, 301);
  assert.equal(current.windowServerPid, 302);
  assert.equal(previous.browserCount, 2);
  assert.deepEqual(browserTransitions(previous, current), {
    appeared: [{ pid: 323, ppid: 1, engine: 'firefox' }],
    exited: [{ pid: 322, ppid: 1, engine: 'chromium' }],
  });
  assert.equal(browserTransitions(previous, null), null);
  assert.equal(browserTransitions(null, current), null);
  assert.doesNotMatch(JSON.stringify([previous, current]), /synthetic|WindowServer/);
});

test('HS2-WQSFQ0 limits recorded PID data and suppresses ambiguous transitions', () => {
  const many = parseBrowserProcesses(
    Array.from({ length: 260 }, (_, index) => `${index + 100} 1 /synthetic/chromium`).join('\n'),
  );
  assert.equal(many.browserCount, 260);
  assert.equal(many.browsers.length, 256);
  assert.equal(browserTransitions(many, parseBrowserProcesses('100 1 /synthetic/chromium')), null);
});

test('HS2-CQ7B7C tracks the Playwright WebKit application through launch and exit', () => {
  const otherProcesses = '201 1 /synthetic/node\n202 1 /synthetic/Playwright';
  const idle = parseBrowserProcesses(otherProcesses);
  const launched = parseBrowserProcesses(
    otherProcesses + '\n203 201 /synthetic/browser cache/Playwright.app/Contents/MacOS/Playwright',
  );
  const browser = { pid: 203, ppid: 201, engine: 'webkit' };
  assert.equal(idle.browserCount, 0);
  assert.deepEqual(launched.browsers, [browser]);
  assert.deepEqual(browserTransitions(idle, launched), { appeared: [browser], exited: [] });
  assert.deepEqual(browserTransitions(launched, idle), { appeared: [], exited: [browser] });
  assert.doesNotMatch(JSON.stringify(launched), /synthetic|Playwright|browser cache/);
});
