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
  deleteAutomationRule: action('delete-automation-rule'),
  submitAutomationRule: action('submit-automation-rule'),
  cancelAutomationRule: action('cancel-automation-rule'),
  deleteAutomationRuleFromDialog: action('delete-automation-rule-from-dialog'),
  retryAutomationRules: action('retry-automation-rules'),
  /** A built-in rule's switch (HS2-FK6PBA); it carries the rule's id as `data-automation-built-in`. */
  toggleBuiltInAutomationRule: action('toggle-built-in-automation-rule'),
  /** A built-in rule's Customize…: New Automation Rule with the built-in's fields (HS2-FK6PBA). */
  customizeAutomationRule: action('customize-automation-rule'),
} as const;

export const AUTOMATION_TARGETS = {
  dialog: attr('data-dialog-component', 'automation-rule-dialog'),
  /** The Then select, whose choice swaps the action's fields. */
  then: attr('name', 'automation-then'),
} as const;
