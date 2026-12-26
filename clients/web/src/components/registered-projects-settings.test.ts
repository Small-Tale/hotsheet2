import { describe, expect, it } from 'vitest';

import type { RegisteredProject } from '../registered-projects-model';
import { REGISTERED_PROJECTS_SETTINGS_PAGE, RegisteredProjectsSettings } from './registered-projects-settings';
import { RegisteredProjectsSettingsMenu } from './registered-projects-settings-menu';

const projects: RegisteredProject[] = [
  { id: 'api-1', alias: 'api', root: '/synthetic/api', available: true },
  { id: 'old-2', alias: '', root: '/Volumes/Backup/old-clone', available: false },
];
const render = (props: Parameters<typeof RegisteredProjectsSettings>[0]) => String(RegisteredProjectsSettings(props));

describe('HS2-R806FZ App Settings → Projects', () => {
  it('lists each project with its folder as a selectable settings row without a row "…"', () => {
    const markup = render({ state: 'ready', list: projects });
    expect(markup).toContain('Removing one never deletes its files or ticket store.');
    expect(markup).toContain('data-registered-project="api-1"');
    expect(markup).toContain('/synthetic/api');
    // HS2-622N6C: rows select through the shared settings selection, and no row carries its own menu.
    expect(markup).toContain('data-action="select-settings-item"');
    expect(markup).toContain(`data-settings-page="${REGISTERED_PROJECTS_SETTINGS_PAGE}"`);
    expect(markup).toContain('data-settings-item-id="old-2"');
    expect(markup).toContain('data-settings-selectable="true"');
    expect(markup).not.toContain('Actions for api');
    expect(markup).not.toContain('aria-haspopup="menu"');
    expect(markup).not.toContain('Remove from Hot Sheet');
  });

  it('marks a missing folder and names an alias-less project after its folder', () => {
    const markup = render({ state: 'ready', list: projects });
    expect(markup.match(/Folder Missing/g)).toHaveLength(1);
    expect(markup).toContain('data-project-available="false"');
    expect(markup).toContain('data-project-available="true"');
    expect(markup).toContain('folder-x');
    expect(markup).toContain('old-clone');
  });

  it('HS2-622N6C marks selected rows pressed and renders the menu only while open over a selection', () => {
    const selected = render({ state: 'ready', list: projects, selectedIds: ['old-2'] });
    expect(selected.match(/aria-pressed="true"/g)).toHaveLength(1);
    expect(selected.match(/aria-pressed="false"/g)).toHaveLength(1);
    expect(selected).not.toContain('data-registered-projects-menu');

    const open = render({ state: 'ready', list: projects, selectedIds: ['old-2'], menu: { x: 10, y: 20 } });
    expect(open).toContain('data-registered-projects-menu');
    expect(open).toContain('data-context-menu="settings-selection"');
    expect(open).toContain('Remove from Hot Sheet');

    // A menu left open over ids the list no longer holds renders nothing.
    expect(render({ state: 'ready', list: projects, selectedIds: ['gone'], menu: { x: 1, y: 1 } })).not.toContain(
      'data-registered-projects-menu',
    );
  });

  it('distinguishes loading, empty, idle, busy, and failed states', () => {
    const loading = render({ state: 'loading' });
    expect(loading).toContain('data-placeholder');
    expect(loading).not.toContain('No projects are registered.');

    expect(render({ state: 'ready', list: [] })).toContain('No projects are registered.');

    const failed = render({ state: 'idle', message: 'Could not load the project list. Down.' });
    expect(failed).toContain('role="alert"');
    expect(failed).not.toContain('data-placeholder');
    expect(failed).not.toContain('No projects are registered.');

    expect(render({ state: 'ready', list: projects, busy: ['api-1'] })).toContain('aria-busy="true"');
  });
});

describe('HS2-622N6C Projects selection menu', () => {
  const menu = (selected: readonly RegisteredProject[]) =>
    String(RegisteredProjectsSettingsMenu({ x: 4, y: 8, selected }));

  it('names one project and removes it', () => {
    const markup = menu([projects[1]!]);
    expect(markup).toContain('Actions for old-clone');
    expect(markup).toContain('Remove from Hot Sheet');
    expect(markup).toContain('data-action="remove-registered-project"');
    expect(markup).toContain('data-project-ids="[&quot;old-2&quot;]"');
  });

  it('counts several projects and removes them together', () => {
    const markup = menu(projects);
    expect(markup).toContain('Actions for 2 Selected Projects');
    expect(markup).toContain('Remove 2 Projects from Hot Sheet');
    expect(markup).toContain('data-project-ids="[&quot;api-1&quot;,&quot;old-2&quot;]"');
  });
});
