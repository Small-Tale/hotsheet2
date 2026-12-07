import { uiColor } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { ListHeader } from '@kerfjs/ui/list-header';
import { Text } from '@kerfjs/ui/text';

import type { DuplicateBacklink } from '../api';
import { DuplicateTicketItem } from './duplicate-ticket-item';

export function TicketDuplicateBacklinks({
  backlinks,
  inaccessibleProjects = [],
}: {
  backlinks: readonly DuplicateBacklink[];
  inaccessibleProjects?: readonly string[];
}) {
  if (backlinks.length === 0 && inaccessibleProjects.length === 0) return null;
  return (
    <section data-component="ticket-duplicate-backlinks" aria-label="Duplicate Backlinks">
      <List gap="2xs" controlInsets="b">
        <ListHeader
          label="Duplicates"
          count={backlinks.length}
          countLabel={`${backlinks.length} ${backlinks.length === 1 ? 'duplicate' : 'duplicates'}`}
        />
        {backlinks.map((backlink) => (
          <DuplicateTicketItem
            id={backlink.reference}
            projectName={backlink.project_name}
            slug={backlink.slug}
            title={backlink.title}
            accessibleLabel={`Open duplicate ${backlink.slug} from ${backlink.project_name}`}
          />
        ))}
        {inaccessibleProjects.length > 0 && (
          <Text size="compact" lineHeight="tight" controlMargins="rl" color={uiColor('warning-on-quiet')} role="status">
            {`Could not check ${inaccessibleProjects.join(', ')} for additional duplicates.`}
          </Text>
        )}
      </List>
    </section>
  );
}
