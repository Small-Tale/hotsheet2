import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Select } from '@kerfjs/ui/select';
import { delegate } from 'kerfjs';
import { action } from 'kerfjs/actions';
import { createScope } from 'kerfjs/scope';

import { type ClaimBackendDialogKind, emptyClaimBackendDraft } from '../claim-backends-model';
import { ClaimBackendDialog } from '../components/claim-backend-dialog';
import {
  CLAIM_BACKEND_DEMO_DIALOGS,
  claimBackendDemo,
  demoList,
  fixedClaimBackendDialog,
} from './claim-backend-settings-demo';
import { DemoEvent } from './components/demo-event';
import { DEMO_ACTIONS } from './demo-actions';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';

const openFixed = action('demo-open-claim-backend-dialog');
let session = 0;

function ClaimBackendDialogSettings() {
  return (
    <DemoSettingsForm settings="claim-backend-dialog">
      <Select
        name="dialog"
        label="Dialog"
        value={claimBackendDemo.dialog.value}
        choices={Object.entries(CLAIM_BACKEND_DEMO_DIALOGS).map(([value, label]) => ({ value, label }))}
      />
      <Button type="button" action={DEMO_ACTIONS.resetSettings.value}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** Each dialog, opened from a visible trigger; Cancel, Escape and its submit close it. */
function ClaimBackendDialogDemo() {
  return (
    <>
      <CatalogExample label="Claim Backend Dialog">
        <Button action={openFixed.value}>{`Open ${CLAIM_BACKEND_DEMO_DIALOGS[claimBackendDemo.dialog.value]}…`}</Button>
        <ClaimBackendDialog state={fixedClaimBackendDialog.value} list={demoList()} />
      </CatalogExample>
      <DemoEvent>{claimBackendDemo.event.value}</DemoEvent>
    </>
  );
}

/** The fixed dialog's trigger and its settings; the dialog's own controls are wired with the page. */
function wireClaimBackendDialogDemo(root: HTMLElement): () => void {
  const scope = createScope();
  scope.add(
    delegate(root, 'click', openFixed.selector, () => {
      const kind = claimBackendDemo.dialog.value;
      fixedClaimBackendDialog.value = {
        projectId: 'demo',
        kind,
        session: ++session,
        draft: emptyClaimBackendDraft(),
        ...(kind === 'import-key' ? { configuration: 'shared-tickets' } : {}),
      };
    }),
  );
  scope.add(
    delegate(root, 'change', '[data-settings="claim-backend-dialog"] [name="dialog"]', (_event, target) => {
      const value = (target as FormControl).value;
      if (Object.hasOwn(CLAIM_BACKEND_DEMO_DIALOGS, value))
        claimBackendDemo.dialog.value = value as ClaimBackendDialogKind;
    }),
  );
  return () => {
    scope.dispose();
  };
}

/** Project Settings › Claim backends' dialog (HS2-VXGJTD). */
export const demoModule: DemoModule = {
  entries: {
    'claim-backend-dialog': {
      catalogExamples: true,
      Demo: ClaimBackendDialogDemo,
      Settings: ClaimBackendDialogSettings,
      reset: () => {
        fixedClaimBackendDialog.value = undefined;
        claimBackendDemo.dialog.value = 'add';
      },
    },
  },
  wire: wireClaimBackendDialogDemo,
};
