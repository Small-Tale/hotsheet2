import '@kerfjs/ui/layout.css';

import { Badge } from '@kerfjs/ui/badge';
import { rem } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { ListHeader } from '@kerfjs/ui/list-header';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import type { SafeHtml } from 'kerfjs';
import {
  ArchiveRestore,
  Bell,
  BookOpen,
  Bot,
  CircleUserRound,
  Compass,
  Database,
  Flag,
  FlaskConical,
  FolderKanban,
  Folders,
  GitBranch,
  Keyboard,
  Lock,
  MemoryStick,
  MonitorSmartphone,
  RadioTower,
  ShieldCheck,
  SlidersHorizontal,
  TerminalSquare,
  Workflow,
  X,
  Zap,
} from 'lucide';

import { SHOW_LOADING_ACTIVITY_STORAGE_KEY } from '../browser-storage';
import { type FeatureId, featureOn } from '../feature-areas';
import { TERMINALS_ACTIONS } from '../interaction-attrs/terminals';
import { SidebarPane, type SidebarPanelParts } from './sidebar-panel';

export type SettingsCategory =
  | 'project-general'
  | 'orchestration'
  | 'sources'
  | 'milestones'
  | 'automation'
  | 'groups'
  | 'ai'
  | 'guidance'
  | 'ticket-guidance'
  | 'commands'
  | 'lifecycle'
  | 'terminals'
  | 'permissions'
  | 'development-strategy'
  | 'claim-backends'
  | 'remote-change'
  | 'general'
  | 'accounts'
  | 'notifications'
  | 'terminal-memory'
  | 'devices'
  | 'projects'
  | 'keyboard'
  | 'features';

/**
 * Project-scoped settings, followed by app-scoped (device-local) settings. The project-scoped General
 * comes first and holds Project Type (HS2-W27N1D) and the former Column view settings with automatic
 * grouping of new tickets (HS2-FN018Q); Orchestration follows it only for an Orchestration project.
 */
const projectCategories = [
  { id: 'project-general', label: 'General', icon: SlidersHorizontal, iconName: 'sliders-horizontal' },
  { id: 'orchestration', label: 'Orchestration', icon: Workflow, iconName: 'workflow' },
  { id: 'sources', label: 'Ticket sources', icon: Database, iconName: 'database' },
  { id: 'milestones', label: 'Milestones', icon: Flag, iconName: 'flag' },
  // Automation rules for new tickets, with the built-in Group new tickets rule first (HS2-Q60S9A).
  { id: 'automation', label: 'Automation', icon: Zap, iconName: 'zap' },
  // Every project group, including empty ones, with rename, merge, and delete (HS2-GXKX1Q).
  { id: 'groups', label: 'Ticket groups', icon: FolderKanban, iconName: 'folder-kanban' },
  { id: 'ai', label: 'AI tools', icon: Bot, iconName: 'bot' },
  { id: 'guidance', label: 'Project guidance', icon: BookOpen, iconName: 'book-open' },
  // Per-category and per-tag guidance AI tools receive with each ticket (HS2-6HNKGA, Design v1 choice B).
  { id: 'ticket-guidance', label: 'Ticket guidance', icon: Compass, iconName: 'compass' },
  { id: 'commands', label: 'Commands', icon: TerminalSquare, iconName: 'terminal-square' },
  { id: 'lifecycle', label: 'Lifecycle', icon: ArchiveRestore, iconName: 'archive-restore' },
  { id: 'terminals', label: 'Terminals', icon: TerminalSquare, iconName: 'terminal-square' },
  { id: 'permissions', label: 'Permissions', icon: ShieldCheck, iconName: 'shield-check' },
  { id: 'development-strategy', label: 'Development workflow', icon: GitBranch, iconName: 'git-branch' },
  // Where resource and ticket claims are kept, for this project and this machine (HS2-VXGJTD).
  { id: 'claim-backends', label: 'Claim backends', icon: Lock, iconName: 'lock' },
  // Hints that a Git remote moved: this machine's connections and this project's bindings (HS2-9DHKTF).
  { id: 'remote-change', label: 'Remote changes', icon: RadioTower, iconName: 'radio-tower' },
] as const;

