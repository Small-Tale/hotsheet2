import { attr } from 'kerfjs';
import { action } from 'kerfjs/actions';

/**
 * Project Settings › Automation (HS2-Q60S9A): the toolbar's New Rule…, each rule's selection menu
 * (HS2-549969), and the Edit Automation Rule dialog. Edit… and Delete… carry the rule's id as
 * `data-automation-rule`; Turn On and Turn Off carry the selection ids they act on as a JSON array in
 * `data-automation-selection`.
 */
export const AUTOMATION_ACTIONS = {
  newAutomationRule: action('new-automation-rule'),
  /** Turn On / Turn Off the selected rules (HS2-549969), built-in or the project's own. */
  turnOnAutomationRules: action('turn-on-automation-rules'),
  turnOffAutomationRules: action('turn-off-automation-rules'),
  editAutomationRule: action('edit-automation-rule'),
  deleteAutomationRule: action('delete-automation-rule'),
  submitAutomationRule: action('submit-automation-rule'),
  cancelAutomationRule: action('cancel-automation-rule'),
  deleteAutomationRuleFromDialog: action('delete-automation-rule-from-dialog'),
  retryAutomationRules: action('retry-automation-rules'),
  /** A built-in rule's Customize…: New Automation Rule with the built-in's fields (HS2-FK6PBA); it carries `data-automation-built-in`. */
  customizeAutomationRule: action('customize-automation-rule'),
} as const;

export const AUTOMATION_TARGETS = {
  dialog: attr('data-dialog-component', 'automation-rule-dialog'),
  /** The Then select, whose choice swaps the action's fields. */
  then: attr('name', 'automation-then'),
} as const;
