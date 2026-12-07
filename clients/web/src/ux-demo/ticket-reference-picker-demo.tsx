import { CatalogExample } from '@kerfjs/ui/catalog';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { GitBranch } from 'lucide';

import { TicketReferencePicker } from '../components/ticket-reference-picker';
import type { DemoModule } from './demo-module';
import { followUpCandidates } from './ticket-link-fixtures';

/** The shared existing-ticket picker in its results, empty, and selected states (HS2-MCGCPQ). */
export function TicketReferencePickerDemo() {
  const props = {
    fieldName: 'demo-ticket-reference-search',
    selectAction: 'demo-select-ticket-reference',
    clearAction: 'demo-clear-ticket-reference',
    candidateIcon: <LucideIcon icon={GitBranch} name="git-branch" />,
  };
  return (
    <>
      <CatalogExample label="Results">
        <TicketReferencePicker {...props} query="stability" candidates={followUpCandidates} />
      </CatalogExample>
      <CatalogExample label="No Matches">
        <TicketReferencePicker {...props} query="nothing" candidates={[]} />
      </CatalogExample>
      <CatalogExample label="Selected">
        <TicketReferencePicker {...props} query="" candidates={[]} selected={followUpCandidates[1]} />
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from app-dialogs-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'ticket-reference-picker': { catalogExamples: true, Demo: TicketReferencePickerDemo },
  },
};
