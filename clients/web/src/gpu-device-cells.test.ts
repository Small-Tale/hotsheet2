import { describe, expect, it } from 'vitest';

import { gpuDeviceGrid } from './gpu-device-cells';
import type { HostGpuVram } from './host-hardware-feed';
import type { HostHardwareRow } from './host-hardware-readings';

const GIB = 1024 ** 3;
const dedicated = (used: number, total: number): HostGpuVram => ({
  state: 'dedicated',
  used_bytes: used * GIB,
  total_bytes: total * GIB,
});
const SHARED: HostGpuVram = { state: 'shared', used_bytes: null, total_bytes: null };
const UNSUPPORTED: HostGpuVram = { state: 'unsupported', used_bytes: null, total_bytes: null };

function row(devices: { name: string; percent?: number; vram?: HostGpuVram }[]): HostHardwareRow {
  return {
    kind: 'gpu',
    name: 'GPU',
    status: 'ready',
    summary: [],
    devices: devices.map(({ name, percent, vram }, index) => ({
      id: `gpu-${index}`,
      name,
      readings: percent === undefined ? [] : [{ label: 'Activity', value: `${percent}%`, raw: percent }],
      ...(vram ? { vram } : {}),
    })),
  };
}

describe('HS2-5KN88Q GPU device cells', () => {
  it('names identical models once and numbers the devices', () => {
    const grid = gpuDeviceGrid(
      row([
        { name: 'NVIDIA GeForce RTX 4090', percent: 87, vram: dedicated(19, 24) },
        { name: 'NVIDIA GeForce RTX 4090 ', percent: 31, vram: dedicated(6.2, 24) },
      ]),
    );
    expect(grid.caption).toBe('2 × NVIDIA GeForce RTX 4090');
    expect(grid.cells).toMatchObject([
      { id: 'gpu-0', label: 'GPU 1', name: 'NVIDIA GeForce RTX 4090', percent: 87 },
      { id: 'gpu-1', label: 'GPU 2', percent: 31 },
    ]);
    expect(grid.cells.map((cell) => cell.vram)).toEqual([
      {
        kind: 'dedicated',
        used: 19 * GIB,
        total: 24 * GIB,
        text: '19 GB / 24 GB',
        valueText: '19 GB of 24 GB VRAM used',
      },
      {
        kind: 'dedicated',
        used: 6.2 * GIB,
        total: 24 * GIB,
        text: '6.2 GB / 24 GB',
        valueText: '6.2 GB of 24 GB VRAM used',
      },
    ]);
  });

  it('keeps distinct model names and says shared or not reported instead of drawing an empty bar', () => {
    const grid = gpuDeviceGrid(
      row([
        { name: 'Intel UHD Graphics 630', percent: 12, vram: SHARED },
        { name: 'AMD Radeon Pro 5500M', percent: 58, vram: dedicated(2.9, 8) },
        { name: 'GPU 3', vram: UNSUPPORTED },
        { name: 'GPU 4' },
      ]),
    );
    expect(grid.caption).toBeUndefined();
    expect(grid.cells.map((cell) => [cell.label, cell.percent, cell.vram?.kind, cell.vram?.text])).toEqual([
      ['Intel UHD Graphics 630', 12, 'shared', 'VRAM: Shared'],
      ['AMD Radeon Pro 5500M', 58, 'dedicated', '2.9 GB / 8 GB'],
      ['GPU 3', undefined, 'unreported', 'VRAM: N/A'],
      // An older server sends no memory reading at all.
      ['GPU 4', undefined, 'unreported', 'VRAM: N/A'],
    ]);
    expect(grid.cells[0]?.vram).toMatchObject({ title: 'Shares system memory; no dedicated VRAM' });
  });

  it('draws dials only when no device has dedicated VRAM', () => {
    for (const vram of [SHARED, UNSUPPORTED, undefined]) {
      const grid = gpuDeviceGrid(
        row([
          { name: 'Apple M5 Pro', percent: 9, vram },
          { name: 'eGPU', percent: 1, vram },
        ]),
      );
      expect(grid.cells.every((cell) => cell.vram === undefined)).toBe(true);
    }
    // Four identical devices without memory readings still share one caption.
    const four = gpuDeviceGrid(row(Array.from({ length: 4 }, () => ({ name: 'Synthetic W6800X', percent: 5 }))));
    expect(four.caption).toBe('4 × Synthetic W6800X');
    expect(four.cells.map((cell) => cell.label)).toEqual(['GPU 1', 'GPU 2', 'GPU 3', 'GPU 4']);
  });
});
