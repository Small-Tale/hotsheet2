import { describe, expect, it } from 'vitest';

import {
  AUTOMATIC_TICKET_GROUP_CHOICE,
  CLOSE_TICKET_CONTEXT_ACTION,
  COMPLETED_TICKET_CONTEXT_ACTIONS,
  COPY_TICKET_IDS_CONTEXT_ACTION,
  eventTargetsContextMenu,
  NEW_TICKET_GROUP_CHOICE,
  REMOVE_FROM_GROUP_CONTEXT_ACTION,
  REOPEN_SELECTED_TICKETS_CONTEXT_ACTION,
  REOPEN_TICKET_CONTEXT_ACTION,
  RESTORE_TICKET_CONTEXT_ACTION,
  TICKET_CONTEXT_ACTIONS,
  TicketRowContextMenu,
} from './ticket-row-context-menu';

/** The opening tag of the Kerf PopupMenu item whose leading attributes start with `attribute`. */
const itemTag = (markup: string, attribute: string) => new RegExp(`<button ${attribute}[^>]*>`).exec(markup)?.[0] ?? '';
/** Kerf PopupMenu items disable with `aria-disabled="true"` (Kerf UI 5.0.0-beta.106). */
const disabledItem = (markup: string, attribute: string) => itemTag(markup, attribute).includes('aria-disabled="true"');

