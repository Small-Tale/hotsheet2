import { describe, expect, it } from 'vitest';

import type { CheckoutGroupSummary } from '../server-response-parsers';
import { defined } from '../test-defined';
import { TicketGroupMergeDialog } from './ticket-group-merge-dialog';
import { TicketGroupOperationBanner } from './ticket-group-operation-banner';
import { legacyTicketGroupTitle, TicketGroupSettings, ticketGroupShortId } from './ticket-group-settings';
import { TicketGroupSettingsMenu } from './ticket-group-settings-menu';

const group = (id: string, name: string, count: number, extra: Partial<CheckoutGroupSummary> = {}) => ({
  id,
  name,
  count,
  named: true,
  legacy: false,
  duplicate: false,
  ...extra,
});
const groups = [
  group('01M7P6A000', 'Launch readiness', 18),
  group('01M7P6B000', 'Design system', 7),
  group('01M7P6C000', 'Future work', 0),
];

describe('TicketGroupSettings (HS2-GXKX1Q)', () => {
  it('lists every group with its icon and a count chip after the name, as selectable list items', () => {
    const markup = String(TicketGroupSettings({ groups }));
    expect(markup).toContain('data-component="ticket-group-settings"');
    expect(markup).toContain('All project groups appear here, including empty ones.');
    expect(markup).toContain('Deleting a group keeps its tickets and removes their group assignment.');
    // Rows keep the list's order; an empty group shows a 0 chip.
    const rows = [...markup.matchAll(/data-group-row="" data-group-id="([^"]+)"/g)].map((match) => match[1]);
    expect(rows).toEqual(['01M7P6A000', '01M7P6B000', '01M7P6C000']);
    expect(markup).toMatch(
      /data-lucide="folder-kanban"[\s\S]*>Launch readiness<[\s\S]*data-group-count="18"[^>]*>[\s\S]*18/,
    );
    expect(markup).toMatch(/>Future work<[\s\S]*data-group-count="0"/);
    // HS2-BR75V8: a row's action selects it; the accessible name carries the count.
    expect(markup.match(/data-action="select-settings-item"/g) ?? []).toHaveLength(3);
    expect(markup).toContain('aria-label="Launch readiness, 18 tickets"');
    expect(markup).toContain('aria-label="Design system, 7 tickets"');
    expect(markup).toContain('data-settings-page="groups"');
    expect(markup).toContain('data-settings-item-id="01M7P6B000"');
    // HS2-CK4088: no row "…" menu; the selection menu is closed.
    expect(markup).not.toContain('Group Actions');
    expect(markup).not.toContain('data-action="view-group-tickets"');
    expect(markup).not.toContain('data-context-menu');
    // HS2-MM4VN2: the shared white settings list. HS2-XAVQH2: it is Kerf's grouped List on the page
    // surface, which draws the separators and insets a focused row's ring inside its clip, so rows
    // carry no divider of their own.
    expect(markup).toContain('class="settings-item-list"');
    expect(markup).toMatch(
      /data-presentation="grouped"[^>]*data-surface="base"|data-surface="base"[^>]*data-presentation="grouped"/u,
    );
    expect(markup).not.toMatch(/data-divider="before"/);
    // No duplicate: no short id.
    expect(markup).not.toContain('01M7P6A<');
  });

  it('HS2-BR75V8 paints the selected rows pressed', () => {
    const markup = String(TicketGroupSettings({ groups, selectedIds: ['01M7P6A000', '01M7P6C000'] }));
    const row = (id: string) => new RegExp(`<[^>]*data-group-id="${id}"[^>]*>`).exec(markup)?.[0] ?? '';
    expect(row('01M7P6A000')).toContain('aria-pressed="true"');
    expect(row('01M7P6B000')).not.toContain('aria-pressed="true"');
    expect(row('01M7P6C000')).toContain('aria-pressed="true"');
  });

  it('HS2-CK4088 renders the selection menu only while it is open on a selection', () => {
    const menu = { x: 10, y: 20 };
    expect(String(TicketGroupSettings({ groups, menu }))).not.toContain('data-context-menu');
    const open = String(TicketGroupSettings({ groups, selectedIds: ['01M7P6B000'], menu }));
    expect(open).toContain('data-context-menu="settings-selection"');
    expect(open).toContain('Design system Group Actions');
    // A selected id the list no longer has is ignored.
    expect(String(TicketGroupSettings({ groups, selectedIds: ['gone'], menu }))).not.toContain('data-context-menu');
  });

  it('tells same-named groups apart by short id', () => {
    const markup = String(
      TicketGroupSettings({
        groups: [
          group('01M7P6A000', 'Launch readiness', 18, { duplicate: true }),
          group('01M7P6B000', 'Launch readiness', 3, { duplicate: true }),
        ],
      }),
    );
    expect(ticketGroupShortId('01M7P6A000')).toBe('01M7P6A');
    expect(markup).toContain('>01M7P6A<');
    expect(markup).toContain('>01M7P6B<');
  });

  it('shows loading, empty, error, and busy states', () => {
    expect(String(TicketGroupSettings({}))).toContain('Loading Ticket Groups…');
    const empty = String(TicketGroupSettings({ groups: [] }));
    expect(empty).toContain('No Ticket Groups Yet');
    expect(empty).not.toContain('data-group-row');
    const failed = String(TicketGroupSettings({ groups, error: 'The server is unreachable.' }));
    expect(failed).toMatch(/role="alert"[^>]*>[\s\S]*The server is unreachable\./);
    expect(failed).toContain('data-group-row');
    // A running merge or delete disables its own row only.
    const busy = String(TicketGroupSettings({ groups, busyGroups: ['01M7P6B000'] }));
    const row = (id: string) => new RegExp(`data-group-id="${id}"[^>]*>`).exec(busy)?.[0] ?? '';
    expect(busy.match(/aria-busy="true"/g) ?? []).toHaveLength(1);
    expect(row('01M7P6A000')).not.toContain('aria-busy');
  });
});

