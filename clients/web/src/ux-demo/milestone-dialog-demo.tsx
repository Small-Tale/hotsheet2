import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';

import { MilestoneDialog } from '../components/milestone-dialog';
import { MILESTONE_ACTIONS } from '../interaction-attrs/milestones';
import { DemoEvent } from './components/demo-event';
import type { DemoModule } from './demo-module';
import { milestonesDemo } from './milestones-demo';

const { event, listing, workspace } = milestonesDemo;

function MilestoneDialogDemo() {
  return (
    <CatalogExample label="Milestone Editor" viewport={{ width: 'full' }}>
      <Button action={MILESTONE_ACTIONS.create.value}>New Milestone…</Button>
      <MilestoneDialog state={workspace.dialog.value} milestones={listing.value.milestones} />
      <DemoEvent>{event.value}</DemoEvent>
    </CatalogExample>
  );
}

/** The catalog entry this file renders; milestones-demo.tsx wires the editor it opens (HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: { 'milestone-dialog': { catalogExamples: true, Demo: MilestoneDialogDemo, reset: milestonesDemo.reset } },
};
