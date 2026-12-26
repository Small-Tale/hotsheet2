import { CatalogExample } from '@kerfjs/ui/catalog';

import type { CommandDefinition } from '../api';
import type { ScheduleView } from '../command-schedules';
import { CommandGroupDialog } from '../components/command-group-dialog';
import { CommandSettingsEditor } from '../components/command-settings-editor';
import type { DemoModule } from './demo-module';
import {
  commandEditorCommands,
  commandEditorEditingId,
  commandEditorExtraGroups,
  commandEditorGroupDialog,
  commandEditorIconSearch,
  commandEditorMenu,
  commandEditorMessage,
  commandEditorSelection,
} from './project-sidebar-demo';

/** A synthetic scheduled AI command and its daily schedule (HS2-W3ZXHK). */
const SCHEDULED_DEMO_COMMAND: CommandDefinition = {
  id: 'nightly-review',
  title: 'Nightly review',
  kind: 'ai',
  prompt: 'Review the day',
  color: '#3b82f6',
  icon: 'file-text',
  // Its tickets move to Trash once completed (HS2-27C161).
  cleanup: 'delete',
};
const SCHEDULED_DEMO_VIEW: ScheduleView = {
  schedule: {
    command_id: 'nightly-review',
    time_zone: 'UTC',
    local_time: '21:00',
    paused: false,
    recurrence: { kind: 'daily', every: 1, start_date: '2027-02-15' },
  },
  next_runs: ['2027-02-15T21:00:00Z', '2027-02-16T21:00:00Z', '2027-02-17T21:00:00Z'],
  history: [],
};
export function CommandSettingsEditorDemo() {
  return (
    <>
      <CatalogExample label="Interactive" viewport={{ width: 'full' }}>
        <CommandSettingsEditor
          commands={commandEditorCommands.value}
          extraGroups={commandEditorExtraGroups.value}
          editingId={commandEditorEditingId.value}
          selectedIds={commandEditorSelection.value}
          menu={commandEditorMenu.value}
          iconSearch={commandEditorIconSearch.value}
          message={commandEditorMessage.value}
        />
        <CommandGroupDialog state={commandEditorGroupDialog.state.value} />
      </CatalogExample>
      {/* Before the project's first command settings read answers, and after it fails (HS2-BZKTDC). Each
          extra editor names its own dialog so the page keeps unique ids (HS2-CP5F46). */}
      {/* A scheduled AI command, selected: its selection menu offers Manage Schedule… with the calendar-clock
          icon (HS2-W3ZXHK, HS2-8VAEM7). */}
      <CatalogExample label="Scheduled AI Command" viewport={{ width: 'full' }}>
        <CommandSettingsEditor
          commands={[SCHEDULED_DEMO_COMMAND]}
          schedules={[SCHEDULED_DEMO_VIEW]}
          selectedIds={[SCHEDULED_DEMO_COMMAND.id]}
          scheduleDialog={{ commandTitle: SCHEDULED_DEMO_COMMAND.title }}
          dialogId="command-editor-dialog-scheduled"
        />
      </CatalogExample>
      <CatalogExample label="Loading" viewport={{ width: 'full' }}>
        <CommandSettingsEditor commands={[]} loadState="loading" dialogId="command-editor-dialog-loading" />
      </CatalogExample>
      <CatalogExample label="Load Failed" viewport={{ width: 'full' }}>
        <CommandSettingsEditor
          commands={[]}
          loadState="failed"
          loadError="Hot Sheet could not reach the server."
          dialogId="command-editor-dialog-load-failed"
          message={commandEditorMessage.value}
        />
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from project-sidebar-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'command-settings-editor': {
      catalogExamples: true,
      Demo: CommandSettingsEditorDemo,
      reset: () => {
        commandEditorSelection.value = [];
        commandEditorMenu.value = undefined;
      },
    },
  },
};
