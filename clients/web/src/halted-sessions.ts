import { conversationError, type ConversationState } from './ai-conversation';
import type { TerminalQuestion, ToolConnection } from './api';
import type { TerminalDashboardGroup, TerminalDashboardSession } from './components/terminal-dashboard';
import type { ChatContinueView } from './continue-offer';
import type { Project } from './interactions/types';
import type { DrawerAIChat } from './project-drive';

export interface HaltedSessionEpisode {
  key: string;
  kind: 'terminal' | 'chat' | 'question';
  projectId: string;
  projectName: string;
  sessionId: string;
  sessionName: string;
  message: string;
  question?: TerminalQuestion;
  /** A chat episode's connection, for its Continue action (HS2-NAR3Y0). */
  connectionId?: string;
  /** HS2-NAR3Y0: the provider a limit halt can continue on, while its own reads Limited. */
  continueWith?: { tool: string; label: string };
}

/**
 * HS2-NAR3Y0: what a limit offers. `chat` is the blocked-chat view (its failure hides once the
 * provider reads Available again); `halt` names the provider a terminal's limit halt can
 * continue on; `label` names a provider for people.
 */
export interface HaltedSessionOffers {
  chat: (projectId: string, connectionId: string, tool: string, error: string | undefined) => ChatContinueView;
  halt: (projectId: string, session: Pick<TerminalDashboardSession, 'halt' | 'tool'>) => string | undefined;
  label: (tool: string) => string;
}

/** Only currently halted terminals and completed failed turns are interruptive episodes. */
export function projectHaltedSessions(
  projects: readonly Project[],
  groups: readonly TerminalDashboardGroup[],
  chats: Readonly<Record<string, DrawerAIChat[]>>,
  connections: Readonly<Record<string, ToolConnection[]>>,
  conversations: Readonly<Record<string, ConversationState>>,
  offers?: HaltedSessionOffers,
): HaltedSessionEpisode[] {
  const continueWith = (tool: string | undefined) => (tool && offers ? { tool, label: offers.label(tool) } : undefined);
  return projects.flatMap((project) => [
    ...(groups.find((group) => group.projectId === project.id)?.sessions ?? []).flatMap(
      (session): HaltedSessionEpisode[] =>
        session.halt
          ? [
              {
                key: JSON.stringify(['terminal', project.id, session.id, session.halt.at]),
                kind: 'terminal' as const,
                projectId: project.id,
                projectName: project.name,
                sessionId: session.id,
                sessionName: session.title ?? session.id,
                message: session.halt.message,
                ...withContinue(continueWith(offers?.halt(project.id, session))),
              },
            ]
          : session.question
            ? [
                {
                  key: JSON.stringify([
                    'question',
                    project.id,
                    session.id,
                    session.question.tool_use_id,
                    session.question.at,
                  ]),
                  kind: 'question' as const,
                  projectId: project.id,
                  projectName: project.name,
                  sessionId: session.id,
                  sessionName: session.title ?? session.id,
                  message: session.question.question,
                  question: session.question,
                },
              ]
            : [],
    ),
    ...(chats[project.id] ?? []).flatMap((chat) => {
      const state = conversations[chat.connectionId] as ConversationState | undefined;
      if (!state) return [];
      const projectConnections = connections[project.id] as ToolConnection[] | undefined,
        assistant = [...state.messages].reverse().find((message) => message.role === 'assistant'),
        connection = projectConnections?.find((item) => item.id === chat.connectionId),
        failure = conversationError(state, connection),
        view = offers ? offers.chat(project.id, chat.connectionId, chat.tool, failure) : { error: failure },
        message = view.error;
      if (assistant?.status !== 'failed' || !message) return [];
      return [
        {
          key: JSON.stringify(['chat', project.id, chat.id, assistant.id]),
          kind: 'chat' as const,
          projectId: project.id,
          projectName: project.name,
          sessionId: chat.id,
          sessionName: chat.name,
          message,
          connectionId: chat.connectionId,
          ...withContinue(continueWith(view.continueWith)),
        },
      ];
    }),
  ]);
}

function withContinue(value: HaltedSessionEpisode['continueWith']) {
  return value ? { continueWith: value } : {};
}

