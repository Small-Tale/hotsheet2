import { CatalogExample } from '@kerfjs/ui/catalog';

import { SidebarPane } from '../components/sidebar-panel';
import { systemsSidebarPanel, type SystemsToolCapacityState } from '../components/systems-sidebar';
import type { DemoModule } from './demo-module';
import { systemsDemoEntrySettings, systemsDemoSettings, type SystemsDemoToolCapacity } from './systems-demo';
import { systemsDemoSidebar } from './systems-fixtures';

function toolCapacityState(choice: SystemsDemoToolCapacity): SystemsToolCapacityState | undefined {
  if (choice === 'loading') return { status: 'loading' };
  if (choice === 'none') return { status: 'none' };
  if (choice === 'error') return { status: 'error', message: 'The Hot Sheet server could not be reached.' };
  return undefined;
}

/** The Machines list and AI Tool Capacity rail. */
export function SystemsSidebarDemo() {
  return (
    <CatalogExample label="Machines" viewport={{ width: 'sidebar' }}>
      <SidebarPane
        parts={systemsSidebarPanel(
          systemsDemoSidebar(
            systemsDemoSettings.machine.value,
            systemsDemoSettings.scenario.value,
            toolCapacityState(systemsDemoSettings.toolCapacity.value),
          ),
        )}
      />
    </CatalogExample>
  );
}

/** The catalog entry this file renders; it shares the Systems demo settings (split out by HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: { 'systems-sidebar': { catalogExamples: true, Demo: SystemsSidebarDemo, ...systemsDemoEntrySettings } },
};
