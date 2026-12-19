import './native-textarea.css';
import './note-card.css';

import { Badge } from '@kerfjs/ui/badge';
import { Button } from '@kerfjs/ui/button';
import { ContentItem } from '@kerfjs/ui/content-item';
import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Plus, X } from 'lucide';

import type { AttachmentReferenceContext } from '../attachment-references';
import { parseFeedbackChoices } from '../feedback-choices';
import { type InlineFeedbackReply, splitFeedbackPrompt } from '../feedback-replies';
import { INSPECTOR_AND_EDITOR_ACTIONS } from '../interaction-attrs/inspector-and-editor';
import { MarkdownPreview } from './markdown-preview';

function FeedbackBlocks({
  source,
  sourceStart,
  noteId,
  replies,
  attachmentContext,
  replyable,
}: {
  source: string;
  sourceStart: number;
  noteId: string;
  replies: readonly InlineFeedbackReply[];
  attachmentContext?: AttachmentReferenceContext;
  replyable: boolean;
}) {
  if (!source) return null;
  // The sidebar inspector shows the prose as plain Markdown; inline replies are written in the reader
  // (HS2-08EAH1), so its blocks are neither response targets nor focus stops.
  if (!replyable)
    return (
      <div class="note-card__feedback-question">
        <MarkdownPreview source={source} attachmentContext={attachmentContext} size="inherit" />
      </div>
    );
  const localReplies = replies
    .filter((reply) => reply.offset >= sourceStart && reply.offset <= sourceStart + source.length)
    .map((reply) => ({ ...reply, offset: reply.offset - sourceStart }));
  return (
    <List gap="2xs">
      {splitFeedbackPrompt(source, localReplies).map((segment) => (
        <div class="note-card__feedback-section">
          {segment.markdown && (
            <div
              class="note-card__feedback-block"
              {...INSPECTOR_AND_EDITOR_ACTIONS.addInlineFeedbackReply.attrs}
              data-note-id={noteId}
              data-segment-start={sourceStart + segment.start}
              data-segment-end={sourceStart + segment.end}
              role="button"
              tabIndex={0}
              aria-label="Add response at a character position"
            >
              <MarkdownPreview source={segment.markdown} attachmentContext={attachmentContext} />
              <span class="note-card__feedback-add" aria-hidden="true">
                <Badge tone="info" size="compact" ariaHidden icon={<LucideIcon size="xs" icon={Plus} name="plus" />}>
                  {''}
                </Badge>
              </span>
            </div>
          )}
          {segment.reply && (
            <div class="note-card__inline-reply-row">
              <textarea
                class="native-textarea note-card__inline-reply"
                data-tone="brand"
                name="inline-feedback-response"
                data-note-id={noteId}
                data-offset={sourceStart + segment.reply.offset}
                aria-label={`Response at character ${sourceStart + segment.reply.offset}`}
              >
                {segment.reply.text}
              </textarea>
              <Button
                size="compact"
                emphasis="plain"
                action={INSPECTOR_AND_EDITOR_ACTIONS.removeInlineFeedbackReply.value}
                rootAttributes={{
                  'data-note-id': noteId,
                  'data-offset': String(sourceStart + segment.reply.offset),
                }}
                ariaLabel={`Remove Response at Character ${sourceStart + segment.reply.offset}`}
                title="Remove response"
                icon={<LucideIcon size="s" icon={X} name="x" />}
              />
            </div>
          )}
        </div>
      ))}
    </List>
  );
}

export function FeedbackPrompt({
  source,
  id,
  inlineReplies = [],
  selectedChoices = [],
  attachmentContext,
  replyable = true,
}: {
  source: string;
  id: string;
  inlineReplies?: readonly InlineFeedbackReply[];
  selectedChoices?: readonly string[];
  attachmentContext?: AttachmentReferenceContext;
  /**
   * Whether prose blocks accept inline replies (the reader). The sidebar inspector passes `false`: its
   * choice groups stay selectable and Respond to Feedback carries them into the reader (HS2-08EAH1).
   */
  replyable?: boolean;
}) {
  const choices = parseFeedbackChoices(source),
    selected = new Set(selectedChoices);
  if (!choices)
    return (
      <div class="note-card__feedback-prompt">
        <List gap="2xs">
          <FeedbackBlocks
            source={source}
            sourceStart={0}
            noteId={id}
            replies={inlineReplies}
            attachmentContext={attachmentContext}
            replyable={replyable}
          />
        </List>
      </div>
    );
  const trailing = choices.regions[choices.groups.length];
  return (
    <div class="note-card__feedback-prompt" data-replyable={replyable ? undefined : 'false'}>
      <List gap="2xs">
        {choices.groups.map((group, index) => (
          <>
            {choices.regions[index] && (
              <FeedbackBlocks
                source={choices.regions[index].source}
                sourceStart={choices.regions[index].sourceStart}
                noteId={id}
                replies={inlineReplies}
                attachmentContext={attachmentContext}
                replyable={replyable}
              />
            )}
            {group.inlineQuestion && group.question && (
              // A `CHOICE: question` header carries its question on the header line (HS2-3MHSBS).
              <div class="note-card__feedback-question">
                <MarkdownPreview
                  source={group.question}
                  attachmentContext={attachmentContext}
                  size={replyable ? 'default' : 'inherit'}
                />
              </div>
            )}
            <List
              selectionMode="multiple"
              ariaLabel={
                choices.groups.length === 1
                  ? 'Feedback Choices'
                  : `Feedback Choices ${group.index}${group.question ? `: ${group.question}` : ''}`
              }
              gap="xs"
            >
              {group.choices.map((choice) => (
                <ContentItem
                  interactive
                  action={INSPECTOR_AND_EDITOR_ACTIONS.toggleFeedbackChoice.value}
                  itemId={choice.id}
                  selectionMode="multiple"
                  selected={selected.has(choice.id)}
                  frame="framed"
                  rootAttributes={{ 'data-note-id': id, 'data-choice-id': choice.id }}
                >
                  {choice.details ? (
                    // A multi-line choice shows its details under the label (HS2-EWF0FT).
                    <List gap="2xs">
                      <MarkdownPreview
                        source={choice.markdown}
                        attachmentContext={attachmentContext}
                        size="inherit"
                        media="thumbnail"
                      />
                      <MarkdownPreview
                        source={choice.details}
                        attachmentContext={attachmentContext}
                        size="small"
                        density="compact"
                        media="thumbnail"
                      />
                    </List>
                  ) : (
                    <MarkdownPreview
                      source={choice.markdown}
                      attachmentContext={attachmentContext}
                      size="inherit"
                      media="thumbnail"
                    />
                  )}
                </ContentItem>
              ))}
            </List>
          </>
        ))}
        {trailing && (
          <FeedbackBlocks
            source={trailing.source}
            sourceStart={trailing.sourceStart}
            noteId={id}
            replies={inlineReplies}
            attachmentContext={attachmentContext}
            replyable={replyable}
          />
        )}
      </List>
    </div>
  );
}
