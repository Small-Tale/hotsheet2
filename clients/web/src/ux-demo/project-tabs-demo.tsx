import { CatalogExample } from '@kerfjs/ui/catalog';

import { ProjectTabBar } from '../components/project-tab-bar';
import { demoMinimizedProjects, minimizedProjectTabs, projectTabs, shellEvent, shellMode } from './app-shell-demo';
import { DemoEvent } from './components/demo-event';
import { type DemoModule } from './demo-module';

export function ProjectTabBarDemo() {
  return (
    <>
      <CatalogExample label="Default" viewport={{ width: 'full', frame: 'solid', overflow: 'hidden' }}>
        <ProjectTabBar
          tabs={projectTabs.value.filter((tab) => !minimizedProjectTabs.value.includes(tab.id))}
          minimizedProjects={demoMinimizedProjects()}
          mode={shellMode.value}
        />
      </CatalogExample>
      {/* Restore Project rows reuse the project tab's location icon and status indicators (HS2-R64JXA)
          inside the default popup inset (HS2-7DWS3S). */}
      <CatalogExample
        label="Restore Project Menu"
        note="Open Minimized Projects: active work, busy work with a two-digit count, a remote project, a disconnected remote, attention, notifications, and a duplicate name."
        viewport={{ width: 'full', frame: 'solid', overflow: 'hidden' }}
      >
        <ProjectTabBar
          tabs={[{ id: 'restore-demo-open', name: 'Hot Sheet 2', location: 'local', selected: true }]}
          label="Open Projects with Minimized Projects"
          minimizedProjects={[
            { id: 'restore-demo-active', name: 'Overview', location: 'local', upNextCount: 2, activeTicketCount: 3 },
            { id: 'restore-demo-queue', name: 'Orchestration', location: 'local', upNextCount: 5 },
            // HS2-AB46NG: busy with a two-digit count; the ring fills the badge, centered like the tab's.
            {
              id: 'restore-demo-busy',
              name: 'Glassbox',
              location: 'local',
              busy: true,
              upNextCount: 17,
              activeTicketCount: 2,
            },
            { id: 'restore-demo-remote', name: 'Build host · Domotion', location: 'remote', activeTicketCount: 1 },
            { id: 'restore-demo-offline', name: 'Build host · Vitween', location: 'remote', disconnected: true },
            {
              id: 'restore-demo-attention',
              name: 'AI Playbook',
              location: 'local',
              attention: true,
              attentionLabel: 'Claude is waiting for your answer',
              notificationCount: 2,
            },
            { id: 'restore-demo-duplicate', name: 'Apple FM', location: 'local', description: '/work/apple-fm' },
          ]}
          mode={shellMode.value}
        />
      </CatalogExample>
      <CatalogExample label="With Workspace Action" viewport={{ width: 'full', frame: 'solid', overflow: 'hidden' }}>
        <ProjectTabBar
          tabs={projectTabs.value}
          label="Open Projects with Workspace Action"
          mode={shellMode.value}
          workspaceAction={{ kind: 'new-ticket' }}
        />
      </CatalogExample>
      {/* While the tabs overflow, the Global Dashboards buttons fold into one menu before the launcher
          compacts, and the compact "Ticket…" launcher follows if they still overflow (HS2-B0RJBY). */}
      <CatalogExample
        label="Folded Dashboards"
        note="Open Global Dashboards: Workspace Grid, Systems, and Cross-Project Stats, the current one checked."
        viewport={{ width: 'full', frame: 'solid', overflow: 'hidden' }}
      >
        <ProjectTabBar
          tabs={projectTabs.value}
          label="Open Projects with Folded Dashboards"
          mode={shellMode.value}
          workspaceAction={{ kind: 'new-ticket' }}
          dashboardsFolded
        />
      </CatalogExample>
      <CatalogExample
        label="Folded Dashboards and Compact Launcher"
        viewport={{ width: 'full', frame: 'solid', overflow: 'hidden' }}
      >
        <ProjectTabBar
          tabs={projectTabs.value}
          label="Open Projects with Folded Dashboards and a Compact Launcher"
          mode={shellMode.value}
          workspaceAction={{ kind: 'new-ticket', label: 'Ticket…', size: 'compact' }}
          dashboardsFolded
        />
      </CatalogExample>
      {/* The Trash view swaps the far-edge action for the outlined danger Empty Trash button (HS2-PNCDAE). */}
      <CatalogExample label="Trash View Action" viewport={{ width: 'full', frame: 'solid', overflow: 'hidden' }}>
        <ProjectTabBar
          tabs={projectTabs.value}
          label="Open Projects with the Trash View Action"
          mode={shellMode.value}
          workspaceAction={{ kind: 'empty-trash' }}
        />
      </CatalogExample>
      {/* The shell-column presentation (HS2-DR549A): the strip shares the column surface and leaves the
          separator to the content below it, as AppShell composes it in project mode. */}
      <CatalogExample label="Shell Column" viewport={{ width: 'full', frame: 'solid', overflow: 'hidden' }}>
        <ProjectTabBar
          tabs={projectTabs.value}
          label="Open Projects in the Shell Column"
          mode={shellMode.value}
          surface="default"
          divider={false}
        />
      </CatalogExample>
      <CatalogExample label="Phone Project Picker" viewport={{ width: 'full', frame: 'solid', overflow: 'hidden' }}>
        <ProjectTabBar
          tabs={projectTabs.value.filter((tab) => !minimizedProjectTabs.value.includes(tab.id))}
          minimizedProjects={demoMinimizedProjects()}
          mode={shellMode.value}
          mobile
        />
        <DemoEvent>{shellEvent.value}</DemoEvent>
      </CatalogExample>
      {/* Per-project pending notifications on the phone picker (HS2-90JEXX): the trigger shows the
          selected project's bell and count, and each option shows its own count as a warning choice
          badge whose meaning its accessible name spells (HS2-49NJRA). */}
      <CatalogExample
        label="Phone Picker Pending Notifications"
        note="Open Project: Alpha has a 1 badge, Beta 2, and Gamma needs attention with 120, capped at 99+."
        viewport={{ width: 'full', frame: 'solid', overflow: 'hidden' }}
      >
        <ProjectTabBar
          tabs={[
            { id: 'pending-demo-alpha', name: 'Alpha', location: 'local', selected: true, notificationCount: 1 },
            { id: 'pending-demo-beta', name: 'Beta', location: 'local', notificationCount: 2 },
            {
              id: 'pending-demo-gamma',
              name: 'Gamma',
              location: 'local',
              attention: true,
              attentionLabel: 'An AI session needs your attention',
              notificationCount: 120,
            },
            { id: 'pending-demo-delta', name: 'Delta', location: 'local' },
          ]}
          label="Open Projects with Pending Notifications"
          mode="project"
          mobile
        />
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from app-shell-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'project-tabs': { catalogExamples: true, stackWidth: 'full', Demo: ProjectTabBarDemo },
  },
};
