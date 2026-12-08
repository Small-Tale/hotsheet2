import { describe, expect, expectTypeOf, it } from 'vitest';

import { projectSettingsValue, updateProjectSettingsValue } from './project-settings-state';

describe('project settings state', () => {
  it('keeps project values independent and falls back only for unseen projects', () => {
    type Category = 'sources' | 'commands';
    const empty: Record<string, Category> = {};
    const first = updateProjectSettingsValue(empty, 'alpha', 'commands');
    const both = updateProjectSettingsValue(first, 'beta', 'sources');
    const alpha = projectSettingsValue(both, 'alpha', 'sources');
    expectTypeOf(first).toEqualTypeOf<Record<string, Category>>();
    expectTypeOf(alpha).toEqualTypeOf<Category>();
    expect(alpha).toBe('commands');
    expect(projectSettingsValue(both, 'beta', 'commands')).toBe('sources');
    expect(projectSettingsValue(both, 'gamma', 'sources')).toBe('sources');
    // @ts-expect-error the existing record is the sole source of the accepted value union
    updateProjectSettingsValue(empty, 'gamma', 'columns');
  });

  it('HS2-YAME3D keeps interleaved, repeated, and refilled edits per project without mutating earlier records', () => {
    let values: Record<string, number> = {};
    const history: Record<string, number>[] = [values];
    // Rapid edits interleaved across two projects: the last edit per project wins.
    for (const [project, value] of [
      ['alpha', 1],
      ['beta', 10],
      ['alpha', 2],
      ['alpha', 2],
      ['beta', 11],
      ['alpha', 3],
    ] as const) {
      values = updateProjectSettingsValue(values, project, value);
      history.push(values);
    }
    expect(values).toEqual({ alpha: 3, beta: 11 });
    // Every earlier record is untouched, so a save that captured one still holds what it sent.
    expect(history.map((record) => projectSettingsValue(record, 'alpha', 0))).toEqual([0, 1, 1, 2, 2, 2, 3]);
    expect(history[0]).toEqual({});
    // A zero is a value, not a missing one, and a reset to empty falls back until the next edit.
    values = updateProjectSettingsValue(values, 'alpha', 0);
    expect(projectSettingsValue(values, 'alpha', 5)).toBe(0);
    values = {};
    expect(projectSettingsValue(values, 'alpha', 5)).toBe(5);
    values = updateProjectSettingsValue(values, 'alpha', 4);
    expect(projectSettingsValue(values, 'alpha', 5)).toBe(4);
    expect(projectSettingsValue(values, 'beta', 5)).toBe(5);
  });
});
