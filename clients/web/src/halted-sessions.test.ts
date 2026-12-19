import { describe, expect, it } from 'vitest';

import type { ConversationState } from './ai-conversation';
import type { ToolConnection } from './api';
import type { TerminalDashboardGroup } from './components/terminal-dashboard';
import {
  HALTED_SESSION_MINIMIZED_KEY,
  HALTED_SESSION_SEEN_KEY,
  type HaltedSessionEpisode,
  HaltedSessionInbox,
  HISTORICAL_SEEN_LIMIT,
  loadHaltedSessionMinimized,
  loadHaltedSessionSeen,
  parseHaltedSessionMinimized,
  parseHaltedSessionSeen,
  persistHaltedSessionMinimized,
  persistHaltedSessionSeen,
  projectAttentionLabel,
  projectHaltedSessions,
  synchronizeHaltedSessionSeen,
} from './halted-sessions';
import type { Project } from './interactions/types';
import { defined } from './test-defined';

const episode = (key: string): HaltedSessionEpisode => ({
  key,
  kind: 'terminal',
  projectId: 'p',
  projectName: 'Project',
  sessionId: 't',
  sessionName: 'Claude',
  message: 'At capacity',
});

describe('halted session inbox (HS2-E6KAWY)', () => {
  it('retains recently acknowledged history when an active episode resolves', () => {
    const inbox = new HaltedSessionInbox(Array.from({ length: HISTORICAL_SEEN_LIMIT }, (_, index) => `old-${index}`));
    inbox.reconcile([episode('recent')]);
    inbox.visible(false, false);
    inbox.presented('recent');
    inbox.reconcile([]);
    expect(inbox.seenKeys()).toContain('recent');
    expect(inbox.seenKeys()).not.toContain('old-0');
  });
  it('converges overlapping window writes once and respects explicit removal without an echo loop', () => {
    const inbox = new HaltedSessionInbox(['local']),
      writes: string[] = [],
      storage = {
        getItem: () => '["peer"]',
        setItem: (_key: string, value: string) => {
          writes.push(value);
        },
      };
    synchronizeHaltedSessionSeen(inbox, '["peer"]', storage);
    expect(JSON.parse(defined(writes[0]))).toEqual(['local', 'peer']);
    synchronizeHaltedSessionSeen(inbox, defined(writes[0]), storage);
    synchronizeHaltedSessionSeen(inbox, null, storage);
    expect(writes).toHaveLength(1);
  });
  it('queues through pause, permission priority and deferred presentation without marking seen', () => {
    const inbox = new HaltedSessionInbox();
    inbox.reconcile([episode('a'), episode('b')]);
    expect(inbox.visible(true, false)).toBeUndefined();
    expect(inbox.visible(false, true)).toBeUndefined();
    expect(inbox.waiting()).toBe(2);
    expect(inbox.visible(false, false)?.key).toBe('a');
    expect(inbox.seenKeys()).toEqual([]);
    expect(inbox.presented('b')).toBe(false);
    expect(inbox.presented('a')).toBe(true);
    expect(inbox.presented('a')).toBe(false);
    expect(inbox.visible(false, false)?.key).toBe('a');
    expect(inbox.visible(false, true)).toBeUndefined();
    expect(inbox.visible(false, false)?.key).toBe('a');
    inbox.dismiss('a');
    expect(inbox.visible(false, false)?.key).toBe('b');
  });

  it('drops resolved queued/current episodes and never repeats an acknowledged active episode after reload', () => {
    const inbox = new HaltedSessionInbox();
    inbox.reconcile([episode('a'), episode('b')]);
    inbox.visible(false, false);
    inbox.presented('a');
    expect(inbox.visible(true, false)).toBeUndefined();
    inbox.reconcile([episode('a')]);
    expect(inbox.visible(false, false)).toBeUndefined();
    const restored = new HaltedSessionInbox(inbox.seenKeys());
    restored.reconcile([episode('a'), episode('new-at')]);
    expect(restored.visible(false, false)?.key).toBe('new-at');
    restored.reconcile([]);
    expect(restored.visible(false, false)).toBeUndefined();
    expect(restored.waiting()).toBe(0);
    restored.reconcile([episode('a')]);
    expect(restored.visible(false, false)).toBeUndefined();
  });

  it('merges another window acknowledgment without removing a locally presented prompt', () => {
    const inbox = new HaltedSessionInbox();
    inbox.reconcile([episode('a'), episode('b')]);
    inbox.visible(false, false);
    inbox.mergeSeen(['a']);
    expect(inbox.visible(false, false)?.key).toBe('b');
    inbox.presented('b');
    inbox.mergeSeen(['b']);
    expect(inbox.visible(false, false)?.key).toBe('b');
  });

  it('bounds inactive history while retaining every active acknowledgment and deduplicating snapshots', () => {
    const inbox = new HaltedSessionInbox(['active']);
    inbox.reconcile([episode('active'), episode('active')]);
    inbox.mergeSeen(Array.from({ length: 400 }, (_, i) => `old-${i}`));
    expect(inbox.seenKeys()).toHaveLength(HISTORICAL_SEEN_LIMIT + 1);
    expect(inbox.seenKeys()).toContain('active');
    expect(inbox.seenKeys()).not.toContain('old-0');
    expect(inbox.visible(false, false)).toBeUndefined();
    inbox.reconcile([]);
    expect(inbox.seenKeys()).toHaveLength(HISTORICAL_SEEN_LIMIT);
  });

  it('tolerates malformed/unavailable storage and merges before writing', () => {
    expect(parseHaltedSessionSeen('{')).toEqual([]);
    expect(parseHaltedSessionSeen('{"key":"a"}')).toEqual([]);
    expect(parseHaltedSessionSeen('["a",2,"a"]')).toEqual(['a']);
    const blocked = {
      getItem: () => {
        throw new Error('blocked');
      },
      setItem: () => {
        throw new Error('blocked');
      },
    };
    expect(loadHaltedSessionSeen(blocked)).toEqual([]);
    const inbox = new HaltedSessionInbox(['a']);
    persistHaltedSessionSeen(inbox, blocked);
    expect(inbox.seenKeys()).toEqual(['a']);
    let saved = '';
    persistHaltedSessionSeen(inbox, {
      getItem: () => '["b"]',
      setItem: (key, value) => {
        expect(key).toBe(HALTED_SESSION_SEEN_KEY);
        saved = value;
      },
    });
    expect(JSON.parse(saved)).toEqual(['a', 'b']);
  });
});

