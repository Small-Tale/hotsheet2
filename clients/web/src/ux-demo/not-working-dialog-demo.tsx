import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { NotWorkingDialog } from '../components/not-working-dialog';
import { PENDING_ATTACHMENT_PICKER } from '../components/pending-attachment-picker';
import { routeFilePicker } from '../file-picker-routes';
import { DemoEvent } from './components/demo-event';
import { DEMO_ACTIONS, DEMO_COMPONENTS, DEMO_FIELDS, DEMO_MARKERS } from './demo-actions';
import type { DemoModule } from './demo-module';

export const notWorkingDemoOpen = signal(false),
  notWorkingDemoNote = signal('The completed change still fails when the project is reopened.'),
  notWorkingDemoFiles = signal([
    { id: 'diagnostic', name: 'diagnostic screenshot with a deliberately long filename.png' },
  ]),
  notWorkingDemoEvent = signal('');
const notWorkingDemoRecovery = signal(false);

// Keep the dialog mounted and drive its controlled open state, exactly like the real app's
// NotWorkingSurface: the controlled-open pass opens the Kerf DialogSurface modally when that state
// turns true (HS2-AVTV2D, HS2-9HDSJB).
export function NotWorkingDialogDemo() {
  return (
    <>
      <CatalogExample align="glyph" label="Interactive">
        <Button action={'open-not-working-demo'}>Open Not Working Dialog</Button>
        <Button action={'open-not-working-demo'} rootAttributes={{ 'data-recovery-failure': 'true' }}>
          Open Recovery Failure
        </Button>
        <NotWorkingDialog
          slug="HS2-DEMO"
          open={notWorkingDemoOpen.value}
          note={notWorkingDemoNote.value}
          attachments={notWorkingDemoFiles.value}
          recoveryBlocked={notWorkingDemoRecovery.value && notWorkingDemoFiles.value.length > 0}
          error={
            notWorkingDemoRecovery.value && notWorkingDemoFiles.value.length > 0
              ? 'Could not restore the staged evidence. Recover or remove it before submitting.'
              : ''
          }
        />
      </CatalogExample>
      <DemoEvent>{notWorkingDemoEvent.value}</DemoEvent>
    </>
  );
}

/** Install this file's demo interactions on the catalog root (HS2-HMVBZW). */
function wireNotWorkingDialogDemo(root: HTMLElement): () => void {
  const demoListeners = createScope();
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.openNotWorkingDemo.selector, (_event, target) => {
      notWorkingDemoRecovery.value = (target as HTMLElement).dataset.recoveryFailure === 'true';
      notWorkingDemoFiles.value = [
        { id: 'diagnostic', name: 'diagnostic screenshot with a deliberately long filename.png' },
      ];
      notWorkingDemoOpen.value = true;
      notWorkingDemoEvent.value = '';
      queueMicrotask(() => root.querySelector<HTMLTextAreaElement>('[name="not-working-note"]')?.focus());
    }),
  );
  demoListeners.add(
    delegate(root, 'input', DEMO_FIELDS.notWorkingNote.selector, (_event, target) => {
      notWorkingDemoNote.value = (target as HTMLTextAreaElement).value;
    }),
  );
  demoListeners.add(
    routeFilePicker(root, PENDING_ATTACHMENT_PICKER, (files) => {
      notWorkingDemoFiles.value = [
        ...notWorkingDemoFiles.value,
        ...files.map((file, index) => ({
          id: `demo-${Date.now()}-${index}`,
          name: file.name,
        })),
      ];
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.removeNotWorkingAttachment.selector, (_event, target) => {
      notWorkingDemoFiles.value = notWorkingDemoFiles.value.filter(
        (item) => item.id !== (target as HTMLElement).dataset.pendingAttachmentId,
      );
    }),
  );
  demoListeners.add(
    delegate(root, 'dragover', DEMO_MARKERS.notWorkingDropzone.selector, (event, target) => {
      event.preventDefault();
      (target as HTMLElement).dataset.dragging = 'true';
    }),
  );
  demoListeners.add(
    delegate(root, 'dragleave', DEMO_MARKERS.notWorkingDropzone.selector, (_event, target) => {
      delete (target as HTMLElement).dataset.dragging;
    }),
  );
  demoListeners.add(
    delegate(root, 'drop', DEMO_MARKERS.notWorkingDropzone.selector, (event, target) => {
      event.preventDefault();
      delete (target as HTMLElement).dataset.dragging;
      const files = (event as DragEvent).dataTransfer?.files;
      if (files?.length)
        notWorkingDemoFiles.value = [
          ...notWorkingDemoFiles.value,
          ...Array.from(files).map((file, index) => ({
            id: `drop-${Date.now()}-${index}`,
            name: file.name,
          })),
        ];
    }),
  );
  demoListeners.add(
    delegate(root, 'submit', DEMO_ACTIONS.submitNotWorking.selector, (event) => {
      event.preventDefault();
      if (notWorkingDemoRecovery.value && notWorkingDemoFiles.value.length > 0) return;
      notWorkingDemoEvent.value = 'Ticket returned to Not Started and added to Up Next.';
      notWorkingDemoOpen.value = false;
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.cancelNotWorking.selector, () => {
      notWorkingDemoOpen.value = false;
      notWorkingDemoRecovery.value = false;
      notWorkingDemoEvent.value = 'Report cancelled.';
    }),
  );
  // Close and Escape close the demo dialog like Cancel, as in the app (HS2-9HDSJB).
  demoListeners.add(
    delegate(root, 'kui-request-close', DEMO_COMPONENTS.notWorkingDialog.selector, (event, target) => {
      if (event.target !== target) return;
      notWorkingDemoOpen.value = false;
      notWorkingDemoRecovery.value = false;
      notWorkingDemoEvent.value = 'Report cancelled.';
    }),
  );
  return () => {
    demoListeners.dispose();
  };
}

/** The catalog entries this file renders (HS2-HMVBZW). */
export const demoModule: DemoModule = {
  entries: {
    'not-working-dialog': { catalogExamples: true, Demo: NotWorkingDialogDemo },
  },
  wire: wireNotWorkingDialogDemo,
};
