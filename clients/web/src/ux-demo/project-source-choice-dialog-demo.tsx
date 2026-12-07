import type { DemoModule } from './demo-module';
import { DesktopRemoteDialogDemo, resetDesktopRemoteDialogDemo } from './desktop-remote-dialog-demo';

/**
 * The project-source choice dialog's catalog entry (HS2-BT4KN6). It shares the desktop remote
 * dialog's interactive demo, whose first state is this dialog, and that module's wiring
 * (split out by HS2-3QQK5Q).
 */
export const demoModule: DemoModule = {
  entries: {
    'project-source-choice-dialog': {
      catalogExamples: true,
      Demo: DesktopRemoteDialogDemo,
      reset: resetDesktopRemoteDialogDemo,
    },
  },
};
