import { describe, expect, it } from 'vitest';

import type { SettingProvenance } from '../api';
import { SettingScopeControl } from './setting-scope-control';

const base: SettingProvenance = {
  key: 'auto_group_new_tickets',
  scopes: ['global', 'shared', 'local'],
  default_scope: 'shared',
  effective: true,
  source: 'local',
  layers: { global: null, shared: false, local: true },
};

describe('SettingScopeControl (HS2-8D5S9E)', () => {
  it('names the source scope, offers only allowed scopes with where they are stored, and an inline Reset', () => {
    const markup = String(SettingScopeControl({ label: 'Group new tickets', machine: 'studio-mac', provenance: base }));
    expect(markup).toContain('data-setting-scope="local"');
    expect(markup).toContain('Only on studio-mac');
    expect(markup).toContain('Overrides Shared with project (Off)');
    expect(markup.match(/data-action="move-setting-scope"/g)).toHaveLength(3);
    expect(markup.match(/role="menuitemradio"/g) ?? []).toHaveLength(3);
    expect(markup.match(/aria-checked="true"/g) ?? []).toHaveLength(1);
    expect(markup).toContain('.hotsheet2/settings.local.json, not committed');
    expect(markup).toContain('Store this setting in');
    // The inline Reset and the menu's Reset both remove the local value.
    expect(
      markup.match(
        /data-action="reset-setting-scope"[^>]*data-setting-scope="local"|data-setting-scope="local"[^>]*data-action="reset-setting-scope"/g,
      )?.length,
    ).toBeGreaterThanOrEqual(1);
    expect(markup).toContain('aria-label="Reset Group new tickets to Shared with project"');
    expect(markup).toContain('Group new tickets Storage: Only on studio-mac');
  });

  it('shows an inherited value as From …, with no checked scope and no Reset', () => {
    const markup = String(
      SettingScopeControl({
        label: 'Group new tickets',
        machine: 'studio-mac',
        provenance: { ...base, source: 'global', layers: { global: true, shared: null, local: null } },
      }),
    );
    expect(markup).toContain('From All projects on studio-mac');
    expect(markup).toContain('Set a value for');
    expect(markup.match(/role="menuitemradio"/g) ?? []).toHaveLength(3);
    expect(markup).not.toContain('aria-checked="true"');
    expect(markup).not.toContain('reset-setting-scope');
    expect(markup).not.toContain('Overrides');
  });

  it('shows the built-in default, a Shared-only setting, and a browser-only setting', () => {
    const builtin = String(
      SettingScopeControl({
        label: 'Trash retention',
        provenance: {
          ...base,
          key: 'trash_cleanup_days',
          source: null,
          effective: null,
          layers: { global: null, shared: null, local: null },
        },
      }),
    );
    expect(builtin).toContain('Built-in default');
    expect(builtin.match(/role="menuitemradio"/g) ?? []).toHaveLength(3);
    expect(builtin).not.toContain('aria-checked="true"');
    expect(builtin).not.toContain('reset-setting-scope');
    const zone = String(
      SettingScopeControl({
        label: 'Time zone',
        provenance: {
          ...base,
          key: 'time_zone',
          scopes: ['shared'],
          source: 'shared',
          layers: { global: null, shared: 'UTC', local: null },
        },
      }),
    );
    expect(zone.match(/data-action="move-setting-scope"/g)).toHaveLength(1);
    expect(zone.match(/role="menuitemradio"/g) ?? []).toHaveLength(1);
    expect(zone.match(/aria-checked="true"/g) ?? []).toHaveLength(1);
    expect(zone).toContain('Reset to Built-in default');
    const browser = String(SettingScopeControl({ label: 'Theme', browser: true }));
    expect(browser).toContain('data-setting-scope="browser"');
    expect(browser).toContain('This browser');
    expect(browser).not.toContain('data-action');
  });

  it('disables the chip and inline Reset while a save runs', () => {
    const markup = String(SettingScopeControl({ label: 'Group new tickets', provenance: base, disabled: true }));
    expect(markup).toMatch(/disabled/);
  });
});
