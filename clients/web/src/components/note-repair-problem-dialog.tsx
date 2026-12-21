import { Button } from '@kerfjs/ui/button';
import { List } from '@kerfjs/ui/list';
import { RadioGroup } from '@kerfjs/ui/radio-group';
import { Row } from '@kerfjs/ui/row';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { TextField } from '@kerfjs/ui/text-field';

import { INSPECTOR_AND_EDITOR_ACTIONS, INSPECTOR_AND_EDITOR_TARGETS } from '../interaction-attrs/inspector-and-editor';
import { noteRepairProblemChoices, noteRepairProblemDescription } from '../note-repair-problem';

export interface NoteRepairProblemDraft {
  problem: string;
  details: string;
}

export function NoteRepairProblemDialog({
  draft,
  open = true,
  activeReaderId,
}: {
  draft?: NoteRepairProblemDraft;
  open?: boolean;
  activeReaderId?: string;
}) {
  if (!draft) return <></>;
  return (
    <DialogSurface
      label="AI Fix This Note"
      size="small"
      rootAttributes={{
        ...INSPECTOR_AND_EDITOR_TARGETS.noteRepairProblemDialog.attrs,
        'data-key': activeReaderId ? `note-repair-problem-dialog-${activeReaderId}` : 'note-repair-problem-dialog',
        'data-controlled-open': String(open),
      }}
      footer={
        <Row gap="xs" hAlign="right" wrap>
          <Button emphasis="plain" action={INSPECTOR_AND_EDITOR_ACTIONS.cancelNoteRepairProblem.value}>
            Cancel
          </Button>
          <Button
            emphasis="primary"
            action={INSPECTOR_AND_EDITOR_ACTIONS.continueNoteRepairProblem.value}
            disabled={!noteRepairProblemDescription(draft.problem, draft.details)}
          >
            Continue
          </Button>
        </Row>
      }
    >
      <List gap="m">
        <RadioGroup
          label="What's wrong with this note?"
          name={INSPECTOR_AND_EDITOR_TARGETS.noteRepairProblemField.value}
          value={draft.problem || undefined}
          choices={noteRepairProblemChoices}
        />
        <TextField
          name={INSPECTOR_AND_EDITOR_TARGETS.noteRepairDetailsField.value}
          label="Describe the Problem"
          hint="Choose a preset or enter details."
          value={draft.details}
          multiline
          rows={3}
          placeholder="What should the AI fix?"
        />
      </List>
    </DialogSurface>
  );
}
