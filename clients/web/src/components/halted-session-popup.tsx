import './halted-session-popup.css';

import { Button } from '@kerfjs/ui/button';
import { CheckboxGroup } from '@kerfjs/ui/checkbox-group';
import { foregroundColorVar } from '@kerfjs/ui/css-values';
import { RadioGroup } from '@kerfjs/ui/radio-group';
import { Row } from '@kerfjs/ui/row';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';
import { CircleAlert, CircleHelp } from 'lucide';

import type { TerminalQuestion } from '../api';
import type { HaltedSessionEpisode } from '../halted-sessions';
import { NOTIFICATIONS_AND_LINKS_ACTIONS } from '../interaction-attrs/notifications-and-links';
import {
  TOP_LAYER_DISMISS_ATTRIBUTE,
  TOP_LAYER_OVERLAY_ATTRIBUTE,
  TOP_LAYER_PRESENTATION_KEY_ATTRIBUTE,
} from '../top-layer-overlay';
import { NotificationCard } from './notification-card';
import { PromptMinimizeButton } from './prompt-minimize-button';

/** A native top-layer shell around the same compact card pattern as permission popups. */
export function HaltedSessionPopup({ episode }: { episode: HaltedSessionEpisode }) {
  const question = episode.kind === 'question',
    questions = (question && episode.question?.questions) || [],
    answerable = questions.length > 0,
    delivery = episode.question?.delivery,
    waiting = delivery === 'pending',
    summary =
      delivery === 'uncertain'
        ? 'Answer delivery unconfirmed'
        : waiting
          ? 'Sending answer…'
          : 'AI waiting for your answer';
  return (
    <dialog
      class="halted-session-popup"
      data-component="halted-session-popup"
      data-kind={episode.kind}
      data-halt-key={episode.key}
      popover="manual"
      {...{ [TOP_LAYER_OVERLAY_ATTRIBUTE]: '' }}
      {...{ [TOP_LAYER_PRESENTATION_KEY_ATTRIBUTE]: episode.key }}
      tabindex={-1}
      aria-label={episode.kind === 'question' ? summary : 'AI session halted'}
    >
      {/* The dialog scrolls, so it paints the shadow outside its scrollport and the card keeps only its
          loud border; a card shadow would be clipped into square corners (HS2-D6T8EH, as HS2-Q3R273). */}
      <NotificationCard
        headerActions={
          question ? (
            <PromptMinimizeButton
              label="Minimize Question"
              attributes={{
                ...NOTIFICATIONS_AND_LINKS_ACTIONS.minimizeHaltedSession.attrs,
                'data-halt-key': episode.key,
              }}
            />
          ) : undefined
        }
        elevation="popup-contained"
        identity={episode.sessionName}
        projectName={episode.projectName}
        summary={{
          icon: question ? CircleHelp : CircleAlert,
          iconName: question ? 'circle-help' : 'circle-alert',
          label: question ? summary : 'AI session halted',
          color: foregroundColorVar(question ? '--wa-color-brand-fill-loud' : '--wa-color-danger-fill-loud'),
        }}
        details={answerable ? undefined : { text: episode.message, appearance: question ? 'prose' : 'code' }}
        quietActions={
          <>
            <Button
              emphasis="plain"
              size="compact"
              action={NOTIFICATIONS_AND_LINKS_ACTIONS.dismissHaltedSession.value}
              rootAttributes={{ 'data-halt-key': episode.key, ...{ [TOP_LAYER_DISMISS_ATTRIBUTE]: '' } }}
            >
              Dismiss
            </Button>
            <Button emphasis="plain" size="compact" action={NOTIFICATIONS_AND_LINKS_ACTIONS.pauseNotifications.value}>
              Pause Notifications
            </Button>
          </>
        }
        endActions={
          <Row gap="xs" vAlign="middle" hAlign="right" wrap>
            {/* HS2-NAR3Y0: a limit halt offers the next available provider as a deliberate second step;
                opening the halted session stays the primary action. */}
            {!question && episode.continueWith && (
              <Button
                className={'halted-session-popup__continue'}
                size="compact"
                emphasis="secondary"
                tone="neutral"
                action={NOTIFICATIONS_AND_LINKS_ACTIONS.continueHaltedSession.value}
                rootAttributes={{ 'data-halt-key': episode.key }}
              >
                {`Continue with ${episode.continueWith.label}`}
              </Button>
            )}
            <Button
              className={'halted-session-popup__primary'}
              size="compact"
              emphasis={answerable ? 'secondary' : 'primary'}
              tone={answerable ? 'neutral' : 'brand'}
              action={
                answerable && !delivery
                  ? NOTIFICATIONS_AND_LINKS_ACTIONS.returnTerminalQuestion.value
                  : NOTIFICATIONS_AND_LINKS_ACTIONS.openHaltedSession.value
              }
              rootAttributes={{ 'data-halt-key': episode.key }}
            >
              {answerable && !delivery ? 'Answer in terminal' : delivery ? 'Open Session' : 'Open session'}
            </Button>
          </Row>
        }
      >
        {answerable ? (
          <form
            class="halted-session-popup__questions"
            {...NOTIFICATIONS_AND_LINKS_ACTIONS.answerTerminalQuestion.attrs}
            data-key={episode.key}
            data-halt-key={episode.key}
          >
            {questions.map((question, index) => (
              <TerminalQuestionField question={question} index={index} disabled={Boolean(delivery)} />
            ))}
            {delivery === 'uncertain' && (
              <Text live="polite">
                The answer may already be queued. Open the session to check before answering again.
              </Text>
            )}
            <p class="halted-session-popup__answer-error" role="alert" hidden />
            {delivery !== 'uncertain' && (
              <Row hAlign="right">
                <Button
                  className={'halted-session-popup__send'}
                  tone={'brand'}
                  emphasis="primary"
                  size="compact"
                  type="submit"
                  disabled={waiting}
                  loading={waiting}
                >
                  Send Answer
                </Button>
              </Row>
            )}
          </form>
        ) : undefined}
      </NotificationCard>
    </dialog>
  );
}