/**
 * The project tab's attention label, naming each terminal session that is halted or waiting on an
 * AI question (HS2-BM4Y6J). Undefined when no session needs the user, which clears the tab's icon.
 */
export function projectAttentionLabel(
  sessions: readonly Pick<TerminalDashboardSession, 'id' | 'title' | 'halt' | 'question'>[],
): string | undefined {
  const waiting = sessions.filter((session) => session.halt || session.question);
  if (waiting.length === 0) return undefined;
  if (waiting.length === 1) {
    const [session] = waiting,
      name = session.title ?? session.id;
    if (session.halt) return `${name} halted`;
    if (session.question?.delivery === 'pending') return `${name} is sending your answer`;
    if (session.question?.delivery === 'uncertain') return `${name}: answer delivery unconfirmed`;
    return `${name} is waiting for your answer`;
  }
  return `${waiting.length} AI sessions need your attention: ${waiting.map((session) => session.title ?? session.id).join(', ')}`;
}

export const HALTED_SESSION_SEEN_KEY = 'hotsheet.halted-session-seen';
export const HISTORICAL_SEEN_LIMIT = 256;
type SeenStorage = Pick<Storage, 'getItem' | 'setItem'>;

export function parseHaltedSessionSeen(value: string | null): string[] {
  try {
    const parsed: unknown = JSON.parse(value ?? '[]');
    return Array.isArray(parsed) ? [...new Set(parsed.filter((item): item is string => typeof item === 'string'))] : [];
  } catch {
    return [];
  }
}

/** Active acknowledged episodes survive pruning; only inactive history is capped. */
export class HaltedSessionInbox {
  private episodes: HaltedSessionEpisode[] = [];
  private seen: Set<string>;
  private currentKey: string | undefined;
  /** The user asked for this episode from its project's attention icon; it shows even when seen or paused (HS2-BM4Y6J). */
  private revealedKey: string | undefined;
  private unresolvedProjects = new Set<string>();
  private restoring = false;
  /** HS2-Y1MACR: minimized questions, by key, with when each was minimized. */
  private minimizedAt = new Map<string, number>();
  /** Restored questions waiting to show again, next first. */
  private restored: string[] = [];
  /** The restored question showing now; it shows even while notifications are paused. */
  private restoredKey: string | undefined;

  constructor(seen: readonly string[] = [], minimized: readonly (readonly [string, number])[] = []) {
    this.seen = new Set(seen);
    this.minimizedAt = new Map(minimized);
  }

  reconcile(
    episodes: readonly HaltedSessionEpisode[],
    unresolvedProjects: readonly string[] = [],
    restoring = false,
  ): void {
    this.restoring = restoring;
    this.unresolvedProjects = new Set(unresolvedProjects);
    this.episodes = [...new Map(episodes.map((episode) => [episode.key, episode])).values()];
    if (!this.episodes.some((episode) => episode.key === this.currentKey)) this.currentKey = undefined;
    if (this.revealedKey !== this.currentKey) this.revealedKey = undefined;
    if (this.restoredKey !== this.currentKey) this.restoredKey = undefined;
    // An answered or gone question leaves the Minimized control, which lists only live episodes. Its
    // saved entry is kept like a seen key, in a bounded tail, because a reload reconciles before
    // every terminal's question has loaded again.
    if (!restoring) {
      const active = new Set(this.episodes.map((episode) => episode.key)),
        absent = [...this.minimizedAt.entries()]
          .filter(([key]) => !this.retained(key, active))
          .sort((a, b) => a[1] - b[1]);
      for (const [key] of absent.slice(0, Math.max(0, absent.length - HISTORICAL_SEEN_LIMIT)))
        this.minimizedAt.delete(key);
      this.restored = this.restored.filter((key) => active.has(key));
    }
    this.prune();
  }

  /**
   * Present the project's first halted or questioning terminal episode again, even after it was seen,
   * because the user clicked that project's attention icon (HS2-BM4Y6J). Returns whether one exists.
   * A minimized question shown this way leaves the Minimized control (HS2-Y1MACR).
   */
  reveal(projectId: string): boolean {
    const episode = this.episodes.find((item) => item.projectId === projectId && item.kind !== 'chat');
    if (!episode) return false;
    this.minimizedAt.delete(episode.key);
    this.restored = this.restored.filter((key) => key !== episode.key);
    this.currentKey = episode.key;
    this.revealedKey = episode.key;
    return true;
  }

