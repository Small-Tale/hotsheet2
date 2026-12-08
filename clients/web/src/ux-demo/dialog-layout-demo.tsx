import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { Hs1MigrationDialog } from '../components/hs1-migration';
import { type DemoDevice, DeviceSetting } from './components/device-setting';
import { DEMO_ACTIONS, DEMO_COMPONENTS } from './demo-actions';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import { syncSettingsControls } from './settings-controls';

export const hs1MigrationDialogDemoOpen = signal(true);
/** On a remote device the import form and its folder chooser are host-only (HS2-14RX3G). */
export const hs1MigrationDialogDemoDevice = signal<DemoDevice>('host');
export function openHs1MigrationDialogDemo() {
  hs1MigrationDialogDemoOpen.value = true;
}
export function closeHs1MigrationDialogDemo() {
  hs1MigrationDialogDemoOpen.value = false;
}
export function Hs1MigrationDialogDemo() {
  return (
    <CatalogExample align="glyph" label="Interactive">
      {!hs1MigrationDialogDemoOpen.value && (
        <Button emphasis="primary" action={'open-hs1-migration-demo'}>
          Open Import Dialog
        </Button>
      )}
      <Hs1MigrationDialog
        projectName="Demo"
        projectRoot="/work/demo"
        sourcePath="/work/demo/.hotsheet"
        databasePath="/work/demo/.hotsheet/db"
        postgresVersion="17"
        defaultStore="/work/demo.hs2"
        open={hs1MigrationDialogDemoOpen.value}
        busy={false}
        hostActionsAvailable={hs1MigrationDialogDemoDevice.value === 'host'}
      />
    </CatalogExample>
  );
}
export function Hs1MigrationDialogSettings() {
  return (
    <DemoSettingsForm settings="hs1-migration-dialog">
      <DeviceSetting value={hs1MigrationDialogDemoDevice.value} />
      <Button type="button" action={'reset-settings'}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** Restore the import dialog's device setting and reopen it (HS2-NWWF1Z). */
export function resetHs1MigrationDialogDemo(root?: ParentNode): void {
  hs1MigrationDialogDemoDevice.value = 'host';
  hs1MigrationDialogDemoOpen.value = true;
  if (root) syncSettingsControls(root, 'hs1-migration-dialog', { values: { device: 'host' } });
}

/** Install this file's demo interactions on the catalog root (HS2-HMVBZW). */
function wireDialogLayoutDemo(root: HTMLElement): () => void {
  const demoListeners = createScope();
  demoListeners.add(delegate(root, 'click', DEMO_ACTIONS.openHs1MigrationDemo.selector, openHs1MigrationDialogDemo));
  demoListeners.add(
    delegate(root, 'change', '[data-settings="hs1-migration-dialog"] [name="device"]', (_event, target) => {
      hs1MigrationDialogDemoDevice.value = (target as FormControl).value as DemoDevice;
      openHs1MigrationDialogDemo();
    }),
  );
  demoListeners.add(delegate(root, 'click', DEMO_ACTIONS.dismissHs1Migration.selector, closeHs1MigrationDialogDemo));
  demoListeners.add(
    delegate(root, 'kui-request-close', DEMO_COMPONENTS.hs1MigrationDialog.selector, (event, target) => {
      if (event.target === target) closeHs1MigrationDialogDemo();
    }),
  );
  return () => {
    demoListeners.dispose();
  };
}

/** The catalog entry this file renders (HS2-HMVBZW). */
export const demoModule: DemoModule = {
  entries: {
    'hs1-migration-dialog': {
      catalogExamples: true,
      Demo: Hs1MigrationDialogDemo,
      Settings: Hs1MigrationDialogSettings,
      reset: resetHs1MigrationDialogDemo,
    },
  },
  wire: wireDialogLayoutDemo,
};
