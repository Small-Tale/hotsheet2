import { describe, expect, it } from 'vitest';

import { REMOTE_HOST_FALLBACK, statsHostKey, statsHostTargets } from './stats-hosts';
import { defined } from './test-defined';

const BINDING = '01ARZ3NDEKTSV4RRFFQ69G5FAV';
const local = { id: 'launch-a1b2', apiPath: '/__hotsheet/project-api/launch-a1b2' };
const remoteId = `remote:${BINDING}:api-c3d4`;
const remote = {
  id: remoteId,
  apiPath: `/__hotsheet/project-api/${encodeURIComponent(remoteId)}`,
  remoteHost: 'Build Host',
};

describe('HS2-0TRWE1 statsHostTargets', () => {
  it('describes this server for a local scope and a scope that is no longer open', () => {
    for (const scope of [local.id, 'closed-e5f6', `remote:${BINDING}:gone`])
      expect(statsHostTargets([local, remote], scope)).toEqual([{ kind: 'local' }]);
    expect(statsHostTargets([], undefined)).toEqual([{ kind: 'local' }]);
    expect(statsHostTargets([local], undefined)).toEqual([{ kind: 'local' }]);
  });

  it("describes a remote tab's own server through that tab's path and host label", () => {
    expect(statsHostTargets([local, remote], remoteId)).toEqual([
      { kind: 'remote', projectId: remoteId, apiPath: remote.apiPath, bindingId: BINDING, name: 'Build Host' },
    ]);
    // Before the remote names its host, the section uses the fallback Systems uses.
    for (const remoteHost of [undefined, '  '])
      expect(statsHostTargets([{ ...remote, remoteHost }], remoteId)[0]).toMatchObject({
        name: REMOTE_HOST_FALLBACK,
      });
  });

  it('keys a follow by machine and path, so the same remote keeps one follow', () => {
    const [target] = statsHostTargets([remote], remoteId);
    expect(statsHostKey({ kind: 'local' })).toBe('local');
    expect(statsHostKey(defined(target))).toBe(`remote:${remoteId}\n${remote.apiPath}`);
  });
});

describe('HS2-2396Q3 statsHostTargets for all projects', () => {
  const LAB = '01ARZ3NDEKTSV4RRFFQ69G5FB0';
  const tab = (binding: string, checkout: string, remoteHost?: string) => {
    const id = `remote:${binding}:${checkout}`;
    return { id, apiPath: `/__hotsheet/project-api/${encodeURIComponent(id)}`, ...(remoteHost ? { remoteHost } : {}) };
  };
  const names = (targets: ReturnType<typeof statsHostTargets>) =>
    targets.map((target) => (target.kind === 'local' ? 'local' : `${target.name}@${target.projectId}`));

  it('puts this server first, then one section per remote server ordered by host name', () => {
    const build = tab(BINDING, 'api-c3d4', 'Build Host'),
      build2 = tab(BINDING, 'web-e5f6', 'Build Host'),
      lab = tab(LAB, 'ops-a1a1', 'Analysis Lab');
    expect(names(statsHostTargets([build, local, lab, build2], undefined))).toEqual([
      'local',
      `Analysis Lab@${lab.id}`,
      // Two tabs on one server are one section, read through the first open tab.
      `Build Host@${build.id}`,
    ]);
    // Without a local tab, this server still leads.
    expect(names(statsHostTargets([build2, build], undefined))).toEqual(['local', `Build Host@${build2.id}`]);
  });

  it("adds a server's section when its first tab opens and removes it when its last tab closes", () => {
    const build = tab(BINDING, 'api-c3d4', 'Build Host'),
      build2 = tab(BINDING, 'web-e5f6', 'Build Host');
    expect(statsHostTargets([local], undefined)).toHaveLength(1);
    expect(statsHostTargets([local, build, build2], undefined)).toHaveLength(2);
    // Closing one of two tabs keeps the section, read through the remaining tab.
    expect(names(statsHostTargets([local, build2], undefined))).toEqual(['local', `Build Host@${build2.id}`]);
    expect(statsHostTargets([local], undefined)).toEqual([{ kind: 'local' }]);
  });

  it('orders servers with the same or no name by binding, under the fallback name', () => {
    const first = tab(BINDING, 'a'),
      second = tab(LAB, 'b');
    expect(names(statsHostTargets([second, first], undefined))).toEqual([
      'local',
      `${REMOTE_HOST_FALLBACK}@${first.id}`,
      `${REMOTE_HOST_FALLBACK}@${second.id}`,
    ]);
  });
});
