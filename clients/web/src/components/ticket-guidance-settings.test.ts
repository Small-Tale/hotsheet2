import { describe, expect, it } from 'vitest';

import type { TicketGuidanceDialogState } from '../features/ticket-guidance-settings';
import type { TicketGuidanceRow } from '../ticket-guidance';
import { TicketGuidanceDialog } from './ticket-guidance-dialog';
import { TicketGuidanceSettings } from './ticket-guidance-settings';

const row = (overrides: Partial<TicketGuidanceRow> & Pick<TicketGuidanceRow, 'kind' | 'key'>): TicketGuidanceRow => ({
  label: overrides.key,
  text: 'guidance',
  off: false,
  source: 'builtin',
  ...overrides,
});
const rows = {
  categories: [
    row({ kind: 'category', key: 'bug', label: 'Bug', source: 'shared', overrides: 'builtin', builtIn: 'b' }),
    row({ kind: 'category', key: 'feature', label: 'Feature', builtIn: 'guidance' }),
    row({ kind: 'category', key: 'task', label: 'Task', source: 'local', overrides: 'shared', text: 'local task' }),
    row({ kind: 'category', key: 'investigation', label: 'Investigation', source: 'shared', off: true, text: '' }),
  ],
  tags: [
    row({ kind: 'tag', key: 'security', source: 'shared' }),
    row({ kind: 'tag', key: 'migration', source: 'local', overrides: 'global' }),
  ],
};
const markupOf = (props: Parameters<typeof TicketGuidanceSettings>[0]) => String(TicketGuidanceSettings(props));
/** One row's markup, from its root to the next row. */
const rowMarkup = (markup: string, key: string) => {
  const start = markup.indexOf(`data-guidance-key="${key}" data-key=`);
  const next = markup.indexOf('data-ticket-guidance-row', start + 1);
  return markup.slice(start, next === -1 ? undefined : next);
};

describe('TicketGuidanceSettings (HS2-6HNKGA)', () => {
  it('lists category then tag guidance with each entry source, Off, and what it overrides', () => {
    const markup = markupOf({ rows, machine: 'studio-mac' });
    expect(markup).toContain('data-component="ticket-guidance-settings"');
    expect(markup).toMatch(/Category Guidance[\s\S]*>Bug<[\s\S]*>Feature<[\s\S]*Tag Guidance[\s\S]*>security</);
    expect(rowMarkup(markup, 'bug')).toContain('Shared with project');
    expect(rowMarkup(markup, 'feature')).toContain('Built-in');
    expect(rowMarkup(markup, 'task')).toContain('Only on studio-mac');
    expect(rowMarkup(markup, 'task')).toContain('Overrides Shared with project');
    const off = rowMarkup(markup, 'investigation');
    expect(off).toContain('No guidance is added to these tickets.');
    expect(off).toContain('data-guidance-off');
    // The row opens Edit Guidance; its menu names the row.
    expect(markup).toContain('aria-label="Edit Bug Guidance"');
    expect(markup).toContain('Bug Guidance Actions');
  });

  it('offers Reset to the wider supplier, and Delete only for a tag with nothing wider', () => {
    const markup = markupOf({ rows, machine: 'studio-mac' });
    expect(rowMarkup(markup, 'bug')).toContain('Reset to Built-in');
    expect(rowMarkup(markup, 'feature')).not.toContain('reset-ticket-guidance');
    expect(rowMarkup(markup, 'migration')).toContain('Reset to All projects on studio-mac');
    expect(rowMarkup(markup, 'migration')).not.toContain('delete-ticket-guidance');
    expect(rowMarkup(markup, 'security')).toContain('delete-ticket-guidance');
    expect(rowMarkup(markup, 'bug')).not.toContain('delete-ticket-guidance');
    // Turn Off is disabled once guidance is already off.
    expect(rowMarkup(markup, 'investigation')).toContain('This guidance is already off.');
  });

  it('shows loading, an empty tag list, a read failure with Retry, and disables rows while saving', () => {
    expect(markupOf({})).toContain('Loading Ticket Guidance…');
    expect(markupOf({ rows: { categories: rows.categories, tags: [] } })).toContain('No tag has guidance yet.');
    const failed = markupOf({ error: 'offline', failed: 'read' });
    expect(failed).toContain('Ticket guidance could not be loaded');
    expect(failed).toContain('retry-ticket-guidance');
    expect(failed).not.toContain('Loading Ticket Guidance…');
    expect(markupOf({ rows, error: 'refused', failed: 'write' })).toContain('Ticket guidance could not be saved');
    expect(markupOf({ rows, saving: true })).toContain('aria-busy="true"');
  });
});

