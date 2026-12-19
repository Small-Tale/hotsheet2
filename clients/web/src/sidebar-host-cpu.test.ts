import { describe, expect, it, vi } from 'vitest';

import { createHostCpuFeed, type HostCpuFrame } from './host-cpu-feed';
import { createSidebarHostCpu, sidebarCpuHostKey } from './sidebar-host-cpu';
import { defined } from './test-defined';

describe('HS2-A7E4H1 per-host core layout memory', () => {
  const frame = (cores: number[], status: HostCpuFrame['status'] = 'live'): HostCpuFrame => ({
    seq: 1,
    status,
    sampled_at: '2026-12-01T00:00:00Z',
    busy_percent: 8,
    core_percent: cores,
    core_kind: cores.map((_, index) => (index === 0 ? 'performance' : 'efficiency')),
    interval_ms: 2000,
  });

  it('keys local projects together and each remote machine by its reviewed binding', () => {
    expect(sidebarCpuHostKey('demo-checkout')).toBe('local');
    expect(sidebarCpuHostKey('remote:01M7S5JGSGWFWB3A2WHJ0P2NTC:a')).toBe('remote:01M7S5JGSGWFWB3A2WHJ0P2NTC');
    expect(sidebarCpuHostKey('remote:01M7S5JGSGWFWB3A2WHJ0P2NTC:b')).toBe('remote:01M7S5JGSGWFWB3A2WHJ0P2NTC');
    expect(sidebarCpuHostKey(encodeURIComponent('remote:01M7S5JH74D4GDMHHFPTRD300Q:c'))).toBe(
      encodeURIComponent('remote:01M7S5JH74D4GDMHHFPTRD300Q:c'),
    );
  });

  it('remembers the layout a host showed when the sidebar leaves it, without a request', async () => {
    type Poll = (after: number | undefined, signal: AbortSignal) => Promise<HostCpuFrame>;
    const answers: Record<string, HostCpuFrame> = {
      '/a': frame([1, 2, 3]),
      '/b': frame([4, 5], 'starting'),
      '/r': frame([6, 7, 8, 9]),
    };
    const polls: Record<string, ReturnType<typeof vi.fn<Poll>>> = {};
    const cpu = createSidebarHostCpu(
      (path) => {
        polls[path] = vi.fn<Poll>(() => new Promise(() => {})).mockResolvedValueOnce(defined(answers[path]));
        return createHostCpuFeed(() => ({ hostCpu: defined(polls[path]) }));
      },
      () => Promise.resolve(),
    );
    expect(cpu.coreLayout('local')).toBeUndefined();
    cpu.select('/a', 'local');
    await Promise.resolve();
    await Promise.resolve();
    expect(cpu.reading('/a')?.frame?.core_percent).toEqual([1, 2, 3]);
    // Still on the host: nothing is remembered yet.
    expect(cpu.coreLayout('local')).toBeUndefined();
    // Another local project: the first one's layout is the local host's.
    cpu.select('/b', 'local');
    expect(cpu.coreLayout('local')).toEqual({ count: 3, kinds: ['performance', 'efficiency', 'efficiency'] });
    await Promise.resolve();
    await Promise.resolve();
    // A remote machine has its own entry; leaving a starting feed still records the cores it named.
    cpu.select('/r', 'remote:one');
    expect(cpu.coreLayout('local')).toEqual({ count: 2, kinds: ['performance', 'efficiency'] });
    expect(cpu.coreLayout('remote:one')).toBeUndefined();
    await Promise.resolve();
    await Promise.resolve();
    // Hiding the sidebar records too, and each feed answered exactly once.
    cpu.select(undefined);
    expect(cpu.coreLayout('remote:one')?.count).toBe(4);
    expect(Object.values(polls).map((poll) => poll.mock.calls[0]?.[0])).toEqual([undefined, undefined, undefined]);
    cpu.dispose();
  });
});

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
    expect(defined(local.mock.calls[1])[1].aborted).toBe(true);
    expect(cpu.reading('local')).toBeUndefined();
    await Promise.resolve();
    expect(defined(remote.mock.calls[0])[0]).toBeUndefined();
    cpu.dispose();
    expect(defined(remote.mock.calls[0])[1].aborted).toBe(true);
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
    defined(pendingPaints[0])();
    defined(pendingPaints[1])();
    await Promise.resolve();
    expect(hostCpu).not.toHaveBeenCalled();
    defined(pendingPaints[2])();
    await Promise.resolve();
    expect(hostCpu).toHaveBeenCalledTimes(1);

    cpu.select('remote');
    cpu.dispose();
    defined(pendingPaints[3])();
    await Promise.resolve();
    expect(hostCpu).toHaveBeenCalledTimes(1);
  });
});