  visible(paused: boolean, permissionVisible: boolean): HaltedSessionEpisode | undefined {
    if (this.revealedKey && this.revealedKey === this.currentKey) {
      const revealed = this.episodes.find((episode) => episode.key === this.revealedKey);
      if (revealed) return revealed;
    }
    const showingRestored = this.restoredKey !== undefined && this.restoredKey === this.currentKey;
    if (paused) {
      // Only what the user restored shows while paused (HS2-Y1MACR); a new question waits.
      if (!permissionVisible) {
        const restored = showingRestored ? this.find(this.currentKey!) : this.takeRestored();
        if (restored) return restored;
      }
      if (!showingRestored) this.currentKey = undefined;
      return;
    }
    if (permissionVisible) return;
    const current = this.episodes.find((episode) => episode.key === this.currentKey);
    if (current) return current;
    const restored = this.takeRestored();
    if (restored) return restored;
    const next = this.episodes.find((episode) => !this.seen.has(episode.key) && !this.minimizedAt.has(episode.key));
    this.currentKey = next?.key;
    return next;
  }

  /** The next restored question still waiting, now current. */
  private takeRestored(): HaltedSessionEpisode | undefined {
    while (this.restored.length > 0) {
      const restored = this.find(this.restored.shift()!);
      if (restored) {
        this.currentKey = restored.key;
        this.restoredKey = restored.key;
        return restored;
      }
    }
    return undefined;
  }

  presented(key: string): boolean {
    if (this.currentKey !== key || !this.episodes.some((episode) => episode.key === key) || this.seen.has(key))
      return false;
    this.seen.add(key);
    this.prune();
    return true;
  }

  dismiss(key: string): void {
    if (this.currentKey === key) this.currentKey = undefined;
    if (this.revealedKey === key) this.revealedKey = undefined;
    if (this.restoredKey === key) this.restoredKey = undefined;
  }

  /**
   * HS2-Y1MACR: put a waiting question aside, unanswered, into the Minimized control. It counts as
   * seen, so it does not show again until restored; a later question shows as usual.
   */
  minimize(key: string, now = Date.now()): boolean {
    const episode = this.find(key);
    if (episode?.kind !== 'question' || this.minimizedAt.has(key)) return false;
    if (this.currentKey === key) this.currentKey = undefined;
    if (this.revealedKey === key) this.revealedKey = undefined;
    if (this.restoredKey === key) this.restoredKey = undefined;
    this.restored = this.restored.filter((value) => value !== key);
    this.minimizedAt.set(key, now);
    this.seen.add(key);
    return true;
  }

  /**
   * Show minimized questions again, the first now, even while notifications are paused, because the
   * user asked for them; still one prompt at a time, so they wait behind a permission popup. A
   * question already showing waits until after them rather than being lost, since it has been seen.
   */
  restore(keys: readonly string[]): boolean {
    const restoring = keys.filter((key) => this.minimizedAt.delete(key) && this.find(key));
    if (restoring.length === 0) return false;
    const displaced = this.currentKey === undefined ? [] : [this.currentKey];
    this.currentKey = undefined;
    this.revealedKey = undefined;
    this.restored = [...restoring, ...displaced, ...this.restored.filter((key) => !restoring.includes(key))];
    return true;
  }

  /** Every minimized key with its time, for storage; includes saved ones restoration has not settled. */
  minimizedEntries(): [string, number][] {
    return [...this.minimizedAt.entries()];
  }

  /** The minimized questions still waiting, oldest minimized first. */
  minimized(): { episode: HaltedSessionEpisode; minimizedAt: number }[] {
    return this.episodes
      .flatMap((episode) => {
        const at = this.minimizedAt.get(episode.key);
        return at === undefined ? [] : [{ episode, minimizedAt: at }];
      })
      .sort((a, b) => a.minimizedAt - b.minimizedAt);
  }

  find(key: string): HaltedSessionEpisode | undefined {
    return this.episodes.find((episode) => episode.key === key);
  }

