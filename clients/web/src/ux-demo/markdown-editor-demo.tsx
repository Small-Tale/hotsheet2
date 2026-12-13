import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Select } from '@kerfjs/ui/select';

import { MarkdownEditor } from '../components/markdown-editor';
import { DemoEvent } from './components/demo-event';
import {
  markdownAppearance,
  markdownEvent,
  markdownExpanded,
  markdownInset,
  markdownMode,
  markdownSavedValue,
  markdownValue,
  resetMarkdownEditorDemo,
} from './content-components-demo';
import { DEMO_ACTIONS } from './demo-actions';
import type { DemoModule } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';

/** The MarkdownEditor's public appearance and inset variants (HS2-MGVE50). */
export function MarkdownEditorSettings() {
  return (
    <DemoSettingsForm settings="markdown-editor">
      <Select
        name="markdown-appearance"
        label="Appearance"
        value={markdownAppearance.value}
        choices={[
          { value: 'standalone', label: 'Standalone' },
          { value: 'embedded', label: 'Embedded' },
        ]}
      />
      <Select
        name="markdown-inset"
        label="Inset"
        value={markdownInset.value}
        choices={[
          { value: 'padded', label: 'Padded' },
          { value: 'flush', label: 'Flush (Host Owns the Inset)' },
        ]}
      />
      <Button type="button" action={DEMO_ACTIONS.resetSettings.value}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

export function MarkdownEditorDemo() {
  return (
    <CatalogExample label="Interactive">
      <MarkdownEditor
        value={markdownValue.value}
        mode={markdownMode.value}
        expanded={markdownExpanded.value}
        dirty={markdownValue.value !== markdownSavedValue.value}
        appearance={markdownAppearance.value}
        inset={markdownInset.value}
        sourceSizing={{ finePointerResize: typeof CSS !== 'undefined' && CSS.supports('field-sizing', 'content') }}
      />
      <DemoEvent>{markdownEvent.value}</DemoEvent>
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from content-components-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'markdown-editor': {
      catalogExamples: true,
      Demo: MarkdownEditorDemo,
      Settings: MarkdownEditorSettings,
      reset: resetMarkdownEditorDemo,
    },
  },
};
