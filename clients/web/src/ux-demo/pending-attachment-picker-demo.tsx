import { CatalogExample } from '@kerfjs/ui/catalog';

import { PendingAttachmentPicker } from '../components/pending-attachment-picker';
import type { DemoModule } from './demo-module';
import { notWorkingDemoFiles } from './not-working-dialog-demo';

/** The picker shares the Not Working dialog demo's files; that module wires its add, drop and remove. */
export function PendingAttachmentPickerDemo() {
  return (
    <CatalogExample label="Interactive" viewport={{ width: 'medium' }}>
      <PendingAttachmentPicker attachments={notWorkingDemoFiles.value} />
    </CatalogExample>
  );
}

/** The catalog entry this file renders (split from not-working-dialog-demo.tsx, HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: { 'pending-attachment-picker': { catalogExamples: true, Demo: PendingAttachmentPickerDemo } },
};
