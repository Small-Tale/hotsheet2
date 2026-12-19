import { Button } from '@kerfjs/ui/button';
import { Form } from '@kerfjs/ui/form';
import { List } from '@kerfjs/ui/list';
import { Row } from '@kerfjs/ui/row';
import { Select } from '@kerfjs/ui/select';
import { Spacer } from '@kerfjs/ui/spacer';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';

import {
  boundClaimSources,
  CLAIM_BACKEND_KINDS,
  CLAIM_BACKEND_SETTING_FIELDS,
  claimBackendChoices,
  claimBackendTakesProvisional,
} from '../claim-backends-model';
import type { ClaimBackendList } from '../claim-backends-response-schema';
import type { ClaimBackendDialogState } from '../features/claim-backend-settings';
import { CLAIM_BACKEND_ACTIONS, CLAIM_BACKEND_TARGETS } from '../interaction-attrs/claim-backends';

export interface ClaimBackendDialogProps {
  state?: ClaimBackendDialogState;
  /** The page's list, for the Backend and Source choices. */
  list?: ClaimBackendList;
  /** A bottom sheet on a narrow viewport, a modal otherwise. */
  compact?: boolean;
}

const TITLES = {
  add: 'Add Backend',
  'bind-namespace': 'Bind Namespace',
  'bind-source': 'Bind Source',
  'import-key': 'Import Key',
} as const;

const SUBMIT = {
  add: 'Add Backend',
  'bind-namespace': 'Bind Namespace',
  'bind-source': 'Bind Source',
  'import-key': 'Import Key',
} as const;

/**
 * Settings › Claim backends' dialog (HS2-VXGJTD): Add Backend (Scope, ID, Kind, the kind's non-secret
 * settings, Metadata Key and When Unreachable), Bind Namespace, Bind Source (a backend, or Same
 * Backend As another bound source), and Import Key. It writes only on submit (HS2-RE1PS6); a refusal
 * shows here and keeps the fields. The imported key is never kept in the draft or shown again.
 */
