import { CatalogExample } from '@kerfjs/ui/catalog';

import { TicketJobIndicator } from '../components/ticket-job-indicator';
import { ticketJobIndicator } from '../ticket-jobs';
import type { DemoModule } from './demo-module';
import { jobsDemoResource, resetJobsDemo } from './jobs-demo';

function TicketJobIndicatorDemo() {
  const indicator = ticketJobIndicator(jobsDemoResource.value?.state.value.page?.jobs ?? []);
  return (
    <CatalogExample label="Linked Jobs">{indicator && <TicketJobIndicator indicator={indicator} />}</CatalogExample>
  );
}

/** The catalog entry this file renders; jobs-demo.tsx wires the jobs resource it reads (HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: { 'ticket-job-indicator': { Demo: TicketJobIndicatorDemo, catalogExamples: true, reset: resetJobsDemo } },
};
