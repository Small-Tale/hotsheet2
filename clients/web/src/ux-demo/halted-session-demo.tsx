import { CatalogExample } from '@kerfjs/ui/catalog';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { HaltedSessionPopup } from '../components/halted-session-popup';
import type { HaltedSessionEpisode } from '../halted-sessions';
import { NOTIFICATIONS_AND_LINKS_ACTIONS } from '../interaction-attrs/notifications-and-links';
import { DemoEvent } from './components/demo-event';
import { selectedId } from './components/demo-state';
import type { DemoModule } from './demo-module';

export const haltedSessionDemoVisible = signal(true),
  haltedSessionDemoKind = signal<'terminal' | 'limit' | 'question' | 'pending' | 'uncertain'>('terminal'),
  haltedSessionDemoResult = signal('The session remains halted after dismissing this prompt.');

const haltedEpisode: HaltedSessionEpisode = {
    key: 'demo-halt',
    kind: 'terminal',
    projectId: 'demo',
    projectName: 'Hot Sheet demo',
    sessionId: 'claude-main',
    sessionName: 'Claude main worker',
    message: 'Selected model is at capacity. Please try a different model.',
  },
  /** HS2-NAR3Y0: a usage-limit halt offers the next available provider beside Open session. */
  limitEpisode: HaltedSessionEpisode = {
    key: 'demo-limit',
    kind: 'terminal',
    projectId: 'demo',
    projectName: 'Hot Sheet demo',
    sessionId: 'codex-main',
    sessionName: 'Codex main worker',
    message: 'Usage limit reached. Your limit resets at 3:40 PM.',
    continueWith: { tool: 'claude', label: 'Claude Code' },
  },
  /** A long question that wraps to two lines at popup width, a multi-select one and a free-text one
   * (HS2-VYE8TW). */
  questionEpisode = {
    key: 'demo-question',
    kind: 'question',
    projectId: 'demo',
    projectName: 'Hot Sheet demo',
    sessionId: 'claude-main',
    sessionName: 'Claude main worker',
    message: 'When the status pills wrap at a narrow sidebar width, which pill should come first in the row?',
    question: {
      question: 'When the status pills wrap at a narrow sidebar width, which pill should come first in the row?',
      tool_use_id: 'demo-tool',
      at: '2026-01-01T00:00:00Z',
      questions: [
        {
          question: 'When the status pills wrap at a narrow sidebar width, which pill should come first in the row?',
          options: [
            {
              label: 'Needs you first',
              description: 'The pill you can act on leads, so it stays put when the row wraps.',
            },
            { label: 'CI first', description: 'The CI status pill leads, and the Needs-you pill follows it.' },
          ],
        },
        {
          question: 'Which checks should run?',
          options: [{ label: 'Unit' }, { label: 'Browser' }],
          multiSelect: true,
        },
        { question: 'Any details?' },
      ],
    },
  } satisfies HaltedSessionEpisode;

export function HaltedSessionPopupDemo() {
  return (
    <CatalogExample label="Interactive" align="glyph">
      <DemoEvent>{haltedSessionDemoResult.value}</DemoEvent>
      <button type="button" data-reset-halt-demo="terminal">
        Show Halted Session
      </button>
      <button type="button" data-reset-halt-demo="limit">
        Show Limit Halt
      </button>
      <button type="button" data-reset-halt-demo="question">
        Show Question
      </button>
      <button type="button" data-reset-halt-demo="pending">
        Show Pending Answer
      </button>
      <button type="button" data-reset-halt-demo="uncertain">
        Show Unconfirmed Answer
      </button>
      {haltedSessionDemoVisible.value && (
        <HaltedSessionPopup
          episode={
            ['question', 'pending', 'uncertain'].includes(haltedSessionDemoKind.value)
              ? {
                  ...questionEpisode,
                  question: {
                    ...questionEpisode.question,
                    delivery:
                      haltedSessionDemoKind.value === 'pending'
                        ? 'pending'
                        : haltedSessionDemoKind.value === 'uncertain'
                          ? 'uncertain'
                          : undefined,
                  },
                }
              : haltedSessionDemoKind.value === 'limit'
                ? limitEpisode
                : haltedEpisode
          }
        />
      )}
    </CatalogExample>
  );
}

/** Install this file's demo interactions on the catalog root (HS2-HMVBZW). */
function wireHaltedSessionDemo(root: HTMLElement): () => void {
  const demoListeners = createScope();
  void delegate(root, 'click', '[data-reset-halt-demo]', (_event, target) => {
    const kind = (target as HTMLElement).dataset.resetHaltDemo;
    haltedSessionDemoKind.value =
      kind === 'question' || kind === 'limit' || kind === 'pending' || kind === 'uncertain' ? kind : 'terminal';
    haltedSessionDemoVisible.value = true;
  });
  // The demo answers locally; production sends the answer through features/halted-sessions.tsx.
  void delegate(root, 'submit', NOTIFICATIONS_AND_LINKS_ACTIONS.answerTerminalQuestion.selector, (event) => {
    event.preventDefault();
    if (selectedId.value !== 'halted-session-popup') return;
    haltedSessionDemoResult.value = 'Answer sent. The question prompt closes.';
    haltedSessionDemoVisible.value = false;
  });
  for (const [action, result] of [
    [
      NOTIFICATIONS_AND_LINKS_ACTIONS.openHaltedSession,
      'Open session returns to the originating project and session without clearing its halt indicator.',
    ],
    [NOTIFICATIONS_AND_LINKS_ACTIONS.dismissHaltedSession, 'Prompt dismissed. The session remains halted.'],
    [
      NOTIFICATIONS_AND_LINKS_ACTIONS.continueHaltedSession,
      'Continue opens a new Claude Code session; the halted session stays as it is.',
    ],
    [
      NOTIFICATIONS_AND_LINKS_ACTIONS.returnTerminalQuestion,
      'Answer in terminal returns to the session so the question can be answered there.',
    ],
    [
      NOTIFICATIONS_AND_LINKS_ACTIONS.pauseNotifications,
      'Notifications paused. Unseen halted sessions wait until Resume.',
    ],
  ] as const)
    void delegate(root, 'click', action.selector, () => {
      if (selectedId.value !== 'halted-session-popup') return;
      haltedSessionDemoResult.value = result;
      haltedSessionDemoVisible.value = false;
    });
  return () => {
    demoListeners.dispose();
  };
}

/** The catalog entries this file renders (HS2-HMVBZW). */
export const demoModule: DemoModule = {
  entries: {
    'halted-session-popup': { catalogExamples: true, Demo: HaltedSessionPopupDemo },
  },
  wire: wireHaltedSessionDemo,
};
