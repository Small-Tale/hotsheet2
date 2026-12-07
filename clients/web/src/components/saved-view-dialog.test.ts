import { existsSync } from 'node:fs';

import { describe, expect, it } from 'vitest';

import { createTicketSearchModel, replaceTicketSearch } from '../ticket-search-model';
import { SavedViewDeleteDialog } from './saved-view-delete-dialog';
import { SavedViewDialog } from './saved-view-dialog';

/** A Kerf-managed query model: `text` committed through the app parser, `typing` left as trailing text. */
function queryModel(text = '', typing = '', tags: readonly string[] = ['design', 'docs', 'server']) {
  const model = createTicketSearchModel({ tags: () => tags });
  if (text) replaceTicketSearch(model, text);
  if (typing) model.edit({ query: `${model.state.value.query}${typing}`, tokens: model.state.value.tokens });
  return model;
}

describe('SavedViewDialog', () => {
  it('lays the query out as a Kerf form field beside the name input, not a toolbar (HS2-E40KC0)', () => {
    // Kerf's form-field presentation owns the label, inset, and full width; the dialog has no component CSS.
    expect(existsSync(new URL('./saved-view-dialog.css', import.meta.url))).toBe(false);
    const markup = String(SavedViewDialog({ open: true, name: 'Needs docs', searchModel: queryModel('tag:docs') }));
    expect(markup).not.toContain('kui-toolbar');
    expect(markup).not.toContain('saved-view-dialog__query-toolbar');
    // A Kerf List stacks the form field and its surface state (HS2-4GX2YS).
    const field = markup.match(/<div[^>]*ticket-search-form-field[^>]*>/u)?.[0] ?? '';
    expect(field).toContain('data-component="list"');
    expect(field).toContain('data-ticket-search-for="saved-view-query"');
    expect(markup).toContain('data-presentation="form-field"');
    expect(markup).toMatch(
      /<div class="kui-search-field__field-label" id="saved-view-query-label"[^>]*>Search query<span class="kui-search-field__field-required" aria-hidden="true">\*<\/span>/,
    );
    expect(markup).toContain('aria-labelledby="saved-view-query-label"');
    expect(markup).toContain('aria-describedby="saved-view-query-hint"');
    expect(markup).toContain('aria-required="true"');
    expect(markup).toContain('Use the same words, fields, operators, and filter chips as ticket search.');
  });
  it('collects a shared view name in the standard tokenized query editor', () => {
    const markup = String(
      SavedViewDialog({
        open: true,
        name: 'Needs docs',
        searchModel: queryModel('tag:docs', ' AND NOT status:completed tag:d'),
        helpOpen: true,
      }),
    );
    expect(markup).toContain('data-dialog-component="saved-view-dialog"');
    // The shared ticket search brings tag completion and syntax help into the dialog (HS2-N5G6JS).
    expect(markup).not.toContain('workspace-header__search-group');
    expect(markup).toContain('aria-label="Search Syntax Help"');
    // The help surface is a Kerf anchored surface hosted in the dialog (KF-F52T5D, HS2-8TE69P); the
    // field renders only its state marker, never an in-flow surface.
    expect(markup).not.toContain('ticket-search-surfaces');
    expect(markup).toContain(
      '<span hidden data-ticket-search-surface-state data-ticket-search-for="saved-view-query" data-surfaces-open="true" data-date-prefix="" data-help-open="true">',
    );
    // Kerf's tag completion excludes the committed chip (HS2-5JXBQY).
    expect(markup).toContain('data-search-field-suggestion="tag:design"');
    expect(markup).not.toContain('data-search-field-suggestion="tag:docs"');
    expect(markup).not.toContain('data-search-field-suggestion="tag:server"');
    expect(markup).toContain('data-action="clear-ticket-search"');
    expect(markup).toContain('aria-label="Clear search query"');
    expect(markup).toContain('name="saved-view-name"');
    expect(markup).toContain('name="saved-view-query"');
    expect(markup).toContain('data-search-field-editor="saved-view-query"');
    expect(markup).toContain('data-component="search-field-token"');
    expect(markup).toContain('data-token-value="tag:docs"');
    expect(markup).toContain('Everyone using this ticket store will see it.');
    expect(markup).toContain('data-action="save-saved-view"');
    expect(markup).toContain('data-component="list"');
    expect(markup).toContain('data-gap="true"');
    expect(markup).toContain('data-component="row"');
    expect(markup).toContain('data-h-align="right"');
  });

  it('keeps validation feedback in the dialog and locks controls while saving', () => {
    const markup = String(
      SavedViewDialog({
        open: true,
        name: '',
        searchModel: queryModel(),
        busy: true,
        error: 'That name is already in use.',
      }),
    );
    expect(markup).toContain('role="alert"');
    expect(markup).toContain('That name is already in use.');
    expect(markup.match(/disabled/g)?.length).toBeGreaterThanOrEqual(3);
    expect(markup).toContain('Creating…');
  });

  it('edits both the shared view name and tokenized query', () => {
    const markup = String(
      SavedViewDialog({
        open: true,
        mode: 'rename',
        name: 'Needs docs',
        searchModel: queryModel('tag:docs'),
      }),
    );
    expect(markup).toContain('label="Edit View"');
    expect(markup).toContain('Change the shared view name or search query.');
    expect(markup).toContain('name="saved-view-query"');
    expect(markup).toContain('data-action="edit-ticket-search-token"');
  });

  it('retains one native name autofocus target through opening, edits, busy, close, rename, and reset', () => {
    for (const state of [
      { open: false, name: '', searchModel: queryModel() },
      { open: true, name: '', searchModel: queryModel() },
      { open: true, name: '', searchModel: queryModel('before is:active after') },
      { open: true, name: 'Draft', searchModel: queryModel('before after'), busy: true },
      { open: true, name: 'Draft', searchModel: queryModel('before after'), error: 'Try another name.' },
      { open: false, name: 'Draft', searchModel: queryModel('before after') },
      { open: true, mode: 'rename' as const, name: 'Shared view', searchModel: queryModel('tag:docs') },
      { open: false, name: '', searchModel: queryModel() },
      { open: true, name: '', searchModel: queryModel() },
    ]) {
      const markup = String(SavedViewDialog(state));
      expect(markup.match(/autofocus/g)).toHaveLength(1);
      expect(markup).toMatch(/<input[^>]*name="saved-view-name"[^>]*autofocus/);
      // The native Kerf dialog declares its state; the controlled-open pass opens it modally, so the
      // template never sets the non-modal `open` attribute itself (HS2-BH7NZ4).
      const dialogStart = markup.indexOf('<dialog'),
        host = markup.slice(dialogStart, markup.indexOf('>', dialogStart) + 1);
      expect(host).toContain(`data-controlled-open="${String(state.open)}"`);
      expect(/\sopen(?:[\s=>])/.test(host)).toBe(false);
      expect(markup).toContain(`value="${state.name}"`);
      expect(markup).toContain('data-search-field-editor="saved-view-query"');
    }
  });

  it('confirms shared deletion without implying tickets are removed', () => {
    const markup = String(SavedViewDeleteDialog({ open: true, name: 'Needs docs' }));
    expect(markup).toContain('data-dialog-component="saved-view-delete-dialog"');
    expect(markup).toContain('Tickets are not affected.');
    expect(markup).toContain('data-action="confirm-delete-saved-view"');
    expect(markup).toContain('data-component="list"');
    expect(markup).toContain('data-component="text"');
  });
});
