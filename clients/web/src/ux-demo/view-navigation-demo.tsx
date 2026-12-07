import { ViewNavigation } from '../components/view-navigation';
import type { DemoModule } from './demo-module';
import { DemoFrame, selectedViewId, sidebarViews } from './project-sidebar-demo';

export function ViewNavigationDemo() {
  return (
    <DemoFrame>
      <ViewNavigation items={sidebarViews} selectedId={selectedViewId.value} />
    </DemoFrame>
  );
}

/**
 * The catalog entry this file renders, split from project-sidebar-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'view-navigation': { catalogExamples: true, Demo: ViewNavigationDemo },
  },
};
