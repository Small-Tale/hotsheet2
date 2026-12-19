import type { HostHardwareRow } from './host-hardware-readings';
import { formatBytes } from './stats-this-mac';

/** One device cell's VRAM line (HS2-5KN88Q). */
export type GpuCellVram =
  | { kind: 'dedicated'; used: number; total: number; text: string; valueText: string }
  | { kind: 'shared' | 'unreported'; text: string; title: string };

export interface GpuDeviceCell {
  id: string;
  /** The visible label: the model, or `GPU n` when every device is the same model. */
  label: string;
  /** The full model name, for the tooltip and accessible names. */
  name: string;
  percent: number | undefined;
  /** Absent when no device on the host has dedicated VRAM: the grid then shows dials only. */
  vram?: GpuCellVram;
}

export interface GpuDeviceGrid {
  /** `2 × NVIDIA GeForce RTX 4090` when every device is the same model, named once under the title. */
  caption?: string;
  cells: GpuDeviceCell[];
}

function cellVram(vram: HostHardwareRow['devices'][number]['vram']): GpuCellVram {
  if (vram?.state === 'dedicated') {
    const used = formatBytes(vram.used_bytes),
      total = formatBytes(vram.total_bytes);
    return {
      kind: 'dedicated',
      used: vram.used_bytes,
      total: vram.total_bytes,
      text: `${used} / ${total}`,
      valueText: `${used} of ${total} VRAM used`,
    };
  }
  if (vram?.state === 'shared')
    return { kind: 'shared', text: 'VRAM: Shared', title: 'Shares system memory; no dedicated VRAM' };
  return { kind: 'unreported', text: 'VRAM: N/A', title: 'VRAM not reported' };
}

/**
 * The multi-GPU card's cells (HS2-5KN88Q, maintainer's choice "Cells: dial over a horizontal VRAM bar, two per
 * row"). Identical models are named once in a caption and the devices numbered `GPU 1`…`GPU n`. A VRAM line shows
 * under every cell only when some device has dedicated VRAM; a shared or unreported device then says so in words
 * rather than drawing an empty bar that would read as 0%.
 */
export function gpuDeviceGrid(row: HostHardwareRow): GpuDeviceGrid {
  const names = row.devices.map((device) => device.name.trim());
  const same = names.length > 1 && names.every((name) => name === names[0]);
  const anyDedicated = row.devices.some((device) => device.vram?.state === 'dedicated');
  return {
    ...(same ? { caption: `${names.length} × ${names[0]}` } : {}),
    cells: row.devices.map((device, index) => ({
      id: device.id,
      label: same ? `GPU ${index + 1}` : device.name.trim(),
      name: device.name.trim(),
      percent: device.readings.find((reading) => reading.label === 'Activity')?.raw,
      ...(anyDedicated ? { vram: cellVram(device.vram) } : {}),
    })),
  };
}