  waiting(): number {
    return this.episodes.filter((episode) => !this.seen.has(episode.key)).length;
  }

  mergeSeen(keys: readonly string[]): void {
    // Another window's acknowledgment removes only an as-yet-unpresented local selection.
    if (this.currentKey && !this.seen.has(this.currentKey) && keys.includes(this.currentKey))
      this.currentKey = undefined;
    for (const key of keys) this.seen.add(key);
    this.prune();
  }

  seenKeys(): string[] {
    return [...this.seen];
  }

  private prune(): void {
    // The open-project registry has not settled; saved active identities may belong to a project
    // that is not registered yet. Prune once restoration establishes which projects still exist.
    if (this.restoring) return;
    const active = new Set(this.episodes.map((episode) => episode.key)),
      historical = new Set([...this.seen].filter((key) => !this.retained(key, active)).slice(-HISTORICAL_SEEN_LIMIT));
    this.seen = new Set([...this.seen].filter((key) => this.retained(key, active) || historical.has(key)));
  }

  /** Whether a saved key is live, or belongs to a project whose sessions have not resolved yet. */
  private retained(key: string, active: ReadonlySet<string>): boolean {
    if (active.has(key)) return true;
    try {
      const identity: unknown = JSON.parse(key);
      return Array.isArray(identity) && typeof identity[1] === 'string' && this.unresolvedProjects.has(identity[1]);
    } catch {
      return false;
    }
  }
}

export function loadHaltedSessionSeen(storage: SeenStorage | undefined): string[] {
  try {
    return parseHaltedSessionSeen(storage?.getItem(HALTED_SESSION_SEEN_KEY) ?? null);
  } catch {
    return [];
  }
}

/** HS2-Y1MACR: this browser's minimized questions, so a reload keeps them in the Minimized control. */
export const HALTED_SESSION_MINIMIZED_KEY = 'hotsheet.minimized-questions';

export function parseHaltedSessionMinimized(value: string | null): [string, number][] {
  try {
    const parsed: unknown = JSON.parse(value ?? '[]');
    if (!Array.isArray(parsed)) return [];
    return parsed
      .filter(
        (entry): entry is [string, number] =>
          Array.isArray(entry) && typeof entry[0] === 'string' && Number.isFinite(entry[1]),
      )
      .slice(-HISTORICAL_SEEN_LIMIT)
      .map(([key, at]) => [key, at]);
  } catch {
    return [];
  }
}

export function loadHaltedSessionMinimized(storage: Pick<Storage, 'getItem'> | undefined): [string, number][] {
  try {
    return parseHaltedSessionMinimized(storage?.getItem(HALTED_SESSION_MINIMIZED_KEY) ?? null);
  } catch {
    return [];
  }
}

export function persistHaltedSessionMinimized(
  inbox: HaltedSessionInbox,
  storage: Pick<Storage, 'setItem' | 'removeItem'> | undefined,
): void {
  const entries = inbox.minimizedEntries();
  try {
    if (entries.length === 0) storage?.removeItem(HALTED_SESSION_MINIMIZED_KEY);
    else storage?.setItem(HALTED_SESSION_MINIMIZED_KEY, JSON.stringify(entries));
  } catch {
    // The live window keeps its minimized questions even when this device cannot persist them.
  }
}

/** Merge before writing so a window doesn't overwrite acknowledgments it hasn't received yet. */
export function persistHaltedSessionSeen(inbox: HaltedSessionInbox, storage: SeenStorage | undefined): void {
  inbox.mergeSeen(loadHaltedSessionSeen(storage));
  try {
    storage?.setItem(HALTED_SESSION_SEEN_KEY, JSON.stringify(inbox.seenKeys()));
  } catch {
    // The live window retains acknowledgment even when this device cannot persist it.
  }
}

/** Converge overlapping window writes without echoing an already-complete storage event. */
export function synchronizeHaltedSessionSeen(
  inbox: HaltedSessionInbox,
  value: string | null,
  storage: SeenStorage | undefined,
): void {
  const incoming = parseHaltedSessionSeen(value);
  inbox.mergeSeen(incoming);
  if (value !== null && inbox.seenKeys().some((key) => !incoming.includes(key)))
    persistHaltedSessionSeen(inbox, storage);
}