describe('TicketGroupSettings legacy-group notice (HS2-9MDX5N)', () => {
  const board = group('Board drag', 'Board drag', 4, { legacy: true }),
    search = group('Search syntax', 'Search syntax', 2, { legacy: true });
  const notice = (markup: string) =>
    /<[^>]*data-legacy-group-notice="[^"]*"[\s\S]*?Migrate Groups…[\s\S]*?<\/button>/.exec(markup)?.[0] ?? '';

  it('shows no notice while no listed group is legacy, nor while loading or empty', () => {
    for (const props of [{ groups }, {}, { groups: [] }])
      expect(String(TicketGroupSettings(props))).not.toContain('data-legacy-group-notice');
  });

  it('offers Migrate Groups… in an info notice above the rows while legacy groups remain', () => {
    const markup = String(TicketGroupSettings({ groups: [board, search, ...groups] }));
    const banner = notice(markup);
    expect(banner).toContain('data-legacy-group-notice="2"');
    expect(banner).toContain('data-tone="info"');
    expect(banner).toContain('2 groups still use stored names');
    expect(banner).toContain('Tickets keep their groups.');
    expect(banner).toContain('data-lucide="folder-sync"');
    expect(banner).toMatch(/<button[^>]*data-action="migrate-settings-groups"[^>]*>/);
    expect(banner).not.toMatch(/<button[^>]*data-action="migrate-settings-groups"[^>]*disabled/);
    // The notice sits above the rows, and the legacy rows are still listed.
    expect(markup.indexOf('data-legacy-group-notice')).toBeLessThan(markup.indexOf('data-group-row'));
    expect(markup).toContain('data-group-id="Board drag"');
    expect(markup).not.toContain('data-legacy-group-error');
  });

  it('names a single legacy group', () => {
    expect(legacyTicketGroupTitle([board])).toBe('“Board drag” still uses a stored name');
    expect(legacyTicketGroupTitle([board, search])).toBe('2 groups still use stored names');
  });

  it('keeps Migrate Groups… mounted but disabled, with the reason, while a group change runs', () => {
    for (const props of [
      { groups: [board, ...groups], busyGroups: [board.id] },
      { groups: [board, ...groups], busyReason: 'Wait for the group change in Alpha to finish.' },
    ]) {
      const banner = notice(String(TicketGroupSettings(props)));
      expect(banner).toMatch(/<button[^>]*data-action="migrate-settings-groups"[^>]*disabled/);
      expect(banner).toContain(props.busyReason ?? 'Wait for the running group change to finish.');
    }
  });

  it('keeps a failed migration beside the notice as an alert', () => {
    const markup = String(
      TicketGroupSettings({ groups: [board, ...groups], migrationError: 'Migrating groups failed: Locked.' }),
    );
    expect(markup).toMatch(/role="alert"[^>]*>[\s\S]*Migrating groups failed: Locked\./);
    // With no legacy group left, there is no notice and no stale failure either.
    expect(String(TicketGroupSettings({ groups, migrationError: 'Migrating groups failed: Locked.' }))).not.toContain(
      'Migrating groups failed',
    );
  });
});

