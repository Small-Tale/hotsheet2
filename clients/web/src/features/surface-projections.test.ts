import { signal } from 'kerfjs';
import { describe, expect, it } from 'vitest';

import type { CheckoutTicketCounts, ProviderConnection } from '../api';
import type { WorkspaceViewMode } from '../components/workspace-header';
import type { LaunchAvailability } from '../continue-offer';
import type { Project } from '../interactions/types';
import type { ProjectTicketSources } from '../new-ticket-source';
import { demoJob } from '../ux-demo/jobs-fixtures';
import { createSettingsSurface, type SettingsSurfaceDependencies } from './settings-surface';
import { createSidebarSurface, type SidebarSurfaceDependencies } from './sidebar-surface';

const current = { id: 'p1', apiPath: '/api/p1', root: '/p1', stores: [] } as unknown as Project;
const read = <T>(value: T) => ({ value });

function sidebarSurface(mode: WorkspaceViewMode, overrides: Partial<SidebarSurfaceDependencies> = {}) {
  const counts = { queued: 3, backlog: 1, archive: 2, open: 4, completed_today: 1, started: 2 } as CheckoutTicketCounts;
  return createSidebarSurface({
    viewMode: read(mode),
    notificationView: read('pending'),
    clientNotifications: { items: () => [] } as unknown as SidebarSurfaceDependencies['clientNotifications'],
    notificationsPaused: read(false),
    partialSourcesByProject: read({}),
    sidebarSearchCounts: read(undefined),
    repository: read({ branch: 'main', ahead: 2, behind: 0, staged: 1, unstaged: 1, untracked: 1, conflicted: 0 }),
    repositoryError: read(''),
    tickets: read([]),
    selectedView: read('all'),
    corruptTickets: read([]),
    driveConnectionsByProject: read({}),
    terminalGroups: read([]),
    drivePendingByProject: read({}),
    commandDefinitions: read([{ id: 'c1', title: 'Run tests', kind: 'shell', command: 'npm test' }]),
    commandGroupExpanded: read(true),
    commandGroupsCollapsed: read({}),
    driveOptionsOpen: read(false),
    driveOptionsAnchor: read(undefined),
    aiTools: read([]),
    aiSettingsLoading: read(false),
    aiSettingsMessage: read(''),
    driveOverridesByProject: read({}),
    aiDefaults: read({ tool: 'codex' }),
    conversationOpen: read(false),
    conversationConnectionId: read(undefined),
    projectConversationUnread: (projectId) => (projectId === 'p1' ? 3 : 0),
    project: () => current,
    settingsCategory: () => 'ai',
    projectPermissionHistory: () => [{ resolvedAt: Date.now() }, { resolvedAt: 0 }],
    projectPendingPermissions: () => [1],
    projectTicketCounts: () => counts,
    searchBarActive: () => false,
    searchSignature: () => '',
    searchScope: () => 'all',
    customViewsFor: () => [{ id: 'v1', name: 'Mine', query: 'status:started' }],
    effectiveDriveSelection: () => ({ tool: 'codex' }),
    commandRunFor: () => ({ id: 'r1', command_id: 'c1', state: 'failed', exit_code: 2 }) as never,
    commandJobFor: () => undefined,
    commandJobPending: () => false,
    commandIcon: () => 'terminal',
    aiToolLabel: (tool) => tool.toUpperCase(),
    ...overrides,
  });
}

function sidebar(mode: WorkspaceViewMode, overrides: Partial<SidebarSurfaceDependencies> = {}) {
  return sidebarSurface(mode, overrides).sidebarSurfaceProps();
}

