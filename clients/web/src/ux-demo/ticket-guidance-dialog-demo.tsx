import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Select } from '@kerfjs/ui/select';
import { delegate } from 'kerfjs';
import { action } from 'kerfjs/actions';
import { createScope } from 'kerfjs/scope';

import { TicketGuidanceDialog } from '../components/ticket-guidance-dialog';
import { DemoEvent } from './components/demo-event';
import { DEMO_ACTIONS } from './demo-actions';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import {
  fixedTicketGuidanceDialog,
  TICKET_GUIDANCE_DEMO_DIALOGS,
  TICKET_GUIDANCE_DEMO_MACHINE,
  ticketGuidanceDemo,
  type TicketGuidanceDemoDialog,
} from './ticket-guidance-settings-demo';

const openDialog = action('demo-open-ticket-guidance-dialog');

export function TicketGuidanceDialogSettings() {
  return (
    <DemoSettingsForm settings="ticket-guidance-dialog">
      <Select
        name="dialog"
        label="Dialog"
        value={ticketGuidanceDemo.dialog.value}
        choices={Object.entries(TICKET_GUIDANCE_DEMO_DIALOGS).map(([value, { label }]) => ({ value, label }))}
      />
      <Button type="button" action={DEMO_ACTIONS.resetSettings.value}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** Each dialog state, opened from a visible trigger; Cancel, Escape and Save close it. */
export function TicketGuidanceDialogDemo() {
  const { label } = TICKET_GUIDANCE_DEMO_DIALOGS[ticketGuidanceDemo.dialog.value];
  return (
    <>
      <CatalogExample label="Edit Guidance">
        <Button action={openDialog.value}>{`Open ${label}…`}</Button>
        <div data-demo-ticket-guidance-fixed="">
          <TicketGuidanceDialog state={fixedTicketGuidanceDialog.value} machine={TICKET_GUIDANCE_DEMO_MACHINE} />
        </div>
      </CatalogExample>
      <DemoEvent>{ticketGuidanceDemo.event.value}</DemoEvent>
    </>
  );
}

/** The fixed dialog's trigger and its settings; the dialog's own controls are wired with the page. */
function wireTicketGuidanceDialogDemo(root: HTMLElement): () => void {
  const scope = createScope();
  scope.add(
    delegate(root, 'click', openDialog.selector, () => {
      fixedTicketGuidanceDialog.value = TICKET_GUIDANCE_DEMO_DIALOGS[ticketGuidanceDemo.dialog.value].state();
    }),
  );
  scope.add(
    delegate(root, 'change', '[data-settings="ticket-guidance-dialog"] [name="dialog"]', (_event, target) => {
      const value = (target as FormControl).value;
      if (Object.hasOwn(TICKET_GUIDANCE_DEMO_DIALOGS, value))
        ticketGuidanceDemo.dialog.value = value as TicketGuidanceDemoDialog;
    }),
  );
  return () => {
    scope.dispose();
  };
}

/** Project Settings › Ticket guidance's Edit Guidance / Add Tag Guidance dialog (HS2-6HNKGA). */
export const demoModule: DemoModule = {
  entries: {
    'ticket-guidance-dialog': {
      catalogExamples: true,
      Demo: TicketGuidanceDialogDemo,
      Settings: TicketGuidanceDialogSettings,
      reset: () => {
        fixedTicketGuidanceDialog.value = undefined;
        ticketGuidanceDemo.dialog.value = 'edit';
      },
    },
  },
  wire: wireTicketGuidanceDialogDemo,
};
