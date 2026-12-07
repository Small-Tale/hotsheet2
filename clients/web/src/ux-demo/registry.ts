import { createScope } from 'kerfjs/scope';

import { wireAppComboboxes } from '../components/app-combobox-wiring';
import { demoModule as aiConversation } from './ai-conversation-demo';
import { demoModule as announcerOverlay } from './announcer-overlay-demo';
import { demoModule as appChrome } from './app-chrome-demo';
import { demoModule as appDialogs } from './app-dialogs-demo';
import { demoModule as appLoadingIndicator } from './app-loading-indicator-demo';
import { demoModule as appShell } from './app-shell-demo';
import { demoModule as automationSettings } from './automation-settings-demo';
import { demoModule as awayDigest } from './away-digest-demo';
import { demoModule as bootFailureScreen } from './boot-failure-screen-demo';
import { demoModule as bulkTicketDialog } from './bulk-ticket-dialog-demo';
import { demoModule as choiceCard } from './choice-card-demo';
import { demoModule as commandRunDialog } from './command-run-dialog-demo';
import { demoModule as commandScheduleDialog } from './command-schedule-dialog-demo';
import { demoModule as confidenceBadge } from './confidence-badge-demo';
import { demoModule as confidenceCalibration } from './confidence-calibration-demo';
import { demoModule as confirmationDialog } from './confirmation-dialog-demo';
import { demoModule as connectionDetails } from './connection-details-demo';
import { demoModule as contentComponents } from './content-components-demo';
import { demoModule as contentTransition } from './content-transition-demo';
import { demoModule as corruptTicketInspector } from './corrupt-ticket-inspector-demo';
import { demoModule as cpuCoreMeter } from './cpu-core-meter-demo';
import type { DemoEntry, DemoModule } from './demo-module';
import { demoModule as desktopRemoteDialog } from './desktop-remote-dialog-demo';
import { demoModule as dialogLayout } from './dialog-layout-demo';
import { demoModule as featureSettings } from './feature-settings-demo';
import { demoModule as glanceGauge } from './glance-gauge-demo';
import { demoModule as glanceSparkline } from './glance-sparkline-demo';
import { demoModule as gridSidebar } from './grid-sidebar-demo';
import { demoModule as groupRegistrySyncBanner } from './group-registry-sync-banner-demo';
import { demoModule as haltedSession } from './halted-session-demo';
import { demoModule as hostDiskSettings } from './host-disk-settings-demo';
import { demoModule as inputDialogs } from './input-dialogs-demo';
import { demoModule as jobs } from './jobs-demo';
import { demoModule as list } from './list-demo';
import { demoModule as listHeader } from './list-header-demo';
import { demoModule as listItem } from './list-item-demo';
import { demoModule as milestoneFocusStrip } from './milestone-focus-strip-demo';
import { demoModule as milestoneSettings } from './milestone-settings-demo';
import { demoModule as milestones } from './milestones-demo';
import { demoModule as minimizedTicketsControl } from './minimized-tickets-control-demo';
import { demoModule as notWorkingDialog } from './not-working-dialog-demo';
import { demoModule as noteDelivery } from './note-delivery-demo';
import { demoModule as notificationCard } from './notification-card-demo';
import { demoModule as notificationSettings } from './notification-settings-demo';
import { demoModule as orchestration } from './orchestration-demo';
import { demoModule as orchestrationLimitsHelp } from './orchestration-limits-help-demo';
import { demoModule as orchestrationPatternField } from './orchestration-pattern-field-demo';
import { demoModule as orchestrationPolicySettings } from './orchestration-policy-settings-demo';
import { demoModule as orchestrationProjectDetail } from './orchestration-project-detail-demo';
import { demoModule as orchestrationSettings } from './orchestration-settings-demo';
import { demoModule as permissionComponents } from './permission-components-demo';
import { demoModule as projectDialog } from './project-dialog-demo';
import { demoModule as projectGeneralSettings } from './project-general-settings-demo';
import { demoModule as projectLiveSection } from './project-live-section-demo';
import { demoModule as projectSidebar } from './project-sidebar-demo';
import { demoModule as projectTimeZoneSetting } from './project-time-zone-setting-demo';
import { demoModule as providerIcon } from './provider-icon-demo';
import { demoModule as registeredProjectsSettings } from './registered-projects-settings-demo';
import { demoModule as remoteAuthScreen } from './remote-auth-screen-demo';
import { demoModule as remoteDevicesSettings } from './remote-devices-settings-demo';
import { demoModule as repositorySize } from './repository-size-demo';
import { demoModule as repositoryStatus } from './repository-status-demo';
import { demoModule as searchScopeToolbar } from './search-scope-toolbar-demo';
import { demoModule as select } from './select-demo';
import { demoModule as settingScopeControl } from './setting-scope-control-demo';
import { demoModule as setupSettings } from './setup-settings-demo';
import { demoModule as standby } from './standby-demo';
import { demoModule as statsDashboard } from './stats-dashboard-demo';
import { demoModule as statsOvernight } from './stats-overnight-demo';
import { demoModule as statsProjectsTable } from './stats-projects-table-demo';
import { demoModule as statsRightNow } from './stats-right-now-demo';
import { demoModule as statsThisMac } from './stats-this-mac-demo';
import { demoModule as statusBadge } from './status-badge-demo';
import { demoModule as systems } from './systems-demo';
import { demoModule as tagChip } from './tag-chip-demo';
import { demoModule as terminalComponents } from './terminal-components-demo';
import { demoModule as terminalVisibility } from './terminal-visibility-demo';
import { demoModule as themePicker } from './theme-picker-demo';
import { demoModule as ticketCollections } from './ticket-collections-demo';
import { demoModule as ticketGroup } from './ticket-group-demo';
import { demoModule as ticketGroupDialog } from './ticket-group-dialog-demo';
import { demoModule as ticketGroupSettings } from './ticket-group-settings-demo';
import { demoModule as ticketMetadata } from './ticket-metadata-demo';
import { demoModule as ticketRow } from './ticket-row-demo';
import { demoModule as ticketSearchField } from './ticket-search-field-demo';
import { demoModule as ticketStoreSyncBanner } from './ticket-store-sync-banner-demo';
import { demoModule as toolbarControlGroup } from './toolbar-control-group-demo';
import { demoModule as toolbar } from './toolbar-demo';
import { demoModule as toolbarText } from './toolbar-text-demo';
import { demoModule as workspaceComponents } from './workspace-components-demo';

