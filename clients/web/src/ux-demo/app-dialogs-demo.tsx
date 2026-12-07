import { CatalogExample } from '@kerfjs/ui/catalog';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { focusProjectCloseDialogDefault, ProjectCloseDialog } from '../components/project-close-dialog';
import type { DemoModule } from './demo-module';

// The close dialog's selected running item, so the catalog shows both the chat and the live terminal
// preview (HS2-148B5C).
export const projectCloseDemoSelection = signal('ai-chat:codex-main');

export function ProjectCloseDialogDemo() {
  return (
    <CatalogExample label="Interactive">
      <ProjectCloseDialog
        state={{
          projectId: 'kerf',
          projectName: 'Kerf',
          resources: [
            {
              kind: 'ai-chat',
              id: 'codex-main',
              name: 'Codex',
              tool: 'codex',
              model: 'gpt-5.6-sol-preview',
              effort: 'high',
              progress: 'Reviewing the resize arbiter…',
              messages: [
                {
                  id: 'm1',
                  role: 'user',
                  content: 'Refactor the terminal resize arbiter to remove the hysteresis race.',
                  sequence: 0,
                },
                {
                  id: 'm2',
                  role: 'assistant',
                  content:
                    'I split the focus-follow decision from the size claim and added a bounded settle window, so a late viewport claim can no longer shrink an already-committed grid.',
                  status: 'completed',
                  sequence: 1,
                  usage: { tokensIn: 1840, tokensOut: 512, costUsd: 0.021, model: 'gpt-5.6-sol-preview' },
                },
              ],
              activity: [
                {
                  id: 'a1',
                  tool: 'codex',
                  kind: 'read',
                  summary: 'Read terminal-sizing.ts',
                  importance: 'normal',
                  sequence: 2,
                },
              ],
              totalUsage: { tokensIn: 1840, tokensOut: 512, costUsd: 0.021, model: 'gpt-5.6-sol-preview' },
            },
            { kind: 'terminal', id: 'tests', name: 'Tests', cwd: '~/code/kerf', progress: 0.6 },
          ],
          selectedKey: projectCloseDemoSelection.value,
        }}
      />
    </CatalogExample>
  );
}

/** Install this file's demo interactions on the catalog root (HS2-HMVBZW). */
function wireAppDialogsDemo(root: HTMLElement): () => void {
  const demoListeners = createScope();
  // The production presenter moves the opened dialog's focus to its safe default (HS2-9YGNMX).
  focusProjectCloseDialogDefault(root);
  demoListeners.add(
    delegate(
      root,
      'click',
      '[data-dialog-component="project-close-dialog"] [data-action="select-project-close-resource"]',
      (_event, target) => {
        const key = target.getAttribute('data-item-id');
        if (key) projectCloseDemoSelection.value = key;
      },
    ),
  );
  return () => {
    demoListeners.dispose();
  };
}

/** The project close dialog's catalog entry, rendered from deterministic production state (HS2-HMVBZW). */
export const demoModule: DemoModule = {
  entries: {
    'project-close-dialog': { catalogExamples: true, Demo: ProjectCloseDialogDemo },
  },
  wire: wireAppDialogsDemo,
};
