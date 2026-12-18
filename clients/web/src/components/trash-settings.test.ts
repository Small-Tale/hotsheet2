import { describe, expect, it } from 'vitest';

import { trashDraftIsDirty, trashPurgeHint, TrashSettings } from './trash-settings';

describe('TrashSettings', () => {
  it('renders a positive whole-day shared retention control with recovery context', () => {
    const markup = String(
      TrashSettings({ days: 30, feedback: { saveError: 'Enter a positive whole number of days.' } }),
    );
    expect(markup).toContain('data-action="save-trash-settings"');
    expect(markup).toMatch(/<input[^>]*name="trash-cleanup-days"[^>]*type="number"[^>]*value="30"/);
    expect(markup).toContain('required');
    expect(markup).toContain('aria-label="Keep Deleted Tickets for (Days)"');
    expect(markup).toContain('The default is 30 days');
    expect(markup).toContain('Git history keeps every purged ticket file');
    expect(markup).toContain('Enter a positive whole number of days.');
    expect(markup).toContain('data-role="trash-retention-save-error"');
    expect(markup).not.toContain('role="status"');
    expect(markup).toContain('data-component="list"');
    expect(markup).toContain('data-component="row"');
    expect(markup).toContain('data-component="text"');
    // A Kerf List flex item bounds the field; there is no stylesheet (HS2-J7BTAG).
    expect(markup).toMatch(
      /<div class="kui-list" data-component="list"[^>]*style="[^"]*0 1 (?:20rem|320px)[^"]*"[^>]*><label[^>]*data-component="text-field"/u,
    );
    expect(markup).not.toContain('trash-settings__days');
  });

  it('puts "Apply Now" beside the field and enables it only for an unapplied value (HS2-KPD942)', () => {
    const clean = String(TrashSettings({ days: 30 }));
    expect(clean).toMatch(
      /<button(?=[^>]*type="submit")(?=[^>]*data-tone="brand")(?=[^>]*disabled)[^>]*>[^]*Apply Now<\/span><\/button>/,
    );
    expect(clean).not.toContain('Save retention');
    expect(clean).not.toContain('data-role="trash-purge-hint"');
    const same = String(TrashSettings({ days: 30, draft: { value: ' 30 ', purgeCount: 4 } }));
    expect(same).not.toContain('data-role="trash-purge-hint"');
    const dirty = String(TrashSettings({ days: 30, draft: { value: '7', purgeCount: 3 } }));
    expect(dirty).toContain('value="7"');
    expect(dirty).not.toMatch(/<button(?=[^>]*type="submit")(?=[^>]*disabled)/);
    expect(dirty).toContain('data-dirty="true"');
    expect(dirty).toContain('3 tickets in Trash will be purged');
    expect(dirty).not.toContain('trash-retention-leave-dialog');
  });

  it('asks to apply or revert an unapplied value when navigation is held (HS2-F55956)', () => {
    const markup = String(TrashSettings({ days: 30, draft: { value: '1', purgeCount: 1, leaving: true } }));
    expect(markup).toContain('data-dialog-component="trash-retention-leave-dialog"');
    expect(markup).toContain('You changed Trash retention to 1 day but');
    expect(markup).toContain('1 ticket in Trash will be purged');
    expect(markup).toContain('data-action="revert-trash-settings"');
    expect(markup).toContain('Revert to 30 days');
    expect(markup).toContain('data-action="apply-leaving-trash-settings"');
    // A held navigation whose draft matches the applied value needs no question.
    expect(String(TrashSettings({ days: 30, draft: { value: '30', leaving: true } }))).not.toContain(
      'trash-retention-leave-dialog',
    );
  });

  it('HS2-FPJ3TC presents read states separately and keeps one apply reason inside the open leave dialog', () => {
    const reason = 'This project is read-only.';
    const loading = String(TrashSettings({ days: 30, feedback: { loading: true, saveError: reason } }));
    // HS2-R9EDXN: section status lines are block copy, so they keep the heading's item inset.
    expect(loading).toMatch(/<p[^>]*role="status"[^>]*>Loading…<\/p>/);
    expect(loading).toContain(reason);
    const dialog = String(
      TrashSettings({
        days: 30,
        draft: { value: '7', leaving: true },
        feedback: { readError: 'Retention settings are unavailable.', saveError: reason },
      }),
    );
    expect(dialog).toContain('data-role="trash-retention-read-error"');
    expect(dialog).toContain('Retention settings are unavailable.');
    expect(dialog.match(/data-role="trash-retention-save-error"/g)).toHaveLength(1);
    expect(dialog.indexOf('data-role="trash-retention-save-error"')).toBeGreaterThan(
      dialog.indexOf('data-dialog-component="trash-retention-leave-dialog"'),
    );
  });

  it('formats the purge hint and dirty check', () => {
    expect(trashPurgeHint(undefined)).toBe('');
    expect(trashPurgeHint(0)).toBe('');
    expect(trashPurgeHint(1)).toBe('1 ticket in Trash will be purged');
    expect(trashPurgeHint(12)).toBe('12 tickets in Trash will be purged');
    expect(trashDraftIsDirty(30)).toBe(false);
    expect(trashDraftIsDirty(30, { value: '30' })).toBe(false);
    expect(trashDraftIsDirty(30, { value: '' })).toBe(true);
    expect(trashDraftIsDirty(30, { value: '14' })).toBe(true);
  });
});
