import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { delegate } from 'kerfjs';
import { action } from 'kerfjs/actions';
import { createScope } from 'kerfjs/scope';

import { createAiLaunchDialog } from '../ai-launch-dialog';
import { createCommandGroupDialog } from '../command-group-dialog';
import { AiLaunchDialog } from '../components/ai-launch-dialog';
import { wireInputDialogs } from '../input-dialog-interactions';
import type { DemoModule } from './demo-module';

const openAi = action('demo-open-ai-launch');

const ai = createAiLaunchDialog({
  tools: () => [{ id: 'fixture', display_name: 'Fixture AI', models: [] }],
  normalize: (selection) => ({ tool: selection.tool ?? 'fixture', model: selection.model, effort: selection.effort }),
});
/** The command group dialog demo's controller; `wireInputDialogs` wires it with the AI launch dialog. */
export const commandGroupDemoDialog = createCommandGroupDialog((_project, name) =>
  name.trim() === 'Existing' ? 'A group named "Existing" already exists.' : undefined,
);

export function AiLaunchDialogDemo() {
  return (
    <CatalogExample label="Interactive">
      <Button action={openAi.value}>New AI Chat</Button>
      <AiLaunchDialog state={ai.state.value} />
    </CatalogExample>
  );
}

/** The AI launch dialog's catalog entry; command-group-dialog-demo.tsx renders the group dialog it also wires. */
export const demoModule: DemoModule = {
  entries: {
    'ai-launch-dialog': {
      catalogExamples: true,
      Demo: AiLaunchDialogDemo,
      reset: () => {
        ai.cancel();
      },
    },
  },
  wire(root) {
    const scope = createScope();
    scope.add(wireInputDialogs(root, { ai, group: commandGroupDemoDialog }));
    scope.add(
      delegate(root, 'click', openAi.selector, () => {
        void ai.request('demo', 'ai-chat', { tool: 'fixture', model: 'exact-model' });
      }),
    );
    return () => {
      ai.cancel();
      commandGroupDemoDialog.cancel();
      scope.dispose();
    };
  },
};