/**
 * One question: the question reads as a bold sentence above Kerf-owned choices, never as a legend on an
 * app-drawn frame, so a long question wraps clear of any border (HS2-VYE8TW). It names the group or field
 * rather than being its Kerf field label, whose small uppercase style suits short labels, not prose. The
 * field names (`choice-<index>`, `other-<index>`) are what `terminalQuestionAnswers` reads from the form.
 */
function TerminalQuestionField({
  question,
  index,
  disabled,
}: {
  question: NonNullable<TerminalQuestion['questions']>[number];
  index: number;
  disabled: boolean;
}) {
  const options = question.options ?? [],
    headingId = `halted-session-question-${index}`,
    heading = (
      <Text id={headingId} weight="strong">
        {question.question}
      </Text>
    );
  if (!options.length)
    return (
      <div class="halted-session-popup__question">
        {heading}
        <TextField
          ariaLabel={question.question}
          name={`other-${index}`}
          size="compact"
          placeholder="Enter your answer"
          maxLength={2000}
          disabled={disabled}
        />
      </div>
    );
  const choices = [
      ...options.map((option, optionIndex) => ({
        value: String(optionIndex),
        label: option.label,
        ...(option.description ? { hint: option.description } : {}),
      })),
      { value: 'other', label: 'Other' },
    ],
    name = `choice-${index}`;
  return (
    <div class="halted-session-popup__question">
      {heading}
      {question.multiSelect ? (
        <CheckboxGroup labelledBy={headingId} name={name} size="compact" choices={choices} disabled={disabled} />
      ) : (
        <RadioGroup ariaLabel={question.question} name={name} size="compact" choices={choices} disabled={disabled} />
      )}
      <TextField
        ariaLabel={`Other Answer for ${question.question}`}
        name={`other-${index}`}
        size="compact"
        placeholder="Enter your answer"
        maxLength={2000}
        disabled={disabled}
      />
    </div>
  );
}
