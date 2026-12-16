import '@kerfjs/ui/tab-bar.css';
import './project-tab-bar.css';

import { uiColor } from '@kerfjs/ui/css-values';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu } from '@kerfjs/ui/popup-menu';
import { Row } from '@kerfjs/ui/row';
import { Select, type SelectChoice } from '@kerfjs/ui/select';
import { TabBar } from '@kerfjs/ui/tab-bar';
import { Text } from '@kerfjs/ui/text';
import { Toolbar } from '@kerfjs/ui/toolbar';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { ArchiveRestore, Bell, CircleAlert, Ellipsis, Minus, X } from 'lucide';

import { NOTIFICATIONS_AND_LINKS_ACTIONS } from '../interaction-attrs/notifications-and-links';
import { TERMINALS_ACTIONS } from '../interaction-attrs/terminals';
import { AddProjectAction, type MinimizedProjectChoice } from './add-project-action';
import { ProjectDashboardModes, type ProjectStripMode } from './project-strip-actions';
import { ProjectTab, projectTabNotificationLabel, type ProjectTabProps } from './project-tab';
import { TicketViewAction, type TicketViewActionSpec } from './ticket-view-action';

export interface ProjectTabBarProps {
  tabs: ProjectTabProps[];
  minimizedProjects?: readonly MinimizedProjectChoice[];
  label?: string;
  mode?: ProjectTabBarMode;
  /** Project-specific Stats keeps the active project tab selected instead of the global Stats switch. */
  projectStats?: boolean;
  /** The current ticket view's primary action, pinned in TabBar's far-edge `end` zone. It is data, not
   * markup, so the zone renders literal JSX that Kerf's composition rule checks (HS2-PNCDAE). */
  workspaceAction?: TicketViewActionSpec;
  /** The desktop strip's tabs overflow, so the Global Dashboards buttons fold into one menu before the
   * `end` action compacts (HS2-B0RJBY). The shell decides it from Kerf's fit report. */
  dashboardsFolded?: boolean;
  /** Mobile: the horizontal tab strip does not fit a single narrow column, so the project tabs are
   * replaced with a project Select while the dashboard mode switcher and Add-project action remain
   * (HS2-4C5RM7). */
  mobile?: boolean;
  /** The strip's surface: `lowered` (default) sets it apart as its own band; `default` shares the
   * surface of a column it heads, such as the app shell's main column. */
  surface?: 'lowered' | 'default';
  /** Draw the bottom rule separating the strip from the content below it (default true). */
  divider?: boolean;
}
export type ProjectTabBarMode = ProjectStripMode;

/** Stable id for the projects tab strip; `wireTabBars`'s reorder reports carry it as `barId` so the
 * host can route project reorders (main.tsx) separately from other tab bars. */
export const PROJECT_TAB_BAR_ID = 'projects';

