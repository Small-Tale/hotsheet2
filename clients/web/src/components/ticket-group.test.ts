import { describe, expect, it } from 'vitest';

import { TicketGroup } from './ticket-group';
import { TicketGroupContextMenu } from './ticket-group-context-menu';
import { TicketGroupDialog, type TicketGroupDialogState } from './ticket-group-dialog';
import { decodeHiddenTicketSlugs, HIDDEN_TICKET_SLUGS_ATTRIBUTE } from './ticket-selection';

describe('TicketGroup (HS2-WZ3JGZ, HS2-HV8S4Y)', () => {
  it('renders a lowered panel with a case-preserving disclosure header and count', () => {
    const markup = String(
      TicketGroup({ group: 'Board drag & drop', name: 'Board drag & drop', count: 3, scope: 'list', children: [] }),
    );
    expect(markup).toContain('data-component="sunken-panel"');
    expect(markup).toMatch(/data-component="list-header"[^>]*data-size="m"[^>]*data-wrap="true"/);
    expect(markup).toContain('data-action="toggle-ticket-group"');
    expect(markup).toContain('aria-expanded="true"');
    expect(markup).toContain('aria-label="Board drag &amp; drop, 3 tickets"');
    expect(markup).toContain('>Board drag &amp; drop<');
    expect(markup).toContain('data-ticket-drop-group="Board drag &amp; drop"');
    expect(markup).toContain('data-presentation="list"');
    // The toggle names the region it shows and hides.
    const region = /aria-controls="([^"]+)"/.exec(markup)![1];
    expect(markup).toContain(`id="${region}" class="ticket-group__tickets"`);
    expect(markup).not.toContain('data-drop-target');
  });

  it('starts on the rows’ edge and offers a separate overflow button for the group menu (HS2-HKXSB1)', () => {
    const markup = String(TicketGroup({ group: '7K3M9P2QXA', name: 'Sprint', count: 2, scope: 'list' }));
    expect(markup).toMatch(/data-component="list-header"[^>]*data-leading-edge="summary-row"/);
    const overflow = /<button[^>]*data-action="open-ticket-group-menu"[^>]*>/.exec(markup)![0];
    expect(overflow).toContain('data-ticket-group="7K3M9P2QXA"');
    expect(overflow).toContain('aria-haspopup="menu"');
    expect(markup).toContain('Sprint Group Actions');
    // The overflow button is its own control, not part of the disclosure toggle.
    expect(overflow).not.toContain('toggle-ticket-group');
    expect(overflow).not.toContain('aria-expanded');
  });

  it('keeps the header and removes the region when collapsed', () => {
    const markup = String(
      TicketGroup({
        group: 'Board',
        name: 'Board',
        count: 1,
        scope: 'started',
        presentation: 'column',
        collapsed: true,
      }),
    );
    expect(markup).toContain('aria-expanded="false"');
    expect(markup).toContain('aria-label="Board, 1 ticket"');
    expect(markup).not.toContain('ticket-group__tickets');
    expect(markup).toContain('data-collapsed="true"');
    expect(markup).toContain('data-presentation="column"');
  });

  it('carries its hidden members’ slugs only while collapsed, for Select All (HS2-3SJ5G8)', () => {
    const props = { group: 'Board', name: 'Board', count: 2, scope: 'started', memberSlugs: ['HS2-A', 'HS2-B'] };
    const collapsed = String(TicketGroup({ ...props, collapsed: true })),
      value = new RegExp(`${HIDDEN_TICKET_SLUGS_ATTRIBUTE}="([^"]*)"`).exec(collapsed)?.[1];
    expect(decodeHiddenTicketSlugs(value?.replaceAll('&quot;', '"'))).toEqual(['HS2-A', 'HS2-B']);
    expect(String(TicketGroup({ ...props, collapsed: false }))).not.toContain(HIDDEN_TICKET_SLUGS_ATTRIBUTE);
  });

  it('keys each column’s copy of a group separately and marks a drop target', () => {
    const list = String(TicketGroup({ group: 'Board', name: 'Board', count: 1, scope: 'list' })),
      column = String(TicketGroup({ group: 'board', name: 'board', count: 1, scope: 'started', dropTarget: true }));
    expect(list).toContain('data-key="ticket-group:list:board"');
    expect(column).toContain('data-key="ticket-group:started:board"');
    expect(/aria-controls="([^"]+)"/.exec(list)![1]).not.toBe(/aria-controls="([^"]+)"/.exec(column)![1]);
    expect(column).toContain('data-drop-target="true"');
    expect(column).toMatch(/data-component="sunken-panel"[^>]*data-outlined="true"/);
    expect(list).not.toMatch(/data-outlined="true"/);
  });

  it('HS2-CZ3723 carries full and collapsed partial selection on the frame without replacing the drop outline', () => {
    const props = { group: 'Sprint', name: 'Sprint', count: 3, scope: 'list' };
    const full = String(TicketGroup({ ...props, selectedCount: 3, dropTarget: true }));
    const partial = String(TicketGroup({ ...props, selectedCount: 1, collapsed: true }));
    const expanded = String(TicketGroup({ ...props, selectedCount: 1 }));
    const empty = String(TicketGroup({ ...props, count: 0, collapsed: true }));

    expect(full).toMatch(/data-component="sunken-panel"[^>]*data-outlined="true"[^>]*data-selection="all"/);
    expect(full).toMatch(/aria-describedby="([^"]+)"[^]*id="\1" hidden>All tickets selected/);
    expect(partial).toContain('data-selection="some"');
    expect(partial).toMatch(/aria-describedby="([^"]+)"[^]*id="\1" hidden>1 of 3 tickets selected/);
    expect(expanded).toContain('1 of 3 tickets selected');
    expect(expanded).not.toContain('data-selection=');
    expect(empty).not.toMatch(/data-selection=|aria-describedby=/);
  });

  it('identifies an id group by its id and shows its display name (HS2-9KZSD4)', () => {
    const markup = String(TicketGroup({ group: '7K3M9P2QXA', name: 'Sprint', count: 2, scope: 'list' })),
      twin = String(TicketGroup({ group: '8B4N0R3SYB', name: 'Sprint', count: 1, scope: 'list' }));
    expect(markup).toContain('data-key="ticket-group:list:7K3M9P2QXA"');
    expect(markup).toContain('data-ticket-group="7K3M9P2QXA"');
    expect(markup).toContain('data-ticket-drop-group="7K3M9P2QXA"');
    expect(markup).toContain('>Sprint<');
    expect(markup).toContain('aria-label="Sprint group"');
    expect(/aria-controls="([^"]+)"/.exec(markup)![1]).not.toBe(/aria-controls="([^"]+)"/.exec(twin)![1]);
  });
});

