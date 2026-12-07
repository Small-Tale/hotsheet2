import { RepositorySummary } from '../components/repository-summary';
import type { DemoModule } from './demo-module';
import { DemoFrame } from './project-sidebar-demo';

export function RepositorySummaryDemo() {
  return (
    <DemoFrame>
      <RepositorySummary branch="feature/client-sidebar" unpushed={6} uncommitted={2} />
    </DemoFrame>
  );
}

/**
 * The catalog entry this file renders, split from project-sidebar-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'repository-summary': { catalogExamples: true, Demo: RepositorySummaryDemo },
  },
};
