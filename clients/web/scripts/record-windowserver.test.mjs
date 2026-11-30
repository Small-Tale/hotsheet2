import assert from 'node:assert/strict';

import { test } from 'vitest';

import {
  browserTransitions,
  mountHistoryChange,
  parseBootSession,
  parseBrowserProcesses,
  parseCachedMounts,
  parseDisplayState,
  parseGpuAllocation,
  parseRecorderArgs,
  parseSensor,
  readUptimeSeconds,
} from './record-windowserver.mjs';

test('HS2-WQSFQ0 bounds the recording and validates structured workload labels', () => {
  const defaults = parseRecorderArgs(['--output', 'recording.jsonl']);
  assert.equal(defaults.seconds, 3600);
  assert.equal(defaults.interval, 5);
  assert.equal(defaults.mountHistory, false);
  assert.equal(defaults.displayProbe, null);
  assert.equal(defaults.gpuAllocationProbe, null);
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
    '--mount-history',
    '--display-probe',
    './synthetic-display-probe',
    '--gpu-allocation-probe',
    './synthetic-gpu-probe',
  ]);
  assert.equal(options.seconds, 720);
  assert.equal(options.mountHistory, true);
  assert.match(options.displayProbe, /[/\\]synthetic-display-probe$/);
  assert.match(options.gpuAllocationProbe, /[/\\]synthetic-gpu-probe$/);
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
    ['display-probe', ' '],
    ['gpu-allocation-probe', ' '],
  ]) {
    assert.throws(() => parseRecorderArgs(['--output', 'recording.jsonl', '--' + key, value]));
  }
});

test('HS2-93325Y retains only one nonnegative safe byte count from the GPU allocation probe', () => {
  assert.equal(parseGpuAllocation('6250000000\n'), 6250000000);
  assert.equal(parseGpuAllocation('0\n'), 0);
  assert.equal(parseGpuAllocation('9007199254740991\n'), Number.MAX_SAFE_INTEGER);
  for (const input of ['', '-1\n', '1.5\n', '4\n5\n', '123 bytes\n', '9007199254740992\n']) {
    assert.equal(parseGpuAllocation(input), null, input);
  }
});

test('HS2-WQSFQ0 retains numeric sensor values and distinguishes unavailable data from zero', () => {
  assert.equal(parseSensor('IOSurface = 28780\n', /^IOSurface = (\d+)\s*$/m), 28780);
  assert.equal(parseSensor('IOSurface = 0\n', /^IOSurface = (\d+)\s*$/m), 0);
  assert.equal(parseSensor('', /^IOSurface = (\d+)\s*$/m), null);
  assert.equal(parseSensor('IOSurface = 9999999999999999999999', /^IOSurface = (\d+)\s*$/m), null);
});

test('HS2-HTSFNF keeps only bounded display counts and preserves explicit unavailability', () => {
  assert.deepEqual(parseDisplayState('{"online":2,"asleep":1,"id":"synthetic-private-display"}'), {
    online: 2,
    asleep: 1,
  });
  assert.deepEqual(parseDisplayState('{"online":0,"asleep":0}'), { online: 0, asleep: 0 });
  for (const invalid of [
    '',
    'null',
    '{"online":32,"asleep":1}',
    '{"online":1,"asleep":2}',
    '{"online":1,"asleep":-1}',
    '{"online":"1","asleep":0}',
    '{"online":1}',
    '{"online":1,"asleep":0.5}',
  ]) {
    assert.equal(parseDisplayState(invalid), null, invalid);
  }
});

