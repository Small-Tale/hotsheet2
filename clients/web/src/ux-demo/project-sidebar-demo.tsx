import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Checkbox } from '@kerfjs/ui/checkbox';
import { ResizableRegion } from '@kerfjs/ui/resizable-region';
import { Select } from '@kerfjs/ui/select';
import { wirePagedViews } from '@kerfjs/ui/wire-paged-views';
import { delegate, type SafeHtml, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { CommandDefinition } from '../api';
import { createCommandGroupDialog } from '../command-group-dialog';
import { type CommandDropTarget, keptCommandGroups, reorderCommandsMultiple } from '../command-order';
import { addCommandGroupName, editCommandDefinition } from '../command-settings-workflow';
import { type CommandNavigationItem } from '../components/command-navigation';
import { COMMAND_EDITOR_DIALOG_ID } from '../components/command-settings-editor';
import { wireCommandSettingsEditor } from '../components/command-settings-editor-interactions';
import { COMMAND_SETTINGS_PAGE } from '../components/command-settings-menu';
import { wireContextMenuDismissal } from '../components/context-menu-dismissal';
import { type AiToolDescriptor } from '../components/drive-options-menu';
import { PROJECT_SIDEBAR_PAGED_VIEW_ID, ProjectSidebar, type ProjectSidebarPage } from '../components/project-sidebar';
import { wireSettingsSelection } from '../components/settings-selection-interactions';
import { type ViewNavigationItem } from '../components/view-navigation';
import { revealContextPopupMenu, type TriggeredMenuState } from '../context-menu-position';
import { hostGaugeReadings } from '../host-gauges';
import { wireInputDialogs } from '../input-dialog-interactions';
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import { loadLucideCatalog } from '../lucide-catalog';
import { type HostCallout, projectLiveSummary } from '../project-live-summary';
import { requireData } from '../required-data';
import { pruneSettingsSelection, selectSettingsItem, type SettingsSelection } from '../settings-selection';
import { SETTINGS_SELECTION_MENU_SURFACE } from '../settings-selection-state';
import { DemoEvent } from './components/demo-event';
import { DEMO_ACTIONS } from './demo-actions';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import { hostGaugeDemoReadings } from './host-gauge-fixtures';
import { DEMO_LIVE_NOW_MS, demoLiveState } from './live-section-fixtures';
import { syncSettingsControls } from './settings-controls';

export const selectedViewId = signal('all');
export const commandGroupExpanded = signal(true);
export const collapsedCommandGroups = signal<string[]>([]);
export const runningCommandId = signal<string | undefined>(undefined);
export const driveRunning = signal(false);
export const sidebarEvent = signal('Choose a view or run an action.');
/** Conversation-toggle states the ProjectSidebar demo exposes for review (HS2-PK67QK). */
export const projectSidebarSettings = {
  conversationOpen: signal(false),
  conversationDisabled: signal(false),
  /** Unread AI chat messages badged on the chat toggle (HS2-59CXAC). */
  conversationUnread: signal<'0' | '3' | '120'>('0'),
  hostReported: signal(true),
  page: signal<ProjectSidebarPage>('project'),
  /** Host Stats header states (HS2-NJE8DW): threshold callouts and a remote server host. */
  hostCallouts: signal(false),
  remoteHost: signal(false),
};
/** A warning and a critical host condition, in the order the host reports them. */
export const DEMO_HOST_CALLOUTS: readonly HostCallout[] = [
  { signal: 'power', level: 'warning', text: 'On battery · 49%' },
  { signal: 'disk', level: 'critical', text: 'Disk almost full · 4 GB free' },
];
export function syncProjectSidebarSettingsControls(root: ParentNode): void {
  syncSettingsControls(root, 'project-sidebar', {
    values: {
      'conversation-unread': projectSidebarSettings.conversationUnread.value,
      page: projectSidebarSettings.page.value,
    },
    checked: {
      'conversation-open': projectSidebarSettings.conversationOpen.value,
      'conversation-disabled': projectSidebarSettings.conversationDisabled.value,
      'host-reported': projectSidebarSettings.hostReported.value,
      'host-callouts': projectSidebarSettings.hostCallouts.value,
      'remote-host': projectSidebarSettings.remoteHost.value,
    },
  });
}
export function resetProjectSidebarDemo(controlRoot?: ParentNode): void {
  projectSidebarSettings.conversationOpen.value = false;
  projectSidebarSettings.conversationDisabled.value = false;
  projectSidebarSettings.conversationUnread.value = '0';
  projectSidebarSettings.hostReported.value = true;
  projectSidebarSettings.page.value = 'project';
  projectSidebarSettings.hostCallouts.value = false;
  projectSidebarSettings.remoteHost.value = false;
  if (controlRoot) syncProjectSidebarSettingsControls(controlRoot);
}
export function ProjectSidebarSettings() {
  return (
    <DemoSettingsForm settings="project-sidebar">
      <Checkbox
        name="conversation-open"
        checked={projectSidebarSettings.conversationOpen.value}
        label="Conversation open"
      />
      <Checkbox
        name="conversation-disabled"
        checked={projectSidebarSettings.conversationDisabled.value}
        label="Conversation disabled"
      />
      <Select
        name="conversation-unread"
        label="Unread Chat Messages"
        value={projectSidebarSettings.conversationUnread.value}
        choices={[
          { value: '0', label: 'None' },
          { value: '3', label: '3' },
          { value: '120', label: '120 (Shown as 99+)' },
        ]}
      />
      <Checkbox name="host-reported" checked={projectSidebarSettings.hostReported.value} label="Host Has Reported" />
      <Select
        name="page"
        label="Sidebar Page"
        value={projectSidebarSettings.page.value}
        disabled={!projectSidebarSettings.hostReported.value}
        choices={[
          { value: 'project', label: 'Project' },
          { value: 'host-stats', label: 'Host Stats' },
        ]}
      />
      <Checkbox name="host-callouts" checked={projectSidebarSettings.hostCallouts.value} label="Host Callouts" />
      <Checkbox name="remote-host" checked={projectSidebarSettings.remoteHost.value} label="Remote Host" />
      <Button type="button" action={'reset-settings'}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}
export const projectSidebarHeight = signal(640);
export const projectSidebarLiveSummary = projectLiveSummary([demoLiveState('quiet')], DEMO_LIVE_NOW_MS);
/** A busy machine's AI rate, scaled with a suffix over its unit (HS2-GM2JXQ). */
export const busyAiSummary = projectSidebarLiveSummary && { ...projectSidebarLiveSummary, tokensPerMinute: 141_075 };
const noHostReport = hostGaugeReadings(undefined, undefined, 'Studio', DEMO_LIVE_NOW_MS);
/** The demo's ResizableRegion id; the catalog's shared wireResizableRegions commit routes it here. */
export const PROJECT_SIDEBAR_REGION_ID = 'project-sidebar-demo';
export const PROJECT_SIDEBAR_MIN_HEIGHT = 288;
export const PROJECT_SIDEBAR_MAX_HEIGHT = 768;
export const clampProjectSidebarHeight = (height: number) =>
  Math.min(PROJECT_SIDEBAR_MAX_HEIGHT, Math.max(PROJECT_SIDEBAR_MIN_HEIGHT, Math.round(height)));

export const sidebarViews: ViewNavigationItem[] = [
  { id: 'needs-review', label: 'Needs Review', count: 3, attention: true, icon: 'needs-review' },
  { id: 'all', label: 'Queue', count: 12, icon: 'all' },
  { id: 'backlog', label: 'Backlog', count: 5, icon: 'backlog' },
  { id: 'archive', label: 'Archive', count: 241, icon: 'archive' },
  { id: 'trash', label: 'Trash', count: 4, icon: 'trash' },
];
export const sidebarCommands: CommandNavigationItem[] = [
  {
    id: 'verify',
    label: 'Verify project',
    color: '#14b8a6',
    icon: 'test',
    group: 'Quality',
    jobBacked: true,
    lastRun: 'succeeded (exit 0)',
  },
  { id: 'build', label: 'Build clients', color: '#f97316', icon: 'build', kind: 'shell', group: 'Quality' },
  // The transparent palette slot (no fill) aligns with the filled rows (HS2-F9JKMJ).
  {
    id: 'everything',
    label: 'Run everything',
    color: 'transparent',
    icon: 'balloon',
    group: 'Quality',
    jobBacked: true,
  },
  {
    id: 'publish',
    label: 'Publish preview',
    color: '#8b5cf6',
    icon: 'send',
    kind: 'ai',
    group: 'Release',
    // The tooltip names what a click does (HS2-17Y2EC).
    actionLabel: 'Auto-Start in a New AI Session',
  },
  { id: 'cleanup', label: 'Cleanup', color: 'transparent', icon: 'soap-dispenser-droplet', kind: 'shell' },
];

export function demoSidebarCommandItems(): CommandNavigationItem[] {
  return sidebarCommands.map((command) => {
    const running = command.id === runningCommandId.value;
    return { ...command, running, lastRun: command.jobBacked && running ? 'running' : command.lastRun };
  });
}

/** One sidebar specimen in a sidebar-width (272px) Kerf frame (HS2-5K0VN4), with the shared sidebar event log below it. Resizing
 * the sidebar does not write to the log, so no stale height readout lingers (HS2-3HC2A7, HS2-7F6MJ7). */
export function DemoFrame({ children, label = 'Interactive' }: { children: SafeHtml; label?: string }) {
  return (
    <CatalogExample label={label} viewport={{ width: 'sidebar' }}>
      {children}
      <DemoEvent>{sidebarEvent.value}</DemoEvent>
    </CatalogExample>
  );
}
export const completionTrend = [3, 0, 2, 5, 4, 7, 6];
export const demoAiTools: AiToolDescriptor[] = [
  {
    id: 'codex',
    display_name: 'Codex',
    models: [{ id: 'gpt-5.6', label: 'GPT-5.6', effort_levels: ['low', 'medium', 'high', 'xhigh', 'max'] }],
    default_model: 'gpt-5.6',
    default_effort: 'high',
  },
  { id: 'claude', display_name: 'Claude', models: [{ id: 'sonnet', label: 'Sonnet' }], default_model: 'sonnet' },
];
export const commandEditorCommands = signal<CommandDefinition[]>([
  {
    id: 'verify',
    title: 'Verify project',
    kind: 'shell',
    command: 'npm test',
    group: 'Quality',
    color: '#22c55e',
    icon: 'circle-check-big',
  },
  {
    id: 'build',
    title: 'Build clients',
    kind: 'program',
    program: 'npm',
    args: ['run', 'build'],
    group: 'Quality',
    color: '#f97316',
    icon: 'build',
  },
  {
    id: 'publish',
    title: 'Publish preview',
    kind: 'ai',
    prompt: 'Publish a preview',
    action: 'new_ai_session',
    color: '#8b5cf6',
    icon: 'send',
    group: 'Release',
  },
]);
export const commandEditorEditingId = signal<string | undefined>(undefined);
export const commandEditorSelection = signal<string[]>([]);
let commandEditorSelectionAnchor: string | undefined;
/** The Commands selection menu's anchor in the demo (HS2-8VAEM7), over the production wiring. */
export const commandEditorMenu = signal<TriggeredMenuState | undefined>(undefined);
const commandEditorSettingsSelection = (): SettingsSelection =>
  pruneSettingsSelection(
    { ids: commandEditorSelection.value, anchor: commandEditorSelectionAnchor },
    commandEditorCommands.value.map((command) => command.id),
  );
export const commandEditorExtraGroups = signal<string[]>([]);
export const commandEditorMessage = signal('');
export const commandEditorIconSearch = signal('');
export function openCommandEditorDemo(id: string) {
  commandEditorEditingId.value = id;
  commandEditorIconSearch.value = '';
  void loadLucideCatalog();
  document.querySelector<HTMLElement>(`#${COMMAND_EDITOR_DIALOG_ID}`)?.showPopover();
}
export function closeCommandEditorDemo() {
  document.querySelector<HTMLElement>(`#${COMMAND_EDITOR_DIALOG_ID}`)?.hidePopover();
  commandEditorEditingId.value = undefined;
  commandEditorIconSearch.value = '';
}
/** The demo edits through the production workflow, so new command fields (HS2-MA31ZN) work here too. */
export function updateCommandEditorField(id: string, field: string, value: string) {
  commandEditorCommands.value = editCommandDefinition(commandEditorCommands.value, id, field, value);
  if (field === 'id' && commandEditorEditingId.value === id) commandEditorEditingId.value = value;
}
export function reorderCommandEditorSetting(sourceId: string, target: CommandDropTarget) {
  reorderCommandEditorSettings([sourceId], target);
}
export function reorderCommandEditorSettings(sourceIds: readonly string[], target: CommandDropTarget) {
  const before = commandEditorCommands.value,
    next = reorderCommandsMultiple(before, sourceIds, target);
  commandEditorCommands.value = next;
  commandEditorExtraGroups.value = keptCommandGroups(before, next, commandEditorExtraGroups.value);
}
/** A click with Cmd/Ctrl (toggle) or Shift (range) intent, through the shared selection model (HS2-8VAEM7). */
export function selectCommandEditorRow(id: string, intent: { toggle?: boolean; range?: boolean }) {
  const next = selectSettingsItem(
    commandEditorSettingsSelection(),
    commandEditorCommands.value.map((command) => command.id),
    id,
    { metaKey: Boolean(intent.toggle), ctrlKey: false, shiftKey: Boolean(intent.range) },
    true,
  );
  commandEditorSelection.value = [...next.ids];
  commandEditorSelectionAnchor = next.anchor;
}
/** The production New Command Group dialog over the fixture commands (HS2-6S1346; no window.prompt). */
export const commandEditorGroupDialog = createCommandGroupDialog((_project, name) => {
  const result = addCommandGroupName(name, commandEditorCommands.value, commandEditorExtraGroups.value);
  if (result.groups) commandEditorExtraGroups.value = result.groups;
  return result.message;
});
export function addCommandEditorGroup() {
  commandEditorGroupDialog.open('demo');
}
export function deleteCommandEditorGroup(group: string) {
  commandEditorExtraGroups.value = commandEditorExtraGroups.value.filter((item) => item !== group);
}
/** HS2-8VAEM7: the selection menu's Delete N Commands. */
export function deleteCommandEditorSettings(ids: readonly string[]) {
  for (const id of ids) deleteCommandEditorSetting(id);
}
/** A delete from the selection menu closes it, as the app's binding does (HS2-8VAEM7). */
function deleteFromCommandEditorMenu(ids: readonly string[]) {
  commandEditorMenu.value = undefined;
  deleteCommandEditorSettings(ids);
}
export function deleteCommandEditorSetting(id: string) {
  const before = commandEditorCommands.value;
  commandEditorCommands.value = before.filter((command) => command.id !== id);
  commandEditorExtraGroups.value = keptCommandGroups(
    before,
    commandEditorCommands.value,
    commandEditorExtraGroups.value,
  );
  commandEditorSelection.value = commandEditorSelection.value.filter((item) => item !== id);
  if (commandEditorEditingId.value === id) closeCommandEditorDemo();
}
export function addCommandEditorSetting() {
  const existing = new Set(commandEditorCommands.value.map((command) => command.id));
  let index = 1,
    id = 'command-1';
  while (existing.has(id)) id = `command-${++index}`;
  commandEditorCommands.value = [
    ...commandEditorCommands.value,
    { id, title: 'New command', kind: 'shell', command: '' },
  ];
  openCommandEditorDemo(id);
}
export function ProjectSidebarDemo() {
  // Kerf ResizableRegion owns the grip, pointer, and separator keyboard resizing (HS2-TH52Y3); the
  // shared catalog wireResizableRegions commit mirrors the settled height into projectSidebarHeight.
  return (
    <>
      <CatalogExample
        label="Resizable"
        note="Drag or use the arrow keys on the grip to resize the sidebar."
        viewport={{ width: 'sidebar', layout: 'flex-column', frame: 'solid', surface: 'default', overflow: 'hidden' }}
      >
        <ResizableRegion
          id={PROJECT_SIDEBAR_REGION_ID}
          label="Project Sidebar"
          size={projectSidebarHeight.value}
          min={PROJECT_SIDEBAR_MIN_HEIGHT}
          max={PROJECT_SIDEBAR_MAX_HEIGHT}
          axis="vertical"
        >
          <ProjectSidebar
            completedToday={6}
            inProgress={3}
            completionTrend={completionTrend}
            branch="feature/client-sidebar"
            unpushed={6}
            uncommitted={2}
            views={sidebarViews}
            selectedViewId={selectedViewId.value}
            commandGroupLabel="Project commands"
            commands={demoSidebarCommandItems()}
            commandGroupExpanded={commandGroupExpanded.value}
            collapsedCommandGroups={collapsedCommandGroups.value}
            driveRunning={driveRunning.value}
            driveTool="codex"
            driveTools={demoAiTools}
            driveSelection={{ tool: 'codex' }}
            driveDefaultSelection={{ tool: 'codex', model: 'gpt-5.6', effort: 'high' }}
            openCount={17}
            upNextCount={4}
            activeCount={2}
            conversationOpen={projectSidebarSettings.conversationOpen.value}
            conversationDisabled={projectSidebarSettings.conversationDisabled.value}
            conversationUnread={Number(projectSidebarSettings.conversationUnread.value)}
            page={projectSidebarSettings.page.value}
            live={{
              host: projectSidebarSettings.hostReported.value
                ? {
                    ...hostGaugeDemoReadings,
                    ...(projectSidebarSettings.remoteHost.value ? { hostName: 'Build host' } : {}),
                  }
                : noHostReport,
              summary: projectSidebarLiveSummary,
              hostIsRemote: projectSidebarSettings.remoteHost.value,
              callouts: projectSidebarSettings.hostCallouts.value ? DEMO_HOST_CALLOUTS : [],
            }}
          />
        </ResizableRegion>
      </CatalogExample>
      <DemoEvent>{sidebarEvent.value}</DemoEvent>
    </>
  );
}
/** Install this file's demo interactions on the catalog root (HS2-HMVBZW). */
function wireProjectSidebarDemo(root: HTMLElement): () => void {
  const demoListeners = createScope();
  demoListeners.add(
    wirePagedViews(root, {
      onPageChange: (page, view) => {
        if (view === PROJECT_SIDEBAR_PAGED_VIEW_ID)
          projectSidebarSettings.page.value = page === 'host-stats' ? 'host-stats' : 'project';
      },
    }),
  );
  demoListeners.add(wireInputDialogs(root, { group: commandEditorGroupDialog }));
  // The production settings selection over the demo's command selection and menu (HS2-8VAEM7).
  demoListeners.add(
    wireSettingsSelection(root, {
      items: () => commandEditorCommands.value.map((command) => command.id),
      selection: commandEditorSettingsSelection,
      select: (_page, next) => {
        commandEditorSelection.value = [...next.ids];
        commandEditorSelectionAnchor = next.anchor;
      },
      openMenu: (_page, at) => {
        commandEditorMenu.value = at;
        revealContextPopupMenu(SETTINGS_SELECTION_MENU_SURFACE, at, root);
      },
      currentPage: () => COMMAND_SETTINGS_PAGE,
    }),
  );
  demoListeners.add(
    wireContextMenuDismissal(root, [
      {
        surface: SETTINGS_SELECTION_MENU_SURFACE,
        isOpen: () => Boolean(commandEditorMenu.value),
        stateToken: () => commandEditorMenu.value,
        close: () => {
          commandEditorMenu.value = undefined;
        },
        hide: true,
      },
    ]),
  );
  // The production CommandSettingsEditor handlers over the fixture command list (HS2-RWY78R).
  demoListeners.add(
    wireCommandSettingsEditor(root, {
      ownsCommand: (id) => commandEditorCommands.value.some((command) => command.id === id),
      openEditor: openCommandEditorDemo,
      closeEditor: closeCommandEditorDemo,
      onEditorClosed: () => {
        commandEditorEditingId.value = undefined;
        commandEditorIconSearch.value = '';
      },
      addCommand: addCommandEditorSetting,
      deleteCommand: (id) => {
        deleteFromCommandEditorMenu([id]);
      },
      deleteCommands: deleteFromCommandEditorMenu,
      addGroup: addCommandEditorGroup,
      deleteGroup: deleteCommandEditorGroup,
      retryLoad: () => {
        commandEditorMessage.value = 'Retry requested.';
      },
      selection: () => commandEditorSelection.value,
      orderedIds: () => commandEditorCommands.value.map((command) => command.id),
      selectOnly: (id) => {
        selectCommandEditorRow(id, {});
      },
      reorder: reorderCommandEditorSettings,
      updateField: updateCommandEditorField,
      setIconSearch: (query) => {
        commandEditorIconSearch.value = query;
      },
      chooseAi: (id, choice) => {
        commandEditorMessage.value =
          choice.kind === 'default' ? `${id} uses the default AI.` : `${id} AI ${choice.kind} set to ${choice.value}.`;
      },
      openManualModel: (id) => {
        commandEditorMessage.value = `Manual model entry requested for ${id}.`;
      },
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.openRepositoryStatus.selector, () => {
      sidebarEvent.value = 'Repository status requested.';
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.addView.selector, () => {
      sidebarEvent.value = 'New view editor requested.';
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.selectView.selector, (_event, target) => {
      const id = requireData(target, 'itemId');
      selectedViewId.value = id;
      sidebarEvent.value = `${sidebarViews.find((view) => view.id === id)?.label ?? 'View'} selected.`;
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.toggleCommandGroup.selector, () => {
      commandGroupExpanded.value = !commandGroupExpanded.value;
      sidebarEvent.value = commandGroupExpanded.value ? 'Command group expanded.' : 'Command group collapsed.';
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.toggleCommandSection.selector, (_event, target) => {
      const group = target.closest<HTMLElement>('[data-command-group]')?.dataset.commandGroup;
      if (!group) return;
      collapsedCommandGroups.value = collapsedCommandGroups.value.includes(group)
        ? collapsedCommandGroups.value.filter((item) => item !== group)
        : [...collapsedCommandGroups.value, group];
      sidebarEvent.value = collapsedCommandGroups.value.includes(group) ? `${group} collapsed.` : `${group} expanded.`;
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.runCommand.selector, (_event, target) => {
      const id = requireData(target, 'itemId');
      runningCommandId.value = runningCommandId.value === id ? undefined : id;
      sidebarEvent.value = runningCommandId.value
        ? `${sidebarCommands.find((command) => command.id === id)?.label ?? 'Command'} started.`
        : 'Command stopped.';
    }),
  );
  demoListeners.add(
    delegate(root, 'change', '[data-settings="project-sidebar"] [name]', (_event, target) => {
      const control = target as FormControl;
      if (control.getAttribute('name') === 'conversation-open')
        projectSidebarSettings.conversationOpen.value = control.checked;
      else if (control.getAttribute('name') === 'conversation-disabled')
        projectSidebarSettings.conversationDisabled.value = control.checked;
      else if (control.getAttribute('name') === 'conversation-unread')
        projectSidebarSettings.conversationUnread.value = control.value as '0' | '3' | '120';
      else if (control.getAttribute('name') === 'host-reported')
        projectSidebarSettings.hostReported.value = control.checked;
      else if (control.getAttribute('name') === 'host-callouts')
        projectSidebarSettings.hostCallouts.value = control.checked;
      else if (control.getAttribute('name') === 'remote-host')
        projectSidebarSettings.remoteHost.value = control.checked;
      else if (control.getAttribute('name') === 'page')
        projectSidebarSettings.page.value = control.value === 'host-stats' ? 'host-stats' : 'project';
    }),
  );
  demoListeners.add(
    delegate(root, 'click', `.project-sidebar ${COMMANDS_AND_AI_ACTIONS.openConversation.selector}`, () => {
      projectSidebarSettings.conversationOpen.value = !projectSidebarSettings.conversationOpen.value;
      if (projectSidebarSettings.conversationOpen.value) projectSidebarSettings.conversationUnread.value = '0';
      syncProjectSidebarSettingsControls(root);
      sidebarEvent.value = projectSidebarSettings.conversationOpen.value
        ? 'Conversation opened.'
        : 'Conversation closed.';
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.toggleDrive.selector, () => {
      driveRunning.value = !driveRunning.value;
      sidebarEvent.value = driveRunning.value ? 'Codex drive started.' : 'Codex drive stopped.';
    }),
  );
  return () => {
    demoListeners.dispose();
  };
}

/** The catalog entries this file renders (HS2-HMVBZW). */
export const demoModule: DemoModule = {
  entries: {
    'project-sidebar': {
      catalogExamples: true,
      Demo: ProjectSidebarDemo,
      Settings: ProjectSidebarSettings,
      reset: resetProjectSidebarDemo,
    },
  },
  wire: wireProjectSidebarDemo,
};
