import { CommandNavigation } from '../components/command-navigation';
import type { DemoModule } from './demo-module';
import {
  collapsedCommandGroups,
  commandGroupExpanded,
  DemoFrame,
  runningCommandId,
  sidebarCommands,
} from './project-sidebar-demo';

export function CommandNavigationDemo() {
  return (
    <DemoFrame>
      <CommandNavigation
        label="Project commands"
        expanded={commandGroupExpanded.value}
        collapsedGroups={collapsedCommandGroups.value}
        commands={sidebarCommands.map((command) => ({ ...command, running: command.id === runningCommandId.value }))}
      />
    </DemoFrame>
  );
}

/**
 * The catalog entry this file renders, split from project-sidebar-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'command-navigation': { catalogExamples: true, Demo: CommandNavigationDemo },
  },
};
