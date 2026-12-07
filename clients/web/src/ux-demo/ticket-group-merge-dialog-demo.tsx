import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { delegate } from 'kerfjs';
import { action } from 'kerfjs/actions';

import { TicketGroupMergeDialog } from '../components/ticket-group-merge-dialog';
import { DemoEvent } from './components/demo-event';
import type { DemoModule } from './demo-module';
import { ticketGroupMergeDemoState, ticketGroupSettingsDemo } from './ticket-group-settings-demo';

const openMerge = action('demo-open-group-merge');

/** Merge into…, opened from a visible trigger and dismissed by Cancel, Escape, or Merge groups. */
export function TicketGroupMergeDialogDemo() {
  return (
    <>
      <CatalogExample label="Merge Into…">
        <Button action={openMerge.value}>Merge Group…</Button>
        <TicketGroupMergeDialog state={ticketGroupSettingsDemo.merge.value} />
      </CatalogExample>
      <DemoEvent>{ticketGroupSettingsDemo.event.value}</DemoEvent>
    </>
  );
}

/**
 * The catalog entry this file renders (split from ticket-group-settings-demo.tsx, HS2-3QQK5Q). The
 * settings page's wiring drives the dialog's own controls; this module adds its demo trigger.
 */
export const demoModule: DemoModule = {
  entries: {
    'ticket-group-merge-dialog': {
      catalogExamples: true,
      Demo: TicketGroupMergeDialogDemo,
      reset: () => {
        ticketGroupSettingsDemo.merge.value = undefined;
      },
    },
  },
  wire: (root) =>
    delegate(root, 'click', openMerge.selector, () => {
      ticketGroupSettingsDemo.merge.value = ticketGroupMergeDemoState();
    }),
};
