import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { List } from '@kerfjs/ui/list';
import { delegate, signal } from 'kerfjs';
import { action } from 'kerfjs/actions';
import { createScope } from 'kerfjs/scope';

import { type AttachmentFilenameEditing, createAttachmentFilenameEditor } from '../attachment-filename-editing';
import { wireAttachmentFilenameEditor } from '../attachment-filename-interactions';
import { AttachmentFilenameEditor } from '../components/attachment-filename-editor';
import type { DemoModule } from './demo-module';

const openFilename = action('demo-open-filename');

const filenameState = signal<AttachmentFilenameEditing | undefined>(undefined);
const filename = createAttachmentFilenameEditor(filenameState, () => undefined);

export function AttachmentFilenameEditorDemo() {
  return (
    <CatalogExample label="Interactive">
      <List gap="m">
        <Button action={openFilename.value}>Rename Attachment</Button>
        <AttachmentFilenameEditor name="proof.txt" edit={filenameState.value} />
      </List>
    </CatalogExample>
  );
}

/** The production filename editor wiring plus the demo's Rename Attachment trigger. */
function wireAttachmentFilenameEditorDemo(root: HTMLElement): () => void {
  const scope = createScope();
  scope.add(wireAttachmentFilenameEditor(root, filename));
  scope.add(
    delegate(root, 'click', openFilename.selector, () => {
      filename.begin({ scope: 'demo', ticketKey: 'fixture:ticket', id: 'proof', original: 'proof.txt' }, 'demo', () =>
        Promise.resolve(),
      );
      queueMicrotask(() => root.querySelector<HTMLInputElement>('[name="attachment-filename"]')?.focus());
    }),
  );
  return () => {
    filename.cancel();
    scope.dispose();
  };
}

/** The catalog entry this file renders (split from input-dialogs-demo.tsx, HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: {
    'attachment-filename-editor': {
      catalogExamples: true,
      Demo: AttachmentFilenameEditorDemo,
      reset: () => {
        filename.cancel();
      },
    },
  },
  wire: wireAttachmentFilenameEditorDemo,
};