describe('TicketGroupDialog (HS2-TX17CM, HS2-8CDFKR)', () => {
  const state = (overrides: Partial<TicketGroupDialogState> = {}): TicketGroupDialogState => ({
    mode: 'new',
    name: '',
    groups: ['Board drag & drop', 'Search syntax'],
    session: 1,
    ...overrides,
  });
  const submit = (markup: string) => /<button[^>]*type="submit"[^>]*>/.exec(markup)![0];

  it('renders nothing when closed', () => {
    expect(String(TicketGroupDialog({}))).toBe('');
  });

  it('asks for a required Group Name and disables Create Group until it is valid', () => {
    const empty = String(TicketGroupDialog({ state: state() }));
    expect(empty).toContain('New Group');
    expect(empty).toContain('Group Name');
    expect(empty).toContain('Create Group');
    expect(empty).toContain('data-dialog-component="ticket-group-dialog"');
    expect(submit(empty)).toContain('disabled');
    // An empty field shows no error text; it is simply not submittable.
    expect(empty).not.toContain('already exists');
    const valid = String(TicketGroupDialog({ state: state({ name: 'Polish' }) }));
    expect(submit(valid)).not.toContain('disabled');
  });

  it('shows an inline duplicate error, compared case-insensitively', () => {
    const markup = String(TicketGroupDialog({ state: state({ name: ' board DRAG &  drop ' }) }));
    expect(markup).toContain('A group named “board DRAG &amp; drop” already exists.');
    expect(markup).toContain('aria-invalid="true"');
    expect(submit(markup)).toContain('disabled');
  });

  it('renames with the current name allowed, and reports busy and failed writes', () => {
    // A rename dialog lists only the other groups' names (HS2-9KZSD4).
    const rename = state({ mode: 'rename', group: '7K3M9P2QXA', name: 'Board drag & drop', groups: ['Search syntax'] }),
      markup = String(TicketGroupDialog({ state: rename }));
    expect(markup).toContain('Rename Group');
    expect(markup).toContain('>Rename<');
    expect(markup).not.toContain('already exists');
    expect(submit(markup)).not.toContain('disabled');
    expect(String(TicketGroupDialog({ state: { ...rename, name: 'search syntax' } }))).toContain('already exists');
    const busy = String(TicketGroupDialog({ state: { ...rename, name: 'Next', busy: true } }));
    expect(submit(busy)).toContain('disabled');
    const failed = String(TicketGroupDialog({ state: { ...rename, name: 'Next', error: 'The store is locked.' } }));
    expect(failed).toMatch(/role="alert"[^>]*>The store is locked\./);
  });

  it('replaces the field per session so it never shows a previous open’s text', () => {
    expect(String(TicketGroupDialog({ state: state({ session: 4 }) }))).toContain('data-key="ticket-group-name-4"');
  });
});