export function ClaimBackendDialog({ state, list, compact = false }: ClaimBackendDialogProps) {
  if (!state) return <></>;
  const { draft, busy = false, session, kind } = state,
    key = (field: string) => ({ 'data-key': `claim-backend-${field}-${String(session)}` }),
    backends = claimBackendChoices(list, draft.scope),
    bound = boundClaimSources(list).filter((source) => source !== draft.source),
    available = list?.sources_available ?? [],
    targetChoices = [
      ...backends.map((id) => ({ value: `backend:${id}`, label: id })),
      ...(kind === 'bind-source'
        ? bound.map((source) => ({ value: `like:${source}`, label: `Same Backend As ${source}` }))
        : []),
    ],
    scopeField = (
      <Select
        {...CLAIM_BACKEND_TARGETS.scope.attrs}
        label="Scope"
        value={draft.scope}
        disabled={busy}
        rootAttributes={key('scope')}
        hint={
          draft.scope === 'project'
            ? 'Kept in the project and shared with everyone who has it.'
            : 'Kept on the server’s machine for every project there.'
        }
        choices={[
          { value: 'project', label: 'This Project' },
          { value: 'machine', label: 'This Machine' },
        ]}
      />
    );
  return (
    <DialogSurface
      label={state.configuration ? `${TITLES[kind]} for ${state.configuration}` : TITLES[kind]}
      size="medium"
      presentation={compact ? 'bottom-sheet' : 'modal'}
      rootAttributes={{
        'data-key': `claim-backend-dialog-${String(session)}`,
        ...CLAIM_BACKEND_TARGETS.dialog.attrs,
        'data-claim-dialog-kind': kind,
        'data-controlled-open': 'true',
      }}
    >
      <Form action={CLAIM_BACKEND_ACTIONS.submitClaimBackendDialog.value} noValidate>
        <List gap="m">
          {kind === 'add' && (
            <>
              {scopeField}
              <TextField
                name="claim-backend-id"
                label="ID"
                value={draft.id}
                required
                maxLength={64}
                placeholder="shared-builds"
                disabled={busy}
                autofocus
                rootAttributes={key('id')}
              />
              <Select
                {...CLAIM_BACKEND_TARGETS.kind.attrs}
                label="Kind"
                value={draft.kind}
                disabled={busy}
                rootAttributes={key('kind')}
                choices={CLAIM_BACKEND_KINDS.map((choice) => ({ value: choice.value, label: choice.label }))}
              />
              {CLAIM_BACKEND_SETTING_FIELDS[draft.kind].map((field) => (
                <TextField
                  name={`claim-backend-setting-${field.key}`}
                  label={field.label}
                  value={draft.settings[field.key] ?? ''}
                  required={field.required ?? false}
                  placeholder={field.placeholder}
                  disabled={busy}
                  rootAttributes={key(`setting-${field.key}-${draft.kind}`)}
                />
              ))}
              {draft.kind === 'upstash-redis' && (
                <Text tone="quiet" size="compact" flush>
                  The REST token is stored on the server’s machine with hotsheet-cli resource backend secret; it is
                  never entered here.
                </Text>
              )}
              <Select
                name="claim-backend-key"
                label="Metadata Key"
                value={draft.credential ? 'keyed' : 'none'}
                disabled={busy}
                rootAttributes={key('key')}
                hint="A key lets claims carry private labels. It stays in the credential store and is never shown."
                choices={[
                  { value: 'none', label: 'None' },
                  { value: 'keyed', label: 'Keep a Key on This Machine' },
                ]}
              />
              {claimBackendTakesProvisional(draft.kind) && (
                <Select
                  name="claim-backend-offline"
                  label="When Unreachable"
                  value={draft.provisional ? 'provisional' : 'fail-closed'}
                  disabled={busy}
                  rootAttributes={key('offline')}
                  choices={[
                    { value: 'fail-closed', label: 'Refuse Claims' },
                    { value: 'provisional', label: 'Take Provisional Claims' },
                  ]}
                />
              )}
            </>
          )}
          {kind === 'bind-namespace' && (
            <>
              {scopeField}
              <TextField
                name="claim-backend-namespace"
                label="Namespace"
                value={draft.namespace}
                required
                maxLength={64}
                placeholder="builds"
                disabled={busy}
                autofocus
                rootAttributes={key('namespace')}
              />
              <Select
                name="claim-backend-target"
                label="Backend"
                value={draft.target || targetChoices[0]?.value || ''}
                disabled={busy || backends.length === 0}
                hint={backends.length === 0 ? 'Add a backend first.' : undefined}
                rootAttributes={key(`target-${draft.scope}`)}
                choices={targetChoices}
              />
            </>
          )}
          {kind === 'bind-source' && (
            <>
              {scopeField}
              <Select
                name="claim-backend-source"
                label="Source"
                value={draft.source || (available[0]?.source ?? '')}
                disabled={busy || available.length === 0}
                hint={
                  available.length === 0
                    ? 'This project has no ticket sources.'
                    : 'A shared store identity covers every clone of the store.'
                }
                rootAttributes={key('source')}
                choices={available.map((choice) => ({
                  value: choice.source,
                  label: choice.shared
                    ? `${choice.provider} store, every clone (${choice.source})`
                    : `${choice.provider} connection ${choice.source}`,
                }))}
              />
              <Select
                name="claim-backend-target"
                label="Backend"
                value={draft.target || targetChoices[0]?.value || ''}
                disabled={busy || targetChoices.length === 0}
                rootAttributes={key(`target-${draft.scope}`)}
                choices={targetChoices}
              />
            </>
          )}
          {kind === 'import-key' && (
            <TextField
              name="claim-backend-key-value"
              label="Exported Key"
              type="password"
              value=""
              required
              disabled={busy}
              autofocus
              hint="From hotsheet-cli resource backend key --export on a machine that has it."
              rootAttributes={key('key-value')}
            />
          )}
          {!!state.error && (
            <Text tone="danger" size="compact" role="alert" flush>
              {state.error}
            </Text>
          )}
          <Row hAlign="right" vAlign="middle" gap="xs" wrap>
            <Button
              type="button"
              emphasis="secondary"
              disabled={busy}
              action={CLAIM_BACKEND_ACTIONS.cancelClaimBackendDialog.value}
            >
              Cancel
            </Button>
            <Spacer flex />
            <Button type="submit" tone="brand" disabled={busy} loading={busy}>
              {SUBMIT[kind]}
            </Button>
          </Row>
        </List>
      </Form>
    </DialogSurface>
  );
}
