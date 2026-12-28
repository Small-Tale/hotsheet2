import { expect, test } from 'vitest';

import {
  parseDynamicPorts,
  parseNetstat,
  parseTasklist,
  summarizeTcp,
  windowsTcpDiagnostics,
} from '../tests/tcp-port-diagnostics';

// HS2-BHXWGP: synthetic Windows command output in the shapes netstat, netsh and tasklist print.
const NETSTAT = [
  '',
  'Active Connections',
  '',
  '  Proto  Local Address          Foreign Address        State           PID',
  '  TCP    127.0.0.1:4175         0.0.0.0:0              LISTENING       812',
  '  TCP    127.0.0.1:49200        127.0.0.1:4175         TIME_WAIT       0',
  '  TCP    127.0.0.1:49201        127.0.0.1:4175         TIME_WAIT       0',
  '  TCP    127.0.0.1:49202        127.0.0.1:51000        TIME_WAIT       0',
  '  TCP    127.0.0.1:49203        127.0.0.1:4175         ESTABLISHED     900',
  '  TCP    127.0.0.1:49204        127.0.0.1:51000        CLOSE_WAIT      900',
  '  TCP    127.0.0.1:4175         127.0.0.1:49203        ESTABLISHED     812',
  '  TCP    [::1]:49205            [::1]:4175             ESTABLISHED     900',
  '  TCP    10.0.0.4:1024          10.0.0.9:443           ESTABLISHED     77',
  '  UDP    0.0.0.0:5353           *:*                                    1200',
].join('\r\n');

const NETSH =
  '\r\nProtocol tcp Dynamic Port Range\r\n---------------------------------\r\nStart Port      : 49152\r\nNumber of Ports : 16384\r\n';

const TASKLIST = '"chrome.exe","900","Console","1","120,000 K"\r\n"node.exe","812","Console","1","90,000 K"\r\n';

test('HS2-BHXWGP parses TCP rows, the dynamic port range and process names', () => {
  const rows = parseNetstat(NETSTAT);
  expect(rows).toHaveLength(9);
  expect(rows[0]).toEqual({ local: '127.0.0.1:4175', remote: '0.0.0.0:0', state: 'LISTENING', pid: 812 });
  expect(rows[7]).toEqual({ local: '[::1]:49205', remote: '[::1]:4175', state: 'ESTABLISHED', pid: 900 });
  expect(parseDynamicPorts(NETSH)).toEqual({ start: 49152, count: 16384 });
  expect(parseDynamicPorts('no range')).toBeUndefined();
  expect(parseTasklist(TASKLIST)).toEqual(
    new Map([
      [900, 'chrome.exe'],
      [812, 'node.exe'],
    ]),
  );
});

test('HS2-BHXWGP names the churning remote port and the processes holding sockets open', () => {
  const lines = summarizeTcp(parseNetstat(NETSTAT), parseDynamicPorts(NETSH), parseTasklist(TASKLIST));
  expect(lines).toEqual([
    '- HS2-BHXWGP host TCP connections: 8 (ESTABLISHED 4, TIME_WAIT 3, CLOSE_WAIT 1)',
    '- dynamic TCP ports: 16384 from 49152',
    '- local ports in the dynamic range: 6 of 16384',
    '- TIME_WAIT by remote port (top 5): 4175 x2, 51000 x1',
    '- open connections by owning process (top 5): chrome.exe 900 x3 (CLOSE_WAIT 1), pid 77 x1, node.exe 812 x1',
  ]);
});

test('HS2-BHXWGP reports an empty table and an unknown range plainly', () => {
  expect(summarizeTcp([])).toEqual(['- HS2-BHXWGP host TCP connections: 0', '- dynamic TCP ports: unknown']);
});

test('HS2-BHXWGP runs the three bounded reads and names a failed one', async () => {
  const calls: string[] = [];
  const lines = await windowsTcpDiagnostics(async (command, args) => {
    calls.push([command, ...args].join(' '));
    if (command === 'netsh') throw new Error('access denied');
    return command === 'netstat' ? NETSTAT : TASKLIST;
  });
  expect(calls.sort()).toEqual(['netsh int ipv4 show dynamicport tcp', 'netstat -ano -p TCP', 'tasklist /FO CSV /NH']);
  expect(lines[1]).toBe('- dynamic TCP ports: unknown');
  expect(lines.at(-1)).toContain('chrome.exe 900 x3');
  expect(
    await windowsTcpDiagnostics(async () => {
      throw new Error('timed out');
    }),
  ).toEqual(['- HS2-BHXWGP host TCP connections: netstat failed: timed out']);
});
