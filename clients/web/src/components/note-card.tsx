import './native-textarea.css';
import './note-card.css';

import { Button } from '@kerfjs/ui/button';
import { ContentItem, type ContentItemAppearance } from '@kerfjs/ui/content-item';
import { uiColor } from '@kerfjs/ui/css-values';
import { Disclosure } from '@kerfjs/ui/disclosure';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu } from '@kerfjs/ui/popup-menu';
import { Row } from '@kerfjs/ui/row';
import { Text } from '@kerfjs/ui/text';
import {
  Activity,
  CircleAlert,
  FilePenLine,
  MessageSquareText,
  MoreHorizontal,
  Pencil,
  RefreshCw,
  Sparkles,
  Trash2,
} from 'lucide';

import type { AttachmentReferenceContext } from '../attachment-references';
import { featureOn } from '../feature-areas';
import { parseFeedbackChoices } from '../feedback-choices';
import { type InlineFeedbackReply } from '../feedback-replies';
import { INSPECTOR_AND_EDITOR_ACTIONS } from '../interaction-attrs/inspector-and-editor';
import { AIContentLabel } from './ai-content-label';
import { ConfidenceBadge } from './confidence-badge';
import { FeedbackPrompt } from './feedback-prompt';
import { MarkdownPreview } from './markdown-preview';
import { NoteEditor } from './note-editor';
import { RespondToFeedbackButton } from './respond-to-feedback-button';

export { ConfidenceBadge, type ConfidenceBand, confidenceBand } from './confidence-badge';

export type NoteKind = 'regular' | 'status' | 'feedback_needed' | 'feedback_draft' | 'activity';
export interface NoteCardProps {
  id: string;
  kind: NoteKind;
  author: string;
  time: string;
  body: string;
  title?: string;
  editable?: boolean;
  deletable?: boolean;
  /** Stored ticket notes expose the same repair action by button, pointer, and keyboard. */
  repairable?: boolean;
  /** Provider supports note metadata writes; unsupported actions stay visible with a reason. */
  metadataEditable?: boolean;
  /** Provider supports confidence correction independently of kind correction. */
  confidenceEditable?: boolean;
  /** The note can be linked (or relinked) as a feedback response (HS2-J4G9GB). */
  responseLinkable?: boolean;
  /** Why a disabled response link is unavailable; defaults to the provider reason. */
  responseLinkReason?: string;
  /** Persisted kind, which can differ from the presented kind after an answer. */
  storedKind?: NoteKind;
  hasLinkedResponses?: boolean;
  editing?: boolean;
  /** The edit open on this FEEDBACK NEEDED prompt is an explicit Edit Note, not a reply draft (HS2-ZXGEFE). */
  editingPrompt?: boolean;
  /** Captured local response purpose survives a remote kind correction (HS2-VBFSZJ). */
  responseDraft?: boolean;
  responseRemoved?: boolean;
  draft?: string;
  readerMode?: boolean;
  /** The stored note is an AI FEEDBACK NEEDED prompt, even when an answer presents it as regular. */
  feedbackPrompt?: boolean;
  respondToFeedback?: boolean;
  inlineReplies?: readonly InlineFeedbackReply[];
  selectedChoices?: readonly string[];
  attachmentContext?: AttachmentReferenceContext;
  aiAuthored?: boolean;
  humanEdited?: boolean;
  aiTool?: string;
  aiMayContainErrors?: boolean;
  /** AI completion confidence (0-100) recorded on this note; absent for unscored notes. */
  confidence?: number;
  feedbackFor?: string;
  ratingMetadata?: { target: string; rating: 'helpful' | 'not_helpful' | null; explanation?: string };
  /** Thumbs ratings associated with this source note, hidden until expanded. */
  aiFeedback?: readonly NoteCardProps[];
  /** `comfortable` (default) uses the canonical card inset; `compact` the tighter list inset. */
  density?: 'comfortable' | 'compact';
  /**
   * Whether the note paints its own Kerf ContentItem frame (default). A note nested inside another
   * note's AI-feedback disclosure renders unframed so the parent frame is the only inset.
   */
  framed?: boolean;
}

/** HS2-PATEA0 kind mapping onto Kerf ContentItem appearances. */
function noteAppearance(kind: NoteKind, acknowledgement: boolean): ContentItemAppearance {
  if (acknowledgement || kind === 'status') return 'neutral';
  if (kind === 'activity') return 'transparent';
  if (kind === 'feedback_needed' || kind === 'feedback_draft') return 'warning';
  return 'surface';
}