export function ProjectTabBar({
  tabs,
  minimizedProjects = [],
  label = 'Open Projects',
  mode = 'project',
  projectStats = false,
  workspaceAction,
  dashboardsFolded = false,
  mobile = false,
  surface = 'lowered',
  divider = true,
}: ProjectTabBarProps) {
  const rootAttributes = {
    'data-component': 'project-tab-bar',
    'data-mode': mode,
    'data-surface': surface,
    'data-divider': String(divider),
  };
  if (mobile) {
    // Still-opening projects are selectable choices that show their opening panel (HS2-XGSSK1).
    const choosable = tabs,
      active = choosable.find((tab) => tab.selected) ?? choosable[0];
    return (
      <div class="project-tab-bar project-tab-bar--mobile" {...rootAttributes}>
        {/* The phone strip is a Kerf Toolbar whose leading zone holds the mode switcher, the project
            Select, and Add project as control groups, so each has a cataloged parent (HS2-PNCDAE). */}
        <Toolbar
          label="Projects"
          dividerSides=""
          leading={
            <>
              <ProjectDashboardModes mode={mode} projectStats={projectStats} />
              {choosable.length > 0 && (
                <ToolbarControlGroup single appearance="borderless" size="compact">
                  <Select
                    presentation="toolbar-borderless"
                    size="compact"
                    name="mobile-project"
                    value={active.id}
                    ariaLabel="Project"
                    choices={choosable.map(mobileProjectChoice)}
                    renderSelected={(choice) => (
                      <Row gap="2xs" vAlign="middle" className="project-tab-bar__selected-project">
                        <>{choosable.find((tab) => tab.id === choice.value)?.name ?? choice.label}</>
                        {active.attention && (
                          <LucideIcon
                            icon={CircleAlert}
                            name="circle-alert"
                            size="s"
                            color={uiColor('danger-on-quiet')}
                            label={active.attentionLabel ?? 'Needs attention'}
                          />
                        )}
                        {/* The tab's per-project bell and count (HS2-H8TDMP), on the phone trigger (HS2-90JEXX). */}
                        {pendingNotifications(active) > 0 && (
                          <Text
                            variant="span"
                            size="compact"
                            weight="strong"
                            wrap="nowrap"
                            color={uiColor('warning-on-quiet')}
                            ariaLabel={projectTabNotificationLabel(pendingNotifications(active))}
                            title={projectTabNotificationLabel(pendingNotifications(active))}
                            rootAttributes={{ 'data-project-notification-count': String(pendingNotifications(active)) }}
                          >
                            <LucideIcon inline icon={Bell} name="bell" /> {pendingNotifications(active)}
                          </Text>
                        )}
                        {active.operation && (
                          <Text
                            variant="span"
                            size="compact"
                            wrap="nowrap"
                            className="project-tab-bar__operation"
                            aria-label={active.operation.label}
                            title={active.operation.label}
                          >
                            <LucideIcon inline icon={ArchiveRestore} name="archive-restore" />{' '}
                            {active.operation.percent !== undefined
                              ? `${Math.floor(active.operation.percent)}%`
                              : active.operation.state === 'running'
                                ? 'Working'
                                : active.operation.state === 'succeeded'
                                  ? 'Backup'
                                  : 'Attention'}
                          </Text>
                        )}
                      </Row>
                    )}
                  />
                </ToolbarControlGroup>
              )}
              {choosable.length > 0 && !active.pending && !active.restoreFailure && (
                // Kerf's default PopupMenu inset, like the Restore Project menu (HS2-7DWS3S); `none`
                // ran these rows and their highlight edge to edge (HS2-W68526).
                <ToolbarControlGroup
                  single
                  nestedDropdown
                  menuInset="default"
                  appearance="borderless"
                  size="compact"
                  content="icon"
                >
                  <PopupMenu
                    label={`${active.name} Project Actions`}
                    icon={<LucideIcon size="s" icon={Ellipsis} name="ellipsis" />}
                    caret={false}
                    rootAttributes={{ 'data-mobile-project-actions': active.id }}
                    items={[
                      // The desktop tab menu's route back to a dismissed AI session prompt, on the
                      // phone's Project Actions menu for the selected project (HS2-7G57F8, HS2-QEWM8K).
                      ...(active.attention && active.attentionLabel
                        ? [
                            {
                              label: 'Show Waiting Session',
                              description: active.attentionLabel,
                              icon: <LucideIcon icon={CircleAlert} name="circle-alert" />,
                              action: NOTIFICATIONS_AND_LINKS_ACTIONS.showWaitingSession.value,
                              attributes: { 'data-project-id': active.id },
                            },
                            { kind: 'divider' as const },
                          ]
                        : []),
                      {
                        label: 'Minimize Tab',
                        icon: <LucideIcon icon={Minus} name="minus" />,
                        action: TERMINALS_ACTIONS.minimizeProjectTab.value,
                        attributes: { 'data-project-id': active.id },
                      },
                      ...(active.closable !== false
                        ? [
                            {
                              label: 'Close Tab',
                              icon: <LucideIcon icon={X} name="x" />,
                              action: TERMINALS_ACTIONS.closeProjectTab.value,
                              attributes: { 'data-project-id': active.id },
                            },
                          ]
                        : []),
                    ]}
                  />
                </ToolbarControlGroup>
              )}
              {choosable.length > 0 && active.restoreFailure && (
                <ToolbarControlGroup single appearance="borderless" size="compact" content="icon">
                  <button
                    type="button"
                    {...TERMINALS_ACTIONS.closeProjectTab.attrs}
                    data-project-id={active.id}
                    aria-label={`Close ${active.name} Project`}
                  >
                    <LucideIcon size="s" icon={X} name="x" />
                  </button>
                </ToolbarControlGroup>
              )}
              <AddProjectAction minimizedProjects={minimizedProjects} />
            </>
          }
        />
      </div>
    );
  }
  if (tabs.length === 0 && minimizedProjects.length > 0) {
    return (
      <div class="project-tab-bar" {...rootAttributes}>
        <Toolbar
          label="Projects"
          dividerSides=""
          leading={
            <>
              <ProjectDashboardModes mode={mode} projectStats={projectStats} />
              <AddProjectAction minimizedProjects={minimizedProjects} />
            </>
          }
        />
      </div>
    );
  }
  return (
    <div class="project-tab-bar" {...rootAttributes}>
      <TabBar
        id={PROJECT_TAB_BAR_ID}
        label={label}
        // Selecting a project loads/refreshes it, so keep manual activation: arrow keys move roving focus
        // only and the user selects with Enter/Space/click (HS2-08ZG4J). `wireTabBars` reads this.
        activation="manual"
        // The strip scrolls freely, without `snapTabs`: snapping felt choppy, snapped back after a scroll and
        // jumped a selected tab to the strip start. Kerf reveals a clipped selection at its nearest edge
        // (maintainer, HS2-6CY096; retires HS2-3PKQM2's whole-tab snap).
        // The strip has no visible track (see project-tab-bar.css), so it is Kerf's trackless rail: the rail
        // draws the overflow divider on each edge with tabs scrolled out of view (HS2-19VRFW).
        presentation="rail"
        // A project tab wider than its whole strip keeps its natural width with its start revealed and
        // pans, instead of Kerf's intrinsic fit cutting its name to the strip (HS2-JS47HP, KF-NC70QT;
        // maintainer, HS2-MDJCV9: project tabs are never ellipsized). The close button stays leading
        // under content allocation (KF-PEYQ8T).
        allocation="content"
        // Add project sits beside the last tab in every shell mode, dashboards included (HS2-HV52WR,
        // HS2-YFKQT1); a project view's workspace action uses the far-edge `end` zone.
        trailingPlacement="adjacent"
        leading={<ProjectDashboardModes mode={mode} projectStats={projectStats} folded={dashboardsFolded} />}
        trailing={<AddProjectAction minimizedProjects={minimizedProjects} />}
        end={workspaceAction && <TicketViewAction action={workspaceAction} />}
      >
        {tabs.map((tab) => (
          <ProjectTab {...tab} selected={(mode === 'project' || (mode === 'stats' && projectStats)) && tab.selected} />
        ))}
      </TabBar>
    </div>
  );
}

