import { CatalogExample, CatalogExampleStack } from '@kerfjs/ui/catalog';
import { List } from '@kerfjs/ui/list';
import { delegate } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { HostDiskSettings } from '../components/host-disk-settings';
import { TicketViewAction } from '../components/ticket-view-action';
import { createHostDiskChoices } from '../host-disk-choices';
import { SHELL_AND_GLOBAL_ACTIONS, SHELL_AND_GLOBAL_TARGETS } from '../interaction-attrs/shell-and-global';
import type { DemoModule } from './demo-module';
import { hostHealthDisksFixture } from './host-health-fixtures';

/** A deterministic stand-in for the server: `/nowhere` holds no volume; any other path is added. */
const choices = createHostDiskChoices(
  () => ({
    setHostHealthDisk: () => Promise.resolve(),
    forgetHostHealthDisk: () => Promise.reject(new Error('settings.json is read-only')),
    addHostHealthDisk: (path: string) =>
      path === '/nowhere' ? Promise.reject(new Error(`no volume holds ${path}`)) : Promise.resolve(),
  }),
  () => Promise.resolve(),
);

/** App Settings → General → Host health disks in its states (HS2-KBVZV1). Synthetic volumes only. */
export function HostDiskSettingsDemo() {
  const dialog = choices.dialog.value;
  return (
    <CatalogExampleStack>
      <CatalogExample
        label="Detected, Ignored, and Absent Disks"
        note="The store's disk is always monitored; a disconnected or added disk can be forgotten. The toolbar's Add Disk… pill opens the dialog; /nowhere shows a failure."
      >
        <List gap="m">
          {/* The workspace toolbar's Add Disk… pill (HS2-3QWC22), above the section whose dialog it opens. */}
          <TicketViewAction action={{ kind: 'add-host-disk' }} />
          <HostDiskSettings
            disks={hostHealthDisksFixture()}
            hostName="studio"
            message={choices.message.value ?? ''}
            {...(dialog === undefined ? {} : { dialog })}
          />
        </List>
      </CatalogExample>
      <CatalogExample label="Store Only" note="A machine with no other disks lists only the store's.">
        <HostDiskSettings disks={hostHealthDisksFixture().slice(0, 1)} hostName="studio" />
      </CatalogExample>
      <CatalogExample label="Loading">
        <HostDiskSettings />
      </CatalogExample>
      <CatalogExample label="Forget Failed">
        <HostDiskSettings
          disks={hostHealthDisksFixture().slice(0, 2)}
          hostName="studio"
          message="settings.json is read-only"
        />
      </CatalogExample>
    </CatalogExampleStack>
  );
}

export const demoModule: DemoModule = {
  entries: {
    'host-disk-settings': { catalogExamples: true, Demo: HostDiskSettingsDemo },
  },
  wire(root) {
    const scope = createScope();
    scope.add(
      delegate(root, 'click', SHELL_AND_GLOBAL_ACTIONS.forgetHostDisk.selector, (_event, target) => {
        const id = target.getAttribute('data-disk-id');
        if (id) void choices.forget(id);
      }),
    );
    scope.add(
      delegate(root, 'click', SHELL_AND_GLOBAL_ACTIONS.openAddHostDisk.selector, () => {
        choices.add.open();
      }),
    );
    scope.add(
      delegate(root, 'input', SHELL_AND_GLOBAL_TARGETS.hostDiskPath.selector, (_event, field) => {
        choices.add.input((field as HTMLInputElement).value);
      }),
    );
    scope.add(
      delegate(root, 'submit', SHELL_AND_GLOBAL_ACTIONS.submitAddHostDisk.selector, (event) => {
        event.preventDefault();
        void choices.add.submit();
      }),
    );
    scope.add(
      delegate(root, 'click', SHELL_AND_GLOBAL_ACTIONS.cancelAddHostDisk.selector, () => {
        choices.add.cancel();
      }),
    );
    scope.add(
      delegate(root, 'kui-request-close', '[data-add-host-disk-dialog]', () => {
        choices.add.cancel();
      }),
    );
    return () => {
      choices.add.cancel();
      choices.message.value = undefined;
      scope.dispose();
    };
  },
};
