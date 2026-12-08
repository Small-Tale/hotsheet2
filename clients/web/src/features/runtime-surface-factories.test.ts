import { signal } from 'kerfjs';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import type { Capabilities, CheckoutTicketCounts, TicketRow as WireTicketRow } from '../api';
import type { TicketStatus } from '../components/status-badge';
import type { TicketPriority } from '../components/ticket-row';
import { allFeaturesOn, featureSettings, resetFeatureSettings } from '../feature-areas';
import type { Project } from '../interactions/types';
import type { TicketView } from '../ticket-views';
import { createTerminalOperationsSurface } from './terminal-operations-surface';
import { createTicketViewSurface } from './ticket-view-surface';

// These tests exercise the features themselves, so every feature area is on (HS2-3GJZGG).
beforeEach(() => {
  featureSettings.value = allFeaturesOn();
});
afterEach(() => {
  resetFeatureSettings();
});

const row = (slug: string, status: string) =>
  ({ slug, qualified_id: slug, status, connection_id: 'git' }) as WireTicketRow;

describe('runtime surface factories (HS2-K0VC2C)', () => {
  it('projects terminal operations from the selected rows and other projects cached rows', () => {
    const counts = { completed_today: 2, started: 1 } as CheckoutTicketCounts;
    const surface = createTerminalOperationsSurface({
      partialSourcesByProject: signal({ p2: true }),
      projects: signal([{ id: 'p1', name: 'One' } as Project, { id: 'p2', name: 'Two' } as Project]),
      projectTicketCounts: () => counts,
      selectedProjectId: signal('p1'),
      ticketRowsByProject: signal({}),
      tickets: signal([row('A', 'completed')]),
    });
    const { projects } = surface.terminalOperationsSurfaceProps();
    expect(projects.map((item) => [item.id, item.completedToday, item.inProgress, item.partial])).toEqual([
      ['p1', 2, 1, false],
      ['p2', 2, 1, true],
    ]);
  });

  it('titles views and picks the view action from live capabilities', () => {
    let staging = false;
    const surface = createTicketViewSurface({
      canStageNewTicketAttachments: () => staging,
      capabilitiesFor: () => ({ update: true }) as Capabilities,
      isGitSource: () => true,
      customViewFor: (view) => (view === 'custom:x' ? { id: 'x', name: 'Mine', query: {} } : undefined) as never,
      priority: (value) => (value ?? 'default') as TicketPriority,
      selectedTicketKeys: signal([]),
      status: (value) => (value ?? 'not_started') as TicketStatus,
      ticketCloseDialog: signal(undefined),
      ticketContextMenu: signal(undefined),
      ticketGroups: () => [],
      ticketGroupName: (group) => group,
      ticketGroupMergeable: () => false,
      automaticGroupBusy: () => false,
      tickets: signal([]),
    });
    expect(
      (['archive', 'trash', 'backlog', 'errors', 'custom:x', 'all'] as TicketView[]).map((view) =>
        surface.ticketViewTitle(view),
      ),
    ).toEqual(['Archive', 'Trash', 'Backlog', 'Ticket errors', 'Mine', 'Queue']);
    expect(surface.ticketViewActionSpec('trash', true)).toEqual({ kind: 'empty-trash' });
    expect(surface.ticketViewActionSpec('all', false)).toBeUndefined();
    expect(surface.ticketViewActionSpec('all', true, 'New')).toMatchObject({
      kind: 'new-ticket',
      attachmentsEnabled: false,
      label: 'New',
    });
    staging = true;
    expect(surface.ticketViewActionSpec('all', true)).toMatchObject({ attachmentsEnabled: true });
  });

  it('HS2-2Z11A5 composes follow-up creation only for Git source rows', () => {
    const menu = signal({ x: 0, y: 0, ticketKey: 'EXTERNAL' });
    const surface = createTicketViewSurface({
      canStageNewTicketAttachments: () => false,
      capabilitiesFor: () => ({ update: true }) as Capabilities,
      isGitSource: (connectionId) => connectionId === 'git',
      customViewFor: () => undefined,
      priority: (value) => (value ?? 'default') as TicketPriority,
      selectedTicketKeys: signal([]),
      status: (value) => (value ?? 'not_started') as TicketStatus,
      ticketCloseDialog: signal(undefined),
      ticketContextMenu: menu,
      ticketGroups: () => [],
      ticketGroupName: (group) => group,
      ticketGroupMergeable: () => false,
      automaticGroupBusy: () => false,
      tickets: signal(
        [row('EXTERNAL', 'started'), row('GIT', 'started')].map((item) =>
          item.slug === 'EXTERNAL' ? { ...item, connection_id: 'jira' } : item,
        ),
      ),
    });
    expect(String(surface.ticketContextMenuSurface())).not.toContain('data-context-action="Create follow-up"');
    menu.value = { x: 0, y: 0, ticketKey: 'GIT' };
    expect(String(surface.ticketContextMenuSurface())).toContain('data-context-action="Create follow-up"');
  });

  it('HS2-4C32A0 disables Add to Group › Automatic while a request runs', () => {
    let busy = false;
    const surface = createTicketViewSurface({
      canStageNewTicketAttachments: () => false,
      capabilitiesFor: () => ({ update: true, groups: true }) as Capabilities,
      isGitSource: () => true,
      customViewFor: () => undefined,
      priority: (value) => (value ?? 'default') as TicketPriority,
      selectedTicketKeys: signal([]),
      status: (value) => (value ?? 'not_started') as TicketStatus,
      ticketCloseDialog: signal(undefined),
      ticketContextMenu: signal({ x: 0, y: 0, ticketKey: 'GIT' }),
      ticketGroups: () => [],
      ticketGroupName: (group) => group,
      ticketGroupMergeable: () => false,
      automaticGroupBusy: () => busy,
      tickets: signal([row('GIT', 'started')]),
    });
    const automatic = () =>
      /<button data-context-group=" automatic"[^>]*>/.exec(String(surface.ticketContextMenuSurface()))?.[0] ?? '';
    expect(automatic()).not.toContain('aria-disabled="true"');
    busy = true;
    expect(automatic()).toContain('aria-disabled="true"');
  });
});