describe('TicketGroupSettingsMenu (HS2-CK4088, HS2-4RBNTY)', () => {
  const at = { x: 10, y: 20 };
  it('offers the one-group commands for a single selection, each naming its group', () => {
    const markup = String(TicketGroupSettingsMenu({ ...at, groups, selected: [defined(groups[1])] }));
    expect(markup).toContain('Design system Group Actions');
    for (const action of [
      'view-group-tickets',
      'rename-settings-group',
      'merge-settings-group',
      'delete-settings-group',
    ])
      expect(markup).toMatch(
        new RegExp(
          `data-action="${action}"[^>]*data-group-id="01M7P6B000"|data-group-id="01M7P6B000"[^>]*data-action="${action}"`,
        ),
      );
    for (const icon of ['list', 'pencil', 'git-merge', 'trash-2']) expect(markup).toContain(`data-lucide="${icon}"`);
    expect(markup).not.toContain('Merge Groups…');
  });

  it('disables Merge into… when there is no other group, and every change while one runs', () => {
    const only = group('01M7P6A000', 'Only', 2);
    expect(String(TicketGroupSettingsMenu({ ...at, groups: [only], selected: [only] }))).toContain(
      'There is no other group to merge into.',
    );
    const busy = String(
      TicketGroupSettingsMenu({
        ...at,
        groups,
        selected: [defined(groups[0])],
        busyReason: 'Wait for the running group change to finish.',
      }),
    );
    expect(busy.match(/Wait for the running group change to finish\./g) ?? []).toHaveLength(2);
  });

  it('HS2-1S8MTK disables Merge and Delete with another project’s reason, for one or several groups', () => {
    const reason = 'Wait for the group change in Alpha to finish.';
    for (const selected of [[defined(groups[0])], [defined(groups[0]), defined(groups[2])]]) {
      const markup = String(TicketGroupSettingsMenu({ ...at, groups, selected, busyReason: reason }));
      expect(markup.match(/Wait for the group change in Alpha to finish\./g) ?? []).toHaveLength(2);
    }
    // The page passes the reason to its menu even when none of its own groups is busy.
    const page = String(
      TicketGroupSettings({ groups, selectedIds: [defined(groups[0]).id], menu: at, busyReason: reason }),
    );
    expect(page.match(/Wait for the group change in Alpha to finish\./g) ?? []).toHaveLength(2);
    expect(page).not.toContain('aria-busy="true"');
    // Without any running change, nothing waits.
    const idle = String(TicketGroupSettings({ groups, selectedIds: [defined(groups[0]).id], menu: at }));
    expect(idle).not.toContain('Wait for');
  });

  it('offers Merge Groups… and Delete Groups… for several selected groups', () => {
    const markup = String(
      TicketGroupSettingsMenu({ ...at, groups, selected: [defined(groups[0]), defined(groups[2])] }),
    );
    expect(markup).toContain('Actions for 2 Selected Groups');
    expect(markup).toContain('Merge Groups…');
    expect(markup).toContain('data-action="merge-selected-settings-groups"');
    expect(markup).toContain('Delete Groups…');
    expect(markup).toContain('data-action="delete-selected-settings-groups"');
    expect(markup).not.toContain('Rename…');
    expect(markup).not.toContain('View tickets');
    // Only name-stored (legacy) groups cannot receive members.
    const legacy = [group('a', 'Old a', 1, { legacy: true }), group('b', 'Old b', 1, { legacy: true })];
    expect(String(TicketGroupSettingsMenu({ ...at, groups: legacy, selected: legacy }))).toContain(
      'Select a group that can receive tickets.',
    );
  });
});

