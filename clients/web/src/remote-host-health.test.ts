import { effect } from 'kerfjs';
import { describe, expect, it, vi } from 'vitest';

import { createHostHealthResource, type HostHealthChannel } from './host-health-resource';
import type { RealtimeSubscriber } from './realtime-channel';
import { HOST_HEALTH_SNAPSHOT_TOPIC } from './realtime-protocol';
import { createRemoteHostHealth, createRemoteProviderUsage, projectHostHealth } from './remote-host-health';
import { remoteProjectId } from './remote-projects/identity';
import { hostHealthFixture } from './ux-demo/host-health-fixtures';
import { demoHostHealth } from './ux-demo/live-section-fixtures';

const REMOTE = remoteProjectId('01M7S5JGSGWFWB3A2WHJ0P2NTC', 'far-ab12cd');
const OTHER = remoteProjectId('01M7S5JH74D4GDMHHFPTRD300Q', 'far-ab12cd');

const transport = (scenario: Parameters<typeof demoHostHealth>[0]) => ({
  hostHealth: () => Promise.resolve(demoHostHealth(scenario)),
});

function hostChannel() {
  const stop = vi.fn();
  let subscriber: RealtimeSubscriber | undefined;
  const channel = {
    status: 'open',
    topicAvailable: () => true,
    subscribe: vi.fn((topic: string, next: RealtimeSubscriber) => {
      expect(topic).toBe(HOST_HEALTH_SNAPSHOT_TOPIC);
      subscriber = next;
      return stop;
    }),
  } satisfies HostHealthChannel;
  return {
    channel,
    stop,
    publish: (data: ReturnType<typeof demoHostHealth>) =>
      subscriber?.onLatest?.({ topic: HOST_HEALTH_SNAPSHOT_TOPIC, version: 1, data }),
  };
}

