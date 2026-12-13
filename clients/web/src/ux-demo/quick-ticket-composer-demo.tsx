import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Grid } from '@kerfjs/ui/grid';
import { Select } from '@kerfjs/ui/select';

import { QuickTicketComposer } from '../components/quick-ticket-composer';
import { QuickTicketLauncher } from '../components/quick-ticket-launcher';
import { TicketList } from '../components/ticket-list';
import { DemoEvent } from './components/demo-event';
import type { DemoModule } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import { collectionEvent, collectionTickets } from './ticket-collections-demo';
import {
  composerAttachments,
  composerBacklog,
  composerCategory,
  composerClosing,
  composerDemoMilestones,
  composerDestinationOptionsOpen,
  composerDetails,
  composerExpanded,
  composerLastDestination,
  composerMilestone,
  composerMultipleSources,
  composerPriority,
  composerRecoveryBlocked,
  composerSources,
  composerTitle,
  composerUpNext,
  demoComposerSource,
  resetQuickTicketComposerDemo,
} from './workspace-components-demo';

export function QuickTicketComposerSettings() {
  return (
    <DemoSettingsForm settings="quick-ticket-composer">
      <Select
        name="composer-source-count"
        label="Writable Ticket Sources"
        value={composerMultipleSources.value ? 'several' : 'one'}
        choices={[
          { value: 'one', label: 'One (Plain Text)' },
          { value: 'several', label: 'Several (Source Select)' },
        ]}
      />
      <Select
        name="composer-recovery"
        label="Attachment Recovery"
        value={composerRecoveryBlocked.value ? 'blocked' : 'ready'}
        choices={[
          { value: 'ready', label: 'Ready' },
          { value: 'blocked', label: 'Recovery Failed' },
        ]}
      />
      <Button type="button" action={'reset-settings'}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

export function QuickTicketComposerDemo() {
  return (
    <CatalogExample label="Interactive" viewport={{ width: 'full' }}>
      <Grid columns={1} gap="m">
        <QuickTicketLauncher />
        <QuickTicketComposer
          expanded={composerExpanded.value}
          closing={composerClosing.value}
          title={composerTitle.value}
          details={composerDetails.value}
          category={composerCategory.value}
          upNext={composerUpNext.value}
          priority={composerPriority.value}
          milestone={composerMilestone.value}
          milestoneChoices={composerDemoMilestones}
          backlog={composerBacklog.value}
          lastDestination={composerLastDestination.value}
          destinationOptionsOpen={composerDestinationOptionsOpen.value}
          providerName={demoComposerSource().label}
          defaultSourceName={composerSources[0].label}
          sourceIsDefault={demoComposerSource().value === composerSources[0].value}
          sources={composerMultipleSources.value ? composerSources : composerSources.slice(0, 1)}
          source={demoComposerSource().value}
          attachments={[
            ...composerAttachments.value,
            ...(composerRecoveryBlocked.value ? [{ id: 'unrestored-demo', name: 'unrestored-diagnostic.txt' }] : []),
          ]}
          recoveryBlocked={composerRecoveryBlocked.value}
          attachmentError={composerRecoveryBlocked.value}
          attachmentMessage={
            composerRecoveryBlocked.value
              ? 'Could not restore unrestored-diagnostic.txt. Recover or remove it before creating the ticket.'
              : ''
          }
          attachmentsEnabled={demoComposerSource().attachments}
        />
        <TicketList tickets={collectionTickets.value.slice(0, 3)} label="Recently updated tickets" />
        <DemoEvent>{collectionEvent.value}</DemoEvent>
      </Grid>
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from workspace-components-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'quick-ticket-composer': {
      catalogExamples: true,
      Demo: QuickTicketComposerDemo,
      Settings: QuickTicketComposerSettings,
      reset: resetQuickTicketComposerDemo,
    },
  },
};