describe('TicketRowContextMenu', () => {
  it('uses the composed path so shadow-menu interactions are inside and rows are outside', () => {
    const shadowPart = { matches: () => false };
    const menu = { matches: (selector: string) => selector === '[data-context-menu="ticket"]' };
    expect(eventTargetsContextMenu({ composedPath: () => [shadowPart, menu] })).toBe(true);
    expect(
      eventTargetsContextMenu({
        composedPath: () => [{ matches: (selector: string) => selector === '[data-action="select-ticket-row"]' }],
      }),
    ).toBe(false);
    expect(eventTargetsContextMenu({ composedPath: () => [{}] })).toBe(false);
  });
  it('gives every action a distinct meaningful Lucide icon', () => {
    expect(TICKET_CONTEXT_ACTIONS).toHaveLength(12);
    expect(TICKET_CONTEXT_ACTIONS).toContainEqual(
      expect.objectContaining({ action: 'Create follow-up', iconName: 'git-branch' }),
    );
    expect(new Set(TICKET_CONTEXT_ACTIONS.map((item) => item.iconName)).size).toBe(TICKET_CONTEXT_ACTIONS.length);
    expect(TICKET_CONTEXT_ACTIONS.every((item) => item.icon.length > 0)).toBe(true);
    const markup = String(
      TicketRowContextMenu({
        x: 12,
        y: 24,
        category: 'bug',
        priority: 'high',
        status: 'started',
        canCreateFollowUp: true,
      }),
    );
    for (const item of TICKET_CONTEXT_ACTIONS) expect(markup).toContain(`data-lucide="${item.iconName}"`);
  });

  it('offers Move to Backlog immediately before Archive (HS2-ZEQBMH)', () => {
    const markup = String(TicketRowContextMenu({ x: 0, y: 0, status: 'started' }));
    expect(markup).toContain('data-context-action="Move to Backlog"');
    expect(markup.indexOf('data-context-action="Move to Backlog"')).toBeLessThan(
      markup.indexOf('data-context-action="Archive ticket"'),
    );
  });

  it('HS2-2Z11A5 offers follow-up creation only for one writable source ticket', () => {
    const action = 'data-context-action="Create follow-up"';
    const single = String(TicketRowContextMenu({ x: 0, y: 0, canCreateFollowUp: true }));
    expect(single).toContain(action);
    expect(disabledItem(single, action)).toBe(false);
    expect(
      disabledItem(String(TicketRowContextMenu({ x: 0, y: 0, canCreateFollowUp: true, canBulkUpdate: false })), action),
    ).toBe(true);
    expect(String(TicketRowContextMenu({ x: 0, y: 0, canCreateFollowUp: true, selectionCount: 2 }))).not.toContain(
      action,
    );
    expect(String(TicketRowContextMenu({ x: 0, y: 0, canCreateFollowUp: false }))).not.toContain(action);
  });

  it('copies one ticket ID or the selected ticket IDs through the same shared menu', () => {
    const action = `data-context-action="${COPY_TICKET_IDS_CONTEXT_ACTION.action}"`;
    const single = String(TicketRowContextMenu({ x: 0, y: 0 }));
    expect(single).toContain(action);
    expect(single).toContain('Copy ticket ID');
    expect(single).toContain('data-lucide="clipboard-copy"');
    const multiple = String(TicketRowContextMenu({ x: 0, y: 0, selectionCount: 2, canBulkUpdate: false }));
    expect(multiple).toContain(action);
    expect(multiple).toContain('Copy ticket IDs');
    expect(disabledItem(multiple, action)).toBe(false);
    expect(multiple).not.toContain('data-context-action="Open ticket"');
  });

  it('disables Duplicate with its reason outside the ticket list, leaving the rest enabled (HS2-9WXBGF)', () => {
    const reason = 'Duplicate works on the ticket list’s selection.';
    const standalone = String(
      TicketRowContextMenu({ x: 0, y: 0, status: 'started', duplicateDisabledReason: reason, hideUpNext: true }),
    );
    expect(disabledItem(standalone, 'data-context-action="Duplicate ticket"')).toBe(true);
    expect(standalone).toContain(reason);
    expect(disabledItem(standalone, 'data-context-action="Archive ticket"')).toBe(false);
    expect(standalone).not.toContain('data-context-action="Toggle Up Next"');
    const listed = String(TicketRowContextMenu({ x: 0, y: 0, status: 'started' }));
    expect(disabledItem(listed, 'data-context-action="Duplicate ticket"')).toBe(false);
    expect(listed).not.toContain(reason);
  });
  it('disables destination actions when every selected ticket is already there', () => {
    const backlog = String(TicketRowContextMenu({ x: 0, y: 0, status: 'backlog', allInBacklog: true }));
    expect(disabledItem(backlog, 'data-context-action="Move to Backlog"')).toBe(true);
    expect(disabledItem(backlog, 'data-context-action="Archive ticket"')).toBe(false);
    const archive = String(TicketRowContextMenu({ x: 0, y: 0, status: 'archive', allInArchive: true }));
    expect(disabledItem(archive, 'data-context-action="Archive ticket"')).toBe(true);
    expect(disabledItem(archive, 'data-context-action="Move to Backlog"')).toBe(false);
  });

  it('offers Restore from Trash first only when every selected ticket is in Trash (HS2-MWDR19)', () => {
    const restore = `data-context-action="${RESTORE_TICKET_CONTEXT_ACTION.action}"`;
    expect(String(TicketRowContextMenu({ x: 0, y: 0, status: 'archive', allInArchive: true }))).not.toContain(restore);
    const trash = String(TicketRowContextMenu({ x: 0, y: 0, allInTrash: true, selectionCount: 2 }));
    expect(trash).toContain(restore);
    expect(trash).toContain('Restore from Trash');
    expect(trash).toContain('data-lucide="archive-restore"');
    expect(trash.indexOf(restore)).toBeLessThan(trash.indexOf('data-context-field="category"'));
    expect(disabledItem(trash, restore)).toBe(false);
    expect(
      disabledItem(String(TicketRowContextMenu({ x: 0, y: 0, allInTrash: true, canBulkUpdate: false })), restore),
    ).toBe(true);
  });

  it('renders checked metadata submenus with stable bulk mutation contracts', () => {
    const markup = String(TicketRowContextMenu({ x: 12, y: 24, category: 'bug', priority: 'high', status: 'started' }));
    for (const field of ['category', 'priority', 'status']) expect(markup).toContain(`data-context-field="${field}"`);
    // PopupMenu submenu choices: the app's routing attributes lead, then Kerf's checkable item (HS2-2EHD8R).
    for (const [field, value] of [
      ['category', 'bug'],
      ['priority', 'high'],
      ['status', 'started'],
    ]) {
      const tag = itemTag(markup, `data-context-field="${field}" data-context-value="${value}"`);
      expect(tag).toContain('role="menuitemcheckbox"');
      expect(tag).toContain(`value="${value}" aria-checked="true"`);
    }
    expect(markup).toContain('data-lucide="sparkles"');
    expect(markup).toContain('data-lucide="chevrons-up"');
    expect(markup).toContain('data-lucide="badge-check"');
    // A submenu cannot hold the status separator before Backlog (Kerf gap KF-7KR1BC).
    const backlog = itemTag(markup, 'data-context-field="status" data-context-value="backlog"');
    expect(backlog).toContain('role="menuitemcheckbox"');
    expect(backlog).toContain('aria-checked="false"');
    expect(markup).not.toMatch(/data-submenu=""[^>]*>(?:(?!<\/div>)[^])*kui-popup-menu__divider/);
    expect(markup).toContain('data-context-menu="ticket"');
    expect(markup).toContain('data-context-field="status" data-context-value="archive"');
  });

  it('omits Up Next when the selected ticket set is ineligible', () => {
    expect(String(TicketRowContextMenu({ x: 0, y: 0, upNextEligible: false }))).not.toContain(
      'data-context-action="Toggle Up Next"',
    );
  });

  it('HS2-R3ZS3V places eligible Up Next first in the opening action section', () => {
    const upNext = 'data-context-action="Toggle Up Next"',
      open = 'data-context-action="Open ticket"',
      copy = 'data-context-action="Copy ticket IDs"',
      category = 'data-context-field="category"';
    const single = String(TicketRowContextMenu({ x: 0, y: 0, status: 'started' }));
    expect(single.indexOf(upNext)).toBeLessThan(single.indexOf(open));
    expect(single.indexOf(open)).toBeLessThan(single.indexOf(copy));
    expect(single.indexOf(copy)).toBeLessThan(single.indexOf(category));
    const multiple = String(TicketRowContextMenu({ x: 0, y: 0, status: 'started', selectionCount: 2 }));
    expect(multiple.indexOf(upNext)).toBeLessThan(multiple.indexOf(copy));
    expect(multiple.indexOf(copy)).toBeLessThan(multiple.indexOf(category));
    expect(multiple).not.toContain(open);
    const disabled = String(TicketRowContextMenu({ x: 0, y: 0, canBulkUpdate: false }));
    expect(disabledItem(disabled, upNext)).toBe(true);
    expect(disabled.indexOf(upNext)).toBeLessThan(disabled.indexOf(copy));
  });

  it('keeps Up Next mounted but disabled with the provider reason (HS2-Y32T8A)', () => {
    const upNext = 'data-context-action="Toggle Up Next"',
      reason = 'Jira PROJ tickets do not support Up Next.',
      markup = String(TicketRowContextMenu({ x: 0, y: 0, status: 'started', upNextDisabledReason: reason }));
    expect(disabledItem(markup, upNext)).toBe(true);
    expect(itemTag(markup, upNext)).toContain(`title="${reason}"`);
    // Other updates stay available: only Up Next is unsupported.
    expect(disabledItem(markup, 'data-context-action="Add tag"')).toBe(false);
    expect(disabledItem(String(TicketRowContextMenu({ x: 0, y: 0, status: 'started' })), upNext)).toBe(false);
  });

  it('omits Up Next when a colocated toolbar button already owns that action', () => {
    expect(String(TicketRowContextMenu({ x: 0, y: 0, upNextEligible: true, hideUpNext: true }))).not.toContain(
      'data-context-action="Toggle Up Next"',
    );
  });

  it('capability-disables every mutating bulk action while preserving duplication', () => {
    const markup = String(TicketRowContextMenu({ x: 0, y: 0, canBulkUpdate: false }));
    expect(disabledItem(markup, 'data-context-action="Add tag"')).toBe(true);
    expect(disabledItem(markup, 'data-context-action="Remove tag"')).toBe(true);
    expect(disabledItem(markup, 'data-context-action="Delete ticket"')).toBe(true);
    expect(itemTag(markup, 'data-context-action="Delete ticket"')).toContain('data-tone="danger"');
    expect(markup).toContain('data-context-action="Duplicate ticket"');
    expect(disabledItem(markup, 'data-context-action="Duplicate ticket"')).toBe(false);
  });

  it('hides Open ticket when more than one ticket is selected (HS2-XRENF2)', () => {
    expect(String(TicketRowContextMenu({ x: 0, y: 0 }))).toContain('data-context-action="Open ticket"');
    expect(String(TicketRowContextMenu({ x: 0, y: 0, selectionCount: 1 }))).toContain(
      'data-context-action="Open ticket"',
    );
    expect(String(TicketRowContextMenu({ x: 0, y: 0, selectionCount: 3 }))).not.toContain(
      'data-context-action="Open ticket"',
    );
  });

  it('prepends icon-bearing completed actions only when explicitly eligible', () => {
    const ordinary = String(TicketRowContextMenu({ x: 0, y: 0, status: 'started' }));
    expect(ordinary).not.toContain('data-context-action="Verify ticket"');
    const completed = String(
      TicketRowContextMenu({
        x: 0,
        y: 0,
        status: 'completed',
        upNextEligible: false,
        verifyAction: true,
        notWorkingAction: true,
      }),
    );
    for (const item of COMPLETED_TICKET_CONTEXT_ACTIONS) {
      expect(completed).toContain(`data-context-action="${item.action}"`);
      expect(completed).toContain(`data-lucide="${item.iconName}"`);
    }
    expect(completed.indexOf('data-context-action="Verify ticket"')).toBeLessThan(
      completed.indexOf('data-context-action="Open ticket"'),
    );
    expect(completed).not.toContain('data-context-action="Toggle Up Next"');
    const verifyOnly = String(TicketRowContextMenu({ x: 0, y: 0, verifyAction: true }));
    expect(verifyOnly).toContain('data-context-action="Verify ticket"');
    expect(verifyOnly).not.toContain('data-context-action="Report not working"');
  });

  it('offers a capability-gated Reopen Ticket action for terminal rows', () => {
    const action = `data-context-action="${REOPEN_TICKET_CONTEXT_ACTION.action}"`;
    const verified = String(
      TicketRowContextMenu({ x: 0, y: 0, status: 'verified', upNextEligible: false, reopenAction: true }),
    );
    expect(verified).toContain(action);
    expect(verified).toContain('Reopen Ticket');
    expect(verified).toContain('data-lucide="rotate-ccw"');
    expect(verified.indexOf(action)).toBeLessThan(verified.indexOf('data-context-action="Open ticket"'));
    expect(disabledItem(verified, action)).toBe(false);
    expect(
      disabledItem(
        String(TicketRowContextMenu({ x: 0, y: 0, status: 'archive', reopenAction: true, canBulkUpdate: false })),
        action,
      ),
    ).toBe(true);
    expect(String(TicketRowContextMenu({ x: 0, y: 0, status: 'completed' }))).not.toContain(action);
  });

  it('renders the separate batch reopen action with the selected provider refusal (HS2-BWVD81)', () => {
    const action = `data-context-action="${REOPEN_SELECTED_TICKETS_CONTEXT_ACTION.action}"`,
      props = { x: 0, y: 0, selectionCount: 2, bulkReopenAction: true, upNextEligible: false },
      enabled = String(TicketRowContextMenu(props));
    expect(enabled).toContain(action);
    expect(enabled).toContain('Reopen Tickets');
    expect(enabled).not.toContain(`data-context-action="${REOPEN_TICKET_CONTEXT_ACTION.action}"`);
    expect(disabledItem(enabled, action)).toBe(false);
    const reason = 'One or more selected ticket providers do not support Up Next.';
    const disabled = String(TicketRowContextMenu({ ...props, upNextDisabledReason: reason }));
    expect(disabledItem(disabled, action)).toBe(true);
    expect(disabled).toContain(reason);
    expect(String(TicketRowContextMenu({ ...props, bulkReopenAction: false }))).not.toContain(action);
  });

  it('exposes structured close only when the owning provider supports it', () => {
    const available = String(TicketRowContextMenu({ x: 0, y: 0, closeAction: true }));
    expect(available).toContain(`data-context-action="${CLOSE_TICKET_CONTEXT_ACTION.action}"`);
    expect(available).toContain(`data-lucide="${CLOSE_TICKET_CONTEXT_ACTION.iconName}"`);
    expect(String(TicketRowContextMenu({ x: 0, y: 0 }))).not.toContain('data-context-action="Close ticket"');
  });

  it('offers Add to Group with New Group first, a divider, then existing groups (HS2-TX17CM)', () => {
    const none = String(TicketRowContextMenu({ x: 0, y: 0 }));
    expect(none).not.toContain('Add to Group');
    const markup = String(
      TicketRowContextMenu({
        x: 0,
        y: 0,
        selectionCount: 2,
        group: {
          groups: [
            { id: 'Board drag & drop', label: 'Board drag & drop' },
            { id: '7K3M9P2QXA', label: 'Search syntax' },
          ],
          current: '7K3M9P2QXA',
          removable: true,
        },
      }),
    );
    expect(markup).toContain('data-context-submenu="group"');
    expect(markup).toContain('data-lucide="group"');
    const newGroup = markup.indexOf('data-context-group-new="true"'),
      divider = markup.indexOf('role="separator"', newGroup),
      first = markup.indexOf('data-context-group="Board drag &amp; drop"'),
      second = markup.indexOf('data-context-group="7K3M9P2QXA"');
    expect(newGroup).toBeGreaterThan(-1);
    expect(itemTag(markup, `data-context-group="${NEW_TICKET_GROUP_CHOICE}"`)).toContain(
      'data-context-group-new="true"',
    );
    // HS2-4C32A0: Automatic follows New Group…, before the divider and the groups.
    const automatic = markup.indexOf('data-context-group-automatic="true"');
    expect(automatic).toBeGreaterThan(newGroup);
    expect(itemTag(markup, `data-context-group="${AUTOMATIC_TICKET_GROUP_CHOICE}"`)).toContain(
      'data-context-group-automatic="true"',
    );
    expect(disabledItem(markup, `data-context-group="${AUTOMATIC_TICKET_GROUP_CHOICE}"`)).toBe(false);
    expect(markup).toContain('data-lucide="sparkles"');
    expect(divider).toBeGreaterThan(automatic);
    expect(first).toBeGreaterThan(divider);
    expect(second).toBeGreaterThan(first);
    // HS2-9KZSD4: an item carries the group's id and shows its display name.
    expect(itemTag(markup, 'data-context-group="7K3M9P2QXA"')).toContain('aria-checked="true"');
    expect(markup).toContain('Search syntax');
    expect(itemTag(markup, 'data-context-group="Board drag &amp; drop"')).toContain('aria-checked="false"');
    // Add to Group sits in the same section as the other field submenus, before Change category.
    expect(markup.indexOf('Add to Group')).toBeLessThan(markup.indexOf('Change category'));
    expect(markup).toContain(`data-context-action="${REMOVE_FROM_GROUP_CONTEXT_ACTION.action}"`);
    expect(markup).toContain('data-lucide="ungroup"');
  });

  it('hides Remove from Group for ungrouped targets and disables grouping with a reason', () => {
    const ungrouped = String(TicketRowContextMenu({ x: 0, y: 0, group: { groups: [], removable: false } }));
    expect(ungrouped).toContain('Add to Group');
    expect(ungrouped).not.toContain(REMOVE_FROM_GROUP_CONTEXT_ACTION.action);
    expect(ungrouped).toContain('data-context-group-new="true"');
    const reason = 'One or more selected ticket providers do not support groups.',
      unsupported = String(
        TicketRowContextMenu({
          x: 0,
          y: 0,
          group: { groups: [{ id: 'Board', label: 'Board' }], removable: true, disabledReason: reason },
        }),
      );
    expect(disabledItem(unsupported, 'data-context-submenu="group"')).toBe(true);
    expect(itemTag(unsupported, 'data-context-submenu="group"')).toContain(`title="${reason}"`);
    expect(disabledItem(unsupported, `data-context-action="${REMOVE_FROM_GROUP_CONTEXT_ACTION.action}"`)).toBe(true);
  });

  it('disables Automatic with a reason while an Automatic request runs (HS2-4C32A0)', () => {
    const markup = String(
      TicketRowContextMenu({ x: 0, y: 0, group: { groups: [], removable: false, automaticBusy: true } }),
    );
    expect(disabledItem(markup, `data-context-group="${AUTOMATIC_TICKET_GROUP_CHOICE}"`)).toBe(true);
    expect(itemTag(markup, `data-context-group="${AUTOMATIC_TICKET_GROUP_CHOICE}"`)).toContain(
      'title="The AI is already choosing a group."',
    );
    expect(AUTOMATIC_TICKET_GROUP_CHOICE.trim()).not.toBe(AUTOMATIC_TICKET_GROUP_CHOICE);
  });
});
