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
  readonly place: (sourceIds: readonly string[], target: ListReorderTarget) => void;
}

const dialogSelector = '[data-ai-backup-dialog]';
const listSelector = `[data-list-id="${AI_BACKUP_LIST_ID}"]`;
const toolOf = (target: Element) => target.closest<HTMLElement>('[data-tool]')?.dataset.tool ?? '';

/**
 * Project Settings › AI tools › Backup AI Providers. The header "+" opens Add Backup Provider, whose
 * radios choose one provider and whose Add appends it; Cancel or the dialog's own close request (Escape,
 * the close button) clears the state in the same turn, as the controlled-open pass requires
 * (HS2-KMDJRH). A row's activation opens its "…" menu, whose Remove drops the backup. Rows reorder by
 * drag and Alt+Shift+Arrow through Kerf's wireListReorder, armed on the first drag or key so the
 * on-demand settings pane needs no render hook (as Milestone settings does).
 */
export function wireAiBackupProviders(root: HTMLElement, bindings: AiBackupProvidersBindings): () => void {
  const lifetime = createScope();
  // The dialog returns focus to the "+" that opened it. WebKit does not focus a clicked button, so the
  // native dialog has nothing to restore; when the "+" is gone (nothing left to add), the first row's
  // own button takes focus instead.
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
      const target = trigger?.isConnected
        ? trigger
        : root.querySelector<HTMLElement>(
            `${listSelector} [data-action="${COMMANDS_AND_AI_ACTIONS.openAiBackupMenu.value}"]`,
          );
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
      const tool = toolOf(target);
      if (tool) bindings.remove(tool);
    }),
  );
  lifetime.add(
    delegate(root, 'click', COMMANDS_AND_AI_ACTIONS.openAiBackupMenu.selector, (_event, target) => {
      // The row's own activation opens its trailing "…" menu, the row's only commands.
      target
        .closest('[data-ai-backup]')
        ?.querySelector<HTMLElement>('[data-component="popup-menu"] > button, [aria-haspopup="menu"]')
        ?.click();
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
