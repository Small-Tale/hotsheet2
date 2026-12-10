import './note-repair-review.css';

import { Button } from '@kerfjs/ui/button';
import { foregroundColorVar } from '@kerfjs/ui/css-values';
import { Row } from '@kerfjs/ui/row';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { CircleHelp } from 'lucide';

import { INSPECTOR_AND_EDITOR_ACTIONS } from '../interaction-attrs/inspector-and-editor';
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
            <div class="note-repair-review__comparison">
              <strong>Proposed changes</strong>
              {proposal.text !== undefined && proposal.text !== before ? (
                <>
                  <div>
                    <strong>Before</strong>
                    <pre>{before}</pre>
                  </div>
                  <div>
                    <strong>After</strong>
                    <pre>{proposal.text}</pre>
                  </div>
                </>
              ) : (
                <p>Text unchanged.</p>
              )}
              {proposal.kind !== undefined && (
                <p>
                  Type: {beforeKind} → {proposal.kind}
                </p>
              )}
              {proposal.confidence !== undefined && <p>Confidence: {proposal.confidence ?? 'clear'}</p>}
              {proposal.summary !== undefined && <p>Summary: {proposal.summary ?? 'clear'}</p>}
              {proposal.response_to !== undefined && <p>Response link: {proposal.response_to ?? 'clear'}</p>}
              {proposal.explanation && <p>{proposal.explanation}</p>}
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
            </div>
          )}
          <strong>
            {applicable ? 'Apply these changes to the note?' : 'What would you like to do with this repair?'}
          </strong>
        </div>
      </NotificationCard>
    </section>
  );
}
