import { Button } from '@kerfjs/ui/button';
import { px } from '@kerfjs/ui/css-values';
import { Disclosure } from '@kerfjs/ui/disclosure';
import { List } from '@kerfjs/ui/list';
import { Row } from '@kerfjs/ui/row';
import { Select } from '@kerfjs/ui/select';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { Text } from '@kerfjs/ui/text';

import {
  VIEWS_AND_SAVED_VIEWS_ACTIONS,
  VIEWS_AND_SAVED_VIEWS_TARGETS,
} from '../interaction-attrs/views-and-saved-views';
import type { ProviderQueueState } from '../provider-queue-observation';

export interface ProviderQueuePreviewProps {
  sources: ReadonlyArray<{ connectionId: string; name: string }>;
  selection: string;
  state: ProviderQueueState;
}

export function ProviderQueuePreview({ sources, selection, state }: ProviderQueuePreviewProps) {
  const unavailable =
    state.kind === 'disabled'
      ? 'This GitHub source is disabled.'
      : state.kind === 'unsupported'
        ? 'This source does not support Up Next.'
        : state.kind === 'unavailable'
          ? 'The GitHub queue could not be read.'
          : undefined;
  return (
    <Disclosure title="GitHub Up Next" rootAttributes={{ 'data-provider-queue-preview': '' }}>
      <List gap="xs">
        <Select
          name="provider-queue-source"
          label="GitHub Source"
          value={selection}
          choices={[
            { value: '', label: 'Choose a Source' },
            ...sources.map(({ connectionId, name }) => ({ value: connectionId, label: name })),
          ]}
          rootAttributes={VIEWS_AND_SAVED_VIEWS_TARGETS.providerQueueSource.attrs}
        />
        {state.kind === 'loading' && (
          <Text role="status" flush>
            Reading Up Next…
          </Text>
        )}
        {unavailable && <StateBanner tone="warning" urgency="status" title={unavailable} />}
        {(state.kind === 'unavailable' || (state.kind === 'ready' && (state.stale || !state.snapshot.watch_ready))) && (
          <Row>
            <Button emphasis="plain" size="compact" action={VIEWS_AND_SAVED_VIEWS_ACTIONS.refreshProviderQueue.value}>
              Refresh
            </Button>
          </Row>
        )}
        {state.kind === 'ready' && (
          <>
            {state.stale && (
              <Text role="status" tone="quiet" flush>
                Updates disconnected. Showing the last read.
              </Text>
            )}
            {!state.stale && !state.snapshot.watch_ready && (
              <Text tone="quiet" flush>
                Live updates are awaiting a verified GitHub delivery.
              </Text>
            )}
            {state.snapshot.truncated && (
              <Text role="status" tone="quiet" flush>
                More issues may match. This preview shows up to 40.
              </Text>
            )}
            {state.snapshot.items.length === 0 ? (
              <Text tone="quiet" flush>
                {state.snapshot.truncated
                  ? 'No open Up Next issues found in this preview.'
                  : 'No open issues are labeled Up Next.'}
              </Text>
            ) : (
              <List gap="xs" scrollable maxHeight={px(160)} landmark="region" ariaLabel="Up Next Issues">
                {state.snapshot.items.map((row) => (
                  <Text id={`provider-queue-issue-${row.qualified_id}`} flush>
                    {row.title}
                  </Text>
                ))}
              </List>
            )}
          </>
        )}
      </List>
    </Disclosure>
  );
}
