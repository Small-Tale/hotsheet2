import type { DemoModule } from './demo-module';
import { terminalClipboardDemo } from './terminal-components-demo';

/**
 * The catalog entry this file renders, split from terminal-components-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'terminal-paste-dialog': { catalogExamples: true, Demo: () => terminalClipboardDemo(false) },
  },
};
