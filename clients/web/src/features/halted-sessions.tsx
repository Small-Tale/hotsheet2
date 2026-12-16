import { delegate, effect, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { ApiHttpError, type TerminalQuestion, type TerminalQuestionAnswerResult } from '../api';
import { HaltedSessionPopup } from '../components/halted-session-popup';
import {
  HALTED_SESSION_SEEN_KEY,
  type HaltedSessionEpisode,
  HaltedSessionInbox,
  loadHaltedSessionMinimized,
  loadHaltedSessionSeen,
  persistHaltedSessionMinimized,
  persistHaltedSessionSeen,
  synchronizeHaltedSessionSeen,
} from '../halted-sessions';
import { NOTIFICATIONS_AND_LINKS_ACTIONS } from '../interaction-attrs/notifications-and-links';
import { type TerminalQuestionAnswers, terminalQuestionAnswers } from '../terminal-question-answer';
import { TOP_LAYER_PRESENTED_EVENT } from '../top-layer-overlay';
import { trackReactiveRead } from '../track-reactive-read';
import { focusMinimizedControl, nextFrames } from './minimized-dialogs';

/** The attention icon inside a project tab (HS2-BM4Y6J). */
export const PROJECT_ATTENTION_SELECTOR = '[data-tab-kind="project"] [data-project-attention]';

export function createHaltedSessionsController(dependencies: {
  episodes: () => HaltedSessionEpisode[];
  unresolvedProjects: () => string[];
  restoring: () => boolean;
  paused: () => boolean;
  permissionVisible: () => boolean;
  open: (episode: HaltedSessionEpisode) => void;
  /** HS2-NAR3Y0: continue a limit halt on `episode.continueWith`; never automatic. */
  continueElsewhere?: (episode: HaltedSessionEpisode) => void;
  answer: (episode: HaltedSessionEpisode, answers?: TerminalQuestionAnswers) => Promise<TerminalQuestionAnswerResult>;
}) {
  let storage: Storage | undefined;
  try {
    storage = globalThis.localStorage;
  } catch {
    /* In-memory dedupe still works. */
  }
  const inbox = new HaltedSessionInbox(loadHaltedSessionSeen(storage), loadHaltedSessionMinimized(storage)),
    revision = signal(0),
    attempts = signal<Record<string, TerminalQuestion['delivery']>>({}),
    lifetime = createScope(),
    scopeSignal = lifetime.signal;
  const update = () => {
    revision.value = revision.peek() + 1;
  };
  function dismissAnsweredQuestion(key: string) {
    if (scopeSignal.aborted || !inbox.find(key)) return;
    inbox.dismiss(key);
    update();
  }
  function withAttempt(episode: HaltedSessionEpisode): HaltedSessionEpisode {
    const delivery = attempts.value[episode.key];
    return delivery && episode.question
      ? { ...episode, question: { ...episode.question, delivery: episode.question.delivery ?? delivery } }
      : episode;
  }
  function setAttempt(key: string, delivery: TerminalQuestion['delivery']) {
    if (scopeSignal.aborted || !inbox.find(key)) return;
    attempts.value = { ...attempts.peek(), [key]: delivery };
  }
  let projection = '';
  lifetime.add(
    effect(() => {
      const episodes = dependencies.episodes(),
        unresolvedProjects = dependencies.unresolvedProjects(),
        restoring = dependencies.restoring(),
        next = JSON.stringify([episodes, unresolvedProjects, restoring]);
      if (next === projection) return;
      projection = next;
      const minimizedBefore = JSON.stringify(inbox.minimizedEntries());
      inbox.reconcile(episodes, unresolvedProjects, restoring);
      const active = new Set(episodes.map((episode) => episode.key));
      const retained = Object.entries(attempts.peek()).filter(([key]) => active.has(key));
      if (retained.length !== Object.keys(attempts.peek()).length) attempts.value = Object.fromEntries(retained);
      if (JSON.stringify(inbox.minimizedEntries()) !== minimizedBefore) persistHaltedSessionMinimized(inbox, storage);
      update();
    }),
  );
  const acknowledge = (event: Event) => {
    const key = (event.target as HTMLElement).dataset.haltKey;
    if (!key || !inbox.presented(key)) return;
    persistHaltedSessionSeen(inbox, storage);
    // Presentation happens during the top-layer mutation watcher; render after it settles.
    queueMicrotask(update);
  };
  document.body.addEventListener(TOP_LAYER_PRESENTED_EVENT, acknowledge);
  lifetime.add(() => {
    document.body.removeEventListener(TOP_LAYER_PRESENTED_EVENT, acknowledge);
  });
  const sync = (event: StorageEvent) => {
    if (event.key !== HALTED_SESSION_SEEN_KEY || (event.storageArea && event.storageArea !== storage)) return;
    synchronizeHaltedSessionSeen(inbox, event.newValue, storage);
    update();
  };
  window.addEventListener('storage', sync);
  lifetime.add(() => {
    window.removeEventListener('storage', sync);
  });
  for (const [action, open] of [
    [NOTIFICATIONS_AND_LINKS_ACTIONS.dismissHaltedSession, false],
    [NOTIFICATIONS_AND_LINKS_ACTIONS.openHaltedSession, true],
  ] as const) {
    lifetime.add(
      delegate(document.body, 'click', action.selector, (_event, target) => {
        const key = (target as HTMLElement).dataset.haltKey,
          episode = key ? inbox.find(key) : undefined;
        if (!episode) return;
        inbox.dismiss(episode.key);
        if (open) dependencies.open(episode);
        update();
      }),
    );
  }
  lifetime.add(
    delegate(
      document.body,
      'click',
      NOTIFICATIONS_AND_LINKS_ACTIONS.continueHaltedSession.selector,
      (_event, target) => {
        const key = (target as HTMLElement).dataset.haltKey,
          episode = key ? inbox.find(key) : undefined;
        if (!episode?.continueWith) return;
        inbox.dismiss(episode.key);
        dependencies.continueElsewhere?.(episode);
        update();
      },
    ),
  );
  // The project tab's attention icon names the waiting sessions; clicking it (the tab still selects
  // its project) presents that project's halted or questioning session again, even after it was
  // dismissed, so the user can reach it (HS2-BM4Y6J).
  lifetime.add(
    delegate(document.body, 'click', PROJECT_ATTENTION_SELECTOR, (_event, target) => {
      const projectId = target.closest<HTMLElement>('[data-tab-kind="project"]')?.dataset.projectId;
      const minimizedBefore = inbox.minimizedEntries().length;
      if (!projectId || !inbox.reveal(projectId)) return;
      if (inbox.minimizedEntries().length !== minimizedBefore) persistHaltedSessionMinimized(inbox, storage);
      update();
    }),
  );
  // The same reveal from the project tab menu's Show Waiting Session (the keyboard route, HS2-QEWM8K)
  // and the phone Project Actions menu (HS2-7G57F8).
  lifetime.add(
    delegate(document.body, 'click', NOTIFICATIONS_AND_LINKS_ACTIONS.showWaitingSession.selector, (_event, target) => {
      if (target.getAttribute('aria-disabled') === 'true') return;
      const projectId = (target as HTMLElement).dataset.projectId;
      if (projectId && inbox.reveal(projectId)) update();
    }),
  );
  lifetime.add(
    delegate(
      document.body,
      'submit',
      NOTIFICATIONS_AND_LINKS_ACTIONS.answerTerminalQuestion.selector,
      (event, target) => {
        event.preventDefault();
        const form = target as HTMLFormElement,
          key = form.dataset.haltKey,
          episode = key ? inbox.find(key) : undefined,
          questions = episode?.question?.questions,
          error = form.querySelector<HTMLElement>('.halted-session-popup__answer-error'),
          submit = form.querySelector<HTMLButtonElement>('button[type="submit"]');
        if (!episode || !questions || !error || !submit || withAttempt(episode).question?.delivery) return;
        // A Codex question identifies each question by position, so it may repeat a title (HS2-56T9X6).
        const answers = terminalQuestionAnswers(questions, new FormData(form), {
          repeatedTitles: episode.question?.agent !== undefined,
        });
        if (!answers) {
          error.textContent = 'Answer every question, including any selected Other option.';
          error.hidden = false;
          return;
        }
        submit.disabled = true;
        error.hidden = true;
        setAttempt(episode.key, 'pending');
        void dependencies.answer(episode, answers).then(
          (result) => {
            if (result === 'accepted') dismissAnsweredQuestion(episode.key);
            else setAttempt(episode.key, 'uncertain');
          },
          (reason: unknown) => {
            if (scopeSignal.aborted || !inbox.find(episode.key)) return;
            const refused = reason instanceof ApiHttpError && reason.code === 'question_delivery_refused';
            setAttempt(episode.key, refused ? undefined : 'uncertain');
            if (!refused || !form.isConnected || form.dataset.haltKey !== episode.key) return;
            submit.disabled = false;
            error.textContent = reason instanceof Error ? reason.message : 'Could not send the answer.';
            error.hidden = false;
          },
        );
      },
    ),
  );
  lifetime.add(
    delegate(
      document.body,
      'input',
      `${NOTIFICATIONS_AND_LINKS_ACTIONS.answerTerminalQuestion.selector} input`,
      (_event, target) => {
        const input = target as HTMLInputElement,
          form = input.closest('form'),
          error = form?.querySelector<HTMLElement>('.halted-session-popup__answer-error');
        if (input.name.startsWith('other-') && input.value.trim()) {
          const index = input.name.slice('other-'.length),
            other = form?.querySelector<HTMLInputElement>(`input[name="choice-${index}"][value="other"]`);
          if (other) other.checked = true;
        }
        if (error) error.hidden = true;
      },
    ),
  );
  lifetime.add(
    delegate(
      document.body,
      'click',
      NOTIFICATIONS_AND_LINKS_ACTIONS.returnTerminalQuestion.selector,
      (_event, target) => {
        const key = (target as HTMLElement).dataset.haltKey,
          episode = key ? inbox.find(key) : undefined;
        if (!episode?.question || withAttempt(episode).question?.delivery) return;
        void dependencies.answer(episode).then(
          (result) => {
            if (result === 'accepted') dismissAnsweredQuestion(episode.key);
            else setAttempt(episode.key, 'uncertain');
          },
          () => {
            // The requested terminal is already open for a direct answer.
          },
        );
        // The server can clear the prompt before the reply, so the click owns this navigation.
        dependencies.open(episode);
      },
    ),
  );
  lifetime.add(
    delegate(
      document.body,
      'click',
      NOTIFICATIONS_AND_LINKS_ACTIONS.minimizeHaltedSession.selector,
      (_event, target) => {
        const key = (target as HTMLElement).dataset.haltKey;
        if (!key || !inbox.minimize(key)) return;
        persistHaltedSessionSeen(inbox, storage);
        persistHaltedSessionMinimized(inbox, storage);
        update();
        nextFrames(focusMinimizedControl);
      },
    ),
  );
  function popup() {
    trackReactiveRead(revision.value);
    const episode = inbox.visible(dependencies.paused(), dependencies.permissionVisible());
    return episode ? <HaltedSessionPopup episode={withAttempt(episode)} /> : undefined;
  }
  return {
    popup,
    waiting: () => inbox.waiting(),
    /** HS2-Y1MACR: minimized questions for the Minimized control, and restoring them. */
    minimized: () => {
      trackReactiveRead(revision.value);
      return inbox.minimized().map((item) => ({ ...item, episode: withAttempt(item.episode) }));
    },
    restore: (keys: readonly string[]) => {
      const restored = inbox.restore(keys);
      if (!restored) return false;
      persistHaltedSessionMinimized(inbox, storage);
      update();
      return restored;
    },
    dispose: () => {
      lifetime.dispose();
      attempts.value = {};
    },
  };
}
