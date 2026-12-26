import { describe, expect, it, vi } from 'vitest';

import type { WorkspaceSort, WorkspaceSortDirection } from './workspace-controls';
import { wireWorkspaceHeaderActions } from './workspace-header-interactions';

interface Registration {
  event: string;
  selector: string;
  handle: (event: unknown, target: unknown) => unknown;
}
const registrations = vi.hoisted(() => [] as Registration[]);
vi.mock('kerfjs', async (original) => ({
  ...(await original<typeof import('kerfjs')>()),
  delegate: (_root: unknown, event: string, selector: string, handle: Registration['handle']) => {
    registrations.push({ event, selector, handle });
    return () => undefined;
  },
}));
const handler = (event: string) => registrations.find((item) => item.event === event)!.handle;
const overflow = (dataset: Record<string, string>, trigger: unknown = null) => {
  const item = { dataset };
  const dispatchEvent = vi.fn();
  const menu = { querySelector: (selector: string) => (selector.includes('aria-haspopup') ? trigger : null) };
  handler('kui-menu-select')({ target: { dispatchEvent }, detail: { item } }, menu);
  // HS2-2055AY: close before a synchronous host update can replace the selected menu.
  expect(dispatchEvent).toHaveBeenCalledWith(expect.objectContaining({ type: 'kui-popup-menu-close-request' }));
  return item;
};

describe('wireWorkspaceHeaderActions (HS2-AAX2B5)', () => {
  let current: { sort: WorkspaceSort; direction: WorkspaceSortDirection } = {
    sort: 'updated',
    direction: 'descending',
  };
  const bindings = {
    currentSort: () => current,
    sort: vi.fn((next: typeof current) => {
      current = next;
    }),
    toggleSelectedUpNext: vi.fn(),
    openSelectedTicketActions: vi.fn(),
    openSearch: vi.fn(),
    openGuidanceRecommendations: vi.fn(),
    openGuidanceUpdates: vi.fn(),
    setViewMode: vi.fn(),
  };
  wireWorkspaceHeaderActions({} as HTMLElement, bindings);

  it('cycles the sort from the menu and the overflow, flipping direction on a repeated choice', () => {
    // HS2-BV9PCH: one public `kui-menu-select` command serves both menus; nothing listens to a
    // private Select option or to a click.
    expect(registrations.map((item) => [item.event, item.selector])).toEqual([
      ['kui-menu-select', '[data-workspace-sort-menu], [data-workspace-overflow]'],
    ]);
    // The toolbar/rail sort menu: a new key takes its default direction.
    overflow({ workspaceSort: 'priority' });
    expect(current).toEqual({ sort: 'priority', direction: 'ascending' });
    // Choosing the checked radio again, from either menu, reverses the direction each time.
    overflow({ workspaceSort: 'priority' });
    expect(current).toEqual({ sort: 'priority', direction: 'descending' });
    overflow({ workspaceOverflowAction: 'set-workspace-sort', workspaceSort: 'priority' });
    expect(current).toEqual({ sort: 'priority', direction: 'ascending' });
    overflow({ workspaceSort: 'updated' });
    expect(current).toEqual({ sort: 'updated', direction: 'descending' });
    // A sort row without a key is ignored.
    overflow({ workspaceOverflowAction: 'set-workspace-sort' });
    expect(bindings.sort).toHaveBeenCalledTimes(4);
  });

  it('routes each overflow action and ignores unknown or incomplete ones', () => {
    overflow({ workspaceOverflowAction: 'toggle-selected-up-next' });
    const anchor = overflow({ workspaceOverflowAction: 'open-selected-ticket-actions' });
    overflow({ workspaceOverflowAction: 'open-workspace-search' });
    overflow({ workspaceOverflowAction: 'open-guidance-recommendations' });
    overflow({ workspaceOverflowAction: 'open-guidance-updates' });
    overflow({ workspaceOverflowAction: 'set-view-mode', viewMode: 'board' });
    overflow({ workspaceOverflowAction: 'set-view-mode' });
    overflow({ workspaceOverflowAction: 'unknown' });
    expect(bindings.toggleSelectedUpNext).toHaveBeenCalledTimes(1);
    expect(bindings.openSelectedTicketActions).toHaveBeenCalledWith(anchor);
    // HS2-2EHATQ: with the overflow's trigger rendered, the menu anchors to it, not the closed entry.
    const trigger = { dataset: {} };
    overflow({ workspaceOverflowAction: 'open-selected-ticket-actions' }, trigger);
    expect(bindings.openSelectedTicketActions).toHaveBeenLastCalledWith(trigger);
    expect(bindings.openSearch).toHaveBeenCalledTimes(1);
    expect(bindings.openGuidanceRecommendations).toHaveBeenCalledTimes(1);
    expect(bindings.openGuidanceUpdates).toHaveBeenCalledTimes(1);
    expect(bindings.setViewMode.mock.calls).toEqual([['board']]);
  });
});
