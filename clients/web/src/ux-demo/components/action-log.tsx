import { CatalogExample } from '@kerfjs/ui/catalog';
import { List } from '@kerfjs/ui/list';
import { Text } from '@kerfjs/ui/text';

import type { ActionLogEntry } from '../action-log';

const KIND_LABEL = { action: 'Action', report: 'Report' } as const;

/** The selected entry's mock actions and reports, newest first (HS2-89692E). Not a live region: each
 * `DemoEvent` already announces its report. */
export function ActionLog({ entries }: { entries: readonly ActionLogEntry[] }) {
  return (
    <CatalogExample
      label="Action Log"
      note="Actions and reports from this entry, newest first."
      align="glyph"
      rootAttributes={{ 'data-action-log': '' }}
    >
      <List gap="xs">
        {entries.map((entry) => (
          <Text
            variant="span"
            size="compact"
            data-action-log-entry={entry.kind}
            data-action-log-sequence={String(entry.sequence)}
          >
            {`${KIND_LABEL[entry.kind]}: ${entry.text}`}
          </Text>
        ))}
      </List>
    </CatalogExample>
  );
}
