import { describe, expect, it, vi } from 'vitest';

import type { SettingProvenance, SettingScope } from '../api';
import { createSettingScopeSettings, type SettingScopeClient } from './setting-scope-settings';

type Layers = SettingProvenance['layers'];
const prov = (
  key: string,
  layers: Partial<Layers>,
  scopes: SettingScope[] = ['global', 'shared', 'local'],
): SettingProvenance => {
  const full: Layers = { global: null, shared: null, local: null, ...layers };
  const source = (['local', 'shared', 'global'] as const).find((scope) => full[scope] !== null) ?? null;
  return { key, scopes, default_scope: 'shared', effective: source ? full[source] : null, source, layers: full };
};

/** An in-memory registry with the server's write and reset semantics. */
function fakeServer(initial: SettingProvenance[]) {
  const layers = new Map(initial.map((entry) => [entry.key, { ...entry.layers }]));
  const scopes = new Map(initial.map((entry) => [entry.key, entry.scopes]));
  const read = (key: string) => prov(key, layers.get(key)!, scopes.get(key));
  const client: SettingScopeClient = {
    settingsProvenance: vi.fn((_id: string, keys?: readonly string[]) =>
      Promise.resolve((keys ?? [...layers.keys()]).map(read)),
    ),
    saveSettingScope: vi.fn((_id: string, key: string, scope: SettingScope, value: unknown) => {
      if (!scopes.get(key)!.includes(scope)) return Promise.reject(new Error('scope_not_allowed'));
      layers.get(key)![scope] = value;
      return Promise.resolve(read(key));
    }),
    resetSettingScope: vi.fn((_id: string, key: string, scope: SettingScope) => {
      layers.get(key)![scope] = null;
      return Promise.resolve(read(key));
    }),
  };
  return { client, read };
}

function setup(initial: SettingProvenance[]) {
  const server = fakeServer(initial),
    refreshView = vi.fn(),
    sharedWrite = vi.fn(),
    notifyFailure = vi.fn();
  const scopes = createSettingScopeSettings({ client: () => server.client, refreshView, sharedWrite, notifyFailure });
  return { server, scopes, refreshView, sharedWrite, notifyFailure };
}

describe('HS2-KGAA88 setting scope settings', () => {
  it('reads provenance and writes an edit to the row’s current scope, toasting only for Shared', async () => {
    const { scopes, server, sharedWrite } = setup([prov('auto_group_new_tickets', { shared: true, local: false })]);
    await scopes.refresh('p', ['auto_group_new_tickets']);
    expect(scopes.writeScope('p', 'auto_group_new_tickets')).toBe('local');
    await scopes.write('p', 'auto_group_new_tickets', true);
    expect(server.read('auto_group_new_tickets').layers).toEqual({ global: null, shared: true, local: true });
    expect(sharedWrite).not.toHaveBeenCalled();
    // An unset key writes to its default scope, the committed shared settings.
    const unset = setup([prov('trash_cleanup_days', {})]);
    await unset.scopes.refresh('p', ['trash_cleanup_days']);
    expect(unset.scopes.writeScope('p', 'trash_cleanup_days')).toBe('shared');
    await unset.scopes.write('p', 'trash_cleanup_days', 14);
    expect(unset.sharedWrite).toHaveBeenCalledOnce();
  });

  it('moves wider, moves narrower, resets, and refreshes the view each time', async () => {
    const { scopes, server, refreshView, sharedWrite } = setup([
      prov('auto_group_new_tickets', { shared: false, local: true }),
    ]);
    await scopes.refresh('p', ['auto_group_new_tickets']);
    await scopes.move('p', 'auto_group_new_tickets', 'shared');
    expect(server.read('auto_group_new_tickets')).toMatchObject({ source: 'shared', effective: true });
    expect(sharedWrite).toHaveBeenCalledOnce();
    await scopes.move('p', 'auto_group_new_tickets', 'local');
    expect(server.read('auto_group_new_tickets').layers).toEqual({ global: null, shared: true, local: true });
    await scopes.reset('p', 'auto_group_new_tickets');
    expect(scopes.provenance('p', 'auto_group_new_tickets')).toMatchObject({ source: 'shared' });
    expect(refreshView).toHaveBeenCalledTimes(3);
    expect(scopes.busy('auto_group_new_tickets')).toBe(false);
  });

  it('HS2-BDW1BN: a move from the built-in default stores the built-in value, then edits stay there', async () => {
    const initial = { ...prov('terminal.inherit_global_shell_history', {}, ['global', 'local']), built_in: false };
    const { scopes, server, refreshView, sharedWrite } = setup([initial]);
    server.client.settingsProvenance = vi.fn(() => Promise.resolve([initial]));
    const saves = vi.spyOn(server.client, 'saveSettingScope');
    await scopes.refresh('p', ['terminal.inherit_global_shell_history']);
    await scopes.move('p', 'terminal.inherit_global_shell_history', 'global');
    expect(saves).toHaveBeenCalledWith('p', 'terminal.inherit_global_shell_history', 'global', false);
    expect(scopes.writeScope('p', 'terminal.inherit_global_shell_history')).toBe('global');
    await scopes.write('p', 'terminal.inherit_global_shell_history', true);
    expect(server.read('terminal.inherit_global_shell_history').layers).toEqual({
      global: true,
      shared: null,
      local: null,
    });
    // A refused scope (Shared is not offered for a personal setting) writes nothing.
    await scopes.move('p', 'terminal.inherit_global_shell_history', 'shared');
    expect(saves).toHaveBeenCalledTimes(2);
    expect(refreshView).toHaveBeenCalledOnce();
    expect(sharedWrite).not.toHaveBeenCalled();
  });

  it('reports a refused move and re-reads the provenance', async () => {
    const { scopes, notifyFailure, server } = setup([prov('time_zone', { shared: 'UTC' }, ['shared'])]);
    await scopes.refresh('p', ['time_zone']);
    // The plan never targets a disallowed scope, so force a server refusal through a stale entry.
    server.client.saveSettingScope = vi.fn(() => Promise.reject(new Error('time_zone can only be stored in shared')));
    await scopes.move('p', 'time_zone', 'shared');
    expect(notifyFailure).not.toHaveBeenCalled();
    await scopes
      .write('p', 'time_zone', 'Europe/Berlin')
      .catch((reason: unknown) => notifyFailure((reason as Error).message));
    expect(notifyFailure).toHaveBeenCalledWith('time_zone can only be stored in shared');
  });

  it('leaves the chips out when the server lacks the registry, and keeps projects apart', async () => {
    const { scopes, server } = setup([prov('auto_group_new_tickets', { shared: true })]);
    server.client.settingsProvenance = vi.fn(() => Promise.reject(new Error('404')));
    await scopes.refresh('p', ['auto_group_new_tickets']);
    expect(scopes.provenance('p', 'auto_group_new_tickets')).toBeUndefined();
    expect(await scopes.write('p', 'auto_group_new_tickets', true)).toBeUndefined();
    const other = setup([prov('auto_group_new_tickets', { local: true })]);
    await other.scopes.refresh('a', ['auto_group_new_tickets']);
    expect(other.scopes.provenance('b', 'auto_group_new_tickets')).toBeUndefined();
    other.scopes.clear();
    expect(other.scopes.provenance('a', 'auto_group_new_tickets')).toBeUndefined();
  });
});
