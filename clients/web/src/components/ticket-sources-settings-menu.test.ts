import { describe, expect, it } from 'vitest';

import { SELECTABLE_SETTINGS_PAGES, settingsPageSelection } from '../settings-selection-state';
import { TicketSourcesSettings } from './ticket-sources-settings';
import { TICKET_SOURCES_SETTINGS_PAGE, TicketSourcesSettingsMenu } from './ticket-sources-settings-menu';

const git = { connectionId: 'git-local', name: 'HS git tickets', provider: 'git', nativeStore: true };
const github = { connectionId: 'gh-main', name: 'Issues', provider: 'github', nativeStore: false };
const jira = { connectionId: 'jira-ops', name: 'Ops', provider: 'jira', nativeStore: false };

describe('Ticket sources selection menu (HS2-PWVG2Q)', () => {
  it('joins the selectable settings pages as Sources', () => {
    expect(TICKET_SOURCES_SETTINGS_PAGE).toBe('sources');
    expect(SELECTABLE_SETTINGS_PAGES.sources).toBe('Sources');
    expect(settingsPageSelection('demo', 'sources')).toEqual({ noun: 'Sources', count: 0 });
  });

  it('offers Edit… and Remove from This Project… for one external source', () => {
    const markup = String(TicketSourcesSettingsMenu({ x: 10, y: 20, selected: [github] }));
    expect(markup).toContain('data-context-menu="settings-selection"');
    expect(markup).toContain('Actions for Issues');
    expect(markup).toContain('Edit…');
    expect(markup).toContain('data-action="edit-provider-connection"');
    expect(markup).toContain('data-item-id="gh-main"');
    expect(markup).toContain('data-source-provider="github"');
    expect(markup).toContain('Remove from This Project…');
    expect(markup).toContain('data-action="remove-project-source"');
    expect(markup).toContain('data-source-id="gh-main"');
    expect(markup).not.toMatch(/disabled/);
  });

  it('edits but never removes a Hot Sheet Git source', () => {
    const markup = String(TicketSourcesSettingsMenu({ x: 0, y: 0, selected: [git] }));
    expect(markup).toContain('Edit…');
    expect(markup).toContain('data-source-provider="git"');
    expect(markup).not.toContain('Remove from This Project…');
  });

  it('shows the one-source verbs disabled for several sources', () => {
    const markup = String(TicketSourcesSettingsMenu({ x: 0, y: 0, selected: [git, github, jira] }));
    expect(markup).toContain('Actions for 3 Selected Sources');
    expect(markup).toContain('Edit…');
    expect(markup).toContain('Remove from This Project…');
    expect(markup).not.toContain('data-item-id=');
    expect(markup).not.toContain('data-source-id=');
    expect(markup.match(/disabled/g)?.length ?? 0).toBeGreaterThanOrEqual(2);
    // Only Git sources selected: nothing to remove, so no Remove entry.
    const gitOnly = String(TicketSourcesSettingsMenu({ x: 0, y: 0, selected: [git, { ...git, connectionId: 'g2' }] }));
    expect(gitOnly).not.toContain('Remove from This Project…');
  });

  it('marks selected rows pressed and opens the menu only for a selection', () => {
    const sources = [
      { connectionId: 'git-local', name: 'HS git tickets', provider: 'git', locator: '/work/demo.hs2', default: true },
      { connectionId: 'gh-main', name: 'Issues', provider: 'github', locator: 'small-tale/demo', default: false },
    ].map((source) => ({
      ...source,
      capabilities: { native_store: source.provider === 'git' },
    }));
    const closed = String(TicketSourcesSettings({ sources, selectedIds: ['gh-main'] }));
    expect(closed.match(/aria-pressed="true"/g)).toHaveLength(1);
    expect(closed).not.toContain('data-ticket-sources-menu');
    const open = String(TicketSourcesSettings({ sources, selectedIds: ['gh-main'], menu: { x: 4, y: 8 } }));
    expect(open).toContain('data-ticket-sources-menu');
    expect(open).toContain('Actions for Issues');
    // A menu with nothing selected stays closed.
    expect(String(TicketSourcesSettings({ sources, menu: { x: 4, y: 8 } }))).not.toContain('data-ticket-sources-menu');
  });
});
