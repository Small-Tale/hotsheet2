import { type ListReorderTarget, wireListReorder } from '@kerfjs/ui/wire-list-reorder';
import { delegate, delegateCapture } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import { AI_BACKUP_CHOICE_NAME, AI_BACKUP_LIST_ID } from './ai-tool-settings';

/** What the Backup AI Providers section asks of the application (HS2-83KTJF, HS2-CKEHAW). */
export interface AiBackupProvidersBindings {
  readonly openAddDialog: () => void;
  readonly choose: (tool: string) => void;
  readonly add: (tool: string) => void;
  readonly closeAddDialog: () => void;
  readonly remove: (tool: string) => void;
  /** Remove several selected backups in one save (HS2-ZXPBRX). */
  readonly removeMany: (tools: readonly string[]) => void;
  readonly place: (sourceIds: readonly string[], target: ListReorderTarget) => void;
}

const dialogSelector = '[data-ai-backup-dialog]';
const listSelector = `[data-list-id="${AI_BACKUP_LIST_ID}"]`;
const toolOf = (target: Element) => target.closest<HTMLElement>('[data-tool]')?.dataset.tool ?? '';

/** The backup tool ids a selection menu Remove entry carries in its `data-tools` JSON list (HS2-ZXPBRX). */
export function backupToolsOf(target: Element): readonly string[] {
  const raw = target.closest<HTMLElement>('[data-tools]')?.dataset.tools;
  if (!raw) return [];
  try {
    const tools: unknown = JSON.parse(raw);
    return Array.isArray(tools)
      ? tools.filter((tool): tool is string => typeof tool === 'string' && tool.length > 0)
      : [];
  } catch {
    return [];
  }
}

/**
 * Project Settings › AI tools › Backup AI Providers. The workspace toolbar's Add Backup Provider… pill
 * (HS2-ZXPBRX) opens the add dialog, whose radios choose one provider and whose Add appends it; Cancel or
 * the dialog's own close request (Escape, the close button) clears the state in the same turn, as the
 * controlled-open pass requires (HS2-KMDJRH). Rows select through the shared `wireSettingsSelection`,
 * whose selection menu's Remove drops one backup or several (HS2-ZXPBRX). Rows reorder by
 * drag and Alt+Shift+Arrow through Kerf's wireListReorder, armed on the first drag or key so the
 * on-demand settings pane needs no render hook (as Milestone settings does).
 */
export function wireAiBackupProviders(root: HTMLElement, bindings: AiBackupProvidersBindings): () => void {
  const lifetime = createScope();
  // The dialog returns focus to the pill that opened it. WebKit does not focus a clicked button, so the
  // native dialog has nothing to restore; when the pill is gone or disabled (nothing left to add), the
  // first row takes focus instead.
  let returnFocus: HTMLElement | undefined;
  let restorePending = false;
  const restoreFocus = () => {
    restorePending = true;
  };
  // The native dialog restores focus when its exit motion ends and it closes, so focus moves after the
  // dialog's own `close` (which does not bubble: listen in the capture phase).
  lifetime.add(
    delegateCapture(root, 'close', dialogSelector, () => {
      if (!restorePending) return;
      restorePending = false;
      const trigger = returnFocus;
      returnFocus = undefined;
      const target =
        trigger?.isConnected && !(trigger as HTMLButtonElement).disabled
          ? trigger
          : root.querySelector<HTMLElement>(`${listSelector} [data-ai-backup]`);
      target?.focus();
    }),
  );
  lifetime.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.openAiBackupDialog.selector, (_event, target) => {
      returnFocus = target as HTMLElement;
      bindings.openAddDialog();
    }),
  );
  lifetime.add(
    delegate(root, 'change', `input[name="${AI_BACKUP_CHOICE_NAME}"]`, (_event, target) => {
      const tool = (target as HTMLInputElement).value;
      if (tool) bindings.choose(tool);
    }),
  );
  lifetime.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.addAiBackup.selector, (_event, target) => {
      const tool = toolOf(target);
      if (!tool) return;
      bindings.add(tool);
      restoreFocus();
    }),
  );
  lifetime.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.closeAiBackupDialog.selector, () => {
      bindings.closeAddDialog();
      restoreFocus();
    }),
  );
  lifetime.add(
    delegate(root, 'kui-request-close', dialogSelector, () => {
      bindings.closeAddDialog();
      restoreFocus();
    }),
  );
  lifetime.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.removeAiBackup.selector, (_event, target) => {
      const tools = backupToolsOf(target),
        [only] = tools;
      if (tools.length > 1) bindings.removeMany(tools);
      else if (only) bindings.remove(only);
    }),
  );
  let armed: HTMLElement | null = null;
  let disposeReorder: (() => void) | undefined;
  const arm = (_event: Event, row: Element) => {
    const list = row.closest<HTMLElement>(listSelector);
    if (!list || list === armed) return;
    disposeReorder?.();
    armed = list;
    disposeReorder = wireListReorder(list, {
      onReorder({ listId, sourceIds, target }) {
        if (listId === AI_BACKUP_LIST_ID) bindings.place(sourceIds, target);
      },
    });
  };
  const reorderable = `${listSelector} [draggable="true"]`;
  lifetime.add(delegateCapture(root, 'dragstart', reorderable, arm));
  lifetime.add(delegateCapture(root, 'keydown', reorderable, arm));
  lifetime.add(() => disposeReorder?.());
  return () => {
    lifetime.dispose();
  };
}