/**
 * Every demo source file's catalog contribution. `wireDemoModules` installs their interactions in this
 * order, which follows the delegated listeners' original registration order, so capture/bubble and
 * stopPropagation interplay between modules is unchanged (HS2-HMVBZW).
 */
export const demoModules: readonly DemoModule[] = [
  jobs,
  projectDialog,
  desktopRemoteDialog,
  appShell,
  announcerOverlay,
  workspaceComponents,
  ticketSearchField,
  notificationCard,
  corruptTicketInspector,
  haltedSession,
  noteDelivery,
  permissionComponents,
  appChrome,
  projectSidebar,
  commandScheduleDialog,
  dialogLayout,
  terminalComponents,
  appDialogs,
  inputDialogs,
  terminalVisibility,
  contentTransition,
  repositoryStatus,
  appLoadingIndicator,
  remoteAuthScreen,
  bootFailureScreen,
  aiConversation,
  connectionDetails,
  setupSettings,
  notificationSettings,
  remoteDevicesSettings,
  projectGeneralSettings,
  projectTimeZoneSetting,
  settingScopeControl,
  orchestrationSettings,
  orchestrationPolicySettings,
  orchestrationLimitsHelp,
  orchestrationPatternField,
  orchestrationProjectDetail,
  registeredProjectsSettings,
  tagChip,
  statusBadge,
  confidenceCalibration,
  statsDashboard,
  repositorySize,
  ticketStoreSyncBanner,
  groupRegistrySyncBanner,
  milestones,
  milestoneSettings,
  milestoneFocusStrip,
  ticketGroupSettings,
  automationSettings,
  confidenceBadge,
  toolbarControlGroup,
  contentComponents,
  bulkTicketDialog,
  ticketGroup,
  ticketGroupDialog,
  ticketMetadata,
  ticketRow,
  ticketCollections,
  notWorkingDialog,
  commandRunDialog,
  confirmationDialog,
  toolbar,
  toolbarText,
  themePicker,
  providerIcon,
  select,
  searchScopeToolbar,
  minimizedTicketsControl,
  list,
  listItem,
  listHeader,
  choiceCard,
  glanceGauge,
  glanceSparkline,
  cpuCoreMeter,
  hostDiskSettings,
  featureSettings,
  statsRightNow,
  statsProjectsTable,
  statsThisMac,
  systems,
  statsOvernight,
  projectLiveSection,
  gridSidebar,
  standby,
  awayDigest,
  orchestration,
];

const entries = new Map<string, DemoEntry>();
for (const module of demoModules)
  for (const [id, entry] of Object.entries(module.entries)) {
    if (entries.has(id)) throw new Error(`Duplicate UX demo entry ${id}.`);
    entries.set(id, entry);
  }

/** The demo registered for a catalog entry, if its component demo exists yet. */
export function demoEntry(id: string): DemoEntry | undefined {
  return entries.get(id);
}

/** Every registered entry id, for catalog consistency checks. */
export function registeredDemoIds(): string[] {
  return [...entries.keys()];
}

/** Install every module's delegated interactions on the catalog root and return one disposer. */
export function wireDemoModules(root: HTMLElement): () => void {
  const scope = createScope();
  scope.add(wireAppComboboxes(document.body));
  for (const module of demoModules) if (module.wire) scope.add(module.wire(root));
  return () => {
    scope.dispose();
  };
}
