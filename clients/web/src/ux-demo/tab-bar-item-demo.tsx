import { CatalogExample } from '@kerfjs/ui/catalog';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { TabBar } from '@kerfjs/ui/tab-bar';
import { TabBarItem } from '@kerfjs/ui/tab-bar-item';
import { Activity, FolderGit2, Terminal } from 'lucide';

import type { DemoModule } from './demo-module';

export function AppTabDemo() {
  return (
    <CatalogExample
      label="Project and Terminal Tabs"
      viewport={{ width: 'full', layout: 'flex', frame: 'solid', surface: 'lowered' }}
    >
      <TabBar id="app-tab-demo" label="Shared Application Tab Demo">
        <TabBarItem
          id="project"
          name="Project tab"
          selected
          nameOverflow="visible"
          rootAttributes={{ 'data-tab-kind': 'project', 'data-project-id': 'project' }}
          leading={<LucideIcon icon={FolderGit2} name="folder-git-2" />}
        />
        <TabBarItem
          id="terminal"
          name="Terminal tab"
          className="terminal-tab"
          rootAttributes={{ 'data-tab-kind': 'terminal', 'data-terminal-id': 'terminal' }}
          leading={<LucideIcon icon={Terminal} name="terminal" />}
          trailing={
            <span aria-label="Busy">
              <LucideIcon icon={Activity} name="activity" />
            </span>
          }
        />
      </TabBar>
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from app-chrome-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'tab-bar-item': { catalogExamples: true, Demo: AppTabDemo },
  },
};
