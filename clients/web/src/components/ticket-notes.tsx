import '@kerfjs/ui/list-inset-text.css';
import './ticket-notes.css';

import { Button } from '@kerfjs/ui/button';
import { pct, rem } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { ListHeader } from '@kerfjs/ui/list-header';
import { ListInsetText } from '@kerfjs/ui/list-inset-text';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Row } from '@kerfjs/ui/row';
import { Skeleton } from '@kerfjs/ui/skeleton';
import { Text } from '@kerfjs/ui/text';
import { each, type SafeHtml } from 'kerfjs';
import { Activity, MessageSquareText, Plus } from 'lucide';

import type { AttachmentReferenceContext } from '../attachment-references';
import { featureOn } from '../feature-areas';
import { isFeedbackPromptEdit } from '../feedback-prompt-edits';
import type { InlineFeedbackReply } from '../feedback-replies';
import { INSPECTOR_AND_EDITOR_ACTIONS } from '../interaction-attrs/inspector-and-editor';
import { internTicketNoteRows } from '../ticket-note-rows';
import { ticketNotePage, type TicketNoteWindow } from '../ticket-note-window';
import { NoteCard, type NoteCardProps } from './note-card';
import { NoteComposer } from './note-composer';

/** One value-free note entry: the note-card header (kind + time skeleton) over a skeleton body. */
function PlaceholderNote({ kind }: { kind: 'activity' | 'regular' }) {
  const presentation =
    kind === 'activity'
      ? { label: 'Activity', icon: Activity, iconName: 'activity' }
      : { label: 'Note', icon: MessageSquareText, iconName: 'message-square-text' };
  return (
    <div class="ticket-notes__placeholder-note" data-kind={kind}>
      <List gap="xs">
        <Row hAlign="space-between" vAlign="middle">
          <Row gap="2xs" vAlign="middle">
            <LucideIcon icon={presentation.icon} name={presentation.iconName} size={14.4} />
            <Text variant="span" size="compact" tone="quiet">
              <strong>{presentation.label}</strong>
            </Text>
          </Row>
          <Skeleton width={rem(2.5)} height={rem(0.6875)} />
        </Row>
        <List gap="2xs">
          <Skeleton />
          <Skeleton width={pct(45)} />
        </List>
      </List>
    </div>
  );
}

/**
 * The value-free loading state of {@link TicketNotes} (HS2-XBHADT): the Notes header with its add
 * action disabled over two activity entries and one regular note card, each a skeleton.
 */
function TicketNotesPlaceholder() {
  return (
    <section class="ticket-notes" data-component="ticket-notes" data-placeholder="true">
      <List gap="xs">
        <ListHeader
          label="Notes"
          actionDisabled
          action="add-ticket-note"
          actionLabel="Add Note"
          actionIcon={<LucideIcon icon={Plus} name="plus" />}
        />
        <List gap="m">
          <PlaceholderNote kind="activity" />
          <PlaceholderNote kind="activity" />
          <PlaceholderNote kind="regular" />
        </List>
      </List>
    </section>
  );
}

export function TicketNotes(props: ({ placeholder?: false } & TicketNotesProps) | { placeholder: true }) {
  return props.placeholder ? <TicketNotesPlaceholder /> : <LoadedTicketNotes {...props} />;
}

interface TicketNotesProps {
  notes: readonly NoteCardProps[];
  editingNoteId?: string;
  noteDraft?: string;
  composing?: boolean;
  composerDraft?: string;
  canAdd?: boolean;
  canEdit?: boolean;
  canDelete?: boolean;
  readerMode?: boolean;
  inlineFeedbackReplies?: Readonly<Record<string, readonly InlineFeedbackReply[]>>;
  feedbackChoiceSelections?: Readonly<Record<string, readonly string[]>>;
  attachmentContext?: AttachmentReferenceContext;
  /**
   * A note's conflict card, shown right after that note's card so it never shifts the note being
   * clicked (HS2-3TSEAX). A note no longer listed shows it after the list.
   */
  noteConflict?: NoteConflictRow;
  /** Stable inspector or reader collection identity within the app mount (HS2-0BGD46). */
  listKey?: string;
  noteWindow?: TicketNoteWindow;
}

interface NoteConflictRow {
  noteId: string;
  card: SafeHtml;
}

type NoteListRow = NoteCardProps | NoteConflictRow;

/** Legacy and current thumbs notes keep their source id in the first line. Only a
 * known rating and an existing parent are nested; orphaned/other-target notes stay
 * visible so an edit or provider sync cannot silently discard them. */
export function nestAiFeedback(notes: readonly NoteCardProps[]): NoteCardProps[] {
  const target = (note: NoteCardProps) => {
    const first = note.body.split(/\r?\n/, 1)[0] ?? '';
    const match =
      /^AI feedback for note:([^:\r\n]+): (Helpful — keep suggestions like this\.|Not helpful — stop suggestions like this\.)$/u.exec(
        first,
      );
    const structuredParent = note.ratingMetadata?.target.startsWith('note:')
      ? note.ratingMetadata.target.slice('note:'.length)
      : undefined;
    return structuredParent
      ? { parent: structuredParent, rating: match?.[2], first: match ? first : undefined }
      : note.feedbackFor
        ? { parent: note.feedbackFor, rating: match?.[2], first: match ? first : undefined }
        : match?.[1] !== undefined
          ? { parent: match[1], rating: match[2], first }
          : undefined;
  };
  const parents = new Set(notes.filter((note) => !target(note)).map((note) => note.id));
  const feedback = new Map<string, NoteCardProps[]>();
  const visible: NoteCardProps[] = [];
  for (const note of notes) {
    const link = target(note);
    if (!link || link.parent === note.id || !parents.has(link.parent)) {
      visible.push(note);
      continue;
    }
    const entries = feedback.get(link.parent) ?? [];
    entries.push({
      ...note,
      body: link.first
        ? [link.rating, note.body.slice(link.first.length).trim()].filter(Boolean).join('\n\n')
        : note.body,
    });
    feedback.set(link.parent, entries);
  }
  return visible.map((note) => ({ ...note, aiFeedback: feedback.get(note.id) }));
}

