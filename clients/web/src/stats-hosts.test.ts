import { describe, expect, it } from 'vitest';

import { REMOTE_HOST_FALLBACK, statsHostKey, statsHostTargets } from './stats-hosts';

const BINDING = '01ARZ3NDEKTSV4RRFFQ69G5FAV';
const local = { id: 'launch-a1b2', apiPath: '/__hotsheet/project-api/launch-a1b2' };
const remoteId = `remote:${BINDING}:api-c3d4`;
const remote = {
  id: remoteId,
  apiPath: `/__hotsheet/project-api/${encodeURIComponent(remoteId)}`,
  remoteHost: 'Build Host',
};

describe('HS2-0TRWE1 statsHostTargets', () => {
  it('describes this server for all projects, a local scope, and a scope that is no longer open', () => {
    for (const scope of [undefined, local.id, 'closed-e5f6', `remote:${BINDING}:gone`])
      expect(statsHostTargets([local, remote], scope)).toEqual([{ kind: 'local' }]);
    expect(statsHostTargets([], undefined)).toEqual([{ kind: 'local' }]);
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
    expect(statsHostKey(target)).toBe(`remote:${remoteId}\n${remote.apiPath}`);
  });
});
