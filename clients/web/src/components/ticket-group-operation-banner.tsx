import { ProgressRing } from '@kerfjs/ui/progress-ring';

import { ShellBanner } from './shell-banner';

export interface TicketGroupOperation {
  projectId: string;
  /** The running project's name, for the banner another project's shell shows (HS2-1S8MTK). */
  projectName?: string;
  /** What is running, as a sentence title: "Merging Launch readiness into Design system". */
  title: string;
}

/**
 * A non-blocking banner while a Ticket groups merge or delete runs (HS2-GXKX1Q, Design v6): the page
 * stays usable and the person can leave it. The server rewrites every member in one write per source
 * and reports no progress while it runs, so the ring is indeterminate until a job API reports counts.
 */
export function TicketGroupOperationBanner({
  operation,
  projectId,
}: {
  operation?: TicketGroupOperation;
  /** The project whose shell shows the banner; omitted, the operation is its own (HS2-1S8MTK). */
  projectId?: string;
}) {
  if (!operation) return;
  // HS2-1S8MTK: one group change runs at a time across every project, so another project's shell
  // shows it too and says its own group changes wait.
  const elsewhere = projectId !== undefined && projectId !== operation.projectId;
  const title = elsewhere ? `${operation.title} in ${operation.projectName ?? 'another project'}` : operation.title;
  return (
    <ShellBanner
      component="ticket-group-operation-banner"
      tone="info"
      title={`${title}…`}
      detail={
        elsewhere
          ? 'Group merges and deletes in this project wait until it finishes.'
          : 'You can keep working; the groups list updates when it finishes.'
      }
      icon={<ProgressRing size="small" label={title} />}
    />
  );
}
