import './ticket-field-conflict.css';

import { Button } from '@kerfjs/ui/button';
import { ContentItem } from '@kerfjs/ui/content-item';
import { rem, uiColor } from '@kerfjs/ui/css-values';
import { Grid } from '@kerfjs/ui/grid';
import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Row } from '@kerfjs/ui/row';
import { SunkenPanel } from '@kerfjs/ui/sunken-panel';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';
import { ValuePreview } from '@kerfjs/ui/value-preview';
import { GitMerge, RotateCcw } from 'lucide';

import { INSPECTOR_AND_EDITOR_ACTIONS } from '../interaction-attrs/inspector-and-editor';
import type { TicketFieldConflict as TicketFieldConflictState } from '../ticket-field-reconciliation';

export interface TicketFieldConflictProps {
  conflict: TicketFieldConflictState;
  resolution: string;
  /**
   * The `data-action` of Use Theirs and Apply Merged Value, and the merged field's `name`. They default
   * to the ticket-field handlers; an attachment batch label routes them to its own (HS2-9DQXGY).
   */
  acceptAction?: string;
  mergeAction?: string;
  resolutionName?: string;
}

function Version({ label, value }: { label: string; value: string }) {
  return (
    <div class="ticket-field-conflict__version">
      <Text variant="span" size="compact" tone="quiet">
        <strong>{label}</strong>
      </Text>
      {/* Kerf ValuePreview owns the bounded, wrapping multiline text; the app owns the empty wording (HS2-D96E4W). */}
      <SunkenPanel>
        <ValuePreview label={label} value={value || 'Empty'} />
      </SunkenPanel>
    </div>
  );
}

/** Concurrent-edit resolution card: both versions, an editable merge, and the two resolutions. */
export function TicketFieldConflict({
  conflict,
  resolution,
  acceptAction = INSPECTOR_AND_EDITOR_ACTIONS.acceptRemoteTicketField.value,
  mergeAction = INSPECTOR_AND_EDITOR_ACTIONS.applyTicketFieldMerge.value,
  resolutionName = 'ticket-conflict-resolution',
}: TicketFieldConflictProps) {
  const field = conflict.label.toLocaleLowerCase();
  return (
    <section
      class="ticket-field-conflict"
      data-component="ticket-field-conflict"
      data-key={`conflict-${conflict.key}`}
      data-conflict-field={conflict.key}
      aria-label={`Resolve ${field} Conflict`}
    >
      <ContentItem appearance="warning" frame="framed">
        <List gap="xs">
          <Row gap="xs" vAlign="top">
            <LucideIcon icon={GitMerge} name="git-merge" size="s" color={uiColor('warning-on-quiet')} />
            <List gap="none">
              <Text variant="span" lineHeight="tight">
                <strong>Resolve {field} conflict</strong>
              </Text>
              <Text variant="span" size="compact" tone="quiet">
                This field changed elsewhere while you were editing it.
              </Text>
            </List>
          </Row>
          <Grid minColumnWidth={rem(10)} gap="xs" rootAttributes={{ 'data-versions': 'true' }}>
            <Version label="Their latest version" value={conflict.theirs} />
            <Version label="Your version" value={conflict.mine} />
          </Grid>
          <div class="ticket-field-conflict__merge">
            <TextField multiline name={resolutionName} label={`Merged ${field}`} size="compact" value={resolution} />
          </div>
          <Row hAlign="right" gap="xs" wrap>
            <Button
              size="compact"
              emphasis="secondary"
              type="button"
              action={acceptAction}
              icon={<LucideIcon size="s" icon={RotateCcw} name="rotate-ccw" />}
            >
              Use Theirs
            </Button>
            <Button
              size="compact"
              tone={'brand'}
              type="button"
              action={mergeAction}
              icon={<LucideIcon size="s" icon={GitMerge} name="git-merge" />}
            >
              Apply Merged Value
            </Button>
          </Row>
        </List>
      </ContentItem>
    </section>
  );
}
