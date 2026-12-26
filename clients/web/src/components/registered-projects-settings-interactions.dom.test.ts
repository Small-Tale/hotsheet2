import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { RegisteredProjects } from '../features/registered-projects';
import { EMPTY_SETTINGS_SELECTION, type SettingsSelection } from '../settings-selection';
import {
  APP_SCOPED_SETTINGS_PAGES,
  resetSettingsSelections,
  setSettingsSelection,
  settingsPageSelection,
  settingsSelectionMenu,
  settingsSelectionMenuOf,
  settingsSelectionOf,
} from '../settings-selection-state';
import { REGISTERED_PROJECTS_SETTINGS_PAGE } from './registered-projects-settings';
import { registeredProjectIdsOf, wireRegisteredProjectsSettings } from './registered-projects-settings-interactions';
import { wireSettingsSelection } from './settings-selection-interactions';

const PAGE = REGISTERED_PROJECTS_SETTINGS_PAGE;
let root: HTMLElement;
beforeEach(() => {
  root = document.createElement('div');
  document.body.append(root);
});
afterEach(() => {
  document.body.replaceChildren();
  resetSettingsSelections();
});

const row = (id: string) =>
  `<div data-registered-project="${id}" data-settings-selectable="true" data-settings-page="${PAGE}" data-settings-item-id="${id}">
     <button type="button" data-action="select-settings-item">${id}</button></div>`;

describe('HS2-622N6C App Settings → Projects interactions', () => {
  it('removes the ids a Remove from Hot Sheet entry carries, one or several', () => {
    const removeMany = vi.fn(() => Promise.resolve(0));
    const dispose = wireRegisteredProjectsSettings(root, { removeMany } as unknown as RegisteredProjects);
    root.innerHTML = `
      <button type="button" data-action="remove-registered-project" data-project-ids='["api-1"]'>one</button>
      <button type="button" data-action="remove-registered-project" data-project-ids='["api-1","old-2"]'>two</button>
      <button type="button" data-action="remove-registered-project" data-project-ids='not json'>bad</button>
      <button type="button" data-action="remove-registered-project">none</button>`;
    for (const button of root.querySelectorAll('button')) button.click();
    expect(removeMany.mock.calls).toEqual([[['api-1']], [['api-1', 'old-2']]]);
    dispose();
    root.querySelector('button')?.click();
    expect(removeMany).toHaveBeenCalledTimes(2);
  });

  it('reads only string ids from the entry', () => {
    const entry = document.createElement('button');
    entry.dataset.projectIds = JSON.stringify(['a', 3, '', 'b']);
    expect(registeredProjectIdsOf(entry)).toEqual(['a', 'b']);
    entry.dataset.projectIds = '{"a":1}';
    expect(registeredProjectIdsOf(entry)).toEqual([]);
  });

  it('selects rows and opens the selection menu through the shared settings selection', () => {
    let selection: SettingsSelection = EMPTY_SETTINGS_SELECTION;
    const opened: string[] = [];
    const dispose = wireSettingsSelection(root, {
      items: () => ['api-1', 'old-2', 'web-3'],
      selection: () => selection,
      select: (_page, next) => {
        selection = next;
      },
      openMenu: (page) => opened.push(page),
      currentPage: () => PAGE,
    });
    root.innerHTML = row('api-1') + row('old-2') + row('web-3');
    const button = (id: string) => root.querySelector<HTMLElement>(`[data-settings-item-id="${id}"] button`)!;
    button('api-1').click();
    expect(selection.ids).toEqual(['api-1']);
    button('web-3').dispatchEvent(new MouseEvent('click', { bubbles: true, shiftKey: true }));
    expect(selection.ids).toEqual(['api-1', 'old-2', 'web-3']);
    // A right-click inside the selection keeps it; outside, it selects just that row.
    button('old-2').dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
    expect(selection.ids).toEqual(['api-1', 'old-2', 'web-3']);
    button('api-1').click();
    button('web-3').dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true }));
    expect(selection.ids).toEqual(['web-3']);
    expect(opened).toEqual([PAGE, PAGE]);
    dispose();
  });
});

describe('HS2-622N6C app-scoped settings selection', () => {
  it('keeps one Projects selection across projects while project pages stay per project', () => {
    expect(APP_SCOPED_SETTINGS_PAGES.has(PAGE)).toBe(true);
    setSettingsSelection('alpha', PAGE, { ids: ['api-1'], anchor: 'api-1' });
    expect(settingsSelectionOf('beta', PAGE).ids).toEqual(['api-1']);
    expect(settingsPageSelection('beta', PAGE)).toEqual({ noun: 'Projects', count: 1 });

    setSettingsSelection('alpha', 'groups', { ids: ['g1'] });
    expect(settingsSelectionOf('beta', 'groups').ids).toEqual([]);
  });

  it('matches an open Projects menu from any project, and a groups menu only in its own', () => {
    settingsSelectionMenu.value = { x: 1, y: 2, projectId: 'alpha', page: PAGE };
    expect(settingsSelectionMenuOf('beta', PAGE)).toBe(settingsSelectionMenu.value);
    expect(settingsSelectionMenuOf('beta', 'groups')).toBeUndefined();
    settingsSelectionMenu.value = { x: 1, y: 2, projectId: 'alpha', page: 'groups' };
    expect(settingsSelectionMenuOf('alpha', 'groups')).toBe(settingsSelectionMenu.value);
    expect(settingsSelectionMenuOf('beta', 'groups')).toBeUndefined();
    expect(settingsSelectionMenuOf('alpha', PAGE)).toBeUndefined();
  });
});