describe('TicketGroupContextMenu (HS2-8CDFKR)', () => {
  it('offers Rename Group and Ungroup for the group it was opened on', () => {
    const markup = String(TicketGroupContextMenu({ x: 10, y: 20, group: 'Board' }));
    expect(markup).toContain('data-context-menu="ticket"');
    expect(markup).toContain('aria-label="Board Group Actions"');
    expect(markup).toMatch(/data-action="rename-ticket-group"/);
    expect(markup).toMatch(/data-action="ungroup-ticket-group"/);
    expect(markup.match(/data-ticket-group="Board"/g)).toHaveLength(3);
    expect(markup).not.toContain('aria-disabled="true"');
  });

  it('offers Move Group to › each other status column only in a board column (HS2-4AYKJK)', () => {
    const list = String(TicketGroupContextMenu({ x: 0, y: 0, group: 'Board' })),
      column = String(
        TicketGroupContextMenu({
          x: 0,
          y: 0,
          group: 'Board',
          scope: 'started',
          moveTargets: ['not_started', 'completed'],
        }),
      );
    expect(list).not.toContain('Move Group to');
    expect(column).toContain('Move Group to');
    expect(column.match(/data-action="move-ticket-group"/g)).toHaveLength(2);
    expect(column).toContain('data-ticket-move-status="not_started"');
    expect(column).toContain('data-ticket-move-status="completed"');
    expect(column).not.toContain('data-ticket-move-status="started"');
    const blocked = String(
      TicketGroupContextMenu({
        x: 0,
        y: 0,
        group: 'Board',
        scope: 'started',
        moveTargets: ['completed'],
        moveDisabledReason: 'No updates',
      }),
    );
    expect(blocked).toContain('aria-disabled="true"');
  });

  it('makes a board column group draggable as a whole, never a list group (HS2-4AYKJK)', () => {
    const board = String(
        TicketGroup({ group: 'B', name: 'B', count: 1, scope: 'started', draggable: true, children: [] }),
      ),
      list = String(TicketGroup({ group: 'B', name: 'B', count: 1, scope: 'list', children: [] }));
    expect(board).toMatch(/data-component="ticket-group"[^>]*draggable="true"/);
    expect(list).not.toContain('draggable="true"');
  });

  it('leads with Select All in Group for the container it was opened on (HS2-EYEGDQ)', () => {
    const list = String(TicketGroupContextMenu({ x: 0, y: 0, group: 'Board' })),
      column = String(TicketGroupContextMenu({ x: 0, y: 0, group: 'Board', scope: 'started' }));
    expect(list).toContain('Select All in Group');
    expect(list).toMatch(
      /data-action="select-ticket-group"[^>]*data-ticket-group="Board"[^>]*data-ticket-group-scope="list"|data-ticket-group-scope="list"[^>]*data-action="select-ticket-group"/,
    );
    expect(column).toContain('data-ticket-group-scope="started"');
    expect(list.indexOf('Select All in Group')).toBeLessThan(list.indexOf('Rename Group'));
  });

  it('offers Merge Duplicate Groups only for a duplicate, labeled by display name (HS2-9KZSD4)', () => {
    const plain = String(TicketGroupContextMenu({ x: 0, y: 0, group: '7K3M9P2QXA', name: 'Sprint' })),
      duplicate = String(TicketGroupContextMenu({ x: 0, y: 0, group: '7K3M9P2QXA', name: 'Sprint', mergeable: true }));
    expect(plain).not.toContain('merge-ticket-groups');
    expect(plain).toContain('aria-label="Sprint Group Actions"');
    expect(duplicate).toMatch(/data-action="merge-ticket-groups"/);
    expect(duplicate).toContain('Merge Duplicate Groups');
    expect(duplicate.match(/data-ticket-group="7K3M9P2QXA"/g)).toHaveLength(4);
  });

  it('disables both changes with the reason when the provider cannot group, but still selects', () => {
    const reason = 'One or more selected ticket providers do not support groups.',
      markup = String(TicketGroupContextMenu({ x: 0, y: 0, group: 'Board', disabledReason: reason }));
    expect(markup.match(/aria-disabled="true"/g)).toHaveLength(2);
    expect(markup).not.toMatch(/data-action="select-ticket-group"[^>]*aria-disabled="true"/);
    expect(markup).toContain(`title="${reason}"`);
  });
});
