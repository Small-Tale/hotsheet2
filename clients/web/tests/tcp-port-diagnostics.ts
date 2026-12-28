import { execFile } from 'node:child_process';
import { promisify } from 'node:util';

import { errorText } from '../src/json-value';

/**
 * HS2-BHXWGP: a Windows boot that fails with a socket-resource error names who holds the ports.
 *
 * On the hosted arm64 runner one Vite module load failed with `net::ERR_NO_BUFFER_SPACE`
 * (WSAENOBUFS) deep into `providers.spec.ts`, so the boot never ran. That error means the host ran
 * out of ephemeral ports or socket buffers; the page diagnostics alone cannot say which. This adds
 * the host's TCP table at that moment: connections by state, TIME_WAIT by remote port (a server
 * whose connections churn), open connections by owning process (a process that keeps sockets
 * open), and the dynamic port range they share. It runs only after such a failure, never as a
 * retry or a wait.
 */

/** Chromium errors that mean the host could not open or buffer another socket. */
export const SOCKET_RESOURCE_ERRORS = ['ERR_NO_BUFFER_SPACE', 'ERR_INSUFFICIENT_RESOURCES', 'ERR_ADDRESS_IN_USE'];

const TOP = 5;

export interface TcpRow {
  local: string;
  remote: string;
  state: string;
  pid: number;
}

/** The TCP rows of `netstat -ano -p TCP` (Windows), including LISTENING rows; headers are skipped. */
export function parseNetstat(text: string): TcpRow[] {
  const rows: TcpRow[] = [];
  for (const line of text.split(/\r?\n/u)) {
    const match = /^\s*TCP\s+(\S+)\s+(\S+)\s+([A-Z_]+)\s+(\d+)\s*$/u.exec(line);
    if (match) rows.push({ local: match[1]!, remote: match[2]!, state: match[3]!, pid: Number(match[4]) });
  }
  return rows;
}

/** The port of an `address:port` or `[v6]:port` endpoint. */
function port(endpoint: string): string {
  return endpoint.slice(endpoint.lastIndexOf(':') + 1);
}

function counted<T>(items: readonly T[]): [T, number][] {
  const counts = new Map<T, number>();
  for (const item of items) counts.set(item, (counts.get(item) ?? 0) + 1);
  return [...counts].sort(
    (one, another) => another[1] - one[1] || String(one[0]).localeCompare(String(another[0]), 'en', { numeric: true }),
  );
}

/** `Start Port` and `Number of Ports` from `netsh int ipv4 show dynamicport tcp`, when present. */
export function parseDynamicPorts(text: string): { start: number; count: number } | undefined {
  const start = /Start Port\s*:\s*(\d+)/iu.exec(text)?.[1];
  const count = /Number of Ports\s*:\s*(\d+)/iu.exec(text)?.[1];
  return start && count ? { start: Number(start), count: Number(count) } : undefined;
}

/** Process names by pid from `tasklist /FO CSV /NH`. */
export function parseTasklist(text: string): Map<number, string> {
  const names = new Map<number, string>();
  for (const line of text.split(/\r?\n/u)) {
    const match = /^"([^"]*)","(\d+)"/u.exec(line);
    if (match) names.set(Number(match[2]), match[1]!);
  }
  return names;
}

/** Diagnostic lines for a TCP table, its dynamic port range and process names. */
export function summarizeTcp(
  rows: readonly TcpRow[],
  dynamic?: { start: number; count: number },
  names: ReadonlyMap<number, string> = new Map(),
): string[] {
  const connections = rows.filter((row) => row.state !== 'LISTENING');
  const states = counted(connections.map((row) => row.state))
    .map(([state, count]) => `${state} ${count}`)
    .join(', ');
  const lines = [
    `- HS2-BHXWGP host TCP connections: ${connections.length}${states ? ` (${states})` : ''}`,
    `- dynamic TCP ports: ${dynamic ? `${dynamic.count} from ${dynamic.start}` : 'unknown'}`,
  ];
  if (dynamic) {
    const inRange = connections.filter((row) => {
      const local = Number(port(row.local));
      return local >= dynamic.start && local < dynamic.start + dynamic.count;
    }).length;
    lines.push(`- local ports in the dynamic range: ${inRange} of ${dynamic.count}`);
  }
  const waiting = counted(connections.filter((row) => row.state === 'TIME_WAIT').map((row) => port(row.remote)));
  if (waiting.length)
    lines.push(
      `- TIME_WAIT by remote port (top ${TOP}): ${waiting
        .slice(0, TOP)
        .map(([remote, count]) => `${remote} x${count}`)
        .join(', ')}`,
    );
  // TIME_WAIT rows belong to no process (pid 0); every other row is held open by its owner.
  const held = counted(connections.filter((row) => row.state !== 'TIME_WAIT').map((row) => row.pid));
  if (held.length)
    lines.push(
      `- open connections by owning process (top ${TOP}): ${held
        .slice(0, TOP)
        .map(([pid, count]) => {
          const closeWait = connections.filter((row) => row.pid === pid && row.state === 'CLOSE_WAIT').length;
          return `${names.get(pid) ?? 'pid'} ${pid} x${count}${closeWait ? ` (CLOSE_WAIT ${closeWait})` : ''}`;
        })
        .join(', ')}`,
    );
  return lines;
}

type Run = (command: string, args: string[]) => Promise<string>;

const READ_MS = 10_000;

const runBounded: Run = async (command, args) =>
  (
    await promisify(execFile)(command, args, {
      timeout: READ_MS,
      windowsHide: true,
      maxBuffer: 32 * 1024 * 1024,
    })
  ).stdout;

/** The host TCP summary on Windows; a read that fails or times out is named instead. */
export async function windowsTcpDiagnostics(run: Run = runBounded): Promise<string[]> {
  const read = (command: string, args: string[]) =>
    run(command, args).then(
      (text) => ({ text }),
      (error: unknown) => ({ error: `${command} failed: ${errorText(error)}` }),
    );
  const [netstat, dynamic, tasks] = await Promise.all([
    read('netstat', ['-ano', '-p', 'TCP']),
    read('netsh', ['int', 'ipv4', 'show', 'dynamicport', 'tcp']),
    read('tasklist', ['/FO', 'CSV', '/NH']),
  ]);
  if ('error' in netstat) return [`- HS2-BHXWGP host TCP connections: ${netstat.error}`];
  return summarizeTcp(
    parseNetstat(netstat.text),
    'text' in dynamic ? parseDynamicPorts(dynamic.text) : undefined,
    'text' in tasks ? parseTasklist(tasks.text) : undefined,
  );
}