function pendingNotifications(tab: ProjectTabProps): number {
  return Math.max(0, Math.trunc(tab.notificationCount ?? 0));
}

/**
 * One phone Project select choice. A project's pending notifications show as the choice's trailing
 * warning badge with the tab's bell (KF-CVW76R, HS2-49NJRA); the badge is hidden from assistive
 * technology, so the option's accessible name spells the count in the tab bell's own words
 * (HS2-90JEXX) while the visible label keeps only the project name and its attention or opening state.
 */
function mobileProjectChoice(tab: ProjectTabProps): SelectChoice {
  const count = pendingNotifications(tab),
    // The option names the waiting session in the tab icon's own words (HS2-7G57F8).
    states = tab.attention ? [tab.attentionLabel ?? 'Needs attention'] : tab.pending ? ['Opening…'] : [],
    label = states.length ? `${tab.name} — ${states.join(', ')}` : tab.name;
  return {
    value: tab.id,
    label,
    ...(count > 0
      ? {
          ariaLabel: `${tab.name} — ${[...states, projectTabNotificationLabel(count)].join(', ')}`,
          badge: count,
          badgeTone: 'warning',
          badgeIcon: Bell,
        }
      : {}),
    ...(tab.attention ? { icon: CircleAlert, iconName: 'circle-alert', color: uiColor('danger-on-quiet') } : {}),
  };
}
