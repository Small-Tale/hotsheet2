import '@kerfjs/ui/layout.css';
import './project-sidebar.css';

import { Badge } from '@kerfjs/ui/badge';
import { Button } from '@kerfjs/ui/button';
import { List } from '@kerfjs/ui/list';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PagedView } from '@kerfjs/ui/paged-view';
import { Text } from '@kerfjs/ui/text';
import { Flag, MessageSquare } from 'lucide';

import { featureOn } from '../feature-areas';
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import { MILESTONE_ACTIONS } from '../interaction-attrs/milestones';
import type { AiAllowanceSummaryProps } from './ai-allowance-summary';
import { CommandNavigation, type CommandNavigationItem } from './command-navigation';
import { DriveControl } from './drive-control';
import { type AiToolDescriptor, type AiToolSelection, DriveOptionsMenu } from './drive-options-menu';
import { HostResourceSummary } from './host-resource-summary';
import { HostStatsPage } from './host-stats-page';
import { ProjectLiveSection, type ProjectLiveSectionProps } from './project-live-section';
import { ProjectSummary } from './project-summary';
import { RepositorySummary } from './repository-summary';
import { SidebarPane, type SidebarPanelParts } from './sidebar-panel';
import { ViewNavigation, type ViewNavigationItem } from './view-navigation';

export interface ProjectSidebarProps {
  completedToday: number;
  inProgress: number;
  completionTrend: number[];
  statsSelected?: boolean;
  branch: string;
  unpushed: number;
  behind?: number;
  uncommitted: number;
  conflicted?: number;
  repositoryError?: boolean;
  views: ViewNavigationItem[];
  selectedViewId: string;
  milestonesSelected?: boolean;
  /** The view row a dragged ticket is over (HS2-G8EK08). */
  dropTargetViewId?: string;
  commandGroupLabel: string;
  commands: CommandNavigationItem[];
  commandGroupExpanded: boolean;
  collapsedCommandGroups?: readonly string[];
  driveRunning: boolean;
  driveTool: string;
  driveToolLabel?: string;
  driveDestination?: string;
  driveDisabled?: boolean;
  driveDisabledReason?: string;
  driveOptionsOpen?: boolean;
  driveOptionsAnchor?: { x: number; y: number };
  driveTools?: readonly AiToolDescriptor[];
  driveToolsLoading?: boolean;
  driveToolsError?: string;
  driveSelection?: AiToolSelection;
  driveDefaultSelection?: AiToolSelection;
  conversationOpen?: boolean;
  conversationDisabled?: boolean;
  /** Unread AI chat messages for this project; a positive count badges the chat button (HS2-59CXAC). */
  conversationUnread?: number;
  openCount: number;
  upNextCount: number;
  activeCount: number;
  countsPartial?: boolean;
  collapseControl?: boolean;
  /** The Live section under the completion chart (HS2-F788GW); absent while nothing has reported. */
  live?: ProjectLiveSectionProps;
  /** The Host Stats page's AI allowances (HS2-DWH09K). */
  allowances?: AiAllowanceSummaryProps;
  /** Controlled and persisted by the sidebar surface. */
  page?: ProjectSidebarPage;
}

export const PROJECT_SIDEBAR_PAGED_VIEW_ID = 'project-sidebar-pages';
export const PROJECT_SIDEBAR_PAGES = ['project', 'host-stats'] as const;
export type ProjectSidebarPage = (typeof PROJECT_SIDEBAR_PAGES)[number];
export function projectSidebarPageStorageKey(projectId: string) {
  return `hotsheet.project.${projectId}.sidebar-page`;
}
export function parseProjectSidebarPage(value: string | null | undefined): ProjectSidebarPage {
  return value === 'host-stats' ? value : 'project';
}

/**
 * The project sidebar's panel parts (HS2-RWGQWN): the shell hands them to the Workbench's left
 * rail, whose toolbar carries the standard collapse toggle; {@link ProjectSidebar} renders them
 * standalone.
 */
