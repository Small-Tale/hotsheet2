import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Row } from '@kerfjs/ui/row';

import { TerminalEditMenu } from '../components/terminal-edit-menu';
import { DemoEvent } from './components/demo-event';
import type { DemoModule } from './demo-module';
import { editMenuDemo, editMenuDemoOutput } from './terminal-components-demo';

export function TerminalEditMenuDemo() {
  return (
    <CatalogExample label="Interactive">
      <Row gap="xs">
        <Button rootAttributes={{ 'data-edit-menu-demo-open': '' }}>Long-Press Here</Button>
        <Button rootAttributes={{ 'data-edit-menu-demo-open': 'selection' }}>Long-Press a Word</Button>
      </Row>
      <DemoEvent live={false} attributes={{ 'data-edit-menu-demo-output': '' }}>
        {editMenuDemoOutput.value || 'Open the menu, then choose an action.'}
      </DemoEvent>
      <TerminalEditMenu state={editMenuDemo.value} />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from terminal-components-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'terminal-edit-menu': { catalogExamples: true, Demo: TerminalEditMenuDemo },
  },
};