const appCategories = [
  { id: 'general', label: 'General', icon: SlidersHorizontal, iconName: 'sliders-horizontal' },
  // Machine-wide provider sign-ins; ticket sources themselves belong to projects (HS2-SM9PM8).
  { id: 'accounts', label: 'Accounts', icon: CircleUserRound, iconName: 'circle-user-round' },
  // Machine-wide notifier channels, rules, and delivery options (HS2-DPBJJA).
  { id: 'notifications', label: 'Notifications', icon: Bell, iconName: 'bell' },
  // Machine-wide terminal history, replay, and warm-terminal limits (HS2-Y5DYC0).
  { id: 'terminal-memory', label: 'Terminal memory', icon: MemoryStick, iconName: 'memory-stick' },
  // This host's paired and pending browser devices (HS2-DXM0YN).
  { id: 'devices', label: 'Devices', icon: MonitorSmartphone, iconName: 'monitor-smartphone' },
  // Projects registered on this computer, with removal (HS2-R806FZ).
  { id: 'projects', label: 'Projects', icon: Folders, iconName: 'folders' },
  { id: 'keyboard', label: 'Keyboard', icon: Keyboard, iconName: 'keyboard' },
  // Feature areas a person turns on or off, machine-wide; last by the maintainer's choice (HS2-3GJZGG).
  { id: 'features', label: 'Features', icon: FlaskConical, iconName: 'flask-conical' },
] as const;

const allCategories = [...projectCategories, ...appCategories];

/** Every settings category in navigator order: project categories, then app categories. */
export const SETTINGS_CATEGORY_ORDER: readonly SettingsCategory[] = allCategories.map((item) => item.id);

/**
 * Where a settings control stores its value: a server path as the web client requests it
 * (`{project}` marks the project id; the project bridge decides whether the server sees it
 * checkout-scoped), or a browser `localStorage` key.
 */
export type SettingsStorage =
  { control: string; server: string; browser?: never } | { control: string; browser: string; server?: never };

/**
 * Every settings category's controls and where each one stores its value (HS2-S1184P). A
 * project category may only store per project and an app category only machine- or
 * browser-wide; `settings-storage-scope.test.ts` resolves each entry through the project
 * bridge and fails when a setting is filed under the wrong group. Add a control's storage
 * here when you add the control.
 */
