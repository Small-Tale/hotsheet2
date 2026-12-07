import { CatalogExample } from '@kerfjs/ui/catalog';

import { ProjectSummary } from '../components/project-summary';
import type { DemoModule } from './demo-module';
import { completionTrend, DemoFrame } from './project-sidebar-demo';

export function ProjectSummaryDemo() {
  return (
    <>
      <DemoFrame label="Default">
        <ProjectSummary completedToday={6} inProgress={3} trend={completionTrend} />
      </DemoFrame>
      <CatalogExample label="Project Stats Selected" viewport={{ width: 'sidebar' }}>
        <ProjectSummary completedToday={6} inProgress={3} trend={completionTrend} pressed />
      </CatalogExample>
      <CatalogExample label="Success Tone" viewport={{ width: 'sidebar' }}>
        <ProjectSummary
          completedToday={12}
          inProgress={5}
          trend={completionTrend.map((value) => value * 2)}
          chartTone="success"
        />
      </CatalogExample>
      <CatalogExample label="Compact with Background Trend" viewport={{ width: 'sidebar' }}>
        <ProjectSummary
          completedToday={2}
          inProgress={4}
          trend={completionTrend}
          backgroundTrend={completionTrend.map((value) => value * 2)}
          size="compact"
        />
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from project-sidebar-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'project-summary': { catalogExamples: true, Demo: ProjectSummaryDemo },
  },
};