describe('sidebar surface projection (HS2-BSSWGV)', () => {
  it('projects the settings and notifications navigations', () => {
    expect(sidebar('settings')).toEqual({ kind: 'settings', selected: 'ai', orchestration: false, pairingRequests: 0 });
    // Waiting pairing requests reach the Devices category (HS2-BZHMEV).
    expect(sidebar('settings', { pairingRequestCount: () => 3 })).toEqual({
      kind: 'settings',
      selected: 'ai',
      orchestration: false,
      pairingRequests: 3,
    });
    expect(sidebar('notifications')).toMatchObject({
      kind: 'notifications',
      selected: 'pending',
      counts: { pending: 1, day: 1, week: 2 },
      paused: false,
    });
  });

  it('projects the project sidebar with repository, views, commands, and Drive', () => {
    const props = sidebar('list');
    if (props.kind !== 'project') throw new Error('expected the project sidebar');
    expect(props.sidebar).toMatchObject({
      branch: 'main',
      unpushed: 2,
      uncommitted: 3,
      driveToolLabel: 'CODEX',
      conversationUnread: 3,
    });
    expect(props.sidebar.views.map((view) => view.label)).toEqual(['Queue', 'Backlog', 'Archive', 'Mine']);
    expect(props.sidebar.commands).toEqual([
      expect.objectContaining({ id: 'c1', label: 'Run tests', lastRun: 'failed (exit 2)', running: false }),
    ]);
  });

  it('HS2-99S0ME names the provider the default walk will use, following the reading both ways', () => {
    const NOW = 1_800_000_000_000,
      RESET = NOW + 3_600_000;
    const reading = signal<LaunchAvailability | undefined>(undefined),
      clock = signal(NOW),
      overrides = signal<Record<string, { tool?: string }>>({}),
      selection = signal({ tool: 'claude' });
    const surface = sidebarSurface('list', {
      driveOverridesByProject: overrides,
      effectiveDriveSelection: () => selection.value,
      aiToolLabel: (tool) => ({ claude: 'Claude Code', codex: 'Codex' })[tool] ?? tool,
      driveLaunchAvailability: (projectId) => {
        expect(projectId).toBe('p1');
        return { reading: reading.value, now: clock.value };
      },
    });
    const drive = () => {
      const props = surface.sidebarSurfaceProps();
      if (props.kind !== 'project') throw new Error('expected the project sidebar');
      const { driveTool, driveToolLabel, driveLaunchToolLabel, driveLaunchNote, driveDestination } = props.sidebar;
      return { driveTool, driveToolLabel, driveLaunchToolLabel, driveLaunchNote, driveDestination };
    };
    const defaults = {
      driveTool: 'claude',
      driveToolLabel: 'Claude Code',
      driveLaunchToolLabel: undefined,
      driveLaunchNote: undefined,
      driveDestination: 'New Claude Code Drive chat',
    };
    // Before the first reading the button names the default, as a press without one would use.
    expect(drive()).toEqual(defaults);
    // The default reads Limited: the button, its tooltip and the destination name the backup.
    reading.value = {
      providers: [
        { tool: 'claude', state: 'limited', until_ms: RESET },
        { tool: 'codex', state: 'available' },
      ],
    };
    expect(drive()).toEqual({
      ...defaults,
      driveLaunchToolLabel: 'Codex',
      driveLaunchNote: expect.stringMatching(/^Claude Code is at its usage limit until .+\.$/u),
      driveDestination: 'New Codex Drive chat',
    });
    // A named pick never falls back, so the button names it; Default walks again.
    overrides.value = { p1: { tool: 'claude' } };
    expect(drive()).toEqual(defaults);
    overrides.value = { p1: {} };
    expect(drive().driveLaunchToolLabel).toBe('Codex');
    // The known reset passes (the reader's one-shot timer advances the clock): back to the default.
    clock.value = RESET;
    expect(drive()).toEqual(defaults);
    // A tool_capacity re-read says Limited again: the backup again.
    reading.value = {
      providers: [
        { tool: 'claude', state: 'limited' },
        { tool: 'codex', state: 'available' },
      ],
    };
    expect(drive()).toMatchObject({
      driveLaunchToolLabel: 'Codex',
      driveLaunchNote: 'Claude Code is at its usage limit.',
    });
    // It reads Available: the default, with nothing to explain.
    reading.value = {
      providers: [
        { tool: 'claude', state: 'available' },
        { tool: 'codex', state: 'available' },
      ],
    };
    expect(drive()).toEqual(defaults);
    // Every provider reads Limited: Drive uses the first anyway, and the tooltip says so.
    reading.value = {
      providers: [
        { tool: 'claude', state: 'limited' },
        { tool: 'codex', state: 'limited' },
      ],
    };
    expect(drive()).toEqual({
      ...defaults,
      driveLaunchNote: 'Every AI tool looks limited; Drive may stop at its limit.',
    });
  });

  it('HS2-YT619Z projects only keyed program Job status and preserves legacy launch history', () => {
    const program = { id: 'program', title: 'Verify', kind: 'program' as const, job_key: 'project-command:key' };
    const props = sidebar('list', {
      commandDefinitions: read([
        program,
        { id: 'shell', title: 'Shell', kind: 'shell' },
        { id: 'old', title: 'Old program' },
      ]),
      commandJobFor: (projectId, command) => {
        expect(projectId).toBe('p1');
        expect(command).toEqual(program);
        return demoJob({ kind: { family: 'owned', name: 'project-command' }, status: 'queued', liveness: 'idle' });
      },
    });
    if (props.kind !== 'project') throw new Error('expected the project sidebar');
    expect(props.sidebar.commands).toEqual([
      expect.objectContaining({
        id: 'program',
        jobBacked: true,
        running: true,
        runningLabel: 'Queued',
        lastRun: 'queued',
      }),
      expect.objectContaining({ id: 'shell', lastRun: 'failed (exit 2)', running: false }),
      expect.objectContaining({ id: 'old', lastRun: 'failed (exit 2)', running: false }),
    ]);
  });

  it('adds Ticket errors and a no-branch summary when the repository is unknown', () => {
    const props = sidebar('list', { repository: read(null), corruptTickets: read([{ path: 'x' }] as never) });
    if (props.kind !== 'project') throw new Error('expected the project sidebar');
    expect(props.sidebar.branch).toBe('No git branch');
    expect(props.sidebar.views.at(-1)).toMatchObject({ id: 'errors', count: 1, attention: true });
  });

  it('controls and remembers the Host Stats page per project', () => {
    const values = new Map<string, string>([['hotsheet.project.p1.sidebar-page', 'host-stats']]);
    const surface = sidebarSurface('list', {
      storage: {
        getItem: (key) => values.get(key) ?? null,
        setItem: (key, value) => values.set(key, value),
      },
    });
    const initial = surface.sidebarSurfaceProps();
    if (initial.kind !== 'project') throw new Error('expected the project sidebar');
    expect(initial.sidebar.page).toBe('host-stats');
    surface.selectProjectSidebarPage('project');
    const changed = surface.sidebarSurfaceProps();
    if (changed.kind !== 'project') throw new Error('expected the project sidebar');
    expect(changed.sidebar.page).toBe('project');
    expect(values.get('hotsheet.project.p1.sidebar-page')).toBe('project');
  });
});

