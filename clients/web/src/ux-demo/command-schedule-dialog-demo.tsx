import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { closeDialog, openDialog } from '@kerfjs/ui/surface-scaffold';
import { attr, delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import {
  newScheduleDraft,
  type ScheduleFormDraft,
  scheduleInputFromDraft,
  withRepeats,
} from '../command-schedule-form';
import type { ScheduleView } from '../command-schedules';
import { COMMAND_SCHEDULE_DIALOG_ID, CommandScheduleDialog } from '../components/command-schedule-dialog';
import { wireCommandScheduleDialog } from '../components/command-schedule-dialog-interactions';
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import type { DemoModule } from './demo-module';

const draft = signal(newScheduleDraft());
const saved = signal<ScheduleView | undefined>(undefined);
const samplePreview = ['2027-02-15T01:00:00Z', '2028-02-21T01:00:00Z', '2029-02-19T01:00:00Z'];
const preview = signal(samplePreview);
const showSkippedRun = attr('data-action', 'demo-command-schedule-skipped');
const showHourly = attr('data-action', 'demo-command-schedule-hourly');
const hourlyPreview = ['2027-02-15T01:00:00Z', '2027-02-15T02:00:00Z', '2027-02-15T03:00:00Z'];
const showTimeRange = attr('data-action', 'demo-command-schedule-time-range');
/** HS2-8J7ZRF: the same dialog for a shell command with a confirmation message. */
const showShellCommand = attr('data-action', 'demo-command-schedule-shell');
const shellCommand = signal(false);

/** Deterministic synthetic schedule; the dialog and its controls are production components. */
export function CommandScheduleDialogDemo() {
  return (
    <CatalogExample
      label="Schedule AI Command"
      note="Open the dialog, choose a recurrence, then save, pause, resume, or delete it."
    >
      <div data-command-id="review-architecture">
        <Button action={COMMANDS_AND_AI_ACTIONS.openCommandSchedule.value} ariaHasPopup="dialog">
          {saved.value ? 'Manage Schedule…' : 'Schedule…'}
        </Button>
        {saved.value ? <Button action={showSkippedRun.value}>Show Skipped Run</Button> : null}
        <Button action={showHourly.value}>Show Hourly</Button>
        <Button action={showTimeRange.value}>Show Set Time Range</Button>
        <Button action={showShellCommand.value} pressed={shellCommand.value}>
          Show Shell Command
        </Button>
      </div>
      <CommandScheduleDialog
        {...(shellCommand.value
          ? {
              commandTitle: 'Nightly Build',
              commandKind: 'shell' as const,
              commandConfirmation: 'Run the nightly build? It replaces the local build output.',
            }
          : {
              commandTitle: 'Review Architecture',
              commandKind: 'ai' as const,
              commandAction: 'new_ai_session' as const,
            })}
        draft={draft.value}
        saved={saved.value}
        preview={preview.value}
      />
    </CatalogExample>
  );
}

export const demoModule: DemoModule = {
  entries: {
    'command-schedule-dialog': {
      catalogExamples: true,
      Demo: CommandScheduleDialogDemo,
      reset: () => {
        draft.value = newScheduleDraft();
        saved.value = undefined;
        preview.value = samplePreview;
        shellCommand.value = false;
      },
    },
  },
  wire(root) {
    const scope = createScope();
    scope.add(
      wireCommandScheduleDialog(root, {
        ownsCommand: (id) => id === 'review-architecture',
        open: () => {
          const dialog = root.querySelector<HTMLDialogElement>(`#${COMMAND_SCHEDULE_DIALOG_ID}`);
          if (dialog) openDialog(dialog);
        },
        change: (name, value) => {
          if (name === 'weekdays') draft.value = { ...draft.value, weekdays: (value as string[]).map(Number) };
          else if (name === 'repeats') draft.value = withRepeats(draft.value, value as ScheduleFormDraft['repeats']);
          else draft.value = { ...draft.value, [name]: value };
          preview.value = [];
        },
        save: () => {
          saved.value = {
            schedule: { command_id: 'review-architecture', ...scheduleInputFromDraft(draft.value) },
            next_runs: preview.value,
            history: [],
          };
          const dialog = root.querySelector<HTMLDialogElement>(`#${COMMAND_SCHEDULE_DIALOG_ID}`);
          if (dialog) closeDialog(dialog);
        },
        close: () => {
          const dialog = root.querySelector<HTMLDialogElement>(`#${COMMAND_SCHEDULE_DIALOG_ID}`);
          if (dialog) closeDialog(dialog);
        },
        remove: () => {
          saved.value = undefined;
          draft.value = newScheduleDraft();
          const dialog = root.querySelector<HTMLDialogElement>(`#${COMMAND_SCHEDULE_DIALOG_ID}`);
          if (dialog) closeDialog(dialog);
        },
        togglePaused: () => {
          draft.value = { ...draft.value, paused: !draft.value.paused };
        },
      }),
    );
    scope.add(
      delegate(root, 'click', showShellCommand.selector, () => {
        shellCommand.value = !shellCommand.value;
        draft.value = { ...draft.value, action: 'command_default' };
      }),
    );
    scope.add(
      delegate(root, 'click', showHourly.selector, () => {
        // HS2-29V4ZG: a sub-day draft shows the minute floor and the hourly preview.
        draft.value = withRepeats({ ...draft.value, scheduleType: 'repeating' }, 'hourly');
        preview.value = hourlyPreview;
      }),
    );
    scope.add(
      delegate(root, 'click', showTimeRange.selector, () => {
        // HS2-ZRRBCP: a weekly schedule whose collapsed Time Range summary names every value that is not a default.
        draft.value = {
          ...withRepeats({ ...draft.value, scheduleType: 'repeating' }, 'weekly'),
          startDate: '2027-02-15',
          time: '02:00',
          endDate: '2027-06-30',
          count: '12',
          excludeDates: '2027-04-05 - 2027-04-09',
          timeZone: 'UTC',
          openedStart: '',
        };
        preview.value = samplePreview;
      }),
    );
    scope.add(
      delegate(root, 'click', showSkippedRun.selector, () => {
        if (!saved.value) return;
        saved.value = {
          ...saved.value,
          history: [{ occurrence_date: '2027-02-15', outcome: 'skipped_open_ticket', ticket_slug: 'HS2-DEMO01' }],
        };
      }),
    );
    return () => {
      scope.dispose();
    };
  },
};