const presentations = {
  regular: { label: 'Note', icon: MessageSquareText, iconName: 'message-square-text' },
  status: { label: 'Status update', icon: RefreshCw, iconName: 'refresh-cw' },
  feedback_needed: { label: 'Feedback needed', icon: CircleAlert, iconName: 'circle-alert' },
  feedback_draft: { label: 'Feedback draft', icon: FilePenLine, iconName: 'file-pen-line' },
  activity: { label: 'Activity', icon: Activity, iconName: 'activity' },
} as const;

/** Keep automatic event labels distinct from authored prose, including in mixed activity notes. */
function hasAiAuthoredText(kind: NoteKind, body: string): boolean {
  const text = body.trim();
  if (!text) return false;
  if (kind === 'status') return /\r?\n\s*\S/u.test(text);
  if (kind === 'activity' && /^Status changed from [^\r\n]+ to [^\r\n]+$/u.test(text)) return false;
  return true;
}

/** Provenance is stored in the note for idempotency, but is not part of its prose. */
function visibleNoteBody(kind: NoteKind, body: string): string {
  if (kind !== 'activity') return body;
  return body.replace(/\r?\n\r?\n<!-- hotsheet:activity-distillation:v1:[A-Za-z0-9_-]+ -->\s*$/u, '');
}