describe('halt episode projection', () => {
  it('retains active dedupe while reloaded project snapshots are unresolved, then bounds resolved history', () => {
    const keys = Array.from({ length: 300 }, (_, index) =>
        JSON.stringify(['terminal', 'loading-project', `t-${index}`, 'at']),
      ),
      inbox = new HaltedSessionInbox(keys);
    inbox.reconcile([], ['loading-project']);
    expect(inbox.seenKeys()).toHaveLength(300);
    inbox.reconcile([], [], true);
    expect(inbox.seenKeys()).toHaveLength(300);
    inbox.reconcile(keys.map(episode));
    expect(inbox.visible(false, false)).toBeUndefined();
    expect(inbox.seenKeys()).toHaveLength(300);
    inbox.reconcile([]);
    expect(inbox.seenKeys()).toHaveLength(HISTORICAL_SEEN_LIMIT);
  });
  const projects = [{ id: 'p', name: 'Project' }] as Project[],
    chats = { p: [{ id: 'chat', connectionId: 'c', name: 'Codex', tool: 'codex' }] },
    failed: ConversationState = {
      messages: [{ id: 'assistant-1', role: 'assistant', status: 'failed', content: '' }],
      error: 'Capacity',
    };

  it('identifies terminal episodes by project/session/at and ignores closed projects', () => {
    const groups = [
      { projectId: 'p', sessions: [{ id: 't', title: 'Claude', halt: { at: 'one', message: 'Stopped' } }] },
    ] as TerminalDashboardGroup[];
    expect(projectHaltedSessions(projects, groups, {}, {}, {})[0]?.key).toBe(
      JSON.stringify(['terminal', 'p', 't', 'one']),
    );
    expect(projectHaltedSessions([], groups, {}, {}, {})).toEqual([]);
  });

  it('projects a waiting question with its tool-use identity and time and clears it on resolution', () => {
    const groups = [
      {
        projectId: 'p',
        sessions: [
          {
            id: 't',
            title: 'Claude',
            question: { question: 'Which direction?', tool_use_id: 'tool-1', at: 'now' },
          },
        ],
      },
    ] as TerminalDashboardGroup[];
    const episodes = projectHaltedSessions(projects, groups, {}, {}, {});
    expect(episodes).toMatchObject([{ kind: 'question', message: 'Which direction?' }]);
    expect(episodes[0]?.key).toBe(JSON.stringify(['question', 'p', 't', 'tool-1', 'now']));
    const inbox = new HaltedSessionInbox();
    inbox.reconcile(episodes);
    expect(inbox.visible(false, false)?.kind).toBe('question');
    defined(defined(groups[0]).sessions[0]).question = undefined;
    inbox.reconcile(projectHaltedSessions(projects, groups, {}, {}, {}));
    expect(inbox.visible(false, false)).toBeUndefined();
  });

  it('HS2-54AT5H restores exact minimized questions and separates a replacement with the same item', () => {
    const initial = { question: 'Choose a direction', tool_use_id: 'tool-1', at: 'first' };
    const groups = [
      {
        projectId: 'p',
        sessions: [{ id: 't', question: initial }],
      },
    ] as TerminalDashboardGroup[];
    const snapshot = () => projectHaltedSessions(projects, groups, {}, {}, {}),
      first = defined(snapshot()[0]),
      inbox = new HaltedSessionInbox();
    inbox.reconcile([first]);
    expect(inbox.minimize(first.key, 10)).toBe(true);
    const restored = new HaltedSessionInbox(inbox.seenKeys(), inbox.minimizedEntries());
    restored.reconcile([]);
    restored.reconcile(snapshot());
    expect(restored.minimized()).toEqual([{ episode: first, minimizedAt: 10 }]);
    expect(restored.reveal('p')).toBe(true);
    expect(restored.visible(false, false)).toEqual(first);

    const legacy = JSON.stringify(['question', 'p', 't', 'tool-1']);
    const legacyInbox = new HaltedSessionInbox([legacy], [[legacy, 10]]);
    defined(defined(groups[0]).sessions[0]).question = { ...initial, at: 'replacement' };
    const next = defined(snapshot()[0]);
    expect(next.key).not.toBe(first.key);
    inbox.reconcile([next]);
    inbox.dismiss(first.key);
    expect(inbox.minimized()).toEqual([]);
    expect(inbox.visible(false, false)).toEqual(next);
    legacyInbox.reconcile([next]);
    expect(legacyInbox.minimized()).toEqual([]);
    expect(legacyInbox.visible(false, false)).toEqual(next);
  });

  it('offers Continue on limit halts and hides a recovered chat limit (HS2-NAR3Y0)', () => {
    const groups = [
      {
        projectId: 'p',
        sessions: [
          {
            id: 't',
            title: 'Codex',
            tool: 'codex',
            halt: { at: 'one', error_type: 'usage_limit_exceeded', message: 'Limit' },
          },
          { id: 'u', title: 'Other', tool: 'claude', halt: { at: 'two', error_type: 'overloaded', message: 'Busy' } },
        ],
      },
    ] as TerminalDashboardGroup[];
    const connections = { p: [{ id: 'c', busy: false } as ToolConnection] };
    const offers = (chatView: { error?: string; continueWith?: string }) => ({
      chat: () => chatView,
      halt: (_projectId: string, session: { halt?: { error_type: string }; tool?: string }) =>
        session.halt?.error_type === 'usage_limit_exceeded' ? 'claude' : undefined,
      label: (tool: string) => (tool === 'claude' ? 'Claude Code' : tool),
    });
    const limited = projectHaltedSessions(
      projects,
      groups,
      chats,
      connections,
      { c: failed },
      offers({
        error: 'Capacity',
        continueWith: 'claude',
      }),
    );
    expect(limited).toMatchObject([
      { kind: 'terminal', sessionId: 't', continueWith: { tool: 'claude', label: 'Claude Code' } },
      { kind: 'terminal', sessionId: 'u' },
      { kind: 'chat', connectionId: 'c', continueWith: { tool: 'claude', label: 'Claude Code' } },
    ]);
    expect(limited[1]).not.toHaveProperty('continueWith');
    // The chat's provider reads Available again: its limit failure is no longer an episode.
    const recovered = projectHaltedSessions(projects, groups, chats, connections, { c: failed }, offers({}));
    expect(recovered.map((episode) => episode.kind)).toEqual(['terminal', 'terminal']);
    // A failure the offer keeps, without a next provider, stays an episode without Continue.
    const kept = projectHaltedSessions(projects, [], chats, connections, { c: failed }, offers({ error: 'Capacity' }));
    expect(kept).toHaveLength(1);
    expect(kept[0]).not.toHaveProperty('continueWith');
  });

  it('requires the latest assistant to have completed failure, suppressing retryable errors and in-flight retries', () => {
    const project = (state: ConversationState, busy = false) =>
      projectHaltedSessions(
        projects,
        [],
        chats,
        { p: [{ id: 'c', busy, last_error: 'Old failure' } as ToolConnection] },
        { c: state },
      );
    expect(project(failed)[0]?.key).toBe(JSON.stringify(['chat', 'p', 'chat', 'assistant-1']));
    expect(project({ ...failed, activeAssistantId: 'retry' })).toEqual([]);
    expect(project(failed, true)).toEqual([]);
    expect(
      project({
        ...failed,
        messages: [
          ...failed.messages,
          { id: 'assistant-2', role: 'assistant', status: 'completed', content: 'Success' },
        ],
      }),
    ).toEqual([]);
    expect(
      project({
        messages: [{ id: 'retrying', role: 'assistant', status: 'streaming', content: '' }],
        error: 'Retryable provider error',
      }),
    ).toEqual([]);
    expect(projectHaltedSessions(projects, [], {}, {}, { c: failed })).toEqual([]);
  });
});

