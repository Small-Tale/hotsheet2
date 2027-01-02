import { describe, expect, it } from 'vitest';

import type { FeedbackDelivery } from './api';
import { feedbackDeliveryNotice, feedbackDeliveryToast, LAST_SESSION_GONE } from './feedback-delivery-summary';

type Delivered = Extract<FeedbackDelivery, { connection_id: string }>;

const sent = (extra: Partial<Delivered> = {}): Delivered => ({
  status: 'sent',
  note_id: 'N',
  connection_id: 'term-2',
  route: 'last_session',
  tool: 'claude',
  worker: 'claude-w',
  ...extra,
});

describe('where a person’s note went (HS2-XG3RP6)', () => {
  it('names the receiving session and why, for every route', () => {
    const expected = {
      live_claim: 'It holds the claim on this ticket.',
      asker: 'It asked the question you answered.',
      last_session: 'It last worked on this ticket.',
      chosen_primary: 'It is the session you chose for feedback in this project.',
      primary: 'It is the feedback session for this project.',
      only_session: 'It is the only session in this project.',
      person_chose: 'You chose it.',
    } as const;
    for (const [route, detail] of Object.entries(expected)) {
      expect(feedbackDeliveryNotice(sent({ route: route as keyof typeof expected }), 'Claude 2')).toEqual({
        title: 'Sent to Claude 2',
        detail,
      });
    }
  });

  it('says when the ticket’s last session was not connected and a fallback received it', () => {
    expect(
      feedbackDeliveryNotice(sent({ route: 'primary' as const, fallback_from: 'claude-old' }), 'Claude 1'),
    ).toEqual({
      title: 'Sent to Claude 1',
      detail: `It is the feedback session for this project. ${LAST_SESSION_GONE}`,
    });
    expect(feedbackDeliveryToast(sent({ route: 'primary' as const, fallback_from: 'claude-old' }), 'Claude 1')).toBe(
      `Your note was sent to Claude 1. ${LAST_SESSION_GONE}`,
    );
  });

  it('says a queued note waits for the current turn', () => {
    const queued: Delivered = { ...sent(), status: 'queued' };
    expect(feedbackDeliveryNotice(queued, 'Codex chat')).toEqual({
      title: 'Queued for Codex chat',
      detail: 'It last worked on this ticket. It receives the note after its current turn.',
    });
    expect(feedbackDeliveryToast(queued, 'Codex chat')).toBe('Codex chat receives your note after its current turn.');
    expect(feedbackDeliveryToast(queued, undefined)).toBe('The AI session receives your note after its current turn.');
  });

  it('keeps a server from before HS2-XG3RP6 readable, and leaves prompts to the app-level card', () => {
    expect(feedbackDeliveryNotice({ status: 'sent', note_id: 'N', connection_id: 'c' }, 'Claude')).toEqual({
      title: 'Sent to Claude',
      detail: '',
    });
    expect(feedbackDeliveryToast({ status: 'sent', note_id: 'N', connection_id: 'c' }, undefined)).toBe(
      'Your note was sent to the AI session.',
    );
    for (const delivery of [
      { status: 'choose', note_id: 'N', sessions: [], fallback_from: 'x' },
      { status: 'start', note_id: 'N', fallback_from: 'x' },
      { status: 'not_shared', note_id: 'N' },
    ] as FeedbackDelivery[]) {
      expect(feedbackDeliveryNotice(delivery, 'Claude')).toBeUndefined();
    }
    expect(feedbackDeliveryToast({ status: 'start', note_id: 'N' }, 'Claude')).toBeUndefined();
    expect(feedbackDeliveryToast({ status: 'choose', note_id: 'N', sessions: [] }, 'Claude')).toBeUndefined();
    expect(feedbackDeliveryToast({ status: 'not_shared', note_id: 'N' }, 'Claude')).toBe(
      'Saved, but the AI session could not be told right now.',
    );
  });
});