export const SETTINGS_STORAGE: Record<SettingsCategory, readonly SettingsStorage[]> = {
  // HS2-FN018Q: General also holds the former Column view settings.
  'project-general': [
    { control: 'Project type', server: '/checkouts/{project}/orchestration/project-type' },
    // HS2-SZF152: the shared project time zone due dates end in.
    { control: 'Time zone', server: '/checkouts/{project}/time-zone-settings' },
    { control: 'Hide Verified column', browser: 'hotsheet.project.{project}.hide-verified-column' },
  ],
  orchestration: [
    { control: 'Projects this project orchestrates', server: '/checkouts/{project}/orchestration/projects' },
    { control: 'Declared projects', server: '/checkouts/{project}/orchestration/targets' },
    { control: 'Throughput policy limits', server: '/checkouts/{project}/orchestration/policy' },
  ],
  sources: [
    { control: 'Linked sources list', server: '/providers' },
    { control: 'Own, edit, disable, and remove a source', server: '/provider-connections' },
    { control: 'Remove a source from this project', server: '/checkouts/{project}/sources' },
    { control: 'Default source', server: '/checkouts/{project}/default-source' },
  ],
  milestones: [
    { control: 'Shared milestone order', server: '/checkouts/{project}/milestone-settings/order' },
    { control: 'Personal milestone pins', server: '/checkouts/{project}/milestone-settings/{id}/pin' },
  ],
  // HS2-Q60S9A: the built-in Group new tickets rule moved here from General.
  automation: [
    { control: 'Group new tickets', server: '/checkouts/{project}/ticket-creation-settings' },
    { control: 'Automation rules', server: '/checkouts/{project}/automation-rules' },
  ],
  groups: [
    { control: 'Ticket groups list', server: '/checkouts/{project}/groups' },
    { control: 'Rename, merge, and delete a group', server: '/checkouts/{project}/groups' },
  ],
  ai: [{ control: 'Ordered AI tools, model, and effort', server: '/ai-settings' }],
  guidance: [{ control: 'Pinned rule sources and selected guidance', server: '/checkouts/{project}/guidance' }],
  // HS2-6HNKGA: `auto_context` through the HS2-Y3D3SW registry routes, in every scope.
  'ticket-guidance': [{ control: 'Category and tag guidance', server: '/checkouts/{project}/settings/auto_context' }],
  commands: [
    { control: 'Command definitions', server: '/commands' },
    { control: 'Command groups', server: '/command-groups' },
  ],
  lifecycle: [{ control: 'Trash retention', server: '/checkouts/{project}/trash-settings' }],
  terminals: [{ control: 'Use global shell history', server: '/terminal-settings' }],
  permissions: [{ control: 'Automatic decision and delay', server: '/permission-automation' }],
  'development-strategy': [
    {
      control: 'Project development strategy and green main goal',
      server: '/checkouts/{project}/development-strategy',
    },
    {
      control: 'Integration default and allowed modes',
      server: '/checkouts/{project}/integration-strategies',
    },
  ],
  // HS2-VXGJTD: both scopes through the checkout route; a write names its scope.
  'claim-backends': [
    { control: 'Claim backend configurations and bindings', server: '/checkouts/{project}/resource-claim-backends' },
  ],
  // HS2-9DHKTF: machine connections and this project's bindings, through the checkout route.
  'remote-change': [
    { control: 'Remote-change connections and bindings', server: '/checkouts/{project}/remote-change' },
  ],
  general: [
    { control: 'Theme', browser: 'hotsheet.theme' },
    { control: 'Show loading activity', browser: SHOW_LOADING_ACTIVITY_STORAGE_KEY },
  ],
  accounts: [{ control: 'Sign-ins and sign out', server: '/accounts' }],
  notifications: [
    { control: 'Channels, rules, and delivery options', server: '/notification-config' },
    { control: 'Installed notifiers', server: '/notifiers' },
    { control: 'Recent deliveries', server: '/notification-deliveries' },
  ],
  'terminal-memory': [{ control: 'History, replay buffer, and warm terminals', server: '/terminal-limits' }],
  devices: [{ control: 'Pairing requests, paired devices, and their access', server: '/remote-auth/owner' }],
  projects: [{ control: 'Registered projects and removal', server: '/checkouts' }],
  keyboard: [{ control: 'Keyboard shortcut overrides', browser: 'hotsheet.keyboard-shortcuts' }],
  features: [{ control: 'Feature areas on or off', server: '/feature-settings' }],
};

/** Whether a settings category is app-scoped (device-local) rather than project-scoped. */
export function isAppSettingsCategory(category: SettingsCategory): boolean {
  return appCategories.some((item) => item.id === category);
}

export function settingsCategoryTitle(category: SettingsCategory): string {
  const item = allCategories.find((entry) => entry.id === category);
  if (!item) return 'Settings';
  return category === 'keyboard' ? 'Keyboard Shortcuts' : item.label;
}

/**
 * The settings category that belongs to a feature area (HS2-3GJZGG); it is hidden while the feature
 * is off. Every other category is core.
 */
export const SETTINGS_CATEGORY_FEATURES: Partial<Record<SettingsCategory, FeatureId>> = {
  commands: 'commands',
  groups: 'ticket-groups',
};

