import './project-dialog.css';

import { Button } from '@kerfjs/ui/button';
import { remify } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { ListItem } from '@kerfjs/ui/list-item';
import { Row } from '@kerfjs/ui/row';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';

import type { Checkout } from '../api';
import { PROJECT_LIFECYCLE_ACTIONS } from '../interaction-attrs/project-lifecycle';

export function RemoteProjectDialog({
  open,
  checkouts,
  loading = false,
  error = '',
}: {
  open: boolean;
  checkouts: Checkout[];
  loading?: boolean;
  error?: string;
}) {
  return (
    // Kerf bounds the dialog height; the checkout List flexes inside that bound and owns its scrolling
    // (KF-93GZC1), so the app keeps no viewport-size CSS (HS2-W4RNKJ).
    <DialogSurface
      label="Open a project"
      maxHeight={remify(560)}
      viewportGutter={remify(16)}
      bodyLayout="fill"
      rootAttributes={{
        'data-key': 'remote-project-dialog',
        'data-remote-project-dialog': '',
        'data-controlled-open': String(open),
      }}
    >
      <List gap="m" flex className="remote-project-dialog">
        <Text tone="quiet">
          Pick a project that is open on the Hot Sheet server. Browsing the server’s files isn’t available from another
          device.
        </Text>
        {loading ? (
          <Text flush role="status">
            Loading projects…
          </Text>
        ) : error ? (
          <div class="project-dialog__error" role="alert">
            <Text flush tone="danger">
              {error}
            </Text>
          </div>
        ) : checkouts.length === 0 ? (
          <Text flush tone="quiet">
            No projects are open on the server yet. Open one from the device running Hot Sheet first.
          </Text>
        ) : (
          <List
            gap="2xs"
            flex
            scrollable
            controlInsets="tb"
            className="remote-project-dialog__list"
            rootAttributes={{ role: 'navigation', 'aria-label': 'Open Projects' }}
          >
            {checkouts.map((checkout) => (
              <ListItem
                action="open-remote-checkout"
                itemId={checkout.id}
                multiline
                rootAttributes={{ 'data-checkout-root': checkout.root }}
                label={
                  <Text variant="span" wrap="anywhere">
                    {checkout.alias || checkout.root.split('/').filter(Boolean).pop() || checkout.root}
                  </Text>
                }
                description={
                  <Text variant="span" wrap="anywhere" className="remote-project-dialog__path">
                    {checkout.root}
                  </Text>
                }
              />
            ))}
          </List>
        )}
        <footer>
          <Row hAlign="right" vAlign="middle" gap="xs">
            <Button emphasis="plain" type="button" action={PROJECT_LIFECYCLE_ACTIONS.cancelRemoteProject.value}>
              Cancel
            </Button>
          </Row>
        </footer>
      </List>
    </DialogSurface>
  );
}
