import { describe, expect, it } from 'vitest';

import type { SettingProvenance, SettingScope } from './api';
import {
  findTicketGuidanceRow,
  planTicketGuidanceRemove,
  planTicketGuidanceSave,
  ticketGuidanceDefaultScope,
  ticketGuidanceEntries,
  type TicketGuidanceEntry,
  ticketGuidanceResetLabel,
  ticketGuidanceRows,
  ticketGuidanceTagProblem,
  ticketGuidanceTurnOffScope,
  ticketGuidanceWritesShared,
} from './ticket-guidance';

const CATEGORIES = [
  { value: 'task', label: 'Task' },
  { value: 'bug', label: 'Bug' },
  { value: 'investigation', label: 'Investigation' },
];
const BUILT_IN: TicketGuidanceEntry[] = [
  { type: 'category', key: 'task', text: 'built-in task' },
  { type: 'category', key: 'bug', text: 'built-in bug' },
  { type: 'category', key: 'investigation', text: 'built-in investigation' },
  { type: 'category', key: 'concept', text: 'built-in concept' },
];

function provenance(layers: Partial<Record<SettingScope, TicketGuidanceEntry[]>>): SettingProvenance {
  const source = (['local', 'shared', 'global'] as const).find((scope) => layers[scope]) ?? null;
  return {
    key: 'auto_context',
    scopes: ['global', 'shared', 'local'],
    default_scope: 'shared',
    effective: source ? layers[source] : null,
    source,
    layers: { global: layers.global ?? null, shared: layers.shared ?? null, local: layers.local ?? null },
    built_in: BUILT_IN,
  };
}
const tag = (key: string, text: string): TicketGuidanceEntry => ({ type: 'tag', key, text });
const category = (key: string, text: string): TicketGuidanceEntry => ({ type: 'category', key, text });

describe('ticket guidance rows (HS2-6HNKGA)', () => {
  it('lists the project categories from the built-ins and hides other built-in categories', () => {
    const rows = ticketGuidanceRows(provenance({}), CATEGORIES);
    expect(rows.categories.map((row) => [row.key, row.source, row.text, row.off])).toEqual([
      ['task', 'builtin', 'built-in task', false],
      ['bug', 'builtin', 'built-in bug', false],
      ['investigation', 'builtin', 'built-in investigation', false],
    ]);
    expect(rows.tags).toEqual([]);
  });

  it('takes each entry from its most specific layer, names what it overrides, and shows Off', () => {
    const rows = ticketGuidanceRows(
      provenance({
        global: [tag('migration', 'idempotent'), category('bug', 'global bug')],
        shared: [category('bug', 'shared bug'), category('investigation', ''), tag('Security', 'threats')],
        local: [category('task', 'local task')],
      }),
      CATEGORIES,
    );
    expect(rows.categories).toEqual([
      expect.objectContaining({ key: 'task', source: 'local', overrides: 'builtin', text: 'local task' }),
      expect.objectContaining({ key: 'bug', source: 'shared', overrides: 'global', text: 'shared bug' }),
      expect.objectContaining({ key: 'investigation', source: 'shared', off: true, builtIn: 'built-in investigation' }),
    ]);
    // Tags sort case-insensitively and have nothing wider when only one layer holds them.
    expect(rows.tags.map((row) => [row.key, row.source, row.overrides])).toEqual([
      ['migration', 'global', undefined],
      ['Security', 'shared', undefined],
    ]);
  });

  it('shows a configured category that is not a project category, so no configured guidance is hidden', () => {
    const rows = ticketGuidanceRows(
      provenance({ shared: [category('concept', 'mine'), category('x_y', 'z')] }),
      CATEGORIES,
    );
    expect(rows.categories.slice(3).map((row) => [row.key, row.label, row.overrides])).toEqual([
      ['concept', 'Concept', 'builtin'],
      ['x_y', 'X y', undefined],
    ]);
  });

  it('reads malformed layers as empty and finds one row', () => {
    expect(ticketGuidanceEntries({ bad: 'shape' })).toEqual([]);
    expect(ticketGuidanceEntries([{ type: 'tag', key: 'a' }, tag('b', 'c')])).toEqual([tag('b', 'c')]);
    const fresh = provenance({ shared: [tag('ux', 'review')] });
    expect(findTicketGuidanceRow(fresh, CATEGORIES, 'tag', 'ux')?.text).toBe('review');
    expect(findTicketGuidanceRow(fresh, CATEGORIES, 'tag', 'missing')).toBeUndefined();
  });
});

