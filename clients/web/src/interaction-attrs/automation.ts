import { attr } from 'kerfjs';
import { action } from 'kerfjs/actions';

/**
 * Project Settings › Automation (HS2-Q60S9A): the heading's New Rule…, each rule's switch and "…"
 * menu, and the Edit Automation Rule dialog. Menu items and switches carry the rule's id as
 * `data-automation-rule`.
 */
export const AUTOMATION_ACTIONS = {
  newAutomationRule: action('new-automation-rule'),
  toggleAutomationRule: action('toggle-automation-rule'),
  editAutomationRule: action('edit-automation-rule'),
  moveAutomationRuleUp: action('move-automation-rule-up'),
  moveAutomationRuleDown: action('move-automation-rule-down'),
  deleteAutomationRule: action('delete-automation-rule'),
  submitAutomationRule: action('submit-automation-rule'),
  cancelAutomationRule: action('cancel-automation-rule'),
  deleteAutomationRuleFromDialog: action('delete-automation-rule-from-dialog'),
  retryAutomationRules: action('retry-automation-rules'),
} as const;

export const AUTOMATION_TARGETS = {
  dialog: attr('data-dialog-component', 'automation-rule-dialog'),
  /** The Then select, whose choice swaps the action's fields. */
  then: attr('name', 'automation-then'),
} as const;
