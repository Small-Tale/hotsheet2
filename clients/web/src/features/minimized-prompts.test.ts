import { describe, expect, it } from 'vitest';

import type { HaltedSessionEpisode } from '../halted-sessions';
import type { PermissionItem } from '../permission-notifications';
import {
  createMinimizedPromptsKind,
  MINIMIZED_PROMPT_BADGE,
  MINIMIZED_PROMPT_KIND,
  permissionItem,
  promptRequestLabel,
  questionItem,
} from './minimized-prompts';

const question: HaltedSessionEpisode = {
  key: '["question","p","t",1]',
  kind: 'question',
  projectId: 'p',
  projectName: 'Project',
  sessionId: 't',
  sessionName: 'Claude main worker',
  message: 'Which?',
};
const permission: PermissionItem = {
  id: 7,
  key: 'p:7',
  connection: 'c',
  tool: 'Bash',
  action: 'npm test\n--watch',
  projectId: 'p',
  projectName: 'Project',
  agent: 'Codex',
  role: 'worker',
  receivedAt: 1,
  ignored: true,
  minimizedAt: 9,
};

describe('minimized AI prompts (HS2-Y1MACR)', () => {
  it('labels questions and permission requests as still needing an answer', () => {
    expect(questionItem(question, 4)).toMatchObject({
      id: `question:${question.key}`,
      kind: MINIMIZED_PROMPT_KIND,
      label: 'Question · Claude main worker',
      shortLabel: 'question from Claude main worker',
      icon: { name: 'message-circle-question' },
      draft: MINIMIZED_PROMPT_BADGE,
      minimizedAt: 4,
      keepOnCloseAll: true,
    });
    expect(permissionItem(permission)).toMatchObject({
      id: 'permission:p:7',
      label: 'Permission · Codex worker: npm test',
      shortLabel: 'permission request from Codex worker',
      icon: { name: 'shield-question' },
      draft: MINIMIZED_PROMPT_BADGE,
      minimizedAt: 9,
      keepOnCloseAll: true,
    });
    expect(permissionItem({ ...permission, action: '', role: '' }).label).toBe('Permission · Codex: Bash');
    expect(permissionItem({ ...permission, action: '', tool: '' }).label).toBe('Permission · Codex worker');
  });

  it('shortens a long request to one line', () => {
    expect(promptRequestLabel('  run it  ')).toBe('run it');
    const long = promptRequestLabel('x'.repeat(80));
    expect(long).toHaveLength(60);
    expect(long.endsWith('…')).toBe(true);
  });

  it('lists every tab the same prompts and routes Restore by id', async () => {
    const restored: string[] = [];
    const kind = createMinimizedPromptsKind({
      questions: () => [{ episode: question, minimizedAt: 4 }],
      restoreQuestions: (keys) => {
        restored.push(...keys.map((key) => `q ${key}`));
        return true;
      },
      permissions: () => [permission],
      restorePermissions: (keys) => {
        restored.push(...keys.map((key) => `p ${key}`));
        return false;
      },
    });
    expect(kind.items('a').map((item) => item.id)).toEqual([`question:${question.key}`, 'permission:p:7']);
    expect(kind.items('b')).toEqual(kind.items('a'));
    expect(await kind.restore(['permission:p:7'])).toBe(false);
    expect(await kind.restore([`question:${question.key}`, 'permission:p:7', 'other'])).toBe(true);
    expect(await kind.restore([])).toBe(false);
    expect(restored).toEqual(['p p:7', `q ${question.key}`, 'p p:7']);
    // Close All and tab closing leave prompts to their inboxes.
    kind.discard(['permission:p:7']);
    kind.dispose(['p']);
    expect(kind.items('a')).toHaveLength(2);
  });
});

it('HS2-M6VHW4 preserves delivery state when a question is minimized', () => {
  for (const [delivery, label] of [
    ['pending', 'Sending answer'],
    ['uncertain', 'Delivery unconfirmed'],
  ] as const) {
    expect(
      questionItem({ ...question, question: { question: 'Which?', tool_use_id: 'item', at: 'now', delivery } }, 4)
        .draft,
    ).toBe(label);
  }
  expect(questionItem(question, 4).draft).toBe('Needs answer');
});
