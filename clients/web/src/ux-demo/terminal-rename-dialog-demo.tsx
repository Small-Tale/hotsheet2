import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Row } from '@kerfjs/ui/row';

import { TerminalRenameDialog } from '../components/terminal-rename-dialog';
import { DemoEvent } from './components/demo-event';
import type { DemoModule } from './demo-module';
import { renameDemoOutput, renameDemoTarget } from './terminal-components-demo';

export function TerminalRenameDialogDemo() {
  return (
    <CatalogExample label="Interactive">
      <Row gap="xs">
        <Button rootAttributes={{ 'data-rename-demo-open': 'renamed' }}>Rename a Renamed Terminal</Button>
        <Button rootAttributes={{ 'data-rename-demo-open': 'default' }}>Rename a Default-Named Terminal</Button>
      </Row>
      <DemoEvent live={false} attributes={{ 'data-rename-demo-output': '' }}>
        {renameDemoOutput.value || 'Reset to default appears only while a rename applies.'}
      </DemoEvent>
      <TerminalRenameDialog target={renameDemoTarget.value} />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from terminal-components-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'terminal-rename-dialog': { catalogExamples: true, Demo: TerminalRenameDialogDemo },
  },
};
