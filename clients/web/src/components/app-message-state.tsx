import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';

export interface AppMessageStateProps {
  title: string;
  message: string;
}

/** A centered, action-free full-surface message in the empty-state presentation. */
export function AppMessageState({ title, message }: AppMessageStateProps) {
  return (
    <List fill hAlign="center" vAlign="middle">
      <EmptyState title={title} detail={message} />
    </List>
  );
}
