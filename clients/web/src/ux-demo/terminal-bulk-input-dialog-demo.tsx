import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';

import { TerminalBulkInputDialog } from '../components/terminal-bulk-input-dialog';
import { TERMINALS_ACTIONS } from '../interaction-attrs/terminals';
import type { DemoModule } from './demo-module';
import { bulkInputDemo } from './terminal-components-demo';

export function TerminalBulkInputDialogDemo() {
  return (
    <CatalogExample label="Interactive">
      <Button action={TERMINALS_ACTIONS.prepareTerminalText.value}>Prepare Terminal Text…</Button>
      <TerminalBulkInputDialog state={bulkInputDemo.value} />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from terminal-components-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'terminal-bulk-input-dialog': { catalogExamples: true, Demo: TerminalBulkInputDialogDemo },
  },
};
