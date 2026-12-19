import { CatalogExample } from '@kerfjs/ui/catalog';
import { Disclosure } from '@kerfjs/ui/disclosure';
import { List } from '@kerfjs/ui/list';
import { Text } from '@kerfjs/ui/text';

import { ACTION_LOG_TOGGLE_ACTION, type ActionLogEntry } from '../action-log';

const KIND_LABEL = { action: 'Action', report: 'Report' } as const;

/**
 * The selected entry's mock actions and reports, newest first (HS2-89692E). Not a live region: each
 * `DemoEvent` already announces its report. The entries render only while the disclosure is open, so a
 * closed log never repeats a report's text beside the report itself (HS2-ADB6HX).
 */
export function ActionLog({ entries, open }: { entries: readonly ActionLogEntry[]; open: boolean }) {
  return (
    <CatalogExample
      label="Action Log"
      note="Actions and reports from this entry, newest first."
      rootAttributes={{ 'data-action-log': '' }}
    >
      <Disclosure title="Entries" detail={String(entries.length)} open={open} toggleAction={ACTION_LOG_TOGGLE_ACTION}>
        {open ? (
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
        ) : (
          ''
        )}
      </Disclosure>
    </CatalogExample>
  );
}
