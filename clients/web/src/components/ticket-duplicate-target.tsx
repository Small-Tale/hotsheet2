import { List } from '@kerfjs/ui/list';
import { ListHeader } from '@kerfjs/ui/list-header';

import { DuplicateTicketItem } from './duplicate-ticket-item';

export interface DuplicateTargetSummary {
  id: string;
  projectName: string;
  slug: string;
  title: string;
}

export function TicketDuplicateTarget({ target }: { target: DuplicateTargetSummary }) {
  return (
    <section data-component="ticket-duplicate-target" aria-label="Duplicate Target">
      <List gap="2xs" controlInsets="b">
        <ListHeader label="Duplicate Of" />
        <DuplicateTicketItem
          id={target.id}
          projectName={target.projectName}
          slug={target.slug}
          title={target.title}
          accessibleLabel={`Open duplicate target ${target.slug} from ${target.projectName}`}
        />
      </List>
    </section>
  );
}
