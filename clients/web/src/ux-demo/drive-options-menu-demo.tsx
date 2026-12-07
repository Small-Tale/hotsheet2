import { DriveOptionsMenu } from '../components/drive-options-menu';
import type { DemoModule } from './demo-module';
import { demoAiTools, DemoFrame } from './project-sidebar-demo';

export function DriveOptionsMenuDemo() {
  return (
    <DemoFrame>
      {/* The stage anchors the context-mode menu below a 14rem spacer; the demo wiring opens it. */}
      <div style="position:relative;margin-top:14rem;height:1px">
        <DriveOptionsMenu
          tools={demoAiTools}
          selection={{ tool: 'codex', model: 'gpt-5.6', effort: 'high' }}
          defaultSelection={{ tool: 'codex', model: 'gpt-5.6', effort: 'high' }}
          x={320}
          y={360}
        />
      </div>
    </DemoFrame>
  );
}

/**
 * The catalog entry this file renders, split from project-sidebar-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'drive-options-menu': { catalogExamples: true, Demo: DriveOptionsMenuDemo },
  },
};
