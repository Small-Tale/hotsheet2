import { DriveControl } from '../components/drive-control';
import type { DemoModule } from './demo-module';
import { DemoFrame, driveRunning } from './project-sidebar-demo';

export function DriveControlDemo() {
  return (
    <>
      <DemoFrame>
        <DriveControl running={driveRunning.value} tool="Codex" />
      </DemoFrame>
      {/* HS2-99S0ME: no provider override and the default (Codex) reads Limited, so the button names
          the backup the walk will use and its tooltip says why. */}
      <DemoFrame label="Default at its limit">
        <DriveControl
          running={driveRunning.value}
          tool="Claude Code"
          note="Codex is at its usage limit until 3:40 PM."
        />
      </DemoFrame>
    </>
  );
}

/**
 * The catalog entry this file renders, split from project-sidebar-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'drive-control': { catalogExamples: true, Demo: DriveControlDemo },
  },
};
