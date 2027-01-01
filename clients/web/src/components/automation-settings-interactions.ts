import { wireListReorder } from '@kerfjs/ui/wire-list-reorder';
import { delegate, delegateCapture } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { AutomationRuleDropTarget } from '../automation-rules';
import { AUTOMATION_ACTIONS, AUTOMATION_TARGETS } from '../interaction-attrs/automation';

/** What Project Settings › Automation does for each action (HS2-Q60S9A). */
export interface AutomationSettingsBindings {
  newRule(): void;
  /**
   * Turn On / Turn Off from the selection menu (HS2-549969): the selection ids the chosen verb acts on,
   * `built-in:<id>` or `rule:<id>`.
   */
  setEnabled(selectionIds: string[], enabled: boolean): void;
  edit(rule: string): void;
  /** Move the dragged rules beside `target` (HS2-6ZC49J). */
  reorder(sourceIds: string[], target: AutomationRuleDropTarget): void;
  remove(rule: string): void;
  /** Then changed: keep the dialog's typed fields while it swaps the action's fields. */
  changeDraft(form: FormData): void;
  submit(form: FormData): void;
  cancel(): void;
  removeFromDialog(): void;
  retry(): void;
  /** A built-in rule's Customize…: New Automation Rule with its fields (HS2-FK6PBA). */
  customize(rule: string): void;
}

/** The built-in rule an action targets: a menu item's `data-automation-built-in`. */
function builtInOf(target: Element): string | undefined {
  return target.closest<HTMLElement>('[data-automation-built-in]')?.dataset.automationBuiltIn;
}

/** The selection ids Turn On or Turn Off acts on: a menu item's `data-automation-selection` JSON array. */
function selectionOf(target: Element): string[] {
  const raw = target.closest<HTMLElement>('[data-automation-selection]')?.dataset.automationSelection;
  if (!raw) return [];
  try {
    const parsed: unknown = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter((id): id is string => typeof id === 'string') : [];
  } catch {
    return [];
  }
}

/** The rule an action targets: a menu item's `data-automation-rule`. */
function ruleOf(target: Element): string | undefined {
  return target.closest<HTMLElement>('[data-automation-rule]')?.dataset.automationRule;
}

/**
 * Wire Project Settings › Automation (HS2-Q60S9A): New Rule…, the verbs of the rules' selection menu
 * (HS2-549969; `wireSettingsSelection` selects and opens it), drag reorder, and the Edit Automation
 * Rule dialog. Shared by the app and its UX demo; returns a disposer.
 */
export function wireAutomationSettings(root: HTMLElement, bindings: AutomationSettingsBindings): () => void {
  const lifetime = createScope();
  const click = (selector: string, run: (target: Element) => void) => {
    lifetime.add(
      delegate(root, 'click', selector, (_event, target) => {
        run(target);
      }),
    );
  };
  const each = (selector: string, run: (rule: string) => void) => {
    click(selector, (target) => {
      const rule = ruleOf(target);
      if (rule) run(rule);
    });
  };
  click(AUTOMATION_ACTIONS.newAutomationRule.selector, () => {
    bindings.newRule();
  });
  each(AUTOMATION_ACTIONS.editAutomationRule.selector, (rule) => {
    bindings.edit(rule);
  });
  each(AUTOMATION_ACTIONS.deleteAutomationRule.selector, (rule) => {
    bindings.remove(rule);
  });
  click(AUTOMATION_ACTIONS.cancelAutomationRule.selector, () => {
    bindings.cancel();
  });
  click(AUTOMATION_ACTIONS.deleteAutomationRuleFromDialog.selector, () => {
    bindings.removeFromDialog();
  });
  click(AUTOMATION_ACTIONS.retryAutomationRules.selector, () => {
    bindings.retry();
  });
  for (const [verb, enabled] of [
    [AUTOMATION_ACTIONS.turnOnAutomationRules, true],
    [AUTOMATION_ACTIONS.turnOffAutomationRules, false],
  ] as const)
    click(verb.selector, (target) => {
      const ids = selectionOf(target);
      if (ids.length > 0) bindings.setEnabled(ids, enabled);
    });
  click(AUTOMATION_ACTIONS.customizeAutomationRule.selector, (target) => {
    const rule = builtInOf(target);
    if (rule) bindings.customize(rule);
  });
  lifetime.add(
    delegate(root, 'change', AUTOMATION_TARGETS.then.selector, (_event, target) => {
      const form = target.closest('form');
      if (form) bindings.changeDraft(new FormData(form));
    }),
  );
  lifetime.add(
    delegate(root, 'submit', AUTOMATION_ACTIONS.submitAutomationRule.selector, (event, target) => {
      event.preventDefault();
      bindings.submit(new FormData(target as HTMLFormElement));
    }),
  );
  lifetime.add(
    delegate(root, 'kui-request-close', AUTOMATION_TARGETS.dialog.selector, (event, target) => {
      // Only the dialog's own close request counts.
      if (event.target !== target) return;
      bindings.cancel();
    }),
  );
  // Rules reorder by drag and Alt+Shift+Arrow through Kerf's wireListReorder (HS2-6ZC49J), armed on the
  // rule list by its first drag or key, as Milestones does (HS2-V89JFR), so the on-demand settings pane
  // needs no render hook and no other list below `root` is wired.
  let armed: HTMLElement | null = null;
  let disposeReorder: (() => void) | undefined;
  const arm = (_event: Event, row: Element) => {
    const list = row.closest<HTMLElement>('[data-automation-rules]');
    if (!list || list === armed) return;
    disposeReorder?.();
    armed = list;
    disposeReorder = wireListReorder(list, {
      onReorder({ sourceIds, target }) {
        if (list.isConnected) bindings.reorder(sourceIds, target);
      },
    });
  };
  const reorderable = '[data-automation-rules] [data-automation-rule-row][draggable="true"]';
  lifetime.add(delegateCapture(root, 'dragstart', reorderable, arm));
  lifetime.add(delegateCapture(root, 'keydown', reorderable, arm));
  lifetime.add(() => disposeReorder?.());
  return () => {
    lifetime.dispose();
  };
}
