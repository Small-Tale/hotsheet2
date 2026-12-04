import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { ScissorsLineDashed } from 'lucide';

import { PROJECT_LIFECYCLE_ACTIONS } from '../interaction-attrs/project-lifecycle';
import { ShellBanner } from './shell-banner';

/**
 * The user's own Codex `project_doc_max_bytes` is below the instruction bytes a Codex session in this
 * project loads, so Codex silently drops their end (HS2-TJQFNS). Setup keeps the user's value and
 * reports it; this shell banner says what to change (HS2-XQPB6Q). It shares the inset treatment of
 * every other application banner (HS2-YCB15Z).
 */
export function CodexInstructionBudgetBanner({ notice }: { notice: { path: string; value: number; needed: number } }) {
  const bytes = (count: number) => count.toLocaleString();
  return (
    <ShellBanner
      component="codex-instruction-budget-banner"
      title="Codex Cuts Off Project Instructions"
      detail={`Codex reads at most ${bytes(notice.value)} bytes of project instructions, set by project_doc_max_bytes in ${notice.path}, but this project's instructions need ${bytes(notice.needed)} bytes. Raise that value, or remove it so Hot Sheet manages it.`}
      tone="warning"
      actionPlacement="below"
      icon={<LucideIcon icon={ScissorsLineDashed} name="scissors-line-dashed" />}
      action={
        <button type="button" {...PROJECT_LIFECYCLE_ACTIONS.dismissCodexInstructionBudgetNotice.attrs}>
          Dismiss
        </button>
      }
    />
  );
}