describe('TicketGroupMergeDialog (HS2-GXKX1Q)', () => {
  const state = {
    groups: [{ id: '01M7P6A000', name: 'Launch readiness', count: 18 }],
    destinations: [
      { id: '01M7P6B000', name: 'Design system' },
      { id: '01M7P6D000', name: 'Design system', duplicate: true },
    ],
    into: '01M7P6B000',
    session: 1,
  };
  it('says what moves and that the source is removed, then offers the destinations', () => {
    expect(String(TicketGroupMergeDialog({}))).toBe('');
    const markup = String(TicketGroupMergeDialog({ state }));
    expect(markup).toContain('data-dialog-component="ticket-group-merge-dialog"');
    expect(markup).toContain('Merge group');
    expect(markup).toMatch(/Move 18 tickets from <strong>Launch readiness<\/strong> into another group\./);
    expect(markup).toContain('The source group will be removed.');
    expect(markup).toContain('name="ticket-group-merge-into"');
    expect(markup).toContain('Destination Group');
    expect(markup).toContain('Design system (01M7P6D)');
    expect(markup).toContain('data-action="submit-group-merge"');
    expect(markup).toContain('data-action="cancel-group-merge"');
    expect(markup).toContain('Merge Groups');
    expect(
      String(TicketGroupMergeDialog({ state: { ...state, groups: [{ ...defined(state.groups[0]), count: 1 }] } })),
    ).toContain('Move 1 ticket from');
  });
  it('HS2-4RBNTY merges several selected groups into the one chosen among them', () => {
    const markup = String(
      TicketGroupMergeDialog({
        state: {
          groups: [
            { id: 'a', name: 'Alpha', count: 4 },
            { id: 'b', name: 'Beta', count: 3 },
            { id: 'c', name: 'Gamma', count: 2 },
          ],
          destinations: [
            { id: 'a', name: 'Alpha' },
            { id: 'b', name: 'Beta' },
            { id: 'c', name: 'Gamma' },
          ],
          into: 'b',
          session: 2,
        },
      }),
    );
    expect(markup).toContain('Merge groups');
    // The chosen destination stays; the other two groups' 6 tickets move.
    expect(markup).toContain(
      'Move 6 tickets from the other 2 selected groups into the group you choose. They will be removed.',
    );
    expect(markup).toContain('Merge Into');
    expect(markup).not.toContain('data-group-id=');
    // Empty groups say so rather than moving "0 tickets".
    const empty = String(
      TicketGroupMergeDialog({
        state: {
          groups: [
            { id: 'a', name: 'Alpha', count: 4 },
            { id: 'b', name: 'Beta', count: 0 },
          ],
          destinations: [{ id: 'a', name: 'Alpha' }],
          into: 'a',
          session: 3,
        },
      }),
    );
    expect(empty).toContain('The other selected group has no tickets. It will be removed.');
    expect(empty).not.toContain('Move 0');
  });
  it('disables its controls while busy and shows a failure', () => {
    const busy = String(TicketGroupMergeDialog({ state: { ...state, busy: true, error: 'Merge failed.' } }));
    expect(busy).toMatch(/role="alert"[^>]*>[\s\S]*Merge failed\./);
    expect(busy).toMatch(/type="submit"[^>]*disabled/);
  });
});

describe('TicketGroupOperationBanner (HS2-GXKX1Q)', () => {
  it('shows a running merge or delete as a non-blocking info banner with a progress ring', () => {
    expect(TicketGroupOperationBanner({})).toBeUndefined();
    const markup = String(
      TicketGroupOperationBanner({
        operation: { projectId: 'p', title: 'Merging Launch readiness into Design system' },
      }),
    );
    expect(markup).toContain('data-component="ticket-group-operation-banner"');
    expect(markup).toContain('data-tone="info"');
    expect(markup).toContain('Merging Launch readiness into Design system…');
    expect(markup).toContain('You can keep working');
    expect(markup).toContain('progress-ring');
  });

  it('HS2-1S8MTK names the running project in another project and says its changes wait', () => {
    const operation = { projectId: 'alpha', projectName: 'Alpha', title: 'Deleting 5 groups' };
    const own = String(TicketGroupOperationBanner({ operation, projectId: 'alpha' }));
    expect(own).toContain('Deleting 5 groups…');
    expect(own).not.toContain('in Alpha');
    const other = String(TicketGroupOperationBanner({ operation, projectId: 'beta' }));
    expect(other).toContain('Deleting 5 groups in Alpha…');
    expect(other).toContain('Group merges and deletes in this project wait until it finishes.');
    expect(other).not.toContain('You can keep working');
  });
});
