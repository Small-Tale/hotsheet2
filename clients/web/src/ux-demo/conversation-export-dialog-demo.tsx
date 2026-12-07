import { CatalogExample } from '@kerfjs/ui/catalog';

import { ConversationExportDialog } from '../components/conversation-export-dialog';
import type { DemoModule } from './demo-module';

export function ConversationExportDialogDemo() {
  return (
    <CatalogExample label="Interactive">
      <ConversationExportDialog
        state={{
          source: {
            conversationId: 'conv-1',
            tool: 'codex',
            sessionId: 'sess-42',
            projectId: 'kerf',
            model: 'gpt-5.6-sol-preview',
            effort: 'high',
            resumable: true,
          },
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
              content: 'I split the focus-follow decision from the size claim and added a bounded settle window.',
              status: 'completed',
              sequence: 1,
              usage: { tokensIn: 1840, tokensOut: 512, costUsd: 0.021, model: 'gpt-5.6-sol-preview' },
            },
            { id: 'm3', role: 'user', content: 'Add a regression test for the late-claim case.', sequence: 2 },
          ],
          draft: {
            scope: { kind: 'all' },
            writeMode: 'create',
            bundle: { includeAttachments: true, includeMedia: true, includeSummary: true },
            destination: {
              selectionToken: 'sel-token',
              displayPath: '~/exports/kerf-resize-arbiter',
              kind: 'directory',
            },
          },
          step: 2,
          summaryAvailable: true,
        }}
      />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from app-dialogs-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'conversation-export-dialog': { catalogExamples: true, Demo: ConversationExportDialogDemo },
  },
};