test('HS2-MAWKMP represents unavailable host uptime without aborting the record', () => {
  assert.equal(
    readUptimeSeconds(() => 37.75),
    37,
  );
  assert.equal(
    readUptimeSeconds(() => 0),
    0,
  );
  assert.equal(
    readUptimeSeconds(() => {
      throw new Error('uv_uptime returned EPERM');
    }),
    null,
  );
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

test('HS2-XSYJAC carries stable WebKit helper roles across launch and exit', () => {
  const others = [
    '205 1 /synthetic/com.apple.WebKit.Networking',
    '208 1 /synthetic/com.apple.WebKit.WebContent',
    '210 1 /synthetic/com.apple.WebKit.Unknown',
  ].join('\n');
  const before = parseBrowserProcesses(others);
  const after = parseBrowserProcesses(others + '\n203 1 /synthetic/private app/com.apple.WebKit.GPU');
  assert.deepEqual(
    after.browsers.map(({ webkitRole }) => webkitRole),
    ['gpu', 'networking', 'web-content', undefined],
  );
  assert.deepEqual(browserTransitions(before, after).appeared, [
    { pid: 203, ppid: 1, engine: 'webkit', webkitRole: 'gpu' },
  ]);
  assert.deepEqual(browserTransitions(after, before).exited, browserTransitions(before, after).appeared);
  assert.doesNotMatch(JSON.stringify(after), /synthetic|private app|com\.apple/);
});

function mount(name, type, path) {
  return { name, type, 'mounted-on': path };
}

function cachedMounts(...entries) {
  return JSON.stringify({ 'storage-system-information': { filesystem: entries } });
}

test('HS2-X9FFCB retains only safe mount and boot correlation fields', () => {
  const root = mount('/dev/disk3s1s1', 'apfs     ', '/');
  const portable = mount('/dev/disk20s2', 'exfat', '/Volumes/Synthetic Private Name');
  const system = mount('/dev/disk3s4', 'mystery-type', '/System/Volumes/Synthetic Private System Path');
  const share = mount('//private-server/share', 'smbfs', '/Volumes/Synthetic Private Share');
  const deceptive = mount('/dev/disk2s1-private-name', 'apfs', '/Private Place');
  const current = parseCachedMounts(cachedMounts(root, portable, system, share, deceptive));
  assert.deepEqual(current, {
    devices: [
      { device: 'disk20s2', filesystem: 'exfat', scope: 'volumes' },
      { device: 'disk3s1s1', filesystem: 'apfs', scope: 'root' },
      { device: 'disk3s4', filesystem: 'other', scope: 'system' },
    ],
    otherCount: 2,
    omittedDeviceCount: 0,
  });
  assert.deepEqual(parseCachedMounts(cachedMounts(deceptive, share, system, portable, root)), current);
  assert.doesNotMatch(JSON.stringify(current), /synthetic|private|smbfs|mystery-type|\/dev\//i);
  assert.equal(parseBootSession('12345678-ABCD-4321-B000-098765432100\n'), '12345678-abcd-4321-b000-098765432100');
  assert.equal(parseBootSession('private text'), null);
  assert.equal(parseBootSession(''), null);
});

test('HS2-X9FFCB emits mount changes, failure and recovery with a bounded inventory', () => {
  const portable = mount('/dev/disk20s2', 'exfat', '/Volumes/Synthetic Private Name');
  const empty = parseCachedMounts(cachedMounts());
  const attached = parseCachedMounts(cachedMounts(portable));
  const unavailable = parseCachedMounts('');
  assert.equal(unavailable, null);
  assert.equal(parseCachedMounts('{}'), null);
  assert.equal(parseCachedMounts(cachedMounts(portable, {})), null);
  assert.deepEqual(mountHistoryChange(undefined, undefined), {});
  assert.deepEqual(mountHistoryChange(undefined, unavailable), { mountHistory: null });
  assert.deepEqual(mountHistoryChange(undefined, empty), { mountHistory: empty });
  assert.deepEqual(mountHistoryChange(empty, attached), { mountHistory: attached });
  assert.deepEqual(mountHistoryChange(attached, parseCachedMounts(cachedMounts(portable))), {});
  assert.deepEqual(mountHistoryChange(attached, empty), { mountHistory: empty });
  assert.deepEqual(mountHistoryChange(empty, unavailable), { mountHistory: null });
  assert.deepEqual(mountHistoryChange(unavailable, unavailable), {});
  assert.deepEqual(mountHistoryChange(unavailable, attached), { mountHistory: attached });
  const many = parseCachedMounts(
    cachedMounts(...Array.from({ length: 260 }, (_, index) => mount(`/dev/disk${index}s1`, 'apfs', '/'))),
  );
  assert.equal(many.devices.length, 256);
  assert.equal(many.omittedDeviceCount, 4);
});
