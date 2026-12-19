import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Select } from '@kerfjs/ui/select';
import { delegate } from 'kerfjs';
import { action } from 'kerfjs/actions';
import { createScope } from 'kerfjs/scope';

import { RemoteChangeDialog } from '../components/remote-change-dialog';
import { emptyRemoteChangeDraft, type RemoteChangeDialogKind } from '../remote-change-model';
import { DemoEvent } from './components/demo-event';
import { DEMO_ACTIONS } from './demo-actions';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import {
  demoList,
  fixedRemoteChangeDialog,
  REMOTE_CHANGE_DEMO_DIALOGS,
  remoteChangeDemo,
} from './remote-change-settings-demo';

const openFixed = action('demo-open-remote-change-dialog');
let session = 0;

function RemoteChangeDialogSettings() {
  return (
    <DemoSettingsForm settings="remote-change-dialog">
      <Select
        name="dialog"
        label="Dialog"
        value={remoteChangeDemo.dialog.value}
        choices={Object.entries(REMOTE_CHANGE_DEMO_DIALOGS).map(([value, label]) => ({ value, label }))}
      />
      <Button type="button" action={DEMO_ACTIONS.resetSettings.value}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** Each dialog, opened from a visible trigger; Cancel, Escape and its submit close it. */
function RemoteChangeDialogDemo() {
  return (
    <>
      <CatalogExample label="Remote Change Dialog">
        <Button action={openFixed.value}>{`Open ${REMOTE_CHANGE_DEMO_DIALOGS[remoteChangeDemo.dialog.value]}…`}</Button>
        <RemoteChangeDialog state={fixedRemoteChangeDialog.value} list={demoList()} />
      </CatalogExample>
      <DemoEvent>{remoteChangeDemo.event.value}</DemoEvent>
    </>
  );
}

/** The fixed dialog's trigger and its settings; the dialog's own controls are wired with the page. */
function wireRemoteChangeDialogDemo(root: HTMLElement): () => void {
  const scope = createScope();
  scope.add(
    delegate(root, 'click', openFixed.selector, () => {
      const kind = remoteChangeDemo.dialog.value;
      fixedRemoteChangeDialog.value = {
        projectId: 'demo',
        kind,
        session: ++session,
        draft: emptyRemoteChangeDraft(demoList()),
        ...(kind === 'credential' ? { connection: 'github-pushes', replacing: true } : {}),
      };
    }),
  );
  scope.add(
    delegate(root, 'change', '[data-settings="remote-change-dialog"] [name="dialog"]', (_event, target) => {
      const value = (target as FormControl).value;
      if (Object.hasOwn(REMOTE_CHANGE_DEMO_DIALOGS, value))
        remoteChangeDemo.dialog.value = value as RemoteChangeDialogKind;
    }),
  );
  return () => {
    scope.dispose();
  };
}

/** Project Settings › Remote changes' dialog (HS2-9DHKTF). */
export const demoModule: DemoModule = {
  entries: {
    'remote-change-dialog': {
      catalogExamples: true,
      Demo: RemoteChangeDialogDemo,
      Settings: RemoteChangeDialogSettings,
      reset: () => {
        fixedRemoteChangeDialog.value = undefined;
        remoteChangeDemo.dialog.value = 'add';
      },
    },
  },
  wire: wireRemoteChangeDialogDemo,
};