function LoadedTicketNotes({
  notes,
  editingNoteId,
  noteDraft,
  composing = false,
  composerDraft = '',
  canAdd = true,
  canEdit = true,
  canDelete = true,
  readerMode = false,
  inlineFeedbackReplies = {},
  feedbackChoiceSelections = {},
  attachmentContext,
  noteConflict,
  listKey,
  noteWindow,
}: TicketNotesProps) {
  const visibleNotes = nestAiFeedback(
    notes.filter((note) => !(note.kind === 'activity' && note.body.startsWith('Started phase changed from '))),
  );
  const windowData = noteWindow?.data.value;
  const targets = new Set([editingNoteId, noteConflict?.noteId, windowData?.target].filter((id) => id !== undefined));
  for (const [id, replies] of Object.entries(inlineFeedbackReplies)) {
    if (replies.length > 0) targets.add(id);
  }
  for (const [id, choices] of Object.entries(feedbackChoiceSelections)) {
    if (choices.length > 0) targets.add(id);
  }
  for (const note of visibleNotes) {
    if (note.responseDraft) targets.add(note.id);
  }
  const { shown, earlier } = noteWindow
    ? ticketNotePage(visibleNotes, windowData?.revealed, targets)
    : { shown: visibleNotes, earlier: [] };
  const cards = shown.map((note): NoteCardProps => ({
    ...note,
    attachmentContext: undefined,
    density: 'compact',
    editable: canEdit,
    deletable: canDelete,
    editing: note.id === editingNoteId,
    editingPrompt: note.id === editingNoteId && isFeedbackPromptEdit(note.id),
    draft: note.id === editingNoteId ? noteDraft : undefined,
    readerMode,
    respondToFeedback: !readerMode && note.kind === 'feedback_needed',
    inlineReplies: inlineFeedbackReplies[note.id],
    selectedChoices: feedbackChoiceSelections[note.id],
  }));
  const rows: NoteListRow[] = internTicketNoteRows(listKey, cards);
  const conflictIndex = noteConflict ? cards.findIndex((note) => note.id === noteConflict.noteId) : -1;
  if (noteConflict && conflictIndex !== -1) rows.splice(conflictIndex + 1, 0, noteConflict);
  const renderRow = (row: NoteListRow) =>
    'card' in row ? row.card : <NoteCard {...row} attachmentContext={attachmentContext} />;
  const featureKey = `${featureOn('note-repair')}:${featureOn('confidence')}`;
  // The attachment resolver captures the current ticket index. Re-render only rows whose
  // Markdown can use it whenever that context is present, even if the row data is unchanged.
  const attachmentKey = { featureKey, attachmentContext };
  return (
    // A Kerf List stacks the header, cards or empty line, composer, and add row (HS2-ZA1EAG).
    <section class="ticket-notes" data-component="ticket-notes">
      <List gap="xs">
        {canAdd && !composing ? (
          <ListHeader
            label="Notes"
            count={visibleNotes.length}
            countLabel={`${visibleNotes.length} ${visibleNotes.length === 1 ? 'note' : 'notes'}`}
            action="add-ticket-note"
            actionLabel="Add Note"
            actionIcon={<LucideIcon icon={Plus} name="plus" />}
          />
        ) : (
          <ListHeader
            label="Notes"
            count={visibleNotes.length}
            countLabel={`${visibleNotes.length} ${visibleNotes.length === 1 ? 'note' : 'notes'}`}
          />
        )}
        {noteWindow && earlier.length > 0 && (
          <Row hAlign="center" controlInsets="tb" rootAttributes={{ 'data-key': 'earlier-ticket-notes' }}>
            <Button
              type="button"
              emphasis="secondary"
              shape="pill"
              action={INSPECTOR_AND_EDITOR_ACTIONS.showEarlierTicketNotes.value}
              rootAttributes={{
                'data-note-window-scope': noteWindow.scope,
                'data-note-window-ticket': noteWindow.ticket,
                'data-earlier-notes': JSON.stringify(earlier),
              }}
            >
              {`Show ${earlier.length} earlier ${earlier.length === 1 ? 'note' : 'notes'}`}
            </Button>
          </Row>
        )}
        {visibleNotes.length > 0 ? (
          <List className="ticket-notes__list" gap={rem(0.55)}>
            {listKey === undefined
              ? rows.map(renderRow)
              : each(rows, renderRow, {
                  key: listKey,
                  cacheKey: (row) =>
                    'body' in row && attachmentContext && row.body.includes('attachment:') ? attachmentKey : featureKey,
                })}
          </List>
        ) : (
          !composing && (
            <div class="ticket-notes__empty-inset">
              <ListInsetText sides="rl">
                <Text variant="span" tone="quiet">
                  <em class="ticket-notes__empty">No notes added.</em>
                </Text>
              </ListInsetText>
            </div>
          )
        )}
        {noteConflict && conflictIndex === -1 && noteConflict.card}
        {composing && <NoteComposer value={composerDraft} />}
        {canAdd && !composing && (
          <ListItem
            className="ticket-notes__add"
            action="add-ticket-note"
            icon={<LucideIcon icon={Plus} name="plus" />}
            label="Add Note"
          />
        )}
      </List>
    </section>
  );
}