describe('sidebar search-count scope (HS2-S6TXSW)', () => {
  const searching = (selected: string, values: Record<string, number>, pending: string[] = []) => {
    const props = sidebar('list', {
      selectedView: read(selected as never),
      searchScope: () => selected as never,
      searchBarActive: () => true,
      searchSignature: () => 'sig',
      projectTicketCounts: () =>
        ({ queued: 3, backlog: 1, archive: 2, trash: 13, open: 4, completed_today: 1, started: 2 }) as never,
      sidebarSearchCounts: read({ projectId: 'p1', signature: 'sig', generation: 1, values, pending }),
    });
    if (props.kind !== 'project') throw new Error('expected the project sidebar');
    return Object.fromEntries(props.sidebar.views.map((view) => [view.id, view]));
  };

  it('searching Trash counts only the Trash row; other rows keep their normal totals', () => {
    const views = searching('trash', { trash: 1 });
    expect(views.trash).toMatchObject({ count: 1, searchCount: true, countLoading: false });
    expect(views.all).toMatchObject({ count: 3, searchCount: false, countLoading: false });
    expect(views.backlog).toMatchObject({ count: 1, searchCount: false });
    expect(views.archive).toMatchObject({ count: 2, searchCount: false });
    expect(views['custom:v1']).toMatchObject({ searchCount: false, countLoading: false });
  });

  it('shows the Trash row loading while its search count is pending', () => {
    expect(searching('trash', {}, ['trash']).trash).toMatchObject({ countLoading: true, searchCount: false });
  });

  it('searching another view never counts Trash, which keeps its plain total', () => {
    const views = searching('all', { all: 2, backlog: 0, archive: 5, 'custom:v1': 1 });
    expect(views.trash).toMatchObject({ count: 13, searchCount: false });
    expect(views.all).toMatchObject({ count: 2, searchCount: true });
    expect(views.backlog).toMatchObject({ count: 0, searchCount: true });
    expect(views['custom:v1']).toMatchObject({ count: 1, searchCount: true });
  });

  it('counts every sidebar view and selects none while the search covers All Tickets (HS2-4J6764)', () => {
    const props = sidebar('list', {
      selectedView: read('backlog'),
      searchScope: () => 'all-tickets',
      searchBarActive: () => true,
      searchSignature: () => 'sig',
      projectTicketCounts: () => ({ queued: 3, backlog: 1, archive: 2, trash: 13 }) as never,
      sidebarSearchCounts: read({
        projectId: 'p1',
        signature: 'sig',
        generation: 1,
        values: { all: 2, backlog: 1, archive: 4, 'custom:v1': 0 },
        pending: [],
      }),
    });
    if (props.kind !== 'project') throw new Error('expected the project sidebar');
    const views = Object.fromEntries(props.sidebar.views.map((view) => [view.id, view]));
    expect(props.sidebar.selectedViewId).toBe('all-tickets');
    expect(views.all).toMatchObject({ count: 2, searchCount: true });
    expect(views.backlog).toMatchObject({ count: 1, searchCount: true });
    expect(views.archive).toMatchObject({ count: 4, searchCount: true });
    expect(views.trash).toMatchObject({ count: 13, searchCount: false });
  });

  it('drops search counts again once the search ends', () => {
    const props = sidebar('list', {
      selectedView: read('trash'),
      searchScope: () => 'trash',
      projectTicketCounts: () => ({ queued: 3, backlog: 1, archive: 2, trash: 13 }) as never,
      sidebarSearchCounts: read({
        projectId: 'p1',
        signature: 'sig',
        generation: 1,
        values: { trash: 1 },
        pending: [],
      }),
    });
    if (props.kind !== 'project') throw new Error('expected the project sidebar');
    expect(props.sidebar.views.find((view) => view.id === 'trash')).toMatchObject({ count: 13, searchCount: false });
  });
});