describe('ticket guidance writes (HS2-6HNKGA)', () => {
  it('writes a built-in category override to the chosen scope and keeps other entries', () => {
    const fresh = provenance({ shared: [tag('security', 'threats')] });
    expect(planTicketGuidanceSave(fresh, 'category', 'bug', 'new bug', 'shared')).toEqual([
      { scope: 'shared', value: [tag('security', 'threats'), category('bug', 'new bug')] },
    ]);
  });

  it('moves an entry to a wider scope by removing the narrower source, and keeps a wider source', () => {
    const fresh = provenance({ shared: [category('bug', 'shared')], local: [category('bug', 'local')] });
    expect(planTicketGuidanceSave(fresh, 'category', 'bug', 'edited', 'shared')).toEqual([
      { scope: 'shared', value: [category('bug', 'edited')] },
      { scope: 'local', value: undefined },
    ]);
    const shared = provenance({ shared: [category('bug', 'shared'), tag('a', 'b')] });
    expect(planTicketGuidanceSave(shared, 'category', 'bug', 'here', 'local')).toEqual([
      { scope: 'local', value: [category('bug', 'here')] },
    ]);
    expect(planTicketGuidanceSave(shared, 'category', 'bug', 'x', 'global')).toEqual([
      { scope: 'global', value: [category('bug', 'x')] },
      { scope: 'shared', value: [tag('a', 'b')] },
    ]);
  });

  it('refuses a scope the setting does not allow', () => {
    const narrow = { ...provenance({}), scopes: ['shared'] as SettingScope[] };
    expect(planTicketGuidanceSave(narrow, 'tag', 'a', 'b', 'local')).toEqual([]);
  });

  it('removes only the source entry, deleting the key when its layer empties', () => {
    const fresh = provenance({ global: [tag('a', 'g')], shared: [tag('a', 's'), tag('b', 'kept')] });
    expect(planTicketGuidanceRemove(fresh, 'tag', 'a')).toEqual([{ scope: 'shared', value: [tag('b', 'kept')] }]);
    expect(planTicketGuidanceRemove(provenance({ local: [tag('a', 'l')] }), 'tag', 'a')).toEqual([
      { scope: 'local', value: undefined },
    ]);
    expect(planTicketGuidanceRemove(provenance({}), 'category', 'bug')).toEqual([]);
  });

  it('turns off in the row scope for this project, never machine-wide', () => {
    expect(ticketGuidanceTurnOffScope({ source: 'local' })).toBe('local');
    expect(ticketGuidanceTurnOffScope({ source: 'shared' })).toBe('shared');
    expect(ticketGuidanceTurnOffScope({ source: 'global' })).toBe('shared');
    expect(ticketGuidanceTurnOffScope({ source: 'builtin' })).toBe('shared');
  });

  it('starts Save To at the row scope or the setting default, and names Reset targets', () => {
    const fresh = provenance({});
    expect(ticketGuidanceDefaultScope(fresh)).toBe('shared');
    expect(ticketGuidanceDefaultScope(fresh, { source: 'builtin' })).toBe('shared');
    expect(ticketGuidanceDefaultScope(fresh, { source: 'global' })).toBe('global');
    expect(ticketGuidanceResetLabel('builtin')).toBe('Built-in');
    expect(ticketGuidanceResetLabel('global', 'studio-mac')).toBe('All projects on studio-mac');
    expect(ticketGuidanceWritesShared([{ scope: 'local', value: [] }])).toBe(false);
    expect(ticketGuidanceWritesShared([{ scope: 'shared', value: undefined }])).toBe(true);
  });

  it('refuses a duplicate tag case-insensitively and points at the existing entry', () => {
    const tags = [
      { key: 'security', source: 'shared' as const },
      { key: 'migration', source: 'global' as const },
      { key: 'perf', source: 'local' as const },
    ];
    expect(ticketGuidanceTagProblem(tags, ' Security ')).toBe(
      'security already has guidance, shared with the project. Edit that entry instead.',
    );
    expect(ticketGuidanceTagProblem(tags, 'MIGRATION', 'studio-mac')).toContain('for all projects on studio-mac');
    expect(ticketGuidanceTagProblem(tags, 'perf')).toContain('only on this machine');
    expect(ticketGuidanceTagProblem(tags, 'new-tag')).toBeUndefined();
    expect(ticketGuidanceTagProblem(tags, '  ')).toBeUndefined();
  });
});
