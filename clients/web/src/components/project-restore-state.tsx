import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';

export function ProjectRestoreState() {
  return (
    <List fill hAlign="center" vAlign="middle" rootAttributes={{ 'data-project-restore-state': 'true' }}>
      <EmptyState title="Opening Hot Sheet" detail="Restoring projects, tickets, and terminals…" busy />
    </List>
  );
}
