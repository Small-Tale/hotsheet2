// HS2-WQSFQ0: capture host counts through a local browser run without a GUI dependency.
import { execFile } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { closeSync, fsyncSync, openSync, writeFileSync } from 'node:fs';
import { uptime } from 'node:os';
import { resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import { parseArgs, promisify } from 'node:util';

const run = promisify(execFile);
export const browserProcessLimit = 256;
const webkitHelperRoles = new Map([
  ['com.apple.WebKit.GPU', 'gpu'],
  ['com.apple.WebKit.Networking', 'networking'],
  ['com.apple.WebKit.WebContent', 'web-content'],
]);
const webkitRoles = new Set(webkitHelperRoles.values());
const mountLimit = 256;
const filesystemTypes = new Set(['apfs', 'cd9660', 'exfat', 'hfs', 'msdos', 'ntfs', 'udf']);
const sampleByteLimit = 64 * 1024 * 1024;
const usage =
  'node scripts/record-windowserver.mjs --output FILE [--seconds 3600] [--interval 5] [--ticket HS2-SLUG] [--engine chromium|firefox|webkit|mixed] [--workers N] [--reported-slot webkit-N] [--mount-history] [--display-probe FILE] [--gpu-allocation-probe FILE]';

function integer(input, minimum, maximum, option) {
  const value = /^\d+$/.test(input) ? Number(input) : NaN;
  if (!Number.isInteger(value) || value < minimum || value > maximum) {
    throw new Error(`${option} must be an integer from ${minimum} to ${maximum}.`);
  }
  return value;
}

export function parseRecorderArgs(args) {
  const { values } = parseArgs({
    args,
    options: {
      help: { type: 'boolean' },
      output: { type: 'string' },
      seconds: { type: 'string', default: '3600' },
      interval: { type: 'string', default: '5' },
      ticket: { type: 'string' },
      engine: { type: 'string' },
      workers: { type: 'string' },
      'reported-slot': { type: 'string' },
      'mount-history': { type: 'boolean', default: false },
      'display-probe': { type: 'string' },
      'gpu-allocation-probe': { type: 'string' },
    },
  });
  if (values.help) return { help: true };
  if (!values.output?.trim()) throw new Error('--output must name a new file.');
  if (values['display-probe'] !== undefined && !values['display-probe'].trim())
    throw new Error('--display-probe must name an executable.');
  if (values['gpu-allocation-probe'] !== undefined && !values['gpu-allocation-probe'].trim())
    throw new Error('--gpu-allocation-probe must name an executable.');
  if (values.ticket && !/^HS2-[A-Z0-9]{6}$/.test(values.ticket))
    throw new Error('--ticket must be a Hot Sheet 2 slug.');
  if (values.engine && !['chromium', 'firefox', 'webkit', 'mixed'].includes(values.engine)) {
    throw new Error('--engine must be chromium, firefox, webkit, or mixed.');
  }
  if (values['reported-slot'] && !/^webkit-(?:[1-9]|1[0-6])$/.test(values['reported-slot'])) {
    throw new Error('--reported-slot must be a WebKit slot name.');
  }
  return {
    output: values.output,
    seconds: integer(values.seconds, 2, 86400, '--seconds'),
    interval: integer(values.interval, 1, 300, '--interval'),
    mountHistory: values['mount-history'],
    displayProbe: values['display-probe'] ? resolve(values['display-probe']) : null,
    gpuAllocationProbe: values['gpu-allocation-probe'] ? resolve(values['gpu-allocation-probe']) : null,
    context: {
      ticket: values.ticket ?? null,
      engine: values.engine ?? null,
      workers: values.workers === undefined ? null : integer(values.workers, 1, 256, '--workers'),
      reportedSlot: values['reported-slot'] ?? null,
    },
  };
}

export function parseSensor(text, expression) {
  const value = Number(expression.exec(text)?.[1]);
  return Number.isSafeInteger(value) ? value : null;
}

export function readUptimeSeconds(readUptime = uptime) {
  try {
    return Math.floor(readUptime());
  } catch {
    // HS2-MAWKMP: macOS can deny the uptime query while other sensors still work.
    return null;
  }
}

export function parseBrowserProcesses(text) {
  const browsers = [];
  let windowServerPid = null;
  for (const line of text.split('\n')) {
    const row = /^\s*(\d+)\s+(\d+)\s+(.+)$/.exec(line);
    if (!row) continue;
    const [, pid, ppid, command] = row;
    const name = command.split('/').at(-1);
    if (name === 'WindowServer') windowServerPid = Number(pid);
    let engine;
    const playwrightWebKit = /(?:^|\/)Playwright\.app\/Contents\/MacOS\/Playwright$/.test(command);
    if (playwrightWebKit || /webkit|minibrowser|^safari$/i.test(name)) engine = 'webkit';
    else if (/firefox/i.test(name)) engine = 'firefox';
    else if (/chromium|chrome|headless_shell/i.test(name)) engine = 'chromium';
    if (engine) {
      const webkitRole = webkitHelperRoles.get(name);
      browsers.push({ pid: Number(pid), ppid: Number(ppid), engine, ...(webkitRole ? { webkitRole } : {}) });
    }
  }
  browsers.sort((a, b) => a.pid - b.pid);
  return { windowServerPid, browserCount: browsers.length, browsers: browsers.slice(0, browserProcessLimit) };
}

export function normalizeWebKitRole(role) {
  return webkitRoles.has(role) ? role : null;
}

export function browserTransitions(previous, current) {
  if (
    !previous ||
    !current ||
    previous.browserCount > browserProcessLimit ||
    current.browserCount > browserProcessLimit
  )
    return null;
  const prior = new Set(previous.browsers.map((process) => process.pid));
  const live = new Set(current.browsers.map((process) => process.pid));
  return {
    appeared: current.browsers.filter((process) => !prior.has(process.pid)),
    exited: previous.browsers.filter((process) => !live.has(process.pid)),
  };
}

export function normalizeDisplayState(state) {
  const { online, asleep } = state ?? {};
  if (!Number.isSafeInteger(online) || online < 0 || online >= 32) return null;
  if (!Number.isSafeInteger(asleep) || asleep < 0 || asleep > online) return null;
  return { online, asleep };
}

export function parseDisplayState(text) {
  try {
    return normalizeDisplayState(JSON.parse(text));
  } catch {
    return null;
  }
}

export function parseGpuAllocation(text) {
  return parseSensor(text, /^(\d+)\n?$/);
}

export function parseBootSession(text) {
  const id = text.trim().toLowerCase();
  return /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/.test(id) ? id : null;
}

export function parseCachedMounts(text) {
  let filesystems;
  try {
    filesystems = JSON.parse(text)?.['storage-system-information']?.filesystem;
  } catch {
    return null;
  }
  if (!Array.isArray(filesystems)) return null;
  const devices = [];
  let otherCount = 0;
  for (const row of filesystems) {
    const source = row?.name;
    const path = row?.['mounted-on'];
    const type = row?.type;
    if (typeof source !== 'string' || typeof path !== 'string' || typeof type !== 'string') return null;
    const device = /^\/dev\/(disk[0-9]{1,10}(?:s[0-9]{1,10}){0,3})$/.exec(source)?.[1];
    if (!device) {
      otherCount++;
      continue;
    }
    let scope = 'other';
    if (path === '/') scope = 'root';
    else if (path.startsWith('/Volumes/')) scope = 'volumes';
    else if (path.startsWith('/System/')) scope = 'system';
    const filesystem = type.trim();
    devices.push({ device, filesystem: filesystemTypes.has(filesystem) ? filesystem : 'other', scope });
  }
  devices.sort(
    (left, right) =>
      left.device.localeCompare(right.device) ||
      left.scope.localeCompare(right.scope) ||
      left.filesystem.localeCompare(right.filesystem),
  );
  return {
    devices: devices.slice(0, mountLimit),
    otherCount,
    omittedDeviceCount: Math.max(0, devices.length - mountLimit),
  };
}

export function mountHistoryChange(previous, current) {
  if (current === undefined || JSON.stringify(previous) === JSON.stringify(current)) return {};
  return { mountHistory: current };
}

async function readSensor(command, args, signal) {
  try {
    const { stdout } = await run(command, args, {
      env: { LC_ALL: 'C', PATH: '/usr/bin:/bin:/usr/sbin' },
      maxBuffer: 2 * 1024 * 1024,
      timeout: 3000,
      signal,
    });
    return stdout;
  } catch {
    return '';
  }
}

async function sampleHost(signal, { mountHistory, displayProbe, gpuAllocationProbe }) {
  const [surface, memory, processes, display, mounts, displayState, gpuAllocation] = await Promise.all([
    readSensor('/usr/sbin/ioclasscount', ['IOSurface'], signal),
    readSensor('/usr/bin/memory_pressure', ['-Q'], signal),
    readSensor('/bin/ps', ['-axo', 'pid=,ppid=,comm='], signal),
    readSensor('/usr/sbin/ioreg', ['-r', '-c', 'IODisplayWrangler', '-d', '1', '-l'], signal),
    // HS2-X9FFCB: use cached mount data without probing mounted paths.
    mountHistory ? readSensor('/bin/df', ['--libxo', 'json', '-anY'], signal) : undefined,
    displayProbe ? readSensor(displayProbe, [], signal) : undefined,
    gpuAllocationProbe ? readSensor(gpuAllocationProbe, [], signal) : undefined,
  ]);
  return {
    iosurfaces: parseSensor(surface, /^IOSurface = (\d+)\s*$/m),
    memoryFreePercent: parseSensor(memory, /System-wide memory free percentage: (\d+)%/),
    displayPowerState: parseSensor(display, /"CurrentPowerState"\s*=\s*(\d+)/),
    processes: processes.trim() ? parseBrowserProcesses(processes) : null,
    ...(displayProbe ? { displayState: parseDisplayState(displayState) } : {}),
    ...(gpuAllocationProbe ? { gpuAllocatedSystemBytes: parseGpuAllocation(gpuAllocation) } : {}),
    mounts: mounts === undefined ? undefined : parseCachedMounts(mounts),
  };
}

async function record(options) {
  const fd = openSync(options.output, 'wx', 0o600);
  const id = randomUUID();
  const controller = new AbortController();
  const stop = (signal) => controller.abort(signal);
  const onInterrupt = () => stop('SIGINT');
  const onTerminate = () => stop('SIGTERM');
  process.once('SIGINT', onInterrupt);
  process.once('SIGTERM', onTerminate);
  let bytesWritten = 0;
  const emit = (event, values) => {
    const line =
      JSON.stringify({
        id,
        timestamp: new Date().toISOString(),
        uptimeSeconds: readUptimeSeconds(),
        event,
        ...values,
      }) + '\n';
    const bytes = Buffer.byteLength(line);
    if (event === 'sample' && bytesWritten + bytes > sampleByteLimit) return false;
    writeFileSync(fd, line);
    fsyncSync(fd);
    bytesWritten += bytes;
    return true;
  };
  let previous = null;
  let observedCounter = false;
  try {
    const boot = options.mountHistory
      ? {
          bootSessionId: parseBootSession(
            await readSensor('/usr/sbin/sysctl', ['-n', 'kern.bootsessionuuid'], controller.signal),
          ),
        }
      : {};
    emit('start', { ...options.context, ...boot, intervalSeconds: options.interval, durationSeconds: options.seconds });
    const end = performance.now() + options.seconds * 1000;
    while (!controller.signal.aborted && performance.now() < end) {
      const { mounts, ...current } = await sampleHost(controller.signal, options);
      if (controller.signal.aborted) break;
      const delta =
        current.iosurfaces !== null && previous?.iosurfaces != null ? current.iosurfaces - previous.iosurfaces : null;
      observedCounter ||= current.iosurfaces !== null;
      const written = emit('sample', {
        ...current,
        iosurfaceDelta: delta,
        alert: current.iosurfaces >= 45000 || delta >= 2500,
        browserTransitions: browserTransitions(previous?.processes, current.processes),
        ...mountHistoryChange(previous?.mounts, mounts),
      });
      if (!written) {
        stop('size_limit');
        break;
      }
      previous = { ...current, mounts };
      const remaining = Math.max(0, end - performance.now());
      await delay(Math.min(options.interval * 1000, remaining), undefined, { signal: controller.signal });
    }
  } catch (error) {
    if (!controller.signal.aborted || error.name !== 'AbortError') throw error;
  } finally {
    try {
      emit('end', { reason: controller.signal.reason ?? 'duration', observedCounter });
    } finally {
      closeSync(fd);
      process.removeListener('SIGINT', onInterrupt);
      process.removeListener('SIGTERM', onTerminate);
    }
  }
  return observedCounter ? 0 : 1;
}

async function main(args) {
  let options;
  try {
    options = parseRecorderArgs(args);
  } catch (error) {
    console.error(error.message);
    return 2;
  }
  if (options.help) {
    console.log(usage);
    return 0;
  }
  if (process.platform !== 'darwin') {
    console.error('This recorder needs macOS.');
    return 2;
  }
  try {
    const status = await record(options);
    if (status !== 0) console.error('The IOSurface counter was unavailable.');
    return status;
  } catch (error) {
    console.error(`Unable to write the recording (${error.code ?? error.name}).`);
    return 1;
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === resolve(process.argv[1])) {
  process.exitCode = await main(process.argv.slice(2));
}
