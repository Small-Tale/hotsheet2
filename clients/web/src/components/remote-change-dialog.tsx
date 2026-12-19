import { Button } from '@kerfjs/ui/button';
import { Form } from '@kerfjs/ui/form';
import { List } from '@kerfjs/ui/list';
import { Row } from '@kerfjs/ui/row';
import { Select } from '@kerfjs/ui/select';
import { Spacer } from '@kerfjs/ui/spacer';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';

import type { RemoteChangeDialogState } from '../features/remote-change-settings';
import { REMOTE_CHANGE_CREDENTIAL_FIELD } from '../features/remote-change-settings';
import { REMOTE_CHANGE_ACTIONS, REMOTE_CHANGE_TARGETS } from '../interaction-attrs/remote-change';
import { DEFAULT_REMOTE_CHANGE_REF, remoteChangeSentence, remoteChangeSourceLabel } from '../remote-change-model';
import type { RemoteChangeList } from '../remote-change-response-schema';

export interface RemoteChangeDialogProps {
  state?: RemoteChangeDialogState;
  /** The page's list, for the Service, Source and Connection choices. */
  list?: RemoteChangeList;
  /** A bottom sheet on a narrow viewport, a modal otherwise. */
  compact?: boolean;
}

/**
 * Settings › Remote changes' dialog (HS2-9DHKTF): Add Connection (ID, Service, the service's plain
 * settings, and an optional Credential), Store or Replace Credential, and Bind Source (Source,
 * Connection, Channel, Repository, Repository ID, Refs). It writes only on submit (HS2-RE1PS6); a
 * refusal shows here and keeps the fields. The credential field is a password field that is never
 * prefilled, kept in the draft, or shown again.
 */
export function RemoteChangeDialog({ state, list, compact = false }: RemoteChangeDialogProps) {
  if (!state) return <></>;
  const { draft, busy = false, session, kind } = state,
    key = (field: string) => ({ 'data-key': `remote-change-${field}-${String(session)}` }),
    plugin = list?.plugins.find((entry) => entry.id === draft.plugin),
    sources = list?.sources_available ?? [],
    connections = list?.connections ?? [],
    title =
      kind === 'add'
        ? 'Add Connection'
        : kind === 'bind'
          ? 'Bind Source'
          : `${state.replacing ? 'Replace' : 'Store'} Credential for ${state.connection ?? ''}`,
    submit = kind === 'add' ? 'Add Connection' : kind === 'bind' ? 'Bind Source' : 'Store Credential',
    credentialHint =
      plugin?.credential_help ??
      list?.plugins.find((entry) => entry.id === connections.find((c) => c.id === state.connection)?.plugin)
        ?.credential_help;
  return (
    <DialogSurface
      label={title}
      size="medium"
      presentation={compact ? 'bottom-sheet' : 'modal'}
      rootAttributes={{
        'data-key': `remote-change-dialog-${String(session)}`,
        ...REMOTE_CHANGE_TARGETS.dialog.attrs,
        'data-remote-change-dialog-kind': kind,
        'data-controlled-open': 'true',
      }}
    >
      <Form action={REMOTE_CHANGE_ACTIONS.submitRemoteChangeDialog.value} noValidate>
        <List gap="m">
          {kind === 'add' && (
            <>
              <TextField
                name="remote-change-id"
                label="ID"
                value={draft.id}
                required
                maxLength={48}
                placeholder="github-pushes"
                disabled={busy}
                autofocus
                hint="Shared by every project on this machine."
                rootAttributes={key('id')}
              />
              <Select
                {...REMOTE_CHANGE_TARGETS.plugin.attrs}
                label="Service"
                value={draft.plugin}
                disabled={busy || (list?.plugins.length ?? 0) < 2}
                rootAttributes={key('plugin')}
                choices={(list?.plugins ?? []).map((entry) => ({ value: entry.id, label: entry.display_name }))}
              />
              {(plugin?.settings ?? []).map((setting) => (
                <TextField
                  name={`remote-change-setting-${setting.key}`}
                  label={setting.label}
                  value={draft.settings[setting.key] ?? ''}
                  required={setting.required}
                  hint={setting.help}
                  disabled={busy}
                  rootAttributes={key(`setting-${setting.key}-${draft.plugin}`)}
                />
              ))}
              {plugin?.credential && (
                <TextField
                  name={REMOTE_CHANGE_CREDENTIAL_FIELD}
                  label="Credential"
                  type="password"
                  value=""
                  autocomplete="off"
                  disabled={busy}
                  hint={`${remoteChangeSentence(plugin.credential_help)}. Kept in this machine’s credential store and never shown again; you can add it later.`}
                  rootAttributes={key('credential')}
                />
              )}
            </>
          )}
          {kind === 'credential' && (
            <TextField
              name={REMOTE_CHANGE_CREDENTIAL_FIELD}
              label="Credential"
              type="password"
              value=""
              required
              autocomplete="off"
              disabled={busy}
              autofocus
              hint={`${credentialHint ? `${remoteChangeSentence(credentialHint)}. ` : ''}Kept in this machine’s credential store and never shown again.`}
              rootAttributes={key('credential')}
            />
          )}
          {kind === 'bind' && (
            <>
              <Select
                {...REMOTE_CHANGE_TARGETS.source.attrs}
                label="Source"
                value={draft.source}
                disabled={busy || sources.length === 0}
                hint="A ticket store’s binding covers every clone of the store."
                rootAttributes={key('source')}
                choices={sources.map((source) => ({ value: source.source, label: remoteChangeSourceLabel(source) }))}
              />
              <Select
                name="remote-change-connection"
                label="Connection"
                value={draft.connection}
                disabled={busy || connections.length === 0}
                hint={connections.length === 0 ? 'Add a connection first.' : undefined}
                rootAttributes={key('connection')}
                choices={connections.map((connection) => ({ value: connection.id, label: connection.id }))}
              />
              <TextField
                name="remote-change-channel"
                label="Channel"
                value={draft.channel}
                required
                maxLength={128}
                placeholder="code-pushes"
                hint="The service channel the webhook publishes this repository’s pushes to."
                disabled={busy}
                autofocus
                rootAttributes={key('channel')}
              />
              <TextField
                name="remote-change-repository"
                label="Repository"
                value={draft.repository}
                placeholder="owner/name"
                hint="Events about any other repository are ignored."
                disabled={busy}
                rootAttributes={key(`repository-${draft.source}`)}
              />
              <TextField
                name="remote-change-repository-id"
                label="Repository ID"
                value={draft.repositoryId}
                inputMode="numeric"
                hint="Optional: the service’s numeric id, which survives a rename."
                disabled={busy}
                rootAttributes={key('repository-id')}
              />
              <TextField
                name="remote-change-refs"
                label="Refs"
                value={draft.refs}
                placeholder={DEFAULT_REMOTE_CHANGE_REF}
                hint="Exact refs or prefixes ending in *, separated by commas. Empty follows every branch."
                disabled={busy}
                rootAttributes={key('refs')}
              />
            </>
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
              action={REMOTE_CHANGE_ACTIONS.cancelRemoteChangeDialog.value}
            >
              Cancel
            </Button>
            <Spacer flex />
            <Button type="submit" tone="brand" disabled={busy} loading={busy}>
              {submit}
            </Button>
          </Row>
        </List>
      </Form>
    </DialogSurface>
  );
}
