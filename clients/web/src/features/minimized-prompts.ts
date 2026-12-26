import { MessageCircleQuestion, ShieldQuestion } from 'lucide';

import type { HaltedSessionEpisode } from '../halted-sessions';
import type { MinimizedDialogItem, MinimizedDialogKind } from '../minimized-dialogs';
import type { PermissionItem } from '../permission-notifications';

/** HS2-Y1MACR: minimized AI questions and permission requests in the Minimized control. */
export const MINIMIZED_PROMPT_KIND = 'ai-prompt';
/** The badge a minimized prompt shows: it still needs an answer. */
export const MINIMIZED_PROMPT_BADGE = 'Needs answer';
const QUESTION_PREFIX = 'question:',
  PERMISSION_PREFIX = 'permission:',
  REQUEST_LABEL_LIMIT = 60;

export interface MinimizedPromptSources {
  /** Minimized questions still waiting, read reactively. */
  questions: () => readonly { episode: HaltedSessionEpisode; minimizedAt: number }[];
  restoreQuestions: (keys: readonly string[]) => boolean;
  /** One minimized permission request per identical group, read reactively. */
  permissions: () => readonly PermissionItem[];
  restorePermissions: (keys: readonly string[]) => boolean;
}

/** The first line of a request, shortened for a menu row. */
export function promptRequestLabel(action: string): string {
  const line = action.trim().split('\n', 1)[0]?.trim() ?? '';
  return line.length > REQUEST_LABEL_LIMIT ? `${line.slice(0, REQUEST_LABEL_LIMIT - 1).trimEnd()}…` : line;
}

export function questionItem(episode: HaltedSessionEpisode, minimizedAt: number): MinimizedDialogItem {
  return {
    id: `${QUESTION_PREFIX}${episode.key}`,
    kind: MINIMIZED_PROMPT_KIND,
    label: `Question · ${episode.sessionName}`,
    shortLabel: `question from ${episode.sessionName}`,
    icon: { icon: MessageCircleQuestion, name: 'message-circle-question' },
    draft:
      episode.question?.delivery === 'pending'
        ? 'Sending answer'
        : episode.question?.delivery === 'uncertain'
          ? 'Delivery unconfirmed'
          : MINIMIZED_PROMPT_BADGE,
    minimizedAt,
    keepOnCloseAll: true,
    projectId: episode.projectId,
  };
}

export function permissionItem(item: PermissionItem): MinimizedDialogItem {
  const identity = [item.agent, item.role].filter(Boolean).join(' '),
    request = promptRequestLabel(item.action || item.tool);
  return {
    id: `${PERMISSION_PREFIX}${item.key}`,
    kind: MINIMIZED_PROMPT_KIND,
    label: request ? `Permission · ${identity}: ${request}` : `Permission · ${identity}`,
    shortLabel: `permission request from ${identity}`,
    icon: { icon: ShieldQuestion, name: 'shield-question' },
    draft: MINIMIZED_PROMPT_BADGE,
    minimizedAt: item.minimizedAt ?? 0,
    keepOnCloseAll: true,
    // A machine-scope request names no project; its carrier tab only routes the answer (HS2-VA5MGY).
    ...(item.machineScope ? {} : { projectId: item.projectId }),
  };
}

/**
 * The minimized-dialog kind for AI prompts. Prompts belong to the whole app, as their popups do, so
 * every project tab lists them. Restore shows them again; nothing here answers or closes them, so
 * Close All and closing a project tab leave them to their own inboxes.
 */
export function createMinimizedPromptsKind(sources: MinimizedPromptSources): MinimizedDialogKind {
  return {
    kind: MINIMIZED_PROMPT_KIND,
    scope: 'app',
    items: () => [
      ...sources.questions().map(({ episode, minimizedAt }) => questionItem(episode, minimizedAt)),
      ...sources.permissions().map(permissionItem),
    ],
    restore: (ids) => {
      const keys = (prefix: string) => ids.filter((id) => id.startsWith(prefix)).map((id) => id.slice(prefix.length));
      const questions = keys(QUESTION_PREFIX),
        permissions = keys(PERMISSION_PREFIX);
      const restoredQuestions = questions.length > 0 && sources.restoreQuestions(questions),
        restoredPermissions = permissions.length > 0 && sources.restorePermissions(permissions);
      return Promise.resolve(restoredQuestions || restoredPermissions);
    },
    discard: () => undefined,
    dispose: () => undefined,
  };
}
