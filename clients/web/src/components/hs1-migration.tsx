import '@awesome.me/webawesome/dist/components/progress-bar/progress-bar.js';

import { Button } from '@kerfjs/ui/button';
import { remify, uiColor } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { ListInsetText } from '@kerfjs/ui/list-inset-text';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Row } from '@kerfjs/ui/row';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';
import { ValueTable, ValueTableRow } from '@kerfjs/ui/value-table';
import { ArchiveRestore } from 'lucide';

import { hostActionsAvailableHere, hostOnlyDisabledReason } from '../host-only-actions';
import { PROJECT_LIFECYCLE_ACTIONS, PROJECT_LIFECYCLE_TARGETS } from '../interaction-attrs/project-lifecycle';
import { SourcePath } from './hs1-source-path';

export interface Hs1MigrationDialogProps {
  projectName: string;
  projectRoot: string;
  sourcePath: string;
  databasePath: string;
  postgresVersion?: string;
  defaultStore: string;
  open: boolean;
  busy: boolean;
  error?: string;
  /** False on a remote client: host-only controls render disabled with an explanation (HS2-TYS5SS). */
  hostActionsAvailable?: boolean;
}

export function Hs1MigrationDialog({
  projectName,
  projectRoot,
  sourcePath,
  databasePath,
  postgresVersion,
  defaultStore,
  open,
  busy,
  error,
  hostActionsAvailable = hostActionsAvailableHere(),
}: Hs1MigrationDialogProps) {
  const migrationReason = hostOnlyDisabledReason('hs1-migration', hostActionsAvailable);
  return (
    // Kerf DialogSurface owns the modal panel, title, Close, and Escape (HS2-9HDSJB); the controlled-open
    // pass opens and closes it from `open`. A close request refuses while the import runs and otherwise
    // dismisses the prompt in the same turn (interactions/project-lifecycle.ts).
    <div data-key="hs1-migration">
      <DialogSurface
        label="Import Hot Sheet 1 project"
        // Web Awesome's default dialog width (31rem), which this dialog had before the move.
        preferredWidth={remify(496)}
        viewportGutter={remify(16)}
        rootAttributes={{
          'data-key': 'hs1-migration',
          ...PROJECT_LIFECYCLE_TARGETS.hs1MigrationDialog.attrs,
          'data-controlled-open': String(open),
        }}
      >
        <form {...PROJECT_LIFECYCLE_ACTIONS.importHs1Project.attrs}>
          <List gap="l">
            <Row gap="m" vAlign="top">
              <LucideIcon icon={ArchiveRestore} name="archive-restore" size="l" color={uiColor('brand-on-quiet')} />
              <List gap="2xs" flex>
                <Text variant="span">
                  <strong>Hot Sheet 1 data found in {projectName}</strong>
                </Text>
                <Text tone="quiet" flush>
                  Import its tickets, notes, attachments, settings, and AI-tool setup into Hot Sheet 2. Your old data
                  stays in place until the new ticket repository is backed up.
                </Text>
              </List>
            </Row>
            <ValueTable label="Detected Hot Sheet 1 source">
              <ValueTableRow label="Project" value={<SourcePath path={projectRoot} />} />
              <ValueTableRow label="Data folder" value={<SourcePath path={sourcePath} />} />
              <ValueTableRow label="Database" value={<SourcePath path={databasePath} />} />
              {postgresVersion ? <ValueTableRow label="PostgreSQL" value={postgresVersion} /> : <></>}
            </ValueTable>
            <List gap="xs">
              <Row gap="xs" vAlign="bottom" wrap>
                <List flex>
                  <TextField
                    name="hs1-ticket-store"
                    label="Ticket Repository Folder"
                    value={defaultStore}
                    required
                    disabled={busy || !hostActionsAvailable}
                  />
                </List>
                <Button
                  emphasis="secondary"
                  type="button"
                  action={PROJECT_LIFECYCLE_ACTIONS.browseHs1TicketStore.value}
                  disabled={busy || !hostActionsAvailable}
                  title={hostOnlyDisabledReason('choose-folder', hostActionsAvailable)}
                >
                  Choose…
                </Button>
              </Row>
              {migrationReason ? (
                <ListInsetText sides="rl">
                  <Text size="compact" tone="quiet" flush>
                    {migrationReason}
                  </Text>
                </ListInsetText>
              ) : (
                <></>
              )}
            </List>
            {busy && (
              <div role="status">
                <List gap="xs">
                  <wa-progress-bar indeterminate label="Importing Hot Sheet 1 project" />
                  <Text size="compact" color={uiColor('brand-on-quiet')} flush>
                    Exporting and importing tickets, copying attachments, and configuring detected AI tools…
                  </Text>
                </List>
              </div>
            )}
            {error ? (
              <Text size="compact" tone="danger" role="alert" flush>
                {error}
              </Text>
            ) : (
              <></>
            )}
            <Row hAlign="right" gap="xs">
              <Button
                emphasis="plain"
                type="button"
                action={PROJECT_LIFECYCLE_ACTIONS.dismissHs1Migration.value}
                disabled={busy}
              >
                Not Now
              </Button>
              <Button emphasis="primary" type="submit" disabled={busy || !hostActionsAvailable} title={migrationReason}>
                {busy ? 'Importing…' : 'Import project'}
              </Button>
            </Row>
          </List>
        </form>
      </DialogSurface>
    </div>
  );
}
