import { Button } from '@kerfjs/ui/button';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';

import { PROJECT_LIFECYCLE_ACTIONS } from '../interaction-attrs/project-lifecycle';

export function AppEmptyState() {
  return (
    <List fill hAlign="center" vAlign="middle">
      <EmptyState
        title="Open a Hot Sheet Project"
        detail="Choose a code checkout to discover its ticket sources and start working."
        action={
          <Button emphasis="primary" action={PROJECT_LIFECYCLE_ACTIONS.addProject.value}>
            Open Project
          </Button>
        }
      />
    </List>
  );
}