describe('settings surface projection (HS2-BSSWGV)', () => {
  it('lists each source with the other projects that share its connection', () => {
    const dependencies = {
      defaultProviders: signal<Record<string, ProjectTicketSources | undefined>>({
        p1: {
          sources: [
            {
              connectionId: 'gh',
              name: 'GitHub',
              provider: 'github',
              locator: 'o/r',
              default: true,
              capabilities: { native_store: false },
            },
          ],
        } as unknown as ProjectTicketSources,
      }),
      providerConnections: signal<ProviderConnection[]>([
        {
          id: 'gh',
          disabled: true,
          projects: [
            { id: 'p1', alias: 'self' },
            { id: 'p2', alias: 'other' },
          ],
        } as unknown as ProviderConnection,
      ]),
      providerSettingsError: signal('bad token'),
      ticketSourceSetupProject: signal<unknown>(undefined),
    } as unknown as SettingsSurfaceDependencies;
    const settings = createSettingsSurface(dependencies).projectSourcesSettings(current);
    expect(settings).toEqual({
      sources: [
        expect.objectContaining({
          connectionId: 'gh',
          capabilities: { native_store: false },
          disabled: true,
          default: true,
          sharedWith: ['other'],
        }),
      ],
      error: 'bad token',
      setupOpen: false,
      // HS2-PWVG2Q: the shared selection, empty, and no open selection menu.
      selectedIds: [],
      menu: undefined,
    });
  });
});
