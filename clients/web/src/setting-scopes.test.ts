import { describe, expect, it } from 'vitest';

import type { SettingProvenance } from './api';
import {
  planSettingScopeMove,
  planSettingScopeReset,
  REFRESH_ON_OPEN_KEY,
  refreshOnOpenMode,
  settingScopeLabel,
  settingScopeState,
  settingScopeWhere,
  settingValueText,
} from './setting-scopes';

const provenance = (
  layers: Partial<SettingProvenance['layers']>,
  extra: Partial<SettingProvenance> = {},
): SettingProvenance => {
  const full = { global: null, shared: null, local: null, ...layers };
  const source =
    full.local !== null ? 'local' : full.shared !== null ? 'shared' : full.global !== null ? 'global' : null;
  return {
    key: 'auto_group_new_tickets',
    scopes: ['global', 'shared', 'local'],
    default_scope: 'shared',
    effective: source ? full[source] : null,
    source,
    layers: full,
    ...extra,
  };
};

describe('HS2-8D5S9E settings scope model', () => {
  it('names scopes by who they affect, with the machine when known', () => {
    expect(settingScopeLabel('shared')).toBe('Shared with project');
    expect(settingScopeLabel('local', 'studio-mac')).toBe('Only on studio-mac');
    expect(settingScopeLabel('global', 'studio-mac')).toBe('All projects on studio-mac');
    expect(settingScopeLabel('local', '  ')).toBe('Only on this machine');
    expect(settingScopeLabel('browser')).toBe('This browser');
    expect(settingScopeLabel('builtin')).toBe('Built-in default');
    expect(settingScopeWhere('shared')).toBe('.hotsheet2/settings.json, committed');
    expect(settingScopeWhere('local')).toBe('.hotsheet2/settings.local.json, not committed');
    expect(settingScopeWhere('global', 'studio-mac')).toBe('~/.hotsheet2/settings.json on studio-mac');
  });

  it('reports the source, inheritance from a wider scope, and the nearest overridden value', () => {
    expect(settingScopeState(provenance({}))).toEqual({ kind: 'builtin', inherited: false });
    expect(settingScopeState(provenance({ shared: false }))).toEqual({ kind: 'shared', inherited: false });
    expect(settingScopeState(provenance({ global: true }))).toEqual({ kind: 'global', inherited: true });
    expect(settingScopeState(provenance({ shared: false, local: true }))).toEqual({
      kind: 'local',
      inherited: false,
      overrides: { scope: 'shared', value: false },
    });
    // The nearest wider layer is named, even when a wider one also sets the key.
    expect(settingScopeState(provenance({ global: true, shared: false, local: true })).overrides).toEqual({
      scope: 'shared',
      value: false,
    });
    expect(settingScopeState(provenance({ global: true, local: false })).overrides).toEqual({
      scope: 'global',
      value: true,
    });
  });

  it('plans a move: write the target, and remove a narrower source so the value takes effect', () => {
    const local = provenance({ shared: false, local: true });
    expect(planSettingScopeMove(local, 'shared')).toEqual({ set: 'shared', unset: 'local' });
    expect(planSettingScopeMove(local, 'global')).toEqual({ set: 'global', unset: 'local' });
    // Moving narrower keeps the wider value, which still serves teammates or other projects.
    expect(planSettingScopeMove(provenance({ shared: false }), 'local')).toEqual({ set: 'local' });
    expect(planSettingScopeMove(provenance({}), 'shared')).toEqual({ set: 'shared' });
    // The current source, or a scope the key does not allow, writes nothing.
    expect(planSettingScopeMove(local, 'local')).toEqual({});
    expect(planSettingScopeMove(provenance({ shared: 'UTC' }, { scopes: ['shared'] }), 'local')).toEqual({});
  });

  it('plans a reset of the source, and nothing for the built-in default', () => {
    expect(planSettingScopeReset(provenance({ shared: false, local: true }))).toEqual({ unset: 'local' });
    expect(planSettingScopeReset(provenance({ shared: false }))).toEqual({ unset: 'shared' });
    expect(planSettingScopeReset(provenance({}))).toEqual({});
  });

  it('renders override values compactly', () => {
    expect([true, false, 'UTC', 14, { a: 1 }].map(settingValueText)).toEqual(['On', 'Off', 'UTC', '14', 'set']);
  });
});

describe('HS2-K99RB5 refresh on open', () => {
  const refresh = (layers: Partial<SettingProvenance['layers']>) =>
    provenance(layers, {
      key: REFRESH_ON_OPEN_KEY,
      scopes: ['global', 'local'],
      default_scope: 'global',
      built_in: 'automatic',
    });
  it('reads the built-in, the app setting, the project override and reset back', () => {
    expect(refreshOnOpenMode(undefined)).toBe('automatic');
    expect(refreshOnOpenMode(refresh({}))).toBe('automatic');
    expect(refreshOnOpenMode(refresh({ global: 'ask' }))).toBe('ask');
    const override = refresh({ global: 'ask', local: 'off' });
    expect(refreshOnOpenMode(override)).toBe('off');
    expect(planSettingScopeReset(override)).toEqual({ unset: 'local' });
    expect(refreshOnOpenMode(refresh({ global: 'ask' }))).toBe('ask');
    expect(planSettingScopeMove(refresh({ global: 'ask' }), 'local')).toEqual({ set: 'local' });
    expect(planSettingScopeMove(refresh({ global: 'ask' }), 'shared')).toEqual({});
    expect(refreshOnOpenMode(refresh({ local: 'sometimes' }))).toBe('automatic');
  });
});