export function NoteCard({
  id,
  kind,
  author,
  time,
  body,
  title,
  editable = true,
  deletable = true,
  repairable = false,
  metadataEditable = false,
  confidenceEditable = false,
  responseLinkable = false,
  responseLinkReason = 'This source cannot link an existing note as a feedback response.',
  storedKind = kind,
  hasLinkedResponses = false,
  editing = false,
  editingPrompt = false,
  responseDraft = false,
  responseRemoved = false,
  draft,
  readerMode = false,
  feedbackPrompt = kind === 'feedback_needed',
  respondToFeedback = false,
  inlineReplies = [],
  selectedChoices = [],
  attachmentContext,
  aiAuthored = false,
  humanEdited = false,
  aiTool,
  aiMayContainErrors = kind === 'activity',
  confidence,
  aiFeedback = [],
  density = 'comfortable',
  framed = true,
}: NoteCardProps) {
  const presentation = presentations[kind];
  const showAiAttribution = !responseRemoved && aiAuthored && hasAiAuthoredText(kind, body);
  // Editing the prompt itself replaces the response editor with the ordinary note editor (HS2-ZXGEFE).
  const promptEdit = editing && editingPrompt && feedbackPrompt;
  const feedbackEditor =
    readerMode && !promptEdit && (responseDraft || kind === 'feedback_needed' || kind === 'feedback_draft');
  const feedbackResponse = readerMode && !promptEdit && (responseDraft || kind === 'feedback_needed');
  const editorOpen = editing || feedbackEditor;
  // An AI FEEDBACK NEEDED prompt is answered with a new note, never rewritten by a plain click
  // (HS2-MB2Q10); only its explicit Edit Note action or a double-click opens it (HS2-ZXGEFE).
  const editInPlace = editable && !feedbackPrompt && !responseRemoved;
  const editPrompt = editable && feedbackPrompt && !editing && !responseRemoved;
  const source = draft ?? (feedbackResponse ? '' : body);
  const choiceGroup = feedbackResponse ? parseFeedbackChoices(body) : undefined;
  // An unanswered prompt outside the reader (the sidebar inspector) still offers its CHOICE groups as
  // the same selectable lists; Respond to Feedback carries the selection into the reader (HS2-08EAH1).
  const sidebarChoices =
    !readerMode && kind === 'feedback_needed' && !responseRemoved && parseFeedbackChoices(body) !== undefined;
  const editAttributes =
    editInPlace && !editorOpen
      ? {
          'data-edit-on-click': 'true',
          role: 'button',
          tabIndex: 0,
          'aria-label': 'Edit note',
          title: 'Click to edit',
        }
      : {};
  const acknowledgement = kind === 'regular' && body.trim() === 'No response needed';
  const card = (
    <article
      class={`note-card${editorOpen ? ' note-card--editing' : ''}`}
      data-component="note-card"
      data-key={framed ? undefined : `note-${id}`}
      data-note-id={id}
      data-repairable={repairable ? 'true' : undefined}
      tabIndex={repairable ? 0 : undefined}
      data-kind={kind}
      data-density={density === 'compact' ? 'compact' : undefined}
      data-confidence={confidence !== undefined ? String(confidence) : undefined}
      data-ai-authored={aiAuthored ? 'true' : undefined}
      aria-label={
        showAiAttribution
          ? `AI-generated ${presentation.label.toLowerCase()} by ${aiTool ?? author}${humanEdited ? '; edited by human' : ''}${aiMayContainErrors ? '; may contain errors' : ''}`
          : undefined
      }
      data-acknowledgement={acknowledgement ? 'true' : undefined}
      data-edit-on-click={editInPlace && !editorOpen && !aiFeedback.length ? 'true' : undefined}
      title={editInPlace && !editorOpen ? 'Click to edit' : undefined}
    >
      <Row className="note-card__header" hAlign="space-between" vAlign="middle" gap="m">
        <strong class="note-card__kind">
          {/* HS2-D6RRST: one line; when revealed note actions leave too little room, Kerf truncation
              ellipsizes the label (keeping it as the title) rather than wrapping or pushing the time out. */}
          <Text
            variant="span"
            size="compact"
            wrap="truncate"
            title={title ?? presentation.label}
            color={
              kind === 'feedback_needed' || kind === 'feedback_draft'
                ? uiColor('warning-on-quiet')
                : kind === 'status'
                  ? uiColor('text-link')
                  : kind === 'activity' || acknowledgement
                    ? uiColor('neutral-on-quiet')
                    : undefined
            }
          >
            <LucideIcon inline size={15.2} icon={presentation.icon} name={presentation.iconName} />{' '}
            {title ?? presentation.label}
          </Text>
        </strong>
        {/* The trailing group never shrinks (HS2-D6RRST); the kind label absorbs a tight width. */}
        <Row className="note-card__header-end" vAlign="middle" gap="2xs" flex="none">
          {repairable && !responseRemoved && (
            <PopupMenu
              label="Note Actions"
              icon={<LucideIcon icon={MoreHorizontal} name="more-horizontal" />}
              size="compact"
              rootAttributes={{ 'data-note-actions-menu': '', 'data-note-id': id }}
              items={[
                // Note repair and Completion confidence are feature areas (HS2-3GJZGG).
                ...(featureOn('note-repair')
                  ? [
                      {
                        label: 'AI Fix This Note',
                        action: INSPECTOR_AND_EDITOR_ACTIONS.repairNote.value,
                        icon: <LucideIcon icon={Sparkles} name="sparkles" />,
                        attributes: { 'data-note-id': id, 'data-feature': 'note-repair' },
                      },
                    ]
                  : []),
                {
                  label: `Change Type (${presentations[storedKind].label})`,
                  action: INSPECTOR_AND_EDITOR_ACTIONS.editNoteMetadata.value,
                  attributes: { 'data-note-id': id, 'data-mode': 'kind' },
                  disabled: !metadataEditable || hasLinkedResponses,
                  disabledReason: !metadataEditable
                    ? 'This source cannot change note metadata.'
                    : hasLinkedResponses
                      ? 'A linked response exists; review the response before changing this type.'
                      : undefined,
                },
                {
                  label: 'Link as Feedback Response',
                  action: INSPECTOR_AND_EDITOR_ACTIONS.editNoteMetadata.value,
                  attributes: { 'data-note-id': id, 'data-mode': 'response' },
                  disabled: !responseLinkable,
                  disabledReason: responseLinkable ? undefined : responseLinkReason,
                },
                {
                  label: 'Edit Timeline Summary',
                  action: INSPECTOR_AND_EDITOR_ACTIONS.editNoteMetadata.value,
                  attributes: { 'data-note-id': id, 'data-mode': 'summary' },
                  disabled: !metadataEditable || (storedKind !== 'activity' && storedKind !== 'status'),
                  disabledReason: !metadataEditable
                    ? 'This source cannot edit note summaries.'
                    : storedKind !== 'activity' && storedKind !== 'status'
                      ? 'Only activity and status notes have timeline summaries.'
                      : undefined,
                },
                ...(featureOn('confidence')
                  ? [
                      {
                        label: 'Correct Confidence',
                        action: INSPECTOR_AND_EDITOR_ACTIONS.editNoteMetadata.value,
                        attributes: { 'data-note-id': id, 'data-mode': 'confidence', 'data-feature': 'confidence' },
                        disabled: !confidenceEditable,
                        disabledReason: !confidenceEditable ? 'This source cannot edit note confidence.' : undefined,
                      },
                    ]
                  : []),
              ]}
            />
          )}
          {(editPrompt || (!editorOpen && deletable)) && (
            <span class="note-card__actions">
              {editPrompt && (
                <Button
                  size="compact"
                  emphasis="plain"
                  action={INSPECTOR_AND_EDITOR_ACTIONS.editFeedbackPrompt.value}
                  rootAttributes={{ 'data-note-id': id }}
                  ariaLabel="Edit Note"
                  title="Edit note"
                  icon={<LucideIcon size={12.8} icon={Pencil} name="pencil" />}
                />
              )}
              {!editorOpen && deletable && (
                <Button
                  size="compact"
                  emphasis="plain"
                  action={INSPECTOR_AND_EDITOR_ACTIONS.deleteNote.value}
                  rootAttributes={{ 'data-note-id': id }}
                  ariaLabel="Delete Note"
                  title="Delete note"
                  icon={<LucideIcon size={12.8} icon={Trash2} name="trash-2" />}
                />
              )}
            </span>
          )}
          {confidence !== undefined && featureOn('confidence') && <ConfidenceBadge value={confidence} />}
          <time class="note-card__time">
            <Text variant="span" size="compact" tone="quiet">
              {time}
            </Text>
          </time>
        </Row>
      </Row>
      {feedbackResponse && (
        <FeedbackPrompt
          source={body}
          id={id}
          inlineReplies={inlineReplies}
          selectedChoices={selectedChoices}
          attachmentContext={attachmentContext}
        />
      )}
      {editorOpen ? (
        <NoteEditor
          id={id}
          source={source}
          response={feedbackResponse}
          actions={feedbackEditor}
          dismissible={!responseRemoved}
          navFocus={editing}
          placeholder={
            feedbackResponse && choiceGroup
              ? 'Additional response (optional)'
              : feedbackResponse && inlineReplies.length
                ? 'General response (optional)'
                : undefined
          }
        />
      ) : (
        <div
          class="note-card__body"
          {...editAttributes}
          data-feedback-prompt-body={editPrompt ? 'true' : undefined}
          title={editPrompt ? 'Double-click to edit' : editAttributes.title}
        >
          {sidebarChoices ? (
            <FeedbackPrompt
              source={body}
              id={id}
              selectedChoices={selectedChoices}
              attachmentContext={attachmentContext}
              replyable={false}
            />
          ) : (
            <MarkdownPreview
              source={visibleNoteBody(kind, body)}
              attachmentContext={attachmentContext}
              size="inherit"
            />
          )}
        </div>
      )}
      {respondToFeedback && !readerMode && !promptEdit && <RespondToFeedbackButton id={id} />}
      <footer class="note-card__footer">
        {showAiAttribution ? (
          <AIContentLabel
            tool={aiTool ?? author}
            humanEdited={humanEdited}
            mayContainErrors={aiMayContainErrors}
            feedbackTarget={`note:${id}`}
          />
        ) : (
          <Text variant="span" size="compact" tone="quiet">
            {author}
          </Text>
        )}
      </footer>
      {aiFeedback.length > 0 && (
        // Kerf Disclosure owns the summary, arrow, and open state; the arrow alone shows open or
        // closed (HS2-ZGVG8T, maintainer choice: one title, "AI Feedback"). Small and gray per HS2-2V52Z6.
        <Disclosure
          appearance="embedded"
          size="compact"
          title={
            <Text variant="span" size="compact" tone="quiet">
              AI Feedback
            </Text>
          }
          rootAttributes={{ 'data-note-ai-feedback': '' }}
        >
          <div class="note-card__ai-feedback-list">
            {aiFeedback.map((feedback) => (
              <div class="note-card__ai-feedback-entry">
                <NoteCard {...feedback} density="compact" aiFeedback={[]} framed={false} />
              </div>
            ))}
          </div>
        </Disclosure>
      )}
    </article>
  );
  // The frame carries the note's morph key so a re-render (opening the editor) keeps the same nodes.
  return framed ? (
    <ContentItem appearance={noteAppearance(kind, acknowledgement)} rootAttributes={{ 'data-key': `note-${id}` }}>
      {card}
    </ContentItem>
  ) : (
    card
  );
}
