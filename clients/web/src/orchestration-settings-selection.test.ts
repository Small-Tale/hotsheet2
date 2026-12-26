import { describe, expect, it } from 'vitest';

import {
  ORCHESTRATION_SELECTION_NOUN,
  orchestrationProjectAddDisabledReason,
  orchestrationToolbarSelection,
} from './orchestration-settings-selection';

describe('HS2-H9ZRQM orchestration toolbar selection', () => {
  it('names neither section while nothing is selected', () => {
    expect(orchestrationToolbarSelection(undefined, [])).toEqual({ ids: [], noun: ORCHESTRATION_SELECTION_NOUN });
  });

  it('acts on the chosen project', () => {
    expect(orchestrationToolbarSelection('web', [])).toEqual({ section: 'projects', ids: ['web'], noun: 'Project' });
  });

  it('acts on the selected templates', () => {
    expect(orchestrationToolbarSelection(undefined, ['a', 'b'])).toEqual({
      section: 'templates',
      ids: ['a', 'b'],
      noun: 'Templates',
    });
  });

  it('prefers the chosen project in the moment both are set', () => {
    expect(orchestrationToolbarSelection('web', ['a']).section).toBe('projects');
  });

  it('then the templates again once the project closes', () => {
    const sequence = [
      orchestrationToolbarSelection(undefined, ['a']),
      orchestrationToolbarSelection('web', []),
      orchestrationToolbarSelection(undefined, ['b']),
      orchestrationToolbarSelection(undefined, []),
    ].map((selection) => selection.section);
    expect(sequence).toEqual(['templates', 'projects', 'templates', undefined]);
  });
});

describe('HS2-H9ZRQM Add Project… pill', () => {
  it('is enabled once the projects have loaded', () => {
    expect(orchestrationProjectAddDisabledReason({ loading: false })).toBeUndefined();
  });

  it('waits for the first read', () => {
    expect(orchestrationProjectAddDisabledReason({ loading: true })).toBe('Projects are loading.');
  });

  it('says why projects cannot be added', () => {
    expect(orchestrationProjectAddDisabledReason({ loading: true, unavailableReason: 'Could not read.' })).toBe(
      'Could not read.',
    );
  });
});
