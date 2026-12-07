import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Checkbox } from '@kerfjs/ui/checkbox';
import { ResizableRegion } from '@kerfjs/ui/resizable-region';
import { Select } from '@kerfjs/ui/select';
import { wirePagedViews } from '@kerfjs/ui/wire-paged-views';
import { delegate, type SafeHtml, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type {
  CommandDefinition,
  GuidanceInterviewReview,
  GuidanceOverview,
  GuidanceRecommendationReport,
} from '../api';
import { createCommandGroupDialog } from '../command-group-dialog';
import { type CommandDropTarget, keptCommandGroups, reorderCommandsMultiple } from '../command-order';
import type { ScheduleView } from '../command-schedules';
import { addCommandGroupName, editCommandDefinition } from '../command-settings-workflow';
import { AiToolSettings } from '../components/ai-tool-settings';
import { CommandGroupDialog } from '../components/command-group-dialog';
import { CommandNavigation, type CommandNavigationItem } from '../components/command-navigation';
import { COMMAND_EDITOR_DIALOG_ID, CommandSettingsEditor } from '../components/command-settings-editor';
import { wireCommandSettingsEditor } from '../components/command-settings-editor-interactions';
import { DriveControl } from '../components/drive-control';
import { type AiToolDescriptor, DriveOptionsMenu } from '../components/drive-options-menu';
import { GuidanceSettings } from '../components/guidance-settings';
import { HostCallouts } from '../components/host-callouts';
import { HostResourceSummary } from '../components/host-resource-summary';
import { HostStatsPage } from '../components/host-stats-page';
import { NotificationNavigation } from '../components/notification-navigation';
import { PROJECT_SIDEBAR_PAGED_VIEW_ID, ProjectSidebar, type ProjectSidebarPage } from '../components/project-sidebar';
import { ProjectSummary } from '../components/project-summary';
import { RepositorySummary } from '../components/repository-summary';
import { SettingsNavigation } from '../components/settings-navigation';
import { ViewNavigation, type ViewNavigationItem } from '../components/view-navigation';
import { hostGaugeReadings } from '../host-gauges';
import { wireInputDialogs } from '../input-dialog-interactions';
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import { loadLucideCatalog } from '../lucide-catalog';
import { type HostCallout, projectLiveSummary } from '../project-live-summary';
import { DemoEvent } from './components/demo-event';
import { DEMO_ACTIONS } from './demo-actions';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import { hostGaugeDemoReadings, remoteHostGaugeDemoReadings } from './host-gauge-fixtures';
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
const DEMO_HOST_CALLOUTS: readonly HostCallout[] = [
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
const projectSidebarLiveSummary = projectLiveSummary([demoLiveState('quiet')], DEMO_LIVE_NOW_MS);
/** A busy machine's AI rate, scaled with a suffix over its unit (HS2-GM2JXQ). */
const busyAiSummary = projectSidebarLiveSummary && { ...projectSidebarLiveSummary, tokensPerMinute: 141_075 };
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
  { id: 'verify', label: 'Verify project', color: '#14b8a6', icon: 'test', group: 'Quality' },
  { id: 'build', label: 'Build clients', color: '#f97316', icon: 'build', kind: 'shell', group: 'Quality' },
  // The transparent palette slot (no fill) aligns with the filled rows (HS2-F9JKMJ).
  { id: 'everything', label: 'Run everything', color: 'transparent', icon: 'balloon', group: 'Quality' },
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
];

/** One sidebar specimen in a sidebar-width (272px) Kerf frame (HS2-5K0VN4), with the shared sidebar event log below it. Resizing
 * the sidebar does not write to the log, so no stale height readout lingers (HS2-3HC2A7, HS2-7F6MJ7). */
function DemoFrame({ children, label = 'Interactive' }: { children: SafeHtml; label?: string }) {
  return (
    <CatalogExample label={label} viewport={{ width: 'sidebar' }}>
      {children}
      <DemoEvent>{sidebarEvent.value}</DemoEvent>
    </CatalogExample>
  );
}
const completionTrend = [3, 0, 2, 5, 4, 7, 6];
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
/** The non-interactive resource summary in both of its layouts (HS2-JS0ZQW). */
export function HostResourceSummaryDemo() {
  return (
    <>
      <DemoFrame label="Project Page">
        <HostResourceSummary readings={hostGaugeDemoReadings} summary={projectSidebarLiveSummary} />
      </DemoFrame>
      <CatalogExample label="Host Stats with CPU History" viewport={{ width: 'sidebar' }}>
        <HostResourceSummary readings={hostGaugeDemoReadings} summary={projectSidebarLiveSummary} layout="page" />
      </CatalogExample>
      <CatalogExample label="Host Stats with Per-Core CPU" viewport={{ width: 'sidebar' }}>
        <HostResourceSummary
          readings={{ ...hostGaugeDemoReadings, cpuCores: [14, 33, 72, 0, 46, 11, 86, 38], cpuCoreCount: 8 }}
          summary={projectSidebarLiveSummary}
          layout="page"
        />
      </CatalogExample>
      <CatalogExample label="Busy AI Rate" viewport={{ width: 'sidebar' }}>
        <HostResourceSummary readings={hostGaugeDemoReadings} summary={busyAiSummary} />
      </CatalogExample>
      <CatalogExample label="Stale and Unavailable Readings" viewport={{ width: 'sidebar' }}>
        <HostResourceSummary readings={remoteHostGaugeDemoReadings} />
      </CatalogExample>
      <CatalogExample label="Measured and Unavailable Readings" viewport={{ width: 'sidebar' }}>
        <HostResourceSummary readings={{ ...remoteHostGaugeDemoReadings, cpu: hostGaugeDemoReadings.cpu }} />
      </CatalogExample>
    </>
  );
}
/** The Host Stats sidebar page: resources, per-disk storage, and active network interfaces (HS2-NJE8DW). */
export function HostStatsPageDemo() {
  const multiGpuReadings = {
    ...hostGaugeDemoReadings,
    hardware: hostGaugeDemoReadings.hardware?.map((row) =>
      row.kind === 'gpu'
        ? {
            ...row,
            summary: [],
            devices: [
              ...row.devices,
              { id: 'gpu-two', name: 'GPU 2', readings: [{ label: 'Activity', value: '64%', raw: 64 }] },
            ],
          }
        : row,
    ),
  };
  // HS2-R5W6CP: one interface of each best-guess type; only the physical ones count toward the total.
  const kinds = ['wifi', 'ethernet', 'cellular', 'vpn', 'virtual', 'other'] as const;
  const everyNetworkTypeReadings = {
    ...hostGaugeDemoReadings,
    hardware: hostGaugeDemoReadings.hardware?.map((row) =>
      row.kind === 'network'
        ? {
            ...row,
            devices: kinds.map((kind, index) => ({
              id: `network-${kind}`,
              name: ['en0', 'en7', 'pdp_ip0', 'utun8', 'bridge100', 'xyz0'][index],
              kind,
              counted: kind === 'wifi' || kind === 'ethernet',
              readings: [
                { label: 'RX', value: `${(6 - index) * 2} kB/s`, raw: (6 - index) * 2_000 },
                { label: 'TX', value: `${6 - index} kB/s`, raw: (6 - index) * 1_000 },
              ],
            })),
          }
        : row,
    ),
  };
  return (
    <>
      <DemoFrame label="Local Host">
        <HostStatsPage readings={hostGaugeDemoReadings} summary={projectSidebarLiveSummary} />
      </DemoFrame>
      <CatalogExample label="Every Network Interface Type" viewport={{ width: 'sidebar' }}>
        <HostStatsPage readings={everyNetworkTypeReadings} />
      </CatalogExample>
      <CatalogExample label="Stale and Unavailable Readings" viewport={{ width: 'sidebar' }}>
        <HostStatsPage readings={remoteHostGaugeDemoReadings} />
      </CatalogExample>
      <CatalogExample label="Multiple GPUs Without a Host Total" viewport={{ width: 'sidebar' }}>
        <HostStatsPage readings={multiGpuReadings} />
      </CatalogExample>
      <CatalogExample label="Remote Host With Callouts" viewport={{ width: 'sidebar' }}>
        <HostStatsPage
          readings={{ ...hostGaugeDemoReadings, hostName: 'Build host' }}
          callouts={DEMO_HOST_CALLOUTS}
          hostIsRemote
        />
      </CatalogExample>
    </>
  );
}
/** Host threshold callouts as Host Stats shows them under its host header (HS2-NJE8DW). */
export function HostCalloutsDemo() {
  return (
    <>
      <CatalogExample label="Warning and Critical" viewport={{ width: 'sidebar' }}>
        <HostCallouts callouts={DEMO_HOST_CALLOUTS} />
      </CatalogExample>
      <CatalogExample label="One Warning" viewport={{ width: 'sidebar' }}>
        <HostCallouts callouts={DEMO_HOST_CALLOUTS.slice(0, 1)} />
      </CatalogExample>
    </>
  );
}
export function ProjectSummaryDemo() {
  return (
    <>
      <DemoFrame label="Default">
        <ProjectSummary completedToday={6} inProgress={3} trend={completionTrend} />
      </DemoFrame>
      <CatalogExample label="Project Stats Selected" viewport={{ width: 'sidebar' }}>
        <ProjectSummary completedToday={6} inProgress={3} trend={completionTrend} pressed />
      </CatalogExample>
      <CatalogExample label="Success Tone" viewport={{ width: 'sidebar' }}>
        <ProjectSummary
          completedToday={12}
          inProgress={5}
          trend={completionTrend.map((value) => value * 2)}
          chartTone="success"
        />
      </CatalogExample>
      <CatalogExample label="Compact with Background Trend" viewport={{ width: 'sidebar' }}>
        <ProjectSummary
          completedToday={2}
          inProgress={4}
          trend={completionTrend}
          backgroundTrend={completionTrend.map((value) => value * 2)}
          size="compact"
        />
      </CatalogExample>
    </>
  );
}
export function RepositorySummaryDemo() {
  return (
    <DemoFrame>
      <RepositorySummary branch="feature/client-sidebar" unpushed={6} uncommitted={2} />
    </DemoFrame>
  );
}
export function ViewNavigationDemo() {
  return (
    <DemoFrame>
      <ViewNavigation items={sidebarViews} selectedId={selectedViewId.value} />
    </DemoFrame>
  );
}
export function CommandNavigationDemo() {
  return (
    <DemoFrame>
      <CommandNavigation
        label="Project commands"
        expanded={commandGroupExpanded.value}
        collapsedGroups={collapsedCommandGroups.value}
        commands={sidebarCommands.map((command) => ({ ...command, running: command.id === runningCommandId.value }))}
      />
    </DemoFrame>
  );
}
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
export function selectCommandEditorRow(id: string, intent: { toggle?: boolean; range?: boolean }) {
  const ordered = commandEditorCommands.value.map((command) => command.id),
    current = commandEditorSelection.value;
  if (intent.range && commandEditorSelectionAnchor) {
    const from = ordered.indexOf(commandEditorSelectionAnchor),
      to = ordered.indexOf(id);
    if (from >= 0 && to >= 0) {
      const [lo, hi] = from < to ? [from, to] : [to, from];
      commandEditorSelection.value = ordered.slice(lo, hi + 1);
      return;
    }
  }
  if (intent.toggle) {
    commandEditorSelection.value = current.includes(id) ? current.filter((item) => item !== id) : [...current, id];
    commandEditorSelectionAnchor = id;
    return;
  }
  commandEditorSelection.value = [id];
  commandEditorSelectionAnchor = id;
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
export function deleteCommandEditorSetting(id: string) {
  const before = commandEditorCommands.value;
  commandEditorCommands.value = before.filter((command) => command.id !== id);
  commandEditorExtraGroups.value = keptCommandGroups(
    before,
    commandEditorCommands.value,
    commandEditorExtraGroups.value,
  );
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
/** A synthetic scheduled AI command and its daily schedule (HS2-W3ZXHK). */
const SCHEDULED_DEMO_COMMAND: CommandDefinition = {
  id: 'nightly-review',
  title: 'Nightly review',
  kind: 'ai',
  prompt: 'Review the day',
  color: '#3b82f6',
  icon: 'file-text',
  // Its tickets move to Trash once completed (HS2-27C161).
  cleanup: 'delete',
};
const SCHEDULED_DEMO_VIEW: ScheduleView = {
  schedule: {
    command_id: 'nightly-review',
    time_zone: 'UTC',
    local_time: '21:00',
    paused: false,
    recurrence: { kind: 'daily', every: 1, start_date: '2027-02-15' },
  },
  next_runs: ['2027-02-15T21:00:00Z', '2027-02-16T21:00:00Z', '2027-02-17T21:00:00Z'],
  history: [],
};
export function CommandSettingsEditorDemo() {
  return (
    <>
      <CatalogExample label="Interactive" viewport={{ width: 'full' }}>
        <CommandSettingsEditor
          commands={commandEditorCommands.value}
          extraGroups={commandEditorExtraGroups.value}
          editingId={commandEditorEditingId.value}
          selectedIds={commandEditorSelection.value}
          iconSearch={commandEditorIconSearch.value}
          message={commandEditorMessage.value}
        />
        <CommandGroupDialog state={commandEditorGroupDialog.state.value} />
      </CatalogExample>
      {/* Before the project's first command settings read answers, and after it fails (HS2-BZKTDC). Each
          extra editor names its own dialog so the page keeps unique ids (HS2-CP5F46). */}
      {/* A scheduled AI command: its … menu offers Manage Schedule… with the calendar-clock icon (HS2-W3ZXHK). */}
      <CatalogExample label="Scheduled AI Command" viewport={{ width: 'full' }}>
        <CommandSettingsEditor
          commands={[SCHEDULED_DEMO_COMMAND]}
          schedules={[SCHEDULED_DEMO_VIEW]}
          scheduleDialog={{ commandTitle: SCHEDULED_DEMO_COMMAND.title }}
          dialogId="command-editor-dialog-scheduled"
        />
      </CatalogExample>
      <CatalogExample label="Loading" viewport={{ width: 'full' }}>
        <CommandSettingsEditor commands={[]} loadState="loading" dialogId="command-editor-dialog-loading" />
      </CatalogExample>
      <CatalogExample label="Load Failed" viewport={{ width: 'full' }}>
        <CommandSettingsEditor
          commands={[]}
          loadState="failed"
          loadError="Hot Sheet could not reach the server."
          dialogId="command-editor-dialog-load-failed"
          message={commandEditorMessage.value}
        />
      </CatalogExample>
    </>
  );
}
export function DriveControlDemo() {
  return (
    <DemoFrame>
      <DriveControl running={driveRunning.value} tool="Codex" />
    </DemoFrame>
  );
}
export function DriveOptionsMenuDemo() {
  return (
    <DemoFrame>
      {/* The stage anchors the context-mode menu below a 14rem spacer; the demo wiring opens it. */}
      <div style="position:relative;margin-top:14rem;height:1px">
        <DriveOptionsMenu
          tools={demoAiTools}
          selection={{ tool: 'codex', model: 'gpt-5.6', effort: 'high' }}
          defaultSelection={{ tool: 'codex', model: 'gpt-5.6', effort: 'high' }}
          x={320}
          y={360}
        />
      </div>
    </DemoFrame>
  );
}
export function AiToolSettingsDemo() {
  return (
    <>
      <CatalogExample label="Backup Configured">
        <AiToolSettings
          tools={demoAiTools}
          selection={{ tool: 'codex', fallback_tools: ['claude'], model: 'gpt-5.6', effort: 'high' }}
          saveError="The server refused the requested AI defaults."
        />
      </CatalogExample>
      <CatalogExample label="Add Backup">
        <AiToolSettings tools={demoAiTools} selection={{ tool: 'codex', model: 'gpt-5.6' }} />
      </CatalogExample>
      {/* Reorderable backup rows with their "…" menus, and a provider left to add (HS2-83KTJF, HS2-CKEHAW). */}
      <CatalogExample label="Ordered Backups">
        <AiToolSettings
          tools={[
            ...demoAiTools,
            { ...demoAiTools[0], id: 'gemini', display_name: 'Gemini' },
            { ...demoAiTools[0], id: 'qwen', display_name: 'Qwen' },
          ]}
          selection={{ tool: 'codex', fallback_tools: ['qwen', 'claude'], model: 'gpt-5.6' }}
        />
      </CatalogExample>
    </>
  );
}
export function GuidanceSettingsDemo() {
  const interview: GuidanceInterviewReview = {
    state: 'not_started',
    preview: {
      fingerprint: 'interview-demo-v1',
      context: {
        signals: ['react', 'vue'],
        candidates: [
          {
            id: 'candidate-1',
            source: 'playbook',
            kind: 'rule',
            name: 'react-review',
            version: 1,
            pinned_commit: '1111111111111111111111111111111111111111',
            selected: false,
            evidence: ['package.json: react'],
          },
        ],
      },
      questions: [
        {
          id: 'active-framework',
          prompt: 'Which detected UI frameworks are actively used?',
          choices: ['react', 'vue'],
        },
      ],
      outbound_prompt:
        'Use only this context: {"signals":["react","vue"],"candidates":["candidate-1"]}. Return advisory JSON only.',
    },
    answer: null,
  };
  const recommendations: GuidanceRecommendationReport = {
    fingerprint: 'demo-signals-a',
    signals: [{ key: 'manifest', evidence: 'Cargo.toml' }],
    candidates: [
      {
        source: 'playbook',
        kind: 'rule',
        name: 'rust-lint',
        version: 2,
        description: 'Use the Rust lint and formatting defaults.',
        pinned_commit: '1111111111111111111111111111111111111111',
        evidence: ['Cargo.toml', 'Rust rule tags'],
        fingerprint: 'rust-lint-v2',
        selected: false,
        installed_version: 1,
        state: 'new',
      },
      {
        source: 'playbook',
        kind: 'skill',
        name: 'rust-review',
        version: 1,
        description: 'Review Rust changes with the pinned project skill.',
        pinned_commit: '1111111111111111111111111111111111111111',
        evidence: ['Cargo.toml', 'Rust skill name'],
        fingerprint: 'rust-review-v1',
        selected: false,
        installed_version: null,
        state: 'dismissed',
      },
    ],
    changes: [
      { source: 'playbook', kind: 'rule', name: 'rust-lint', change: 'changed' },
      { source: 'playbook', kind: 'rule', name: 'old-rust-rule', change: 'withdrawn' },
    ],
    source_registration_suggested: false,
    first_accept_replaces_bundled_default: false,
  };
  const updateOverview: GuidanceOverview = {
    owner: 'builtin',
    explicit_selection: true,
    default_repository: '',
    sources: [
      {
        id: 'playbook',
        repository: 'https://example.test/playbook.git',
        requested_ref: 'main',
        commit: '1111111111111111111111111111111111111111',
        rules: [
          {
            name: 'example',
            description: 'Example rule',
            version: 1,
            installed_version: 1,
            owner: null,
            tags: [],
            selected: true,
          },
        ],
        skills: [{ name: 'example-skill', selected: true }],
      },
    ],
  };
  const update = {
    id: 'playbook',
    requested_ref: 'main',
    pinned_commit: updateOverview.sources[0].commit,
    observed_commit: '2222222222222222222222222222222222222222',
    state: 'revision_changed' as const,
    other_refs: [{ reference: 'refs/tags/v2', commit: '3333333333333333333333333333333333333333' }],
    other_refs_truncated: false,
  };
  return (
    <>
      <CatalogExample label="Guidance Interview: Preview and Consent">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          interview={interview}
        />
      </CatalogExample>
      <CatalogExample label="Guidance Interview: Awaiting Answer">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          interview={{ ...interview, state: 'awaiting_answer' }}
          interviewAnswerDraft='{"advice":[{"candidate_id":"candidate-1","stance":"uncertain","explanation":"Ask which framework runs in production."}]}'
        />
      </CatalogExample>
      <CatalogExample label="Guidance Interview: Advisory Answer">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          interview={{
            ...interview,
            state: 'answered',
            answer: {
              advice: [
                {
                  candidate_id: 'candidate-1',
                  stance: 'uncertain',
                  explanation: 'Ask which framework runs in production.',
                },
              ],
            },
          }}
        />
      </CatalogExample>
      <CatalogExample label="Guidance Interview: Offline or Unknown">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          interviewError="Local interview status is unavailable."
        />
      </CatalogExample>
      <CatalogExample label="Recommendations: Changed, Dismissed, and Withdrawn">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          recommendations={recommendations}
        />
      </CatalogExample>
      <CatalogExample label="Recommendations: Selected and Reviewed">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          recommendations={{
            ...recommendations,
            changes: [],
            candidates: [{ ...recommendations.candidates[0], selected: true, state: 'accepted' }],
          }}
        />
      </CatalogExample>
      <CatalogExample label="Recommendations: No Source and First Selection">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          recommendations={{
            ...recommendations,
            candidates: [],
            changes: [],
            source_registration_suggested: true,
            first_accept_replaces_bundled_default: true,
          }}
        />
      </CatalogExample>
      <CatalogExample label="Recommendations: Checking and Unknown">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          recommendations={recommendations}
          recommendationsLoading
          recommendationsError="Local project evidence is unavailable."
        />
      </CatalogExample>
      <CatalogExample label="Description-First Rules with Installation Status">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository="https://github.com/Small-Tale/ai-playbook.git"
          sourceRef="v1.2.0"
          sourceId="ai-playbook"
          ownerFilter=""
          tagFilter=""
          overview={{
            owner: 'builtin',
            explicit_selection: true,
            default_repository: 'https://github.com/Small-Tale/ai-playbook.git',
            sources: [
              {
                id: 'ai-playbook',
                repository: 'https://github.com/Small-Tale/ai-playbook.git',
                requested_ref: 'v1.2.0',
                commit: '7cb9499a655a15213666d684a6659db43f840acf',
                rules: [
                  {
                    name: 'rust-lint-and-format',
                    version: 1,
                    installed_version: null,
                    description: 'Rust lint and formatting defaults',
                    owner: 'rust',
                    tags: ['rust', 'lint'],
                    selected: false,
                  },
                  {
                    name: 'hotsheet-visual-qa',
                    version: 2,
                    installed_version: 1,
                    description: 'Visual review of rendered changes',
                    owner: 'hotsheet',
                    tags: ['ui', 'testing'],
                    selected: true,
                  },
                ],
                skills: [{ name: 'example-skill', selected: false }],
              },
            ],
          }}
        />
      </CatalogExample>
      <CatalogExample label="Source Revision Available and Reviewed">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          updates={[update]}
          review={{
            update,
            changes: [
              { name: 'example', kind: 'rule', change: 'updated', selected: true, before_version: 1, after_version: 2 },
              {
                name: 'new-rule',
                kind: 'rule',
                change: 'added',
                selected: false,
                before_version: null,
                after_version: 1,
              },
              {
                name: 'example-skill',
                kind: 'skill',
                change: 'updated',
                selected: true,
                before_version: null,
                after_version: null,
              },
            ],
          }}
        />
      </CatalogExample>
      <CatalogExample label="Current Source">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          updates={[{ ...update, observed_commit: update.pinned_commit, state: 'current' }]}
        />
      </CatalogExample>
      <CatalogExample label="Stale Source Check">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="playbook"
          ownerFilter=""
          tagFilter=""
          overview={updateOverview}
          updates={[update]}
          updatesCheckedAt={Date.UTC(2026, 9, 21, 12)}
          updatesError="Source could not be checked."
        />
      </CatalogExample>
      <CatalogExample label="Unregistered">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="ai-playbook"
          ownerFilter=""
          tagFilter=""
        />
      </CatalogExample>
      <CatalogExample label="Bundled Guidance Needs Review">
        <GuidanceSettings
          loading={false}
          message=""
          query=""
          repository=""
          sourceRef="main"
          sourceId="ai-playbook"
          ownerFilter=""
          tagFilter=""
          bundledGuidanceBlocked={[
            { path: 'AGENTS.md', section: 'ticket-driven-work', installedVersion: 1, bundledVersion: 6 },
          ]}
        />
      </CatalogExample>
      {(['current', 'outdated', 'unlocked', 'unknown'] as const).map((state) => (
        <CatalogExample label={`Standalone Rulesync ${state}`}>
          <GuidanceSettings
            loading={false}
            message=""
            query=""
            repository=""
            sourceRef="main"
            sourceId="ai-playbook"
            ownerFilter=""
            tagFilter=""
            rulesyncUpdateReport={{
              state,
              executable_version: '38.0.0',
              sources: [
                {
                  source: 'https://github.com/Small-Tale/ai-playbook.git',
                  state,
                  requested_ref: 'main',
                  locked_ref: state === 'unlocked' ? null : 'fcb8556bef14a9dfdaf8cc53f8b36dfb13d9a36a',
                  latest_ref: state === 'unknown' ? null : '7cb9499a655a15213666d684a6659db43f840acf',
                },
              ],
              ...(state === 'unknown' ? { reason: 'Source ref could not be resolved' } : {}),
            }}
          />
        </CatalogExample>
      ))}
    </>
  );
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
            commands={sidebarCommands.map((command) => ({
              ...command,
              running: command.id === runningCommandId.value,
            }))}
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
export function SettingsNavigationDemo() {
  return (
    <>
      <CatalogExample label="Interactive" viewport={{ width: 'sidebar' }}>
        <SettingsNavigation selected="guidance" collapseControl />
      </CatalogExample>
      {/* Pairing requests waiting for approval count on Devices (HS2-BZHMEV). */}
      <CatalogExample label="Pairing Requests Waiting" viewport={{ width: 'sidebar' }}>
        <SettingsNavigation selected="general" pairingRequests={2} collapseControl />
      </CatalogExample>
    </>
  );
}
export function NotificationNavigationDemo() {
  return (
    <>
      <CatalogExample label="Active" viewport={{ width: 'sidebar' }}>
        <NotificationNavigation selected="pending" counts={{ pending: 3, day: 5, week: 12 }} collapseControl />
      </CatalogExample>
      {/* Paused: the footer offers Resume instead of Pause (HS2-QYA9SC). */}
      <CatalogExample label="Paused" viewport={{ width: 'sidebar' }} rootAttributes={{ 'data-demo-variant': 'paused' }}>
        <NotificationNavigation selected="pending" counts={{ pending: 3, day: 5, week: 12 }} paused collapseControl />
      </CatalogExample>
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
      deleteCommand: deleteCommandEditorSetting,
      addGroup: addCommandEditorGroup,
      deleteGroup: deleteCommandEditorGroup,
      retryLoad: () => {
        commandEditorMessage.value = 'Retry requested.';
      },
      selection: () => commandEditorSelection.value,
      orderedIds: () => commandEditorCommands.value.map((command) => command.id),
      selectRow: selectCommandEditorRow,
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
      const id = (target as HTMLElement).dataset.itemId!;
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
      const id = (target as HTMLElement).dataset.itemId!;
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
    'project-summary': { catalogExamples: true, Demo: ProjectSummaryDemo },
    'host-resource-summary': { catalogExamples: true, Demo: HostResourceSummaryDemo },
    'host-stats-page': { catalogExamples: true, Demo: HostStatsPageDemo },
    'host-callouts': { catalogExamples: true, Demo: HostCalloutsDemo },
    'project-sidebar': {
      catalogExamples: true,
      Demo: ProjectSidebarDemo,
      Settings: ProjectSidebarSettings,
      reset: resetProjectSidebarDemo,
    },
    'repository-summary': { catalogExamples: true, Demo: RepositorySummaryDemo },
    'settings-navigation': { catalogExamples: true, Demo: SettingsNavigationDemo },
    'notification-navigation': { catalogExamples: true, Demo: NotificationNavigationDemo },
    'view-navigation': { catalogExamples: true, Demo: ViewNavigationDemo },
    'command-navigation': { catalogExamples: true, Demo: CommandNavigationDemo },
    'command-settings-editor': { catalogExamples: true, Demo: CommandSettingsEditorDemo },
    'drive-control': { catalogExamples: true, Demo: DriveControlDemo },
    'drive-options-menu': { catalogExamples: true, Demo: DriveOptionsMenuDemo },
    'ai-tool-settings': { catalogExamples: true, Demo: AiToolSettingsDemo },
    'guidance-settings': { catalogExamples: true, Demo: GuidanceSettingsDemo },
  },
  wire: wireProjectSidebarDemo,
};
