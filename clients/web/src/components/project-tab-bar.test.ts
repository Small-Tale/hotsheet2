import { readFileSync } from 'node:fs';

import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import { allFeaturesOn, featureSettings, resetFeatureSettings } from '../feature-areas';
import { ProjectTabBar } from './project-tab-bar';

// These tests exercise the features themselves, so every feature area is on (HS2-3GJZGG).
beforeEach(() => {
  featureSettings.value = allFeaturesOn();
});
afterEach(() => {
  resetFeatureSettings();
});

describe('ProjectTabBar actions (HS2-402AXQ, HS2-PNCDAE)', () => {
  it('renders a drag target from tab state so a later render keeps it (HS2-6KNWYT)', () => {
    const tab = (dropTarget?: 'ticket' | 'file') =>
      String(ProjectTabBar({ tabs: [{ id: 'other', name: 'other', location: 'local', dropTarget }] }));
    expect(tab('file')).toMatch(/data-drop-target="true"[^>]*/);
    expect(tab('file')).toContain('data-dragging-file="true"');
    expect(tab('file')).not.toContain('data-dragging-ticket');
    expect(tab('ticket')).toMatch(/data-drop-target="true"/);
    expect(tab('ticket')).toContain('data-dragging-ticket="true"');
    expect(tab('ticket')).not.toContain('data-dragging-file');
    expect(tab()).not.toMatch(/data-drop-target|data-dragging-/);
  });

  it('HS2-6CY096 lets the desktop and phone project strips scroll freely without whole-tab snapping', () => {
    const tabs = [{ id: 'demo', name: 'demo', location: 'local' as const, selected: true }];
    expect(String(ProjectTabBar({ tabs }))).not.toContain('data-snap-tabs');
    expect(String(ProjectTabBar({ tabs, mobile: true }))).not.toContain('data-snap-tabs');
  });

  it('leaves the far-edge zone to ticket actions after the announcer moves to the sidebar (HS2-6PZ35D)', () => {
    const tabs = [{ id: 'demo', name: 'demo', location: 'local' as const, selected: true }];
    const desktop = String(ProjectTabBar({ tabs }));
    const phone = String(ProjectTabBar({ tabs, mobile: true }));
    expect(desktop).not.toContain('kui-tab-bar__end');
    expect(desktop).not.toContain('data-announcer-action');
    expect(phone).not.toContain('data-announcer-action');
    expect(String(ProjectTabBar({ tabs, workspaceAction: { kind: 'new-ticket' } }))).toContain('kui-tab-bar__end');
  });

  it('keeps the selected project tab active for project Stats without selecting global Stats (HS2-JK3DXP)', () => {
    const tabs = [{ id: 'demo', name: 'demo', location: 'local' as const, selected: true }];
    const projectStats = String(ProjectTabBar({ tabs, mode: 'stats', projectStats: true }));
    expect(projectStats).toContain('aria-label="Cross-Project Stats" aria-pressed="false"');
    expect(projectStats).toMatch(/role="tab"[^>]*aria-selected="true"/);

    const globalStats = String(ProjectTabBar({ tabs, mode: 'stats' }));
    expect(globalStats).toContain('aria-label="Cross-Project Stats" aria-pressed="true"');
    expect(globalStats).not.toMatch(/role="tab"[^>]*aria-selected="true"/);
  });

  it('renders Add project as a native button in a borderless Kerf control group the strip never styles', () => {
    const markup = String(ProjectTabBar({ tabs: [{ id: 'demo', name: 'demo', location: 'local', selected: true }] }));
    expect(markup).toMatch(
      /<div class="kui-toolbar-control-group" data-component="toolbar-control-group" data-appearance="borderless"[^>]*data-single="true"[^>]*data-size="compact"[^>]*data-content="icon"[^>]*><button type="button" data-action="choose-project" aria-label="Add Project">/,
    );
    expect(markup).not.toContain('<wa-button');
    const css = readFileSync(new URL('./project-tab-bar.css', import.meta.url), 'utf8');
    expect(css).not.toMatch(/wa-button|wa-dropdown/);
    // The strip owns no control chrome: the groups' buttons are Kerf-styled (HS2-PNCDAE).
    expect(css).not.toMatch(/project-tab-bar__(?:action|actions|modes)\b/);
    expect(css).not.toMatch(/(?:^|[\s,])button\b/m);
  });

  it('renders the phone strip as a Kerf Toolbar of control groups with the same actions', () => {
    const markup = String(
      ProjectTabBar({
        mobile: true,
        mode: 'stats',
        tabs: [
          { id: 'demo', name: 'demo', location: 'local', selected: true },
          { id: 'opening', name: 'opening', location: 'local', pending: true },
        ],
      }),
    );
    expect(markup).toContain('data-component="toolbar"');
    expect(markup).toMatch(
      /kui-toolbar__leading" data-toolbar-zone="leading"><div class="kui-toolbar-control-group"[^>]*aria-label="Global Dashboards"[^]*data-shell-mode="stats" aria-label="Cross-Project Stats" aria-pressed="true"[^]*name="mobile-project"[^]*data-action="choose-project" aria-label="Add Project"/,
    );
    // Still-opening projects are selectable choices labeled as opening (HS2-XGSSK1).
    expect(markup).toContain('value="opening"');
    expect(markup).toContain('opening — Opening…');
    const empty = String(
      ProjectTabBar({ mobile: true, tabs: [{ id: 'opening', name: 'opening', location: 'local', pending: true }] }),
    );
    expect(empty).toContain('mobile-project');
    expect(empty).toContain('data-action="choose-project"');
  });

  it('projects attention into phone options and the selected value, then removes it on recovery (HS2-34VG07)', () => {
    const tabs = [
      { id: 'healthy', name: 'Healthy', location: 'local' as const },
      {
        id: 'halted',
        name: 'Halted',
        location: 'local' as const,
        attention: true,
        attentionLabel: 'An AI session stopped on an error',
      },
    ];
    const inactive = String(
      ProjectTabBar({ mobile: true, tabs: tabs.map((tab) => ({ ...tab, selected: tab.id === 'healthy' })) }),
    );
    // The option names the waiting session in the tab icon's words (HS2-7G57F8).
    expect(inactive).toContain('Halted — An AI session stopped on an error');
    expect(inactive).not.toContain('Needs attention');
    expect(inactive).not.toContain('Show Waiting Session');
    expect(inactive.match(/data-lucide="circle-alert"/g)).toHaveLength(1);
    const selected = String(
      ProjectTabBar({ mobile: true, tabs: tabs.map((tab) => ({ ...tab, selected: tab.id === 'halted' })) }),
    );
    // Option, trigger, and the Project Actions menu's Show Waiting Session (HS2-7G57F8).
    expect(selected.match(/data-lucide="circle-alert"/g)).toHaveLength(3);
    expect(selected).toContain('aria-label="An AI session stopped on an error"');
    const show = /<[^>]*data-action="show-waiting-session"[^>]*>/.exec(selected)?.[0] ?? '';
    expect(show).toContain('data-project-id="halted"');
    expect(selected).toContain('Show Waiting Session');
    expect(selected.indexOf('Show Waiting Session')).toBeLessThan(selected.indexOf('Minimize Tab'));
    expect(selected).toContain('var(--kui-color-danger-on-quiet)');
    const recovered = String(
      ProjectTabBar({
        mobile: true,
        tabs: tabs.map((tab) => ({ ...tab, attention: false, selected: tab.id === 'halted' })),
      }),
    );
    expect(recovered).not.toContain('circle-alert');
    expect(recovered).not.toContain('stopped on an error');
    expect(recovered).not.toContain('Show Waiting Session');
    // An unlabelled attention state keeps the generic option words and offers no reveal.
    const unlabelled = String(
      ProjectTabBar({
        mobile: true,
        tabs: tabs.map((tab) => ({ ...tab, attentionLabel: undefined, selected: tab.id === 'halted' })),
      }),
    );
    expect(unlabelled).toContain('Halted — Needs attention');
    expect(unlabelled).not.toContain('Show Waiting Session');
  });

  it('shows each project pending-notification count as a warning choice badge in the phone Project select (HS2-90JEXX, HS2-49NJRA)', () => {
    const render = (counts: Record<string, number>, selectedId: string, attention: string[] = []) =>
      String(
        ProjectTabBar({
          mobile: true,
          tabs: ['alpha', 'beta', 'gamma'].map((id) => ({
            id,
            name: id,
            location: 'local' as const,
            selected: id === selectedId,
            notificationCount: counts[id] ?? 0,
            attention: attention.includes(id),
          })),
        }),
      );
    const trigger = (markup: string) =>
      /class="kui-select__custom-selected-content"[^]*?<\/button>/.exec(markup)?.[0] ?? '';
    const option = (markup: string, id: string) =>
      new RegExp(
        `<div[^>]*role="option"[^>]*data-value="${id}"[^]*?</div>\\s*(?=<div[^>]*role="option"|</div>)`,
        'u',
      ).exec(markup)?.[0] ?? '';
    const badges = (markup: string) => markup.match(/kui-select__option-badge/g) ?? [];
    // Kerf names the closed trigger from the selected choice's own accessible name (HS2-NSJ884).
    const triggerName = (markup: string) => /role="combobox"[^>]*aria-label="([^"]*)"/u.exec(markup)?.[1];
    // An inactive project's request shows on its own option as a warning badge, not on the trigger.
    const first = render({ beta: 2 }, 'alpha');
    const beta = option(first, 'beta');
    expect(beta).toContain('aria-label="beta — 2 pending notifications"');
    expect(beta).toContain('kui-select__option-badge');
    expect(beta).toContain('data-tone="warning"');
    // The badge carries the tab's bell glyph (Kerf names the decorative icon itself).
    expect(beta).toContain('data-has-icon="true"');
    expect(beta).toContain('<span class="kui-badge__label">2</span>');
    // The visible label is the project name alone; the count lives in the badge and accessible name.
    expect(beta).toContain('>beta</span>');
    expect(first).not.toContain('beta — 2 pending notifications<');
    expect(option(first, 'alpha')).not.toContain('aria-label=');
    expect(badges(first)).toHaveLength(1);
    expect(trigger(first)).not.toContain('data-project-notification-count');
    expect(triggerName(first)).toBe('Project');
    // The selected project's own requests show its bell and count on the closed trigger too.
    const selected = render({ alpha: 1, beta: 2 }, 'alpha');
    expect(option(selected, 'alpha')).toContain('aria-label="alpha — 1 pending notification"');
    expect(option(selected, 'beta')).toContain('aria-label="beta — 2 pending notifications"');
    expect(badges(selected)).toHaveLength(2);
    expect(trigger(selected)).toContain('data-project-notification-count="1"');
    expect(trigger(selected)).toContain('aria-label="1 pending notification"');
    expect(trigger(selected)).toContain('data-lucide="bell"');
    expect(triggerName(selected)).toBe('Project: alpha — 1 pending notification');
    // Attention keeps its leading icon and visible words; the badge and accessible name add the count.
    const both = render({ beta: 3 }, 'alpha', ['beta']);
    const attentionOption = option(both, 'beta');
    expect(attentionOption).toContain('aria-label="beta — Needs attention, 3 pending notifications"');
    expect(attentionOption).toContain('>beta — Needs attention</span>');
    expect(attentionOption).toContain('data-lucide="circle-alert"');
    expect(attentionOption).toContain('kui-select__option-badge');
    // Answered requests clear the badge and the accessible count; a new one brings them back.
    const cleared = render({}, 'alpha');
    expect(cleared).not.toContain('pending notification');
    expect(badges(cleared)).toHaveLength(0);
    expect(cleared).not.toContain('data-lucide="bell"');
    expect(cleared).not.toContain('data-has-icon="true"');
    expect(triggerName(cleared)).toBe('Project');
    const refilled = render({ gamma: 1 }, 'alpha');
    expect(option(refilled, 'gamma')).toContain('aria-label="gamma — 1 pending notification"');
    expect(badges(refilled)).toHaveLength(1);
  });

  it('HS2-4Q9DVS offers phone minimize and close, preserving failed-root close and pending behavior', () => {
    const failed = String(
      ProjectTabBar({
        mobile: true,
        tabs: [
          { id: 'healthy', name: 'Healthy', location: 'local' },
          {
            id: 'project-restore-error:/work/missing',
            name: 'Missing',
            location: 'local',
            selected: true,
            restoreFailure: true,
            closable: false,
          },
        ],
      }),
    );
    expect(failed).toContain('data-action="close-project-tab"');
    expect(failed).toContain('data-project-id="project-restore-error:/work/missing"');
    expect(failed).toContain('aria-label="Close Missing Project"');
    expect(failed).toContain('data-lucide="x"');
    const healthy = String(
      ProjectTabBar({ mobile: true, tabs: [{ id: 'healthy', name: 'Healthy', location: 'local', selected: true }] }),
    );
    expect(healthy).toContain('data-project-id="healthy"');
    expect(healthy).toContain('aria-label="Healthy Project Actions"');
    expect(healthy).toContain('Minimize Tab');
    expect(healthy).toContain('Close Tab');
    const pending = String(
      ProjectTabBar({
        mobile: true,
        tabs: [{ id: 'pending:/work/missing', name: 'Missing', location: 'local', pending: true }],
      }),
    );
    expect(pending).not.toContain('data-action="close-project-tab"');
  });

  it('HS2-4Q9DVS shows Minimized Projects before Add Project and keeps it when all tabs are hidden', () => {
    const minimizedProjects = [
      { id: 'docs', name: 'Docs Portal', location: 'local' as const },
      { id: 'analytics', name: 'Analytics Service', location: 'local' as const, description: 'Host B' },
    ];
    const desktop = String(
      ProjectTabBar({ tabs: [{ id: 'studio', name: 'Studio', location: 'local', selected: true }], minimizedProjects }),
    );
    expect(desktop.indexOf('aria-label="Minimized Projects"')).toBeLessThan(
      desktop.indexOf('aria-label="Add Project"'),
    );
    expect(desktop).toContain('data-lucide="list-chevrons-up-down"');
    expect(desktop).toContain('data-action="restore-minimized-project"');
    expect(desktop).toContain('Host B');
    const empty = String(ProjectTabBar({ tabs: [], minimizedProjects }));
    expect(empty).not.toContain('role="tablist"');
    expect(empty).toContain('aria-label="Minimized Projects"');
    expect(empty).toContain('aria-label="Add Project"');
    expect(String(ProjectTabBar({ tabs: [] }))).not.toContain('aria-label="Minimized Projects"');
  });

  it('HS2-7DWS3S keeps the Restore Project menu on the default popup inset in every strip layout', () => {
    const minimizedProjects = [{ id: 'docs', name: 'Docs Portal', location: 'local' as const }];
    for (const markup of [
      String(ProjectTabBar({ tabs: [{ id: 'studio', name: 'Studio', location: 'local' }], minimizedProjects })),
      String(ProjectTabBar({ tabs: [], minimizedProjects })),
      String(ProjectTabBar({ mobile: true, tabs: [], minimizedProjects })),
    ]) {
      const restoreGroup = /<div class="kui-toolbar-control-group"[^>]*data-nested-dropdown="true"[^>]*>/.exec(markup);
      expect(restoreGroup?.[0]).toContain('data-menu-inset="default"');
      expect(markup).toContain('data-minimized-projects="true"');
    }
  });
});
