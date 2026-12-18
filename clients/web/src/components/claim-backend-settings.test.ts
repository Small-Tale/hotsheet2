import { describe, expect, it } from 'vitest';

import { emptyClaimBackendDraft } from '../claim-backends-model';
import type { ClaimBackendList } from '../claim-backends-response-schema';
import { ClaimBackendDialog } from './claim-backend-dialog';
import { ClaimBackendSettings } from './claim-backend-settings';

const LIST: ClaimBackendList = {
  scopes: [
    {
      scope: 'machine',
      configurations: [
        {
          scope: 'machine',
          id: 'box',
          kind: 'local',
          settings: {},
          credential: null,
          offline: 'fail_closed',
          bindings: [],
        },
      ],
      namespaces: [{ namespace: 'shared', configuration: 'box' }],
      sources: [],
    },
    {
      scope: 'project',
      configurations: [
        {
          scope: 'project',
          id: 'team',
          kind: 'git_ref',
          settings: { remote: 'origin' },
          credential: 'resource-claims.team',
          offline: 'fail_closed',
          bindings: ['source store:abc'],
        },
      ],
      namespaces: [],
      sources: [{ source: 'store:abc', configuration: 'team' }],
    },
  ],
  sources_available: [{ source: 'store:abc', provider: 'git', connection_id: 'c1', shared: true }],
};

describe('ClaimBackendSettings (HS2-VXGJTD)', () => {
  it('lists each scope’s backends with their menus and every binding with Unbind', () => {
    const markup = String(ClaimBackendSettings({ list: LIST }));
    expect(markup).toContain('This Project');
    expect(markup).toContain('This Machine');
    expect(markup).toContain('data-claim-backends="project"');
    expect(markup).toContain('data-claim-backend-row="team"');
    expect(markup).toContain('Git Ref · remote origin · key in resource-claims.team · bound to source store:abc');
    // A keyed backend offers key actions; an unkeyed one does not.
    const team = markup.slice(markup.indexOf('data-claim-backend-row="team"'));
    expect(team).toContain('generate-claim-backend-key');
    expect(team).toContain('import-claim-backend-key');
    const box = markup.slice(markup.indexOf('data-claim-backend-row="box"'), markup.indexOf('Claim Bindings'));
    expect(box).not.toContain('generate-claim-backend-key');
    expect(box).toContain('remove-claim-backend');
    expect(markup).toContain('Namespace shared');
    expect(markup).toContain('Source store:abc');
    expect(markup).toContain('unbind-claim-namespace');
    expect(markup).toContain('unbind-claim-source');
    expect(markup).toContain('bind-claim-namespace');
    expect(markup).toContain('bind-claim-source');
  });

  it('distinguishes loading, empty, read and write failures, test answers and next steps', () => {
    expect(String(ClaimBackendSettings({}))).toContain('Loading Claim Backends…');
    const empty = String(
      ClaimBackendSettings({
        list: {
          scopes: [
            { scope: 'machine', configurations: [], namespaces: [], sources: [] },
            { scope: 'project', configurations: [], namespaces: [], sources: [] },
          ],
        },
      }),
    );
    expect(empty).toContain('No backends in this project.');
    expect(empty).toContain('Nothing is bound.');
    const readFailed = String(ClaimBackendSettings({ error: 'offline', failed: 'read' }));
    expect(readFailed).toContain('Claim backends could not be loaded');
    expect(readFailed).toContain('retry-claim-backends');
    expect(readFailed).not.toContain('Loading Claim Backends');
    expect(String(ClaimBackendSettings({ list: LIST, error: 'in_use', failed: 'write' }))).toContain(
      'The change was not made',
    );
    const tested = String(
      ClaimBackendSettings({
        list: LIST,
        tests: { team: { configuration: 'team', kind: 'git_ref', ok: false, reachable: true, key_present: false } },
        nextSteps: ['import the key'],
      }),
    );
    expect(tested).toContain('Not Ready');
    expect(tested).toContain('No key on this machine.');
    expect(tested).toContain('Finish on the Server’s Machine');
  });

  it('renders each dialog’s fields and never a stored key', () => {
    const base = { projectId: 'p1', session: 1, draft: emptyClaimBackendDraft() };
    const add = String(
      ClaimBackendDialog({ state: { ...base, kind: 'add', draft: { ...base.draft, kind: 'git-ref' } }, list: LIST }),
    );
    expect(add).toContain('name="claim-backend-id"');
    expect(add).toContain('name="claim-backend-setting-remote"');
    expect(add).toContain('name="claim-backend-offline"');
    const upstash = String(
      ClaimBackendDialog({
        state: { ...base, kind: 'add', draft: { ...base.draft, kind: 'upstash-redis' } },
        list: LIST,
      }),
    );
    expect(upstash).toContain('name="claim-backend-setting-url"');
    expect(upstash).not.toContain('name="claim-backend-offline"');
    expect(upstash).toContain('never entered here');
    const source = String(ClaimBackendDialog({ state: { ...base, kind: 'bind-source' }, list: LIST }));
    expect(source).toContain('backend:team');
    expect(source).toContain('backend:box');
    expect(source).toContain('like:store:abc');
    const machineNamespace = String(
      ClaimBackendDialog({
        state: { ...base, kind: 'bind-namespace', draft: { ...base.draft, scope: 'machine' } },
        list: LIST,
      }),
    );
    expect(machineNamespace).toContain('backend:box');
    expect(machineNamespace).not.toContain('backend:team');
    const key = String(ClaimBackendDialog({ state: { ...base, kind: 'import-key', configuration: 'team' } }));
    expect(key).toContain('Import Key for team');
    expect(key).toContain('type="password"');
    expect(String(ClaimBackendDialog({}))).toBe('');
  });
});
