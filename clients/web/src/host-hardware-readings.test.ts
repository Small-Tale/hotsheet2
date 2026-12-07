import { describe, expect, it } from 'vitest';

import { parseHostHardwareFrame } from './host-hardware-feed';
import { hostHardwareRows } from './host-hardware-readings';
import { demoHardwareFrame } from './ux-demo/host-gauge-fixtures';

const now = Date.UTC(2026, 5, 1);

describe('host sidebar hardware', () => {
  it('uses the supplied totals, preserves real zero and keeps VPN traffic in its own row', () => {
    const frame = parseHostHardwareFrame(demoHardwareFrame(now));
    expect(hostHardwareRows({ frame }, now)).toMatchObject([
      {
        kind: 'disk',
        summary: [{ value: '2 MB/s' }, { value: '0 B/s' }],
        devices: [
          { name: 'External SSD', readings: [{}, {}], operations: [{ value: '42 ops/s' }, { value: '0 ops/s' }] },
        ],
      },
      {
        kind: 'network',
        summary: [{ value: '8 kB/s' }, { value: '2 kB/s' }],
        devices: [
          { name: 'Wi-Fi (en0)', counted: true },
          { name: 'utun1', readings: [{ value: '5 kB/s' }, {}], counted: false },
        ],
      },
      { kind: 'gpu', summary: [{ value: '0%' }], devices: [{ name: 'GPU 1', readings: [{ value: '0%' }] }] },
    ]);
  });

  it('leaves unavailable and stale readings empty and never invents a multi-GPU average', () => {
    const frame = demoHardwareFrame(now);
    frame.readings!.gpu.summary_percent = null;
    frame.readings!.gpu.devices.push({ id: 'second', name: 'GPU 2', percent: 60 });
    expect(hostHardwareRows({ frame }, now)[2]).toMatchObject({ status: 'ready', summary: [], devices: [{}, {}] });
    expect(hostHardwareRows({ frame }, now + 15_000).map(({ status }) => status)).toEqual([
      'unavailable',
      'unavailable',
      'unavailable',
    ]);
    expect(hostHardwareRows({ frame, error: 'offline' }, now).every(({ devices }) => !devices.length)).toBe(true);
    expect(hostHardwareRows({ frame: { ...frame, status: 'starting', readings: null } }, now)[0].status).toBe(
      'warming_up',
    );
    expect(hostHardwareRows({ frame: { ...frame, status: 'unsupported', readings: null } }, now)).toEqual([]);
  });

  it('rejects invalid numbers and omitted fields at the wire boundary', () => {
    const frame = demoHardwareFrame(now);
    expect(() => parseHostHardwareFrame({ ...frame, seq: -1 })).toThrow();
    frame.readings!.gpu.devices[0].percent = 101;
    expect(() => parseHostHardwareFrame(frame)).toThrow();
    frame.readings!.gpu.devices[0].percent = null;
    expect(parseHostHardwareFrame(frame)).toEqual(frame);
    frame.readings!.network.aggregate!.receive_bytes_per_second = Number.NaN;
    expect(() => parseHostHardwareFrame(frame)).toThrow();
  });

  it('HS2-R2DEM4 carries whether each interface counts toward the total and accepts servers without it', () => {
    const frame = demoHardwareFrame(now);
    const [physical, tunnel] = frame.readings!.network.interfaces;
    expect(hostHardwareRows({ frame: parseHostHardwareFrame(frame) }, now)[1].devices).toMatchObject([
      { name: physical.name, counted: true },
      { name: tunnel.name, counted: false },
    ]);
    delete physical.counted;
    delete tunnel.counted;
    const legacy = hostHardwareRows({ frame: parseHostHardwareFrame(frame) }, now)[1].devices;
    expect(legacy.every((device) => !('counted' in device))).toBe(true);
    expect(() =>
      parseHostHardwareFrame({
        ...frame,
        readings: {
          ...frame.readings!,
          network: {
            ...frame.readings!.network,
            interfaces: [{ ...physical, counted: 'yes' }],
          },
        },
      }),
    ).toThrow();
  });

  it('HS2-R5W6CP carries each interface type, accepts servers without it and rejects unknown types', () => {
    const frame = demoHardwareFrame(now);
    expect(hostHardwareRows({ frame: parseHostHardwareFrame(frame) }, now)[1].devices).toMatchObject([
      { name: 'Wi-Fi (en0)', kind: 'wifi' },
      { name: 'utun1', kind: 'vpn' },
    ]);
    const [physical] = frame.readings!.network.interfaces;
    const withInterface = (item: unknown) => ({
      ...frame,
      readings: { ...frame.readings!, network: { ...frame.readings!.network, interfaces: [item] } },
    });
    for (const kind of ['ethernet', 'wifi', 'cellular', 'vpn', 'virtual', 'other'])
      expect(() => parseHostHardwareFrame(withInterface({ ...physical, kind }))).not.toThrow();
    const legacy = { ...physical };
    delete legacy.kind;
    expect(
      hostHardwareRows({ frame: parseHostHardwareFrame(withInterface(legacy)) }, now)[1].devices[0],
    ).not.toHaveProperty('kind');
    expect(() => parseHostHardwareFrame(withInterface({ ...physical, kind: 'satellite' }))).toThrow();
  });
});
