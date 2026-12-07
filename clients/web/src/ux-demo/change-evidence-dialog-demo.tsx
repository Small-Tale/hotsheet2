import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';

import type { CodeReview } from '../api';
import { ChangeEvidenceDialog } from '../components/change-evidence-dialog';
import { DemoEvent } from './components/demo-event';
import { DeviceSetting } from './components/device-setting';
import type { DemoModule } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import {
  changeEvidenceDemoView,
  repositoryDemoClient,
  repositoryDemoEvent,
  repositoryDemoFileMenu,
  repositoryDemoSelectedFiles,
} from './repository-status-demo';
import { syncSettingsControls } from './settings-controls';

const evidence: CodeReview = {
  difftool: 'Glassbox',
  truncated: false,
  ranges: [],
  commits: [],
  summary: { files: { total: 4, docs: 1, tests: 1, source: 1, other: 1 }, tests_added: 1, tests_modified: 0 },
  files: [
    { path: 'docs/06-clients.md', change: 'modified', category: 'docs' },
    { path: 'clients/web/src/change-evidence.test.ts', change: 'added', category: 'tests' },
    { path: 'clients/web/src/components/change-evidence.tsx', change: 'modified', category: 'source' },
    { path: 'Cargo.toml', change: 'modified', category: 'other' },
  ],
};
export function ChangeEvidenceDialogDemo() {
  return (
    <CatalogExample label="Interactive" viewport={{ width: 'full' }}>
      <ChangeEvidenceDialog
        embedded
        review={evidence}
        view={changeEvidenceDemoView.value}
        fileMenu={repositoryDemoFileMenu.value}
        selectedFiles={repositoryDemoSelectedFiles.value}
        platform="macos"
        hostActionsAvailable={repositoryDemoClient.value === 'host'}
      />
      <DemoEvent>{repositoryDemoEvent.value}</DemoEvent>
    </CatalogExample>
  );
}

export function ChangeEvidenceDialogSettings() {
  return (
    <DemoSettingsForm settings="change-evidence-dialog">
      <DeviceSetting value={repositoryDemoClient.value} />
      <Button type="button" action={'reset-settings'}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** Restore the change evidence dialog's device setting (HS2-NWWF1Z). */
export function resetChangeEvidenceDemo(root?: ParentNode): void {
  repositoryDemoClient.value = 'host';
  if (root) syncSettingsControls(root, 'change-evidence-dialog', { values: { device: 'host' } });
}

/**
 * The change evidence dialog's catalog entry. It shares the repository browser's file menu,
 * selection and device, so repository-status-demo.tsx wires both demos (split out by HS2-3QQK5Q).
 */
export const demoModule: DemoModule = {
  entries: {
    'change-evidence-dialog': {
      catalogExamples: true,
      Demo: ChangeEvidenceDialogDemo,
      Settings: ChangeEvidenceDialogSettings,
      reset: resetChangeEvidenceDemo,
    },
  },
};
