import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Grid } from '@kerfjs/ui/grid';
import { Select } from '@kerfjs/ui/select';
import { SunkenPanel } from '@kerfjs/ui/sunken-panel';
import { Toolbar } from '@kerfjs/ui/toolbar';
import { ToolbarText } from '@kerfjs/ui/toolbar-text';

import { NotificationCenter } from '../components/notification-center';
import { OrchestrationTimelineView } from '../components/orchestration-timeline-view';
import { TicketBoard } from '../components/ticket-board';
import { TicketList } from '../components/ticket-list';
import { WorkspaceHeader } from '../components/workspace-header';
import { DemoEvent } from './components/demo-event';
import type { DemoModule } from './demo-module';
import { DemoSettingsPreview } from './demo-settings-form';
import { demoClock, demoTimeline } from './orchestration-fixtures';
import { collectionEvent } from './ticket-collections-demo';
import { DemoWorkerColumns } from './worker-columns-demo';
import {
  filteredWorkspaceTickets,
  workspaceColumns,
  workspaceDemoNotifications,
  workspaceDemoSelection,
  workspaceHeadingTitle,
  workspaceMode,
  workspaceSearchHelpOpen,
  workspaceSearchModel,
  workspaceSearchOpen,
  workspaceSort,
  workspaceSortDirection,
} from './workspace-components-demo';

function WorkspaceContent() {
  if (workspaceMode.value === 'notifications')
    return (
      <>
        <NotificationCenter {...workspaceDemoNotifications.value} />
        <Button action={'reset-workspace-notifications'}>Reset Notifications</Button>
      </>
    );
  const tickets = filteredWorkspaceTickets();
  if (workspaceMode.value === 'settings')
    return (
      <DemoSettingsPreview description="Configure ticket providers, project defaults, commands, and local checkout behavior for Hot Sheet 2.">
        <Select
          name="default-ticket-provider"
          label="Default Ticket Provider"
          value="git"
          choices={[
            { value: 'git', label: 'Hot Sheet Git' },
            { value: 'github', label: 'GitHub Issues' },
          ]}
        />
      </DemoSettingsPreview>
    );
  if (workspaceMode.value === 'workers') return <DemoWorkerColumns />;
  if (workspaceMode.value === 'orchestration')
    return <OrchestrationTimelineView timeline={demoTimeline('running')} clock={demoClock} />;
  return workspaceMode.value === 'list' ? (
    <TicketList tickets={tickets} label="Workspace tickets" />
  ) : (
    <TicketBoard columns={workspaceColumns(tickets)} label="Workspace board" />
  );
}

export function WorkspaceHeaderDemo() {
  return (
    <CatalogExample
      label="Interactive"
      viewport={{ width: 'full' }}
      rootAttributes={{ 'data-demo-scope': 'workspace-header' }}
    >
      <Grid columns={1} gap="m">
        <WorkspaceHeader
          {...workspaceDemoSelection()}
          projectName="Hot Sheet 2"
          mode={workspaceMode.value}
          searchOpen={workspaceSearchOpen.value}
          searchModel={workspaceSearchModel}
          searchHelpOpen={workspaceSearchHelpOpen.value}
          sort={workspaceSort.value}
          sortDirection={workspaceSortDirection.value}
          notificationCount={workspaceDemoNotifications.value.pending.length}
          workers={{ live: 2, progressAgeMs: 120_000 }}
        />
        <Toolbar
          dividerSides=""
          leading={
            <ToolbarText
              text={workspaceHeadingTitle(workspaceMode.value)}
              id="workspace-demo-page-title"
              size="xlarge"
              headingLevel={1}
            />
          }
        />
        <SunkenPanel>
          <WorkspaceContent />
        </SunkenPanel>
        <DemoEvent>{collectionEvent.value}</DemoEvent>
      </Grid>
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from workspace-components-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'workspace-header': { catalogExamples: true, Demo: WorkspaceHeaderDemo },
  },
};
