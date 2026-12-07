import { CatalogExample } from '@kerfjs/ui/catalog';

import { SidebarPane } from '../components/sidebar-panel';
import { systemsInspectorPanel } from '../components/systems-inspector';
import type { DemoModule } from './demo-module';
import { systemsDemoEntrySettings, systemsDemoSettings } from './systems-demo';
import { systemsDemoInspector } from './systems-fixtures';

/** The selected machine's AI sessions rail. */
export function SystemsInspectorDemo() {
  return (
    <CatalogExample label="Machine Details" viewport={{ width: 'sidebar' }}>
      <SidebarPane
        parts={systemsInspectorPanel(
          systemsDemoInspector(systemsDemoSettings.machine.value, systemsDemoSettings.scenario.value),
        )}
      />
    </CatalogExample>
  );
}

/** The catalog entry this file renders; it shares the Systems demo settings (split out by HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: { 'systems-inspector': { catalogExamples: true, Demo: SystemsInspectorDemo, ...systemsDemoEntrySettings } },
};
