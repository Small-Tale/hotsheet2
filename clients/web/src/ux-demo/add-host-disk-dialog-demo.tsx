import { CatalogExample } from '@kerfjs/ui/catalog';

import { AddHostDiskDialog } from '../components/add-host-disk-dialog';
import type { DemoModule } from './demo-module';

/** The Add Disk dialog (HS2-KBVZV1) opens from Add Disk… in the settings demo. */
export function AddHostDiskDialogDemo() {
  return (
    <CatalogExample label="Closed" note="Open it with Add Disk… in the Host Health Disks demo.">
      <AddHostDiskDialog />
    </CatalogExample>
  );
}

/** The catalog entry this file renders; host-disk-settings-demo.tsx wires the dialog it opens (HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: { 'add-host-disk-dialog': { catalogExamples: true, Demo: AddHostDiskDialogDemo } },
};