describe('project attention icon (HS2-BM4Y6J)', () => {
  const halt = { message: 'At capacity', at: '2026-01-01T00:00:00Z' } as never,
    question = { question: 'Which branch?', tool_use_id: 'tool-1', at: '2026-01-01T00:00:00Z' };

  it('names the one waiting session, several sessions, and clears when none waits', () => {
    expect(projectAttentionLabel([])).toBeUndefined();
    expect(projectAttentionLabel([{ id: 't1', title: 'Claude' }])).toBeUndefined();
    expect(projectAttentionLabel([{ id: 't1', title: 'Claude', question }])).toBe('Claude is waiting for your answer');
    expect(projectAttentionLabel([{ id: 't1', halt }])).toBe('t1 halted');
    expect(
      projectAttentionLabel([
        { id: 't1', title: 'Claude', question },
        { id: 't2', title: 'Shell' },
        { id: 't3', title: 'Codex', halt },
      ]),
    ).toBe('2 AI sessions need your attention: Claude, Codex');
    // Answered from the terminal itself: the hook clears the question and the icon goes away.
    expect(projectAttentionLabel([{ id: 't1', title: 'Claude', question: undefined }])).toBeUndefined();
  });

  it('reveals a seen episode for its project until it is dismissed or resolves', () => {
    const inbox = new HaltedSessionInbox(),
      other = { ...episode('other'), projectId: 'q' },
      chat = { ...episode('chat'), kind: 'chat' as const, projectId: 'r' };
    inbox.reconcile([episode('a'), other, chat]);
    expect(inbox.reveal('missing')).toBe(false);
    expect(inbox.reveal('r')).toBe(false);
    for (const key of ['a', 'other', 'chat']) {
      inbox.visible(false, false);
      inbox.presented(key);
      inbox.dismiss(key);
    }
    expect(inbox.visible(false, false)).toBeUndefined();
    expect(inbox.reveal('q')).toBe(true);
    expect(inbox.visible(false, false)?.key).toBe('other');
    // An explicit reveal shows even while notifications are paused, and repeated reads keep it.
    expect(inbox.visible(true, false)?.key).toBe('other');
    expect(inbox.presented('other')).toBe(false);
    inbox.dismiss('other');
    expect(inbox.visible(true, false)).toBeUndefined();
    expect(inbox.visible(false, false)).toBeUndefined();
    // Reveal again, then the session is answered elsewhere: the episode resolves and nothing shows.
    expect(inbox.reveal('q')).toBe(true);
    inbox.reconcile([episode('a'), chat]);
    expect(inbox.visible(false, false)).toBeUndefined();
    expect(inbox.reveal('q')).toBe(false);
    // A later question in the same project is revealable again after the first resolved.
    inbox.reconcile([episode('a'), { ...episode('other-2'), projectId: 'q' }]);
    expect(inbox.visible(false, false)?.key).toBe('other-2');
    inbox.dismiss('other-2');
    expect(inbox.reveal('p')).toBe(true);
    expect(inbox.visible(false, false)?.key).toBe('a');
  });
});