/**
 * Whether a category shows: Orchestration only for an Orchestration project, and a feature area's
 * category only while that feature is on.
 */
export function settingsCategoryShown(category: SettingsCategory, orchestration: boolean): boolean {
  const feature = SETTINGS_CATEGORY_FEATURES[category];
  if (feature !== undefined && !featureOn(feature)) return false;
  return category !== 'orchestration' || orchestration;
}

/** How the Devices category names its waiting pairing requests (HS2-BZHMEV). */
export function pairingRequestsLabel(count: number): string {
  return `${count} pairing request${count === 1 ? '' : 's'} waiting`;
}

export interface SettingsNavigationOptions {
  selected: SettingsCategory;
  /** The project's type is Orchestration, so its Orchestration category shows (HS2-W27N1D). */
  orchestration?: boolean;
  /** Pairing requests waiting for approval; the Devices row shows the count (HS2-BZHMEV). */
  pairingRequests?: number;
}
/** The settings navigator's panel parts for the Workbench's left rail (HS2-RWGQWN). */
export function settingsNavigationPanel({
  selected,
  orchestration = false,
  pairingRequests = 0,
}: SettingsNavigationOptions): SidebarPanelParts {
  const waiting = (id: SettingsCategory) => (id === 'devices' ? pairingRequests : 0);
  const renderGroup = (heading: string, items: readonly (typeof allCategories)[number][], actions?: SafeHtml) => (
    <section>
      <ListHeader label={heading} />
      <nav aria-label={heading}>
        <List gap={rem(0.125)}>
          {items.map((item) => (
            <ListItem
              action="select-settings-category"
              itemId={item.id}
              selected={selected === item.id}
              icon={<LucideIcon icon={item.icon} name={item.iconName} />}
              label={item.label}
              {...(waiting(item.id) > 0
                ? {
                    accessibleLabel: `${item.label}, ${pairingRequestsLabel(waiting(item.id))}`,
                    trailing: (
                      <Badge
                        tone="warning"
                        appearance="solid"
                        size="compact"
                        title={pairingRequestsLabel(waiting(item.id))}
                        rootAttributes={{ 'data-settings-pending': item.id }}
                        ariaHidden
                      >
                        {waiting(item.id) > 99 ? '99+' : waiting(item.id)}
                      </Badge>
                    ),
                  }
                : {})}
            />
          ))}
        </List>
      </nav>
      {actions}
    </section>
  );
  // The phone client has no project tab close button, so Project Settings offers the same close
  // flow: it opens the tab's running-resources confirmation (HS2-C7GMQN). It sits outside the
  // category landmark because it is a command, not a category.
  const projectActions = (
    <List gap={rem(0.125)}>
      <ListItem
        action={TERMINALS_ACTIONS.closeProjectFromSettings.value}
        divider="before"
        icon={<LucideIcon icon={X} name="x" />}
        label="Close Project…"
      />
    </List>
  );
  return {
    label: 'Settings categories',
    toolbar: { label: 'Settings sidebar toolbar', dividerSides: '' },
    toggle: { action: 'toggle-project-sidebar', name: 'Settings Sidebar' },
    content: (
      <List gap="m" controlInsets="tb">
        {renderGroup(
          'Project Settings',
          projectCategories.filter((item) => settingsCategoryShown(item.id, orchestration)),
          projectActions,
        )}
        {renderGroup(
          'App Settings',
          appCategories.filter((item) => settingsCategoryShown(item.id, orchestration)),
        )}
      </List>
    ),
    pane: { contentElement: 'nav', contentLabel: 'Settings categories' },
  };
}

export function SettingsNavigation({
  selected,
  orchestration = false,
  pairingRequests = 0,
  collapseControl = false,
}: SettingsNavigationOptions & {
  collapseControl?: boolean;
}) {
  return (
    <SidebarPane
      parts={settingsNavigationPanel({ selected, orchestration, pairingRequests })}
      className="settings-navigation"
      collapseControl={collapseControl}
    />
  );
}
