import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { delegate } from 'kerfjs';
import { action } from 'kerfjs/actions';

import { CommandGroupDialog } from '../components/command-group-dialog';
import type { DemoModule } from './demo-module';
import { commandGroupDemoDialog as group } from './input-dialogs-demo';

const openGroup = action('demo-open-command-group');

export function CommandGroupDialogDemo() {
  return (
    <CatalogExample label="Interactive">
      <Button action={openGroup.value}>New Command Group</Button>
      <CommandGroupDialog state={group.state.value} />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders (split from input-dialogs-demo.tsx, HS2-3QQK5Q). The dialog's
 * own controls are wired there with the AI launch dialog, as `wireInputDialogs` takes both.
 */
export const demoModule: DemoModule = {
  entries: {
    'command-group-dialog': {
      catalogExamples: true,
      Demo: CommandGroupDialogDemo,
      reset: () => {
        group.cancel();
      },
    },
  },
  wire: (root) =>
    delegate(root, 'click', openGroup.selector, () => {
      group.open('demo');
    }),
};
