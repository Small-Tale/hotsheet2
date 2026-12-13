import { Button } from '@kerfjs/ui/button';
import { Checkbox } from '@kerfjs/ui/checkbox';
import { List } from '@kerfjs/ui/list';
import { ListInsetControl } from '@kerfjs/ui/list-inset-control';
import { ListInsetText } from '@kerfjs/ui/list-inset-text';
import { Row } from '@kerfjs/ui/row';
import { Select } from '@kerfjs/ui/select';
import { Spacer } from '@kerfjs/ui/spacer';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';

import type { AttachmentRepairDialogState } from '../features/attachment-repair';
import {
  ATTACHMENT_REPAIR_ACTIONS,
  ATTACHMENT_REPAIR_DIALOG,
  ATTACHMENT_REPAIR_SOURCE,
} from '../interaction-attrs/attachment-repair';
import { formatBytes } from './repository-size';

const FORM_ID = 'attachment-repair-form';

/** Review and explicitly approve an unpublished ticket-store repair (HS2-VYPTN0). */
export function AttachmentRepairDialog({ state }: { state?: AttachmentRepairDialogState }) {
  if (!state) return null;
  const frozen = state.busy === 'apply' || state.busy === 'recover';
  const title = state.source.recover ? 'Recover Attachment Repair' : 'Review Attachment Repair';
  return (
    <DialogSurface
      label={title}
      size="medium"
      bodyInset="none"
      rootAttributes={{
        ...ATTACHMENT_REPAIR_DIALOG.attrs,
        'data-key': 'attachment-repair-dialog',
        'data-controlled-open': 'true',
      }}
      footer={
        <Row vAlign="middle" gap="xs" flex wrap>
          <Button type="button" emphasis="secondary" action={ATTACHMENT_REPAIR_ACTIONS.close.value} disabled={frozen}>
            {state.success ? 'Done' : 'Cancel'}
          </Button>
          <Spacer flex />
          {!state.success && (
            <Button
              type="submit"
              form={FORM_ID}
              tone={state.plan ? 'danger' : 'brand'}
              loading={Boolean(state.busy)}
              disabled={Boolean(state.busy)}
            >
              {state.source.recover ? 'Recover' : state.plan ? 'Back Up and Apply Repair' : 'Preview Repair'}
            </Button>
          )}
        </Row>
      }
    >
      <form id={FORM_ID} {...ATTACHMENT_REPAIR_ACTIONS.submit.attrs}>
        <List gap="xs">
          {state.sources.length > 1 && !state.plan && !state.success ? (
            <ListInsetControl>
              <Select
                name="source"
                label="Ticket Store"
                value={state.source.id}
                disabled={Boolean(state.busy)}
                choices={state.sources.map(({ id, label }) => ({ value: id, label }))}
                rootAttributes={ATTACHMENT_REPAIR_SOURCE.attrs}
              />
            </ListInsetControl>
          ) : (
            <ListInsetText>
              <Text flush>{state.source.label}</Text>
            </ListInsetText>
          )}
          {state.success ? (
            <StateBanner
              tone="success"
              title={state.success === 'applied' ? 'Local Repair Applied' : 'Local Checkout Recovered'}
              detail="Keep the mirror backup until normal sync confirms publication."
              copyLayout="stacked"
            />
          ) : state.source.recover ? (
            <ListInsetText>
              <Text flush>
                Check the local checkout and finish or unwind the interrupted repair. Keep its mirror backup.
              </Text>
            </ListInsetText>
          ) : state.plan ? (
            <>
              <ListInsetText>
                <Text flush wrap="anywhere">
                  Mirror backup: <code>{state.backup}</code>
                </Text>
                <Text flush>
                  Only unpublished commits will change. Hot Sheet will upload the verified attachment payloads to Git
                  LFS.
                </Text>
              </ListInsetText>
              <ListInsetText>
                <Text flush wrap="anywhere">
                  Branch <code>{state.plan.inventory.branch}</code>
                </Text>
                <Text flush size="compact" tone="quiet" wrap="anywhere">
                  Publication <code>{state.plan.inventory.publication_remote}</code>{' '}
                  <code>{state.plan.inventory.publication_ref}</code> · {state.plan.inventory.publication_destination}
                </Text>
                <Text flush size="compact" tone="quiet" wrap="anywhere">
                  Published commit <code>{state.plan.inventory.upstream_head}</code>
                </Text>
                <Text flush size="compact" tone="quiet" wrap="anywhere">
                  Current local commit <code>{state.plan.inventory.local_head}</code>
                </Text>
                <Text flush size="compact" tone="quiet" wrap="anywhere">
                  Reviewed local commit <code>{state.plan.candidate_head}</code>
                </Text>
              </ListInsetText>
              {state.plan.converted.map((blob) => (
                <ListInsetText rootAttributes={{ 'data-key': `${blob.path}:${blob.object_id}` }}>
                  <Text flush wrap="anywhere">
                    {blob.path} · {formatBytes(blob.size)}
                  </Text>
                  <Text flush size="compact" tone="quiet" wrap="anywhere">
                    SHA-256 <code>{blob.sha256}</code>
                  </Text>
                </ListInsetText>
              ))}
              <ListInsetControl>
                <Checkbox
                  name="lfs-ready"
                  label="The remote and collaborators can use Git LFS"
                  hint="If they cannot use LFS, retain the original attachments and arrange smaller replacements or an LFS-capable remote."
                  required
                  disabled={Boolean(state.busy)}
                />
              </ListInsetControl>
            </>
          ) : (
            <ListInsetControl>
              <TextField
                name="backup"
                label="New Mirror Backup Path"
                value={state.backup}
                required
                disabled={Boolean(state.busy)}
                hint="Choose an absolute path on this host outside the ticket store."
              />
            </ListInsetControl>
          )}
          {state.error ? (
            <StateBanner
              tone="warning"
              title="Attachment Repair Needs Attention"
              detail={state.error}
              copyLayout="stacked"
            />
          ) : undefined}
        </List>
      </form>
    </DialogSurface>
  );
}