export function projectSidebarPanel(props: ProjectSidebarProps): SidebarPanelParts {
  const driveToolLabel =
    props.driveToolLabel ??
    props.driveTools?.find((tool) => tool.id === props.driveTool)?.display_name ??
    `${props.driveTool.slice(0, 1).toUpperCase()}${props.driveTool.slice(1)}`;
  const unread = Math.max(0, Math.floor(props.conversationUnread ?? 0)),
    unreadLabel = unread ? `${unread} unread message${unread === 1 ? '' : 's'}` : '';
  const drive = featureOn('drive'),
    chat = featureOn('ai-chat');
  // Kerf's Pane owns its footer's (safe-area) edges since beta.51, so the footer's own inset lives on
  // this inner List rather than on the pane footer (HS2-KMDJRH).
  const footer = (
    <List gap="xs" controlInsets="trbl">
      {/* Kerf Text centers and sizes the work summary caption (HS2-TQDZET). */}
      <Text
        variant="p"
        size="compact"
        tone="quiet"
        align="center"
        lineHeight="tight"
        flush
        data-work-summary=""
        title={
          props.countsPartial
            ? `At least ${props.openCount} open, ${props.upNextCount} up next, and ${props.activeCount} active`
            : undefined
        }
        aria-label={
          props.countsPartial
            ? `At least ${props.openCount} open, ${props.upNextCount} up next, and ${props.activeCount} active`
            : undefined
        }
      >
        {`${props.openCount} open, ${props.upNextCount} up next, ${props.activeCount} active`}
      </Text>
      {/* Drive with AI and AI chat are experimental feature areas (HS2-3GJZGG). */}
      {(drive || chat) && (
        <div class="project-sidebar__drive-row">
          {drive && (
            <>
              <DriveControl
                running={props.driveRunning}
                tool={driveToolLabel}
                disabled={props.driveDisabled}
                disabledReason={props.driveDisabledReason}
                optionsOpen={props.driveOptionsOpen}
              />
              {props.driveOptionsOpen && (
                <DriveOptionsMenu
                  tools={props.driveTools ?? []}
                  selection={props.driveSelection ?? { tool: props.driveTool }}
                  defaultSelection={props.driveDefaultSelection ?? { tool: props.driveTool }}
                  loading={props.driveToolsLoading}
                  error={props.driveToolsError}
                  destination={props.driveDestination}
                  x={props.driveOptionsAnchor?.x}
                  y={props.driveOptionsAnchor?.y}
                />
              )}
            </>
          )}
          {chat && (
            <span class="project-sidebar__conversation-anchor" data-feature="ai-chat">
              <Button
                action={COMMANDS_AND_AI_ACTIONS.openConversation.value}
                ariaLabel={`Open ${driveToolLabel} Conversation${unreadLabel ? `, ${unreadLabel}` : ''}`}
                title="Open chat without starting the Hot Sheet workflow"
                icon={<LucideIcon size="s" icon={MessageSquare} name="message-square" />}
                shape="rounded"
                pressed={Boolean(props.conversationOpen)}
                disabled={props.conversationDisabled}
              />
              {unread > 0 && (
                // The button's accessible name already announces the count, so the badge is decorative.
                <span class="project-sidebar__conversation-badge" data-unread-count={String(unread)}>
                  <Badge tone="danger" appearance="solid" shape="pill" size="compact" ariaHidden>
                    {unread > 99 ? '99+' : unread}
                  </Badge>
                </span>
              )}
            </span>
          )}
        </div>
      )}
    </List>
  );
  const projectContent = (
    <List gap="m" controlInsets="tb">
      <List controlInsets="rl" flex="none">
        <ProjectSummary
          completedToday={props.completedToday}
          inProgress={props.inProgress}
          trend={props.completionTrend}
          partial={props.countsPartial}
          pressed={props.statsSelected}
          interactive={featureOn('project-stats')}
        />
      </List>
      {props.live?.host && featureOn('live-activity') && (
        <HostResourceSummary readings={props.live.host} summary={props.live.summary} />
      )}
      {props.live && featureOn('live-activity') && (
        // A passive Live line (maintainer decision); the host's callouts live on Host Stats (HS2-NJE8DW).
        <ProjectLiveSection {...props.live} host={undefined} callouts={[]} showGauges={false} />
      )}
      {featureOn('repository-status') && (
        <RepositorySummary
          branch={props.branch}
          unpushed={props.unpushed}
          behind={props.behind}
          uncommitted={props.uncommitted}
          conflicted={props.conflicted}
          error={props.repositoryError}
        />
      )}
      {props.milestonesSelected !== undefined && (
        <ListItem
          label="Milestones"
          action={MILESTONE_ACTIONS.openView.value}
          selected={props.milestonesSelected}
          pressed={props.milestonesSelected}
          icon={<LucideIcon icon={Flag} name="flag" />}
        />
      )}
      <ViewNavigation
        items={props.views}
        selectedId={props.selectedViewId}
        dropTargetId={props.dropTargetViewId}
        addView={featureOn('ticket-groups')}
      />
      {props.commands.length > 0 && featureOn('commands') ? (
        <CommandNavigation
          label={props.commandGroupLabel}
          commands={props.commands}
          expanded={props.commandGroupExpanded}
          collapsedGroups={props.collapsedCommandGroups}
        />
      ) : (
        <></>
      )}
    </List>
  );
  // Host Stats belongs to the Live activity feature area like the Live section (HS2-0F8V45); the
  // runtime also withholds `live` while the feature is off.
  const host = featureOn('live-activity') ? props.live?.host : undefined;
  // With one page, the Pane content owns scrolling and its fixed chrome follows it (HS2-4F4EBG).
  const content = host?.hasReport ? (
    <PagedView
      id={PROJECT_SIDEBAR_PAGED_VIEW_ID}
      label="Project sidebar pages"
      page={parseProjectSidebarPage(props.page)}
      pages={[
        { id: 'project', label: 'Project', content: projectContent },
        {
          id: 'host-stats',
          label: 'Host Stats',
          content: (
            <HostStatsPage
              readings={host}
              summary={props.live?.summary}
              callouts={props.live?.callouts}
              hostIsRemote={props.live?.hostIsRemote}
              allowances={props.allowances}
            />
          ),
        },
      ]}
    />
  ) : (
    projectContent
  );
  return {
    label: 'Project sidebar',
    toolbar: { label: 'Project sidebar toolbar', dividerSides: '' },
    toggle: { action: 'toggle-project-sidebar', name: 'Project Sidebar' },
    content,
    footer,
    pane: {
      contentElement: 'section',
      contentLabel: 'Project sidebar',
      safeAreaEdges: ['block-start', 'block-end', 'inline-start'],
    },
  };
}

export function ProjectSidebar(props: ProjectSidebarProps) {
  return (
    <SidebarPane
      parts={projectSidebarPanel(props)}
      className="project-sidebar"
      collapseControl={props.collapseControl}
    />
  );
}