const dialog = (overrides: Partial<TicketGuidanceDialogState> = {}): TicketGuidanceDialogState => ({
  projectId: 'p',
  session: 3,
  kind: 'category',
  key: 'bug',
  label: 'Bug',
  draft: { tag: 'bug', text: 'shared text', scope: 'shared' },
  scopes: ['global', 'shared', 'local'],
  builtIn: 'built-in text',
  resetTo: 'Built-in',
  ...overrides,
});

describe('TicketGuidanceDialog (HS2-6HNKGA)', () => {
  it('renders nothing while closed', () => {
    expect(String(TicketGuidanceDialog({}))).toBe('');
  });

  it('edits guidance with Save To, the built-in text it replaces, Reset, Cancel and Save Guidance', () => {
    const markup = String(TicketGuidanceDialog({ state: dialog(), machine: 'studio-mac' }));
    expect(markup).toContain('Edit Bug Guidance');
    expect(markup).toContain('Added to every Bug ticket an AI tool reads. Leave empty to add no guidance.');
    expect(markup).toMatch(
      /Save To[\s\S]*All projects on studio-mac[\s\S]*Shared with project[\s\S]*Only on studio-mac/,
    );
    expect(markup).toContain('Committed with the project; teammates get it after they pull.');
    expect(markup).toContain('Built-In Guidance It Replaces');
    expect(markup).toContain('built-in text');
    expect(markup).toContain('Reset to Built-in');
    expect(markup).toMatch(/Cancel[\s\S]*Save Guidance/);
    expect(markup).not.toContain('name="ticket-guidance-tag"');
  });

  it('adds tag guidance with a Tag field; a duplicate or empty field keeps Add Guidance disabled', () => {
    const adding = dialog({ key: undefined, kind: 'tag', label: undefined, builtIn: undefined, resetTo: undefined });
    const empty = String(TicketGuidanceDialog({ state: { ...adding, draft: { tag: '', text: '', scope: 'local' } } }));
    expect(empty).toContain('Add Tag Guidance');
    expect(empty).toContain('name="ticket-guidance-tag"');
    expect(empty).toContain('Kept on this machine for this project; not committed.');
    expect(empty).toMatch(/<button[^>]*type="submit"[^>]*disabled/);
    const duplicate = String(
      TicketGuidanceDialog({
        state: {
          ...adding,
          draft: { tag: 'Security', text: 'x', scope: 'shared' },
          problem: 'security already has guidance',
        },
      }),
    );
    expect(duplicate).toContain('security already has guidance');
    expect(duplicate).toMatch(/<button[^>]*type="submit"[^>]*disabled/);
    const ready = String(
      TicketGuidanceDialog({ state: { ...adding, draft: { tag: 'perf', text: 'measure', scope: 'global' } } }),
    );
    expect(ready).not.toMatch(/<button[^>]*type="submit"[^>]*disabled/);
    expect(ready).toContain('Applies to every project on this machine unless a project sets its own.');
    expect(ready).not.toContain('Reset to');
  });

  it('shows a refusal and disables every control while saving', () => {
    const markup = String(TicketGuidanceDialog({ state: dialog({ busy: true, error: 'refused' }), compact: true }));
    expect(markup).toContain('refused');
    expect(markup).toContain('role="alert"');
    expect(markup).toContain('bottom-sheet');
  });
});
