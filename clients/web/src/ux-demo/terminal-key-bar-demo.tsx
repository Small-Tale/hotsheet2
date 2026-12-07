import { CatalogExample } from '@kerfjs/ui/catalog';

import { TerminalBulkInputDialog } from '../components/terminal-bulk-input-dialog';
import { TerminalKeyBar } from '../components/terminal-key-bar';
import { DemoEvent } from './components/demo-event';
import type { DemoModule } from './demo-module';
import {
  bulkInputDemo,
  keyBarDemoFunctionRow,
  keyBarDemoModifiers,
  keyBarDemoOutput,
} from './terminal-components-demo';

export function TerminalKeyBarDemo() {
  return (
    <>
      <CatalogExample label="Keys" viewport={{ width: 'compact', overflow: 'hidden' }}>
        <TerminalKeyBar modifiers={keyBarDemoModifiers.value} functionRow={keyBarDemoFunctionRow.value} />
        <DemoEvent live={false} attributes={{ 'data-key-bar-demo-output': '' }}>
          {keyBarDemoOutput.value || 'Tap a key to see the bytes it sends.'}
        </DemoEvent>
      </CatalogExample>
      <CatalogExample label="Function Row" viewport={{ width: 'compact', overflow: 'hidden' }}>
        <TerminalKeyBar modifiers={{ ctrl: 'once', alt: 'locked', shift: 'off' }} functionRow />
      </CatalogExample>
      <TerminalBulkInputDialog state={bulkInputDemo.value} />
    </>
  );
}

/**
 * The catalog entry this file renders, split from terminal-components-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'terminal-key-bar': { catalogExamples: true, Demo: TerminalKeyBarDemo },
  },
};
