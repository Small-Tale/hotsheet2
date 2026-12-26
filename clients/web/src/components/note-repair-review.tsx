import './note-repair-review.css';

import { Button } from '@kerfjs/ui/button';
import { foregroundColorVar, rem } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { Row } from '@kerfjs/ui/row';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { SunkenPanel } from '@kerfjs/ui/sunken-panel';
import { Mark, Text } from '@kerfjs/ui/text';
import { CircleHelp } from 'lucide';

import { INSPECTOR_AND_EDITOR_ACTIONS } from '../interaction-attrs/inspector-and-editor';
import { noteRepairChangedSegments, type NoteRepairDiffSegment, noteRepairDisplayLines } from '../note-repair-diff';
import type { NoteRepairPreview } from '../note-repair-proposal';
import { NotificationCard } from './notification-card';

export interface NoteRepairReviewProps {
  noteId: string;
  /** The AI tool asking, named like every other AI question prompt. */
  tool: string;
  projectName: string;
  before: string;
  beforeKind: string;
  preview?: NoteRepairPreview;
  /** Why there is no proposal to apply (an unparseable reply or a failed turn). */
  issue?: string;
  stale?: boolean;
  applying?: boolean;
}

/**
 * The AI conversation's question about a proposed note repair (HS2-YP9WXV): it shows the proposed
 * changes in the transcript and asks what to do, in the same NotificationCard frame as the app's other
 * AI questions, instead of a separate review popup beside the chat. The note changes only on Apply
 * (HS2-5E8Y9R); Apply is absent when the proposal cannot be applied as it stands.
 */
export function NoteRepairReview({
  noteId,
  tool,
  projectName,
  before,
  beforeKind,
  preview,
  issue,
  stale,
  applying,
}: NoteRepairReviewProps) {
  const proposal = preview?.proposal,
    applicable = Boolean(preview?.changed && !preview.unavailable.length && !stale);
  return (
    <section class="note-repair-review" data-component="note-repair-review" data-note-id={noteId}>
      <NotificationCard
        identity={tool}
        projectName={projectName}
        summary={{
          icon: CircleHelp,
          iconName: 'circle-help',
          label: 'AI waiting for your answer',
          color: foregroundColorVar('--wa-color-brand-fill-loud'),
        }}
        quietActions={
          <Button size="compact" emphasis="plain" action={INSPECTOR_AND_EDITOR_ACTIONS.dismissNoteRepair.value}>
            Close Without Applying
          </Button>
        }
        endActions={
          <Row gap="xs" vAlign="middle" hAlign="right" wrap>
            <Button
              size="compact"
              emphasis="secondary"
              tone="neutral"
              action={INSPECTOR_AND_EDITOR_ACTIONS.discussNoteRepair.value}
            >
              Discuss
            </Button>
            {applicable && (
              <Button
                size="compact"
                emphasis="primary"
                tone="brand"
                action={INSPECTOR_AND_EDITOR_ACTIONS.applyNoteRepair.value}
                disabled={applying}
              >
                Apply Changes
              </Button>
            )}
          </Row>
        }
      >
        <div class="note-repair-review__body">
          {issue ? (
            <StateBanner
              tone="warning"
              title={proposal ? 'Could Not Apply' : 'No Proposal to Apply'}
              detail={issue}
              copyLayout="stacked"
            />
          ) : null}
          {stale && (
            <StateBanner
              tone="warning"
              title="Ticket Changed"
              detail="Close this discussion and start a fresh repair from the current note."
              copyLayout="stacked"
            />
          )}
          {proposal && (
            <>
              <Text weight="strong" flush>
                Proposed changes
              </Text>
              {proposal.text !== undefined && proposal.text !== before ? (
                <>
                  <NoteRepairVersion label="Before" segments={before ? [{ text: before, changed: false }] : []} />
                  <NoteRepairVersion label="After" segments={noteRepairChangedSegments(before, proposal.text)} />
                </>
              ) : (
                <Text flush>Text unchanged.</Text>
              )}
              {proposal.kind !== undefined && (
                <Text flush>
                  Type: {beforeKind} → {proposal.kind}
                </Text>
              )}
              {proposal.confidence !== undefined && <Text flush>Confidence: {proposal.confidence ?? 'clear'}</Text>}
              {proposal.summary !== undefined && <Text flush>Summary: {proposal.summary ?? 'clear'}</Text>}
              {proposal.response_to !== undefined && (
                <Text flush>Response link: {proposal.response_to ?? 'clear'}</Text>
              )}
              {proposal.explanation ? <Text flush>{proposal.explanation}</Text> : null}
              {preview.unavailable.map((reason) => (
                // Each reason is a distinct sentence, so its text keys the banner for Kerf's diff (HS2-3TNEJF).
                <StateBanner
                  rootAttributes={{ 'data-key': `cannot-apply:${reason}` }}
                  tone="warning"
                  title="Cannot Apply"
                  detail={reason}
                  copyLayout="stacked"
                />
              ))}
            </>
          )}
          <strong>
            {applicable ? 'Apply these changes to the note?' : 'What would you like to do with this repair?'}
          </strong>
        </div>
      </NotificationCard>
    </section>
  );
}

/**
 * One labelled version of the note text (HS2-P4ZW5Q): a named SunkenPanel whose bounded List scrolls a
 * monospace Text. Changed spans are a Kerf Mark inside a native `u`, so a change reads as an
 * underlined span and not by its yellow fill alone. Lines and space runs are rendered explicitly
 * because Text has no preserve-whitespace mode and ValuePreview cannot hold marks yet (KF-Z6DKKA).
 * The unstyled block wrapper keeps WebKit from reusing the panel's pre-resize height (KF-N51ZQ8).
 */
function NoteRepairVersion({ label, segments }: { label: string; segments: readonly NoteRepairDiffSegment[] }) {
  const lines = noteRepairDisplayLines(segments);
  return (
    <>
      <Text weight="strong" flush>
        {label}
      </Text>
      <div>
        <SunkenPanel ariaLabel={label}>
          <List scrollable maxHeight={rem(8)}>
            <Text font="monospace" size="compact" wrap="anywhere" flush>
              {segments.length ? (
                lines.map((line, index) => (
                  <>
                    {index > 0 ? <br /> : null}
                    {line.map((segment) =>
                      segment.changed ? (
                        <u>
                          <Mark>{segment.text}</Mark>
                        </u>
                      ) : (
                        segment.text
                      ),
                    )}
                  </>
                ))
              ) : (
                <Text variant="span" tone="quiet">
                  Empty
                </Text>
              )}
            </Text>
          </List>
        </SunkenPanel>
      </div>
    </>
  );
}
