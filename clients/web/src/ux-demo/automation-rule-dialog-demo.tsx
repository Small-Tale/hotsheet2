import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Select } from '@kerfjs/ui/select';
import { delegate } from 'kerfjs';
import { action } from 'kerfjs/actions';
import { createScope } from 'kerfjs/scope';

import { AutomationRuleDialog } from '../components/automation-rule-dialog';
import {
  AUTOMATION_DEMO_COMMANDS,
  AUTOMATION_DEMO_DIALOGS,
  AUTOMATION_DEMO_TOOLS,
  type AutomationDemoDialog,
  automationSettingsDemo,
  fixedAutomationRuleDialog,
} from './automation-settings-demo';
import { DemoEvent } from './components/demo-event';
import { DEMO_ACTIONS } from './demo-actions';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';

const openDialog = action('demo-open-automation-rule-dialog');

export function AutomationRuleDialogSettings() {
  return (
    <DemoSettingsForm settings="automation-rule-dialog">
      <Select
        name="dialog"
        label="Dialog"
        value={automationSettingsDemo.dialog.value}
        choices={Object.entries(AUTOMATION_DEMO_DIALOGS).map(([value, { label }]) => ({ value, label }))}
      />
      <Button type="button" action={DEMO_ACTIONS.resetSettings.value}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** Each dialog state, opened from a visible trigger; Cancel, Escape and Save Changes close it. */
export function AutomationRuleDialogDemo() {
  const { label } = AUTOMATION_DEMO_DIALOGS[automationSettingsDemo.dialog.value];
  return (
    <>
      <CatalogExample label="Edit Automation Rule">
        <Button action={openDialog.value}>{`Open ${label}…`}</Button>
        <div data-demo-automation-fixed="">
          <AutomationRuleDialog
            state={fixedAutomationRuleDialog.value}
            commands={AUTOMATION_DEMO_COMMANDS}
            aiTools={AUTOMATION_DEMO_TOOLS}
          />
        </div>
      </CatalogExample>
      <DemoEvent>{automationSettingsDemo.event.value}</DemoEvent>
    </>
  );
}

/** The fixed dialog's trigger and its settings; the dialog's own controls are wired with the page. */
function wireAutomationRuleDialogDemo(root: HTMLElement): () => void {
  const scope = createScope();
  scope.add(
    delegate(root, 'click', openDialog.selector, () => {
      fixedAutomationRuleDialog.value = AUTOMATION_DEMO_DIALOGS[automationSettingsDemo.dialog.value].state();
    }),
  );
  scope.add(
    delegate(root, 'change', '[data-settings="automation-rule-dialog"] [name="dialog"]', (_event, target) => {
      const value = (target as FormControl).value;
      if (Object.hasOwn(AUTOMATION_DEMO_DIALOGS, value))
        automationSettingsDemo.dialog.value = value as AutomationDemoDialog;
    }),
  );
  return () => {
    scope.dispose();
  };
}

/** Project Settings › Automation's Edit Automation Rule dialog (HS2-Q60S9A; split out by HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: {
    'automation-rule-dialog': {
      catalogExamples: true,
      Demo: AutomationRuleDialogDemo,
      Settings: AutomationRuleDialogSettings,
      reset: () => {
        fixedAutomationRuleDialog.value = undefined;
        automationSettingsDemo.dialog.value = 'instructions';
      },
    },
  },
  wire: wireAutomationRuleDialogDemo,
};
