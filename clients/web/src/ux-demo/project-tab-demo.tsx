import { CatalogExample } from '@kerfjs/ui/catalog';
import { px } from '@kerfjs/ui/css-values';
import { Grid } from '@kerfjs/ui/grid';

import { ProjectTab } from '../components/project-tab';
import { type DemoModule } from './demo-module';

export function ProjectTabDemo() {
  return (
    <CatalogExample
      label="States"
      viewport={{ width: 'full', frame: 'solid', surface: 'lowered' }}
      note="Selected, remote, busy, still opening, active queue, active work, attention, unavailable, disconnected, and fixed states."
    >
      <div role="tablist" aria-label="ProjectTab states">
        <Grid minColumnWidth={px(240)} gap="xs" controlInsets="trbl">
          <ProjectTab id="selected" name="Selected local" location="local" selected />
          <ProjectTab id="remote" name="Remote project" location="remote" />
          <ProjectTab id="busy" name="Busy project" location="local" busy />
          <ProjectTab id="pending" name="Still opening" location="local" pending />
          <ProjectTab id="active" name="Active queue" location="local" upNextCount={3} activeTicketCount={2} />
          <ProjectTab id="working" name="Active work" location="local" activeTicketCount={1} />
          <ProjectTab id="three" name="Three active" location="local" activeTicketCount={3} />
          <ProjectTab id="four" name="Four active" location="local" activeTicketCount={4} />
          <ProjectTab id="capped" name="Capped active" location="local" upNextCount={7} activeTicketCount={12} />
          <ProjectTab
            id="migration"
            name="Copying database"
            location="local"
            upNextCount={3}
            operation={{ label: 'Copying database, 50 percent', state: 'running', percent: 50 }}
          />
          <ProjectTab
            id="migration-unknown"
            name="Opening database"
            location="local"
            operation={{ label: 'Opening database', state: 'running' }}
          />
          <ProjectTab
            id="migration-retry"
            name="Import failed"
            location="local"
            operation={{ label: 'Import needs attention', state: 'failed' }}
          />
          <ProjectTab
            id="migration-complete"
            name="Imported"
            location="local"
            operation={{ label: 'Import complete, connect backup', state: 'succeeded' }}
          />
          <ProjectTab id="attention" name="Needs attention" location="remote" attention />
          <ProjectTab
            id="unavailable"
            name="Unavailable project"
            location="local"
            attention
            restoreFailure
            draggable={false}
          />
          <ProjectTab id="offline" name="Disconnected" location="remote" disconnected />
          <ProjectTab id="fixed" name="Not closable" location="local" closable={false} upNextCount={100} />
        </Grid>
      </div>
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from app-shell-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'project-tab': { catalogExamples: true, stackWidth: 'full', Demo: ProjectTabDemo },
  },
};
