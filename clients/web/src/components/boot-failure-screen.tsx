import { Button } from '@kerfjs/ui/button';
import { Disclosure } from '@kerfjs/ui/disclosure';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Text } from '@kerfjs/ui/text';
import { action } from 'kerfjs/actions';
import { CircleAlert } from 'lucide';

/** The failure screen's one action: reload the page (HS2-C10P75). */
export const BOOT_FAILURE_ACTIONS = {
  reload: action('reload-after-boot-failure'),
};

export const BOOT_FAILURE_TITLE = 'Hot Sheet Could Not Start';
export const BOOT_FAILURE_DETAIL = 'Something went wrong while Hot Sheet was starting. Choose Reload to try again.';

export interface BootFailureScreenProps {
  /** The cause, shown behind Technical Details for diagnosis. */
  message: string;
  /** Opens Technical Details initially; the demo uses it to show the open state. */
  detailsOpen?: boolean;
}

/**
 * What `#app` shows when the application fails before its first render (HS2-C10P75): a plain
 * explanation, Reload as the one recovery action, and the raw cause behind Technical Details. It is the
 * ProjectRestoreError composition (HS2-ZKAVZZ) for the whole window instead of one project's workspace.
 */
export function BootFailureScreen({ message, detailsOpen = false }: BootFailureScreenProps) {
  return (
    <List fill hAlign="center" vAlign="middle" rootAttributes={{ 'data-boot-failure': '' }}>
      <EmptyState
        title={BOOT_FAILURE_TITLE}
        detail={BOOT_FAILURE_DETAIL}
        icon={<LucideIcon icon={CircleAlert} name="circle-alert" />}
        action={
          <Button emphasis="primary" action={BOOT_FAILURE_ACTIONS.reload.value}>
            Reload
          </Button>
        }
        secondaryContent={
          <Disclosure
            title="Technical Details"
            size="compact"
            open={detailsOpen}
            rootAttributes={{ 'data-boot-failure-details': '' }}
          >
            <Text size="compact" tone="quiet" font="monospace" wrap="anywhere">
              {message}
            </Text>
          </Disclosure>
        }
      />
    </List>
  );
}
