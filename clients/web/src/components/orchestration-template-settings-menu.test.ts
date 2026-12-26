import { describe, expect, it } from 'vitest';

import { SELECTABLE_SETTINGS_PAGES, settingsPageSelection } from '../settings-selection-state';
import { OrchestrationTemplateSettings, type TemplateSettingsRow } from './orchestration-template-settings';
import {
  ORCHESTRATION_TEMPLATES_SETTINGS_PAGE,
  OrchestrationTemplateSettingsMenu,
} from './orchestration-template-settings-menu';
import { TicketViewAction } from './ticket-view-action';

const feature = { templateId: 'tpl-feature', name: 'Feature in Self', retired: false, busy: false };
const old = { templateId: 'tpl-old', name: 'Old Rollout', retired: true, busy: false };

const rows: TemplateSettingsRow[] = [
  { templateId: 'tpl-feature', name: 'Feature in Self', description: '', retired: false, summary: '1 step' },
  { templateId: 'tpl-old', name: 'Old Rollout', description: 'Retired plan', retired: true, summary: '2 steps' },
];

describe('Orchestration templates selection menu (HS2-0HST1D)', () => {
  it('joins the selectable settings pages, which Projects shares (HS2-H9ZRQM)', () => {
    expect(ORCHESTRATION_TEMPLATES_SETTINGS_PAGE).toBe('orchestration');
    expect(SELECTABLE_SETTINGS_PAGES.orchestration).toBe('Projects and Templates');
    expect(settingsPageSelection('demo', 'orchestration')).toEqual({ noun: 'Projects and Templates', count: 0 });
    expect(settingsPageSelection('demo', 'orchestration', { ids: ['a', 'b'], noun: 'Templates' })).toEqual({
      noun: 'Templates',
      count: 2,
    });
  });

  it('offers Edit Template… and Retire Template… for one active template', () => {
    const markup = String(OrchestrationTemplateSettingsMenu({ x: 10, y: 20, selected: [feature] }));
    expect(markup).toContain('data-context-menu="settings-selection"');
    expect(markup).toContain('Actions for Feature in Self');
    expect(markup).toContain('Edit Template…');
    expect(markup).toContain('data-action="edit-orchestration-template"');
    expect(markup).toContain('Retire Template…');
    expect(markup).toContain('data-action="retire-orchestration-template"');
    expect(markup.match(/data-template-id="tpl-feature"/g)).toHaveLength(2);
    expect(markup).not.toMatch(/disabled/);
  });

  it('shows a retired template and keeps its retire disabled, as a busy one is', () => {
    const retired = String(OrchestrationTemplateSettingsMenu({ x: 0, y: 0, selected: [old] }));
    expect(retired).toContain('Show Template');
    expect(retired).not.toContain('Edit Template…');
    expect(retired).toContain('This template is already retired.');
    expect(retired).toMatch(/disabled/);
    const busy = String(OrchestrationTemplateSettingsMenu({ x: 0, y: 0, selected: [{ ...feature, busy: true }] }));
    expect(busy).toContain('Edit Template…');
    expect(busy).toMatch(/disabled/);
  });

  it('shows the one-template verbs disabled for several templates', () => {
    const markup = String(OrchestrationTemplateSettingsMenu({ x: 0, y: 0, selected: [feature, old] }));
    expect(markup).toContain('Actions for 2 Selected Templates');
    expect(markup).toContain('Edit Template…');
    expect(markup).toContain('Retire Template…');
    expect(markup).not.toContain('data-template-id=');
    expect(markup.match(/disabled/g)?.length ?? 0).toBeGreaterThanOrEqual(2);
  });

  it('marks selected rows pressed, has no per-row menu or in-page add, and opens the menu only for a selection', () => {
    const closed = String(OrchestrationTemplateSettings({ rows, selectedIds: ['tpl-old'] }));
    expect(closed.match(/aria-pressed="true"/g)).toHaveLength(1);
    expect(closed).toContain('data-settings-page="orchestration"');
    expect(closed).toContain('data-settings-item-id="tpl-feature"');
    expect(closed).not.toContain('Template Actions');
    expect(closed).not.toContain('data-action="new-orchestration-template"');
    expect(closed).not.toContain('data-orchestration-template-menu');
    const open = String(OrchestrationTemplateSettings({ rows, selectedIds: ['tpl-old'], menu: { x: 4, y: 8 } }));
    expect(open).toContain('data-orchestration-template-menu');
    expect(open).toContain('Actions for Old Rollout');
    expect(String(OrchestrationTemplateSettings({ rows, menu: { x: 4, y: 8 } }))).not.toContain(
      'data-orchestration-template-menu',
    );
  });

  it('points an empty list at the toolbar New Template… action', () => {
    const empty = String(OrchestrationTemplateSettings({ rows: [] }));
    expect(empty).toContain('Create one with New Template…');
    expect(String(OrchestrationTemplateSettings({ loading: true }))).toContain('Loading');
  });

  it('adds from the toolbar Add Project… and New Template… pills, compact and disabled while loading', () => {
    const pills = String(TicketViewAction({ action: { kind: 'orchestration-settings' } }));
    expect(pills).toContain('Add Project…');
    expect(pills).toContain('data-action="show-orchestration-add-project-menu"');
    expect(pills).toContain('New Template…');
    expect(pills).toContain('data-action="new-orchestration-template"');
    expect(pills).not.toMatch(/\sdisabled/);
    const compact = String(
      TicketViewAction({
        action: {
          kind: 'orchestration-settings',
          size: 'compact',
          projectAddDisabledReason: 'Projects are loading.',
          templateAddDisabledReason: 'Templates are loading.',
        },
      }),
    );
    expect(compact).toContain('Project…');
    expect(compact).toContain('Template…');
    expect(compact).not.toContain('New Template…');
    expect(compact).not.toContain('Add Project…');
    expect(compact).toContain('Projects are loading.');
    expect(compact).toContain('Templates are loading.');
    expect(compact.match(/\sdisabled/g)).toHaveLength(2);
  });
});
