import { delegate } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { AUTOMATION_ACTIONS, AUTOMATION_TARGETS } from '../interaction-attrs/automation';

/** What Project Settings › Automation does for each action (HS2-Q60S9A). */
export interface AutomationSettingsBindings {
  newRule(): void;
  toggle(rule: string, enabled: boolean): void;
  edit(rule: string): void;
  move(rule: string, delta: -1 | 1): void;
  remove(rule: string): void;
  /** Then changed: keep the dialog's typed fields while it swaps the action's fields. */
  changeDraft(form: FormData): void;
  submit(form: FormData): void;
  cancel(): void;
  removeFromDialog(): void;
  retry(): void;
}

/** The rule an action targets: a menu item's or switch's `data-automation-rule`. */
function ruleOf(target: Element): string | undefined {
  return target.closest<HTMLElement>('[data-automation-rule]')?.dataset.automationRule;
}

/**
 * Wire Project Settings › Automation (HS2-Q60S9A): New Rule…, each rule's switch and "…" menu, and
 * the Edit Automation Rule dialog. Shared by the app and its UX demo; returns a disposer.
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
  each(AUTOMATION_ACTIONS.moveAutomationRuleUp.selector, (rule) => {
    bindings.move(rule, -1);
  });
  each(AUTOMATION_ACTIONS.moveAutomationRuleDown.selector, (rule) => {
    bindings.move(rule, 1);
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
  lifetime.add(
    delegate(root, 'change', AUTOMATION_ACTIONS.toggleAutomationRule.selector, (_event, target) => {
      const rule = ruleOf(target);
      if (rule) bindings.toggle(rule, (target as HTMLInputElement).checked);
    }),
  );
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
  return () => {
    lifetime.dispose();
  };
}
