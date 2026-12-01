import { describe, expect, it, vi } from 'vitest';

import { createHostCpuFeed, type HostCpuFrame } from './host-cpu-feed';
import { createSidebarHostCpu } from './sidebar-host-cpu';

describe('sidebar CPU subscription (HS2-EQFKM2)', () => {
  it('uses one held request and aborts it on host switch or hide without carrying its cursor', async () => {
    type Poll = (after: number | undefined, signal: AbortSignal) => Promise<HostCpuFrame>;
    const local = vi
      .fn<Poll>(() => new Promise(() => {}))
      .mockResolvedValueOnce({
        seq: 12,
        status: 'live',
        sampled_at: '2026-12-01T00:00:00Z',
        busy_percent: 8,
        core_percent: [8],
        interval_ms: 2000,
      });
    const remote = vi.fn<Poll>(() => new Promise(() => {}));
    const cpu = createSidebarHostCpu(
      (path) => createHostCpuFeed(() => ({ hostCpu: path === 'local' ? local : remote })),
      () => Promise.resolve(),
    );
    expect(local).not.toHaveBeenCalled();
    cpu.select('local');
    cpu.select('local');
    await Promise.resolve();
    expect(local).toHaveBeenCalledTimes(1);
    await Promise.resolve();
    expect(local.mock.calls.map(([cursor]) => cursor)).toEqual([undefined, 12]);
    expect(cpu.reading('local')?.frame?.busy_percent).toBe(8);
    expect(cpu.reading('remote')).toBeUndefined();
    cpu.select('remote');
    expect(local.mock.calls[1][1].aborted).toBe(true);
    expect(cpu.reading('local')).toBeUndefined();
    await Promise.resolve();
    expect(remote.mock.calls[0][0]).toBeUndefined();
    cpu.dispose();
    expect(remote.mock.calls[0][1].aborted).toBe(true);
    expect(cpu.reading('remote')).toBeUndefined();
    await Promise.resolve();
    expect(remote).toHaveBeenCalledTimes(1);
  });

  it('starts only the still-selected host after paint, including when returning to the same route', async () => {
    const pendingPaints: Array<() => void> = [];
    const hostCpu = vi.fn<() => Promise<HostCpuFrame>>(() => new Promise(() => {}));
    const cpu = createSidebarHostCpu(
      () => createHostCpuFeed(() => ({ hostCpu })),
      () =>
        new Promise<void>((resolve) => {
          pendingPaints.push(resolve);
        }),
    );

    cpu.select('local');
    cpu.select('remote');
    cpu.select('local');
    expect(hostCpu).not.toHaveBeenCalled();
    pendingPaints[0]();
    pendingPaints[1]();
    await Promise.resolve();
    expect(hostCpu).not.toHaveBeenCalled();
    pendingPaints[2]();
    await Promise.resolve();
    expect(hostCpu).toHaveBeenCalledTimes(1);

    cpu.select('remote');
    cpu.dispose();
    pendingPaints[3]();
    await Promise.resolve();
    expect(hostCpu).toHaveBeenCalledTimes(1);
  });
});