const question = (key: string): HaltedSessionEpisode => ({ ...episode(key), kind: 'question', message: 'Which?' });

describe('minimized questions (HS2-Y1MACR)', () => {
  it('minimizes the showing question, shows a later one, and lists the minimized one', () => {
    const inbox = new HaltedSessionInbox();
    inbox.reconcile([question('q1')]);
    expect(inbox.visible(false, false)?.key).toBe('q1');
    inbox.presented('q1');
    expect(inbox.minimize('q1', 10)).toBe(true);
    expect(inbox.minimize('q1', 11)).toBe(false);
    expect(inbox.visible(false, false)).toBeUndefined();
    expect(inbox.minimized()).toEqual([{ episode: question('q1'), minimizedAt: 10 }]);
    // A new question shows while the minimized one stays listed.
    inbox.reconcile([question('q1'), question('q2')]);
    expect(inbox.visible(false, false)?.key).toBe('q2');
    expect(inbox.minimized().map(({ episode }) => episode.key)).toEqual(['q1']);
    expect(inbox.waiting()).toBe(1);
  });

  it('minimizes only waiting questions, never halt notices or unknown keys', () => {
    const inbox = new HaltedSessionInbox();
    inbox.reconcile([episode('halt'), question('q1')]);
    expect(inbox.minimize('halt')).toBe(false);
    expect(inbox.minimize('missing')).toBe(false);
    expect(inbox.minimized()).toEqual([]);
  });

  it('restores a question first, then the displaced one, then the rest', () => {
    const inbox = new HaltedSessionInbox();
    inbox.reconcile([question('q1'), question('q2'), question('q3')]);
    inbox.visible(false, false);
    inbox.presented('q1');
    inbox.minimize('q1', 1);
    expect(inbox.visible(false, false)?.key).toBe('q2');
    inbox.presented('q2');
    expect(inbox.restore(['q1'])).toBe(true);
    expect(inbox.restore(['q1'])).toBe(false);
    expect(inbox.minimized()).toEqual([]);
    expect(inbox.visible(false, false)?.key).toBe('q1');
    inbox.dismiss('q1');
    // The question showing before the restore was seen; it shows again rather than being lost.
    expect(inbox.visible(false, false)?.key).toBe('q2');
    inbox.dismiss('q2');
    expect(inbox.visible(false, false)?.key).toBe('q3');
  });

  it('shows a restored question while paused, but keeps it behind a permission popup', () => {
    const inbox = new HaltedSessionInbox();
    inbox.reconcile([question('q1')]);
    inbox.visible(false, false);
    inbox.presented('q1');
    inbox.minimize('q1');
    inbox.restore(['q1']);
    expect(inbox.visible(false, true)).toBeUndefined();
    expect(inbox.visible(true, true)).toBeUndefined();
    expect(inbox.visible(true, false)?.key).toBe('q1');
    expect(inbox.visible(true, false)?.key).toBe('q1');
    // Dismissed, it stays answered elsewhere; a new question does not show while paused.
    inbox.dismiss('q1');
    inbox.reconcile([question('q1'), question('q2')]);
    expect(inbox.visible(true, false)).toBeUndefined();
    expect(inbox.visible(false, false)?.key).toBe('q2');
  });

  it('drops answered questions from the list and the restore queue', () => {
    const inbox = new HaltedSessionInbox([], [['q1', 5]]);
    inbox.reconcile([], [], true);
    expect(inbox.minimizedEntries()).toEqual([['q1', 5]]);
    inbox.reconcile([question('q1'), question('q2')]);
    expect(inbox.minimized()).toEqual([{ episode: question('q1'), minimizedAt: 5 }]);
    inbox.minimize('q2', 6);
    inbox.restore(['q2']);
    inbox.reconcile([question('q1')]);
    expect(inbox.visible(false, false)).toBeUndefined();
    inbox.reconcile([]);
    expect(inbox.minimized()).toEqual([]);
  });

  it('keeps a minimized question across a reload whose sessions load after restoration settles', () => {
    // The first settled reconcile can arrive before the terminal's question is read again.
    const inbox = new HaltedSessionInbox(['q1'], [['q1', 5]]);
    inbox.reconcile([], [], true);
    inbox.reconcile([]);
    inbox.reconcile([question('q1')]);
    expect(inbox.minimized()).toEqual([{ episode: question('q1'), minimizedAt: 5 }]);
    expect(inbox.visible(false, false)).toBeUndefined();
  });

  it('bounds the saved minimized entries of questions no longer live, oldest dropped first', () => {
    const inbox = new HaltedSessionInbox(
      [],
      Array.from({ length: HISTORICAL_SEEN_LIMIT + 2 }, (_, index) => [`old-${index}`, index] as const),
    );
    inbox.reconcile([]);
    const kept = inbox.minimizedEntries();
    expect(kept).toHaveLength(HISTORICAL_SEEN_LIMIT);
    expect(kept.map(([key]) => key)).not.toContain('old-0');
    expect(kept.map(([key]) => key)).not.toContain('old-1');
    expect(kept.map(([key]) => key)).toContain(`old-${HISTORICAL_SEEN_LIMIT + 1}`);
  });

  it('persists minimized questions and ignores malformed storage', () => {
    const values = new Map<string, string>();
    const storage = {
      getItem: (key: string) => values.get(key) ?? null,
      setItem: (key: string, value: string) => values.set(key, value),
      removeItem: (key: string) => values.delete(key),
    };
    const inbox = new HaltedSessionInbox();
    inbox.reconcile([question('q1')]);
    inbox.minimize('q1', 7);
    persistHaltedSessionMinimized(inbox, storage);
    expect(values.get(HALTED_SESSION_MINIMIZED_KEY)).toBe('[["q1",7]]');
    expect(loadHaltedSessionMinimized(storage)).toEqual([['q1', 7]]);
    inbox.restore(['q1']);
    persistHaltedSessionMinimized(inbox, storage);
    expect(values.has(HALTED_SESSION_MINIMIZED_KEY)).toBe(false);
    expect(parseHaltedSessionMinimized('not json')).toEqual([]);
    expect(parseHaltedSessionMinimized('{"q1":1}')).toEqual([]);
    expect(parseHaltedSessionMinimized('[["q1","x"],[2,3],["q2",4]]')).toEqual([['q2', 4]]);
    expect(
      loadHaltedSessionMinimized({
        getItem: () => {
          throw new Error('denied');
        },
      }),
    ).toEqual([]);
  });
});

