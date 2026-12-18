import { raw } from 'kerfjs';
import { describe, expect, it } from 'vitest';

import type { SettingProvenance } from '../api';
import type { SettingsWorkspaceProps } from './settings-workspace';
import { SettingsWorkspace } from './settings-workspace';

const props: SettingsWorkspaceProps = {
  category: 'general',
  sources: { sources: [] },
  accounts: { accounts: [] },
  ai: { tools: [], selection: { tool: 'codex' }, loading: false, message: '' },
  commands: { commands: [] },
  lifecycle: { days: 30 },
  terminals: { checked: false, readError: '', saveError: '' },
  permissions: { automation: { action: 'off', delayMs: 60_000 }, delays: [15_000, 60_000] },
  columns: { hideVerified: false },
  general: { showLoadingActivity: true, theme: 'auto' },
  keyboard: { overrides: {}, apple: true },
};

describe('SettingsWorkspace', () => {
  it('shows project guidance only in its own category', () => {
    const guidance: NonNullable<SettingsWorkspaceProps['guidance']> = {
      loading: false,
      message: '',
      query: '',
      repository: '',
      sourceRef: 'main',
      sourceId: 'ai-playbook',
      ownerFilter: '',
      tagFilter: '',
    };
    const ownTab = String(SettingsWorkspace({ ...props, category: 'guidance', guidance }));
    expect(ownTab).toContain('aria-label="Project guidance Settings"');
    expect(ownTab).toContain('data-component="guidance-settings"');
    expect(ownTab).toContain('Register a source to browse its rules and skills.');
    const aiTab = String(SettingsWorkspace({ ...props, category: 'ai', guidance }));
    expect(aiTab).toContain('data-component="ai-tool-settings"');
    expect(aiTab).not.toContain('data-component="guidance-settings"');
  });

  it('HS2-K99RB5 shows Update AI Tool Files on Open with its app and project scopes', () => {
    const guidance: NonNullable<SettingsWorkspaceProps['guidance']> = {
      loading: false,
      message: '',
      query: '',
      repository: '',
      sourceRef: 'main',
      sourceId: 'ai-playbook',
      ownerFilter: '',
      tagFilter: '',
    };
    const entry = (layers: SettingProvenance['layers']): SettingProvenance => {
      const source = layers.local !== null ? 'local' : layers.global !== null ? 'global' : null;
      return {
        key: 'ai_setup.refresh_on_open',
        scopes: ['global', 'local'],
        default_scope: 'global',
        effective: source ? layers[source] : null,
        source,
        layers,
        built_in: 'automatic',
      };
    };
    const render = (layers: SettingProvenance['layers'], busy = false) =>
      String(
        SettingsWorkspace({
          ...props,
          category: 'guidance',
          guidance,
          scopes: {
            provenance: (key) => (key === 'ai_setup.refresh_on_open' ? entry(layers) : undefined),
            busy: () => busy,
            machine: 'studio-mac',
          },
        }),
      );
    const builtIn = render({ global: null, shared: null, local: null });
    expect(builtIn).toContain('name="guidance-refresh-on-open"');
    expect(builtIn).toContain('Update AI Tool Files on Open');
    expect(builtIn).toMatch(
      /name="guidance-refresh-on-open"[^>]*value="automatic"|value="automatic"[^>]*name="guidance-refresh-on-open"/,
    );
    expect(builtIn).toContain('Built-in default');
    const app = render({ global: 'ask', shared: null, local: null });
    expect(app).toContain('All projects on studio-mac');
    expect(app).toMatch(/value="ask"/);
    const project = render({ global: 'ask', shared: null, local: 'off' });
    expect(project).toContain('Only on studio-mac');
    expect(project).toMatch(/value="off"/);
    // The chip never offers the committed project scope for this setting.
    expect(project).not.toContain('Shared with project');
    // Busy while a scope move runs; absent before the provenance loads (an older server).
    expect(render({ global: null, shared: null, local: 'ask' }, true)).toMatch(
      /name="guidance-refresh-on-open"[^>]*disabled/,
    );
    expect(String(SettingsWorkspace({ ...props, category: 'guidance', guidance }))).not.toContain(
      'guidance-refresh-on-open',
    );
  });

  it('renders the selected category with its stable delegated action', () => {
    const general = String(SettingsWorkspace(props));
    expect(general).toContain('data-component="settings-workspace"');
    expect(general).toContain('aria-label="General Settings"');
    expect(general).toContain('data-action="toggle-loading-activity"');
    const terminals = String(
      SettingsWorkspace({
        ...props,
        category: 'terminals',
        terminals: { checked: true, readError: '', saveError: 'The write was refused.' },
      }),
    );
    expect(terminals).toContain('data-action="toggle-global-shell-history"');
    expect(terminals).toContain('The write was refused.');
    expect(terminals).not.toContain('role="status"');
  });

  it('shows fixed browser scope below Theme and loading activity (HS2-1RS1S4)', () => {
    const general = String(SettingsWorkspace(props));
    const browserScope = 'data-setting-scope="browser"';
    const themeBadge = general.indexOf(browserScope);
    const activityBadge = general.lastIndexOf(browserScope);
    const theme = general.indexOf('data-theme-picker');
    const activity = general.indexOf('data-action="toggle-loading-activity"');
    expect(general.match(/data-setting-scope="browser"/g)).toHaveLength(2);
    expect(theme).toBeGreaterThanOrEqual(0);
    expect(themeBadge).toBeGreaterThan(theme);
    expect(themeBadge).toBeLessThan(activity);
    expect(activityBadge).toBeGreaterThan(activity);
    expect(general).toMatch(/Shows a small label[^"]+only in this browser/);
    expect(general).not.toContain(' Storage:');
  });

  it('renders permission transitions and source composition from typed inputs', () => {
    const permissions = String(
      SettingsWorkspace({
        ...props,
        category: 'permissions',
        permissions: { automation: { action: 'allow', delayMs: 60_000 }, delays: [15_000, 60_000, 120_000] },
      }),
    );
    expect(permissions).toContain('name="permission-automation-action"');
    expect(permissions).toContain('value="allow"');
    expect(permissions).toContain('2 minutes');
    // HS2-EBGCGW: immediate (0 s) is an Auto-allow-only choice; Auto-deny never offers it.
    const delays = [0, 15_000, 60_000],
      allowImmediately = String(
        SettingsWorkspace({
          ...props,
          category: 'permissions',
          permissions: { automation: { action: 'allow', delayMs: 0 }, delays },
        }),
      ),
      deny = String(
        SettingsWorkspace({
          ...props,
          category: 'permissions',
          permissions: { automation: { action: 'deny', delayMs: 15_000 }, delays },
        }),
      );
    expect(allowImmediately).toContain('0 seconds');
    expect(allowImmediately).toContain('without showing the popup');
    expect(deny).not.toContain('>0 seconds');
    expect(deny).toContain('15 seconds');
    const sources = String(
      SettingsWorkspace({
        ...props,
        category: 'sources',
        sources: {
          sources: [
            {
              connectionId: 'git',
              name: 'Hot Sheet Git',
              provider: 'git',
              locator: '/work/demo.hs2',
              default: true,
              capabilities: { native_store: true },
            },
          ],
        },
      }),
    );
    expect(sources).toContain('data-component="ticket-sources-settings"');
    expect(sources).toContain('/work/demo.hs2');
  });

  it('composes Kerf switches and a Kerf page column (HS2-0ZF0KS, HS2-1MSTXP)', () => {
    const general = String(SettingsWorkspace(props));
    expect(general).toContain('data-content-width="wide"');
    expect(general).toContain('data-content-align="center"');
    expect(general).toContain('data-inset="document"');
    expect(general).toMatch(
      /<input[^>]*type="checkbox" role="switch" checked data-action="toggle-loading-activity"[^>]*aria-description="Shows a small label/,
    );
    const permissions = String(SettingsWorkspace({ ...props, category: 'permissions' }));
    expect(permissions).toContain('data-component="grid"');
    expect(permissions).toContain('data-permission-note="true"');
    // The help copy keeps Kerf Text item geometry so it starts on the field-label edge (HS2-4JXTS8).
    expect(permissions.match(/<p[^>]*data-permission-note="true"[^>]*>/)?.[0]).not.toContain('data-flush');
  });

  it('shows a scope chip under each registered Project setting, and This browser for a browser-only one (HS2-KGAA88)', () => {
    const provenance = (key: string): SettingProvenance => ({
      key,
      scopes: key === 'time_zone' ? ['shared'] : ['global', 'shared', 'local'],
      default_scope: 'shared',
      effective: false,
      source: 'local',
      layers: { global: null, shared: true, local: false },
    });
    const scopes = { provenance, machine: 'studio-mac' };
    const general = String(SettingsWorkspace({ ...props, category: 'project-general', scopes }));
    expect(general).toContain('Time Zone Storage: Only on studio-mac');
    expect(general).toContain('data-setting-scope="browser"');
    const lifecycle = String(SettingsWorkspace({ ...props, category: 'lifecycle', scopes }));
    expect(lifecycle).toContain('Trash retention Storage: Only on studio-mac');
    // Without provenance (an older server) the controls show no chips.
    const plain = String(SettingsWorkspace({ ...props, category: 'project-general' }));
    expect(plain).not.toContain('data-setting-scope');
  });

  it('shows the Terminals and Permissions scope chips with only their allowed scopes (HS2-BDW1BN)', () => {
    const provenance = (key: string): SettingProvenance | undefined =>
      key === 'terminal.inherit_global_shell_history'
        ? {
            key,
            scopes: ['global', 'local'],
            default_scope: 'local',
            effective: true,
            source: 'global',
            layers: { global: true, shared: null, local: null },
            built_in: false,
          }
        : key === 'permissions.automation'
          ? {
              key,
              scopes: ['local'],
              default_scope: 'local',
              effective: { action: 'deny', delayMs: 60_000 },
              source: 'local',
              layers: { global: null, shared: null, local: { action: 'deny', delayMs: 60_000 } },
            }
          : undefined;
    const scopes = { provenance, machine: 'studio-mac' };
    const terminals = String(SettingsWorkspace({ ...props, category: 'terminals', scopes }));
    expect(terminals).toContain('Use my global shell history Storage: From All projects on studio-mac');
    expect(terminals).not.toContain('Shared with project');
    const permissions = String(SettingsWorkspace({ ...props, category: 'permissions', scopes }));
    expect(permissions).toContain('Automatic Decision Storage: Only on studio-mac');
    expect(permissions).not.toContain('All projects on studio-mac');
    // Without provenance (an older server) neither view shows a chip.
    expect(String(SettingsWorkspace({ ...props, category: 'terminals' }))).not.toContain('data-setting-scope');
    expect(String(SettingsWorkspace({ ...props, category: 'permissions' }))).not.toContain('data-setting-scope');
  });

  it('lays a pending permission request out above the automation controls (HS2-84XE8Q)', () => {
    const idle = String(SettingsWorkspace({ ...props, category: 'permissions' }));
    expect(idle).not.toContain('data-key="permission-pending-request"');
    expect(idle).toContain('data-key="permission-automation"');
    const pending = String(
      SettingsWorkspace({
        ...props,
        category: 'permissions',
        permissions: {
          ...props.permissions,
          pendingRequest: raw('<aside data-component="permission-request-popup" data-layer="flow"></aside>'),
        },
      }),
    );
    const request = pending.indexOf('data-key="permission-pending-request"'),
      form = pending.indexOf('data-key="permission-automation"'),
      control = pending.indexOf('name="permission-automation-action"');
    expect(request).toBeGreaterThan(-1);
    expect(request).toBeLessThan(form);
    expect(form).toBeLessThan(control);
    // Another category never hosts it.
    expect(
      String(
        SettingsWorkspace({
          ...props,
          category: 'general',
          permissions: {
            ...props.permissions,
            pendingRequest: raw('<aside data-component="permission-request-popup"></aside>'),
          },
        }),
      ),
    ).not.toContain('permission-request-popup');
  });
});