describe('remote project host health (HS2-K4DY5G)', () => {
  it('shows a remote project its own server snapshot and a local project the local one', async () => {
    const local = createHostHealthResource(() => transport('disk-critical'));
    const remote = createRemoteHostHealth();
    await local.refresh();
    await remote.resourceFor(REMOTE, () => transport('battery')).refresh();
    const health = projectHostHealth({ value: local.state.value.snapshot }, remote);
    expect(health.forProject('demo-ab12')).toEqual(demoHostHealth('disk-critical'));
    expect(health.forProject(REMOTE)).toEqual(demoHostHealth('battery'));
  });

  it('never falls back to the local snapshot while a remote project has not reported', async () => {
    const local = createHostHealthResource(() => transport('disk-critical'));
    await local.refresh();
    const health = projectHostHealth({ value: local.state.value.snapshot }, createRemoteHostHealth());
    expect(health.forProject(REMOTE)).toBeUndefined();
  });

  it('keeps two remote projects on different servers apart', async () => {
    const remote = createRemoteHostHealth();
    await remote.resourceFor(REMOTE, () => transport('disk-critical')).refresh();
    await remote.resourceFor(OTHER, () => transport('battery')).refresh();
    expect(remote.snapshot(REMOTE)).toEqual(demoHostHealth('disk-critical'));
    expect(remote.snapshot(OTHER)).toEqual(demoHostHealth('battery'));
  });

  it('reuses one resource per project and reads only through the project transport', async () => {
    const remote = createRemoteHostHealth();
    let reads = 0;
    const counting = () => ({
      hostHealth: () => {
        reads += 1;
        return Promise.resolve(demoHostHealth('normal'));
      },
    });
    const first = remote.resourceFor(REMOTE, counting);
    expect(remote.resourceFor(REMOTE, () => transport('battery'))).toBe(first);
    await first.refresh();
    expect(reads).toBe(1);
    expect(remote.snapshot(REMOTE)).toEqual(demoHostHealth('normal'));
  });

  it('follows only the visible remote sidebar and resumes legacy reads when it stops (HS2-5K3XFW)', async () => {
    const remote = createRemoteHostHealth();
    const first = hostChannel();
    const second = hostChannel();
    const hostHealth = vi.fn(transport('normal').hostHealth);
    const remoteSelection = { projectId: REMOTE, transport: () => ({ hostHealth }), channel: first.channel };
    const resource = remote.resourceFor(REMOTE, remoteSelection.transport);
    const invalidation = (cursor: number) => [
      { kind: 'host_health' as const, id: 'health', slug: '', store: '', cursor },
    ];

    remote.selectSidebar(remoteSelection);
    await resource.applyEvents(invalidation(1));
    const pushed = hostHealthFixture('disks');
    first.publish(pushed);
    remote.selectSidebar(remoteSelection);
    await resource.applyEvents(invalidation(2));
    expect(remote.snapshot(REMOTE)).toEqual(pushed);
    expect(hostHealth).toHaveBeenCalledTimes(1);
    expect(first.channel.subscribe).toHaveBeenCalledOnce();

    remote.selectSidebar({ projectId: OTHER, transport: () => transport('battery'), channel: second.channel });
    expect(first.stop).toHaveBeenCalledOnce();
    first.publish({ ...pushed, level: 'critical' });
    const other = { ...pushed, host: { ...pushed.host, name: 'Peer host' } };
    second.publish(other);
    expect(remote.snapshot(REMOTE)).toEqual(pushed);
    expect(remote.snapshot(OTHER)).toEqual(other);
    await resource.applyEvents(invalidation(3));
    expect(hostHealth).toHaveBeenCalledTimes(2);

    remote.drop(OTHER);
    expect(second.stop).toHaveBeenCalledOnce();
    expect(remote.snapshot(OTHER)).toBeUndefined();
    remote.selectSidebar(remoteSelection);
    remote.selectSidebar();
    remote.reset();
    expect(first.stop).toHaveBeenCalledTimes(2);
  });

  it('forgets a closed project and refills after a drop and after a reset', async () => {
    const remote = createRemoteHostHealth();
    await remote.resourceFor(REMOTE, () => transport('battery')).refresh();
    remote.drop(REMOTE);
    expect(remote.snapshot(REMOTE)).toBeUndefined();
    expect(() => {
      remote.drop(REMOTE);
    }).not.toThrow();
    await remote.resourceFor(REMOTE, () => transport('disk-warning')).refresh();
    expect(remote.snapshot(REMOTE)).toEqual(demoHostHealth('disk-warning'));
    remote.reset();
    expect(remote.snapshot(REMOTE)).toBeUndefined();
    expect(() => {
      remote.reset();
    }).not.toThrow();
  });

  it('stops a dropped project resource so a late read cannot repopulate it', async () => {
    const remote = createRemoteHostHealth();
    let release: (() => void) | undefined;
    const resource = remote.resourceFor(REMOTE, () => ({
      hostHealth: () =>
        new Promise((resolve) => {
          release = () => {
            resolve(demoHostHealth('battery'));
          };
        }),
    }));
    const reading = resource.refresh();
    remote.drop(REMOTE);
    release?.();
    await reading;
    expect(remote.snapshot(REMOTE)).toBeUndefined();
  });

  it('re-renders a reader that looked before the stream created the resource', async () => {
    const remote = createRemoteHostHealth();
    const seen: Array<'normal' | 'warning' | 'critical' | undefined> = [];
    const stop = effect(() => {
      seen.push(remote.snapshot(REMOTE)?.level);
    });
    await remote.resourceFor(REMOTE, () => transport('battery')).refresh();
    stop();
    expect(seen.at(0)).toBeUndefined();
    expect(seen.at(-1)).toBe('warning');
  });
});

describe('remote provider usage (HS2-DWH09K)', () => {
  it('keeps each remote project its own server allowances and forgets a closed one', async () => {
    const usage = createRemoteProviderUsage();
    const hostProviderUsage = vi.fn(() => Promise.resolve({ host_id: 'remote', as_of_ms: 3, accounts: [] }));
    const resource = usage.resourceFor(REMOTE, () => ({ hostProviderUsage }));
    expect(usage.resourceFor(REMOTE, () => ({ hostProviderUsage }))).toBe(resource);
    expect(usage.snapshot(REMOTE)).toBeUndefined();
    await resource.resync();
    expect(usage.snapshot(REMOTE)?.host_id).toBe('remote');
    expect(usage.reading(OTHER)).toBeUndefined();
    usage.drop(REMOTE);
    expect(usage.snapshot(REMOTE)).toBeUndefined();
    usage.resourceFor(OTHER, () => ({ hostProviderUsage }));
    usage.reset();
    expect(usage.reading(OTHER)).toBeUndefined();
  });
});