describe('revealing and minimizing together (HS2-Y1MACR, HS2-BM4Y6J)', () => {
  it('a revealed question minimizes, and revealing a minimized one takes it out of the control', () => {
    const inbox = new HaltedSessionInbox();
    inbox.reconcile([question('q1')]);
    inbox.visible(false, false);
    inbox.presented('q1');
    inbox.dismiss('q1');
    expect(inbox.reveal('p')).toBe(true);
    expect(inbox.visible(true, false)?.key).toBe('q1');
    // Minimizing the revealed question hides it, even while paused.
    expect(inbox.minimize('q1', 5)).toBe(true);
    expect(inbox.visible(true, false)).toBeUndefined();
    expect(inbox.visible(false, false)).toBeUndefined();
    expect(inbox.minimizedEntries()).toEqual([['q1', 5]]);
    // The attention icon shows it again and it is no longer listed as minimized.
    expect(inbox.reveal('p')).toBe(true);
    expect(inbox.visible(false, false)?.key).toBe('q1');
    expect(inbox.minimized()).toEqual([]);
  });

  it('restoring shows at once, even paused, and a revealed question waits behind it', () => {
    const inbox = new HaltedSessionInbox();
    inbox.reconcile([question('q1'), { ...question('q2'), projectId: 'q' }]);
    inbox.visible(false, false);
    inbox.presented('q1');
    inbox.minimize('q1', 1);
    inbox.visible(false, false);
    inbox.presented('q2');
    inbox.dismiss('q2');
    expect(inbox.reveal('q')).toBe(true);
    expect(inbox.visible(false, false)?.key).toBe('q2');
    expect(inbox.restore(['q1'])).toBe(true);
    expect(inbox.visible(true, false)?.key).toBe('q1');
    expect(inbox.visible(false, false)?.key).toBe('q1');
    inbox.dismiss('q1');
    expect(inbox.visible(false, false)?.key).toBe('q2');
  });
});

it('HS2-M6VHW4 updates project attention through pending, uncertain and new-question states', () => {
  const question = { question: 'Which?', tool_use_id: 'synthetic', at: 'now' };
  const session = { id: 't', title: 'Codex', question };
  expect(projectAttentionLabel([session])).toBe('Codex is waiting for your answer');
  expect(projectAttentionLabel([{ ...session, question: { ...question, delivery: 'pending' } }])).toBe(
    'Codex is sending your answer',
  );
  expect(projectAttentionLabel([{ ...session, question: { ...question, delivery: 'uncertain' } }])).toBe(
    'Codex: answer delivery unconfirmed',
  );
  expect(projectAttentionLabel([])).toBeUndefined();
  expect(projectAttentionLabel([session])).toBe('Codex is waiting for your answer');
});
