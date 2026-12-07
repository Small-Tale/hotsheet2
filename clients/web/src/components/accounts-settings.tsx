import './ticket-sources-settings.css';

import { Button } from '@kerfjs/ui/button';
import { flex, px, uiColor } from '@kerfjs/ui/css-values';
import { FramedList, FramedListRow } from '@kerfjs/ui/framed-list';
import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Row } from '@kerfjs/ui/row';
import { Text } from '@kerfjs/ui/text';
import { Cable, LogOut } from 'lucide';

import type { ProviderAccount } from '../api';
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import { DisabledBadge } from './disabled-badge';
import { ProviderIcon, type ProviderIconKind } from './provider-icon';
import { Detail } from './settings-detail';

export interface AccountsSettingsProps {
  accounts: readonly ProviderAccount[];
  error?: string;
  /** The account whose sign-out is in flight. */
  signingOut?: string;
  /** The orphaned connection selected for an inline removal confirmation. */
  sourceRemovalChoice?: string;
  removingSource?: string;
}

const accountProviderName = (provider: string) =>
  ({ github: 'GitHub', gitlab: 'GitLab', jira: 'Jira Cloud' })[provider] ?? provider;

function projectList(projects: readonly { alias: string }[]) {
  return projects.length ? `Used by ${projects.map((project) => project.alias).join(', ')}` : 'Not used by any project';
}

/**
 * App Settings → Accounts (HS2-SM9PM8): the machine-wide sign-ins ticket sources use, each with the
 * sources signed in through it and the projects that own them. Sources themselves belong to projects;
 * an account can be signed out only once no source uses it.
 */
export function AccountsSettings({
  accounts,
  error = '',
  signingOut,
  sourceRemovalChoice,
  removingSource,
}: AccountsSettingsProps) {
  return (
    <div class="ticket-provider-settings" data-component="accounts-settings">
      <List gap="l">
        <List gap="m">
          {/* The workspace toolbar already titles the page (HS2-MF9D1K). */}
          <Text tone="quiet">
            Sign-ins Hot Sheet uses to reach GitHub, GitLab, and Jira. Every project on this computer can reuse them
            when adding a ticket source; each project still chooses its own repository or Jira project.
          </Text>
          {accounts.length ? (
            // The cards' frames sit outside the settings text edge so their icons land on it: the
            // wrapper zeroes FramedList's public inline-margin token (HS2-1JSPX7, HS2-EN1E76).
            <div class="ticket-provider-settings__accounts">
              <List gap="m">
                {accounts.map((account) => {
                  const name = accountProviderName(account.provider),
                    host = account.host,
                    kind = (
                      ['github', 'gitlab', 'jira'].includes(account.provider) ? account.provider : 'github'
                    ) as ProviderIconKind,
                    busy = signingOut === account.id;
                  return (
                    // Kerf FramedList owns the account card, its rows, and their dividers (HS2-EN1E76).
                    <FramedList
                      surface="base"
                      label={`${name} account ${account.identity ?? (account.host || account.id)}`}
                      rootAttributes={{ 'data-account-id': account.id }}
                    >
                      <FramedListRow rootAttributes={{ 'data-account-header': '' }}>
                        <Row vAlign="middle" gap="xs" wrap>
                          <ProviderIcon kind={kind} size="l" />
                          <Row flex={flex(1, 1, px(140))}>
                            <List gap="2xs">
                              <Row vAlign="baseline" gap="xs" wrap>
                                <strong>{name}</strong>
                                {host ? (
                                  <Text variant="span" tone="quiet" wrap="anywhere">
                                    {host}
                                  </Text>
                                ) : (
                                  <></>
                                )}
                              </Row>
                              <Detail>
                                {account.identity ? `${account.identity} · ` : ''}
                                {account.managed ? 'Signed in with Hot Sheet' : `Keychain credential ${account.id}`}
                              </Detail>
                            </List>
                          </Row>
                          {account.sources.length === 0 ? (
                            <Button
                              size="compact"
                              emphasis="secondary"
                              type="button"
                              action={COMMANDS_AND_AI_ACTIONS.signOutAccount.value}
                              disabled={busy}
                              rootAttributes={{ 'data-item-id': account.id }}
                              icon={<LucideIcon icon={LogOut} name="log-out" />}
                            >
                              {busy ? 'Signing out…' : 'Sign out'}
                            </Button>
                          ) : null}
                        </Row>
                      </FramedListRow>
                      {account.sources.length ? (
                        account.sources.map((source) => {
                          const unused = source.projects.length === 0,
                            confirming = sourceRemovalChoice === source.connection_id,
                            removing = removingSource === source.connection_id;
                          return (
                            <FramedListRow rootAttributes={{ 'data-source-id': source.connection_id }}>
                              <List gap="xs">
                                <Row vAlign="middle" gap="xs" wrap>
                                  <LucideIcon icon={Cable} name="cable" size="s" color={uiColor('neutral-on-quiet')} />
                                  <Row flex={flex(1, 1, px(208))}>
                                    <List gap="2xs">
                                      <Row vAlign="middle" gap="xs" wrap>
                                        <strong>{source.name}</strong>
                                        {source.disabled ? <DisabledBadge /> : <></>}
                                      </Row>
                                      <Detail>
                                        {source.locator} · {projectList(source.projects)}
                                      </Detail>
                                      {unused ? <Detail>Connection ID: {source.connection_id}</Detail> : <></>}
                                    </List>
                                  </Row>
                                  {unused && !confirming && (
                                    <Button
                                      size="compact"
                                      emphasis="secondary"
                                      type="button"
                                      action={COMMANDS_AND_AI_ACTIONS.requestUnusedAccountSourceRemoval.value}
                                      rootAttributes={{
                                        'data-account-id': account.id,
                                        'data-source-id': source.connection_id,
                                      }}
                                    >
                                      Remove
                                    </Button>
                                  )}
                                </Row>
                                {unused && confirming && (
                                  <Row hAlign="space-between" vAlign="middle" gap="xs" wrap>
                                    <Text variant="span" tone="quiet" size="compact">
                                      Remove this unused connection? The sign-in stays available.
                                    </Text>
                                    <Row gap="xs">
                                      <Button
                                        size="compact"
                                        emphasis="plain"
                                        type="button"
                                        action={COMMANDS_AND_AI_ACTIONS.cancelUnusedAccountSourceRemoval.value}
                                        disabled={removing}
                                      >
                                        Keep
                                      </Button>
                                      <Button
                                        size="compact"
                                        tone={'danger'}
                                        type="button"
                                        action={COMMANDS_AND_AI_ACTIONS.removeUnusedAccountSource.value}
                                        disabled={removing}
                                        rootAttributes={{
                                          'data-account-id': account.id,
                                          'data-source-id': source.connection_id,
                                        }}
                                      >
                                        {removing ? 'Removing…' : 'Remove connection'}
                                      </Button>
                                    </Row>
                                  </Row>
                                )}
                              </List>
                            </FramedListRow>
                          );
                        })
                      ) : (
                        <FramedListRow>
                          <Text tone="quiet" size="compact" flush>
                            No ticket source uses this sign-in. Reuse it when adding a source to a project, or sign out.
                          </Text>
                        </FramedListRow>
                      )}
                    </FramedList>
                  );
                })}
              </List>
            </div>
          ) : (
            <Text tone="quiet">
              No accounts yet. Signing in while adding a GitHub, GitLab, or Jira ticket source to a project adds one.
            </Text>
          )}
        </List>
        {error ? (
          <Text tone="danger" role="alert">
            {error}
          </Text>
        ) : (
          <></>
        )}
        <Text tone="quiet" class="ticket-provider-settings__footnote">
          Credentials stay in the operating system keychain; Hot Sheet stores only their references and non-secret
          labels.
        </Text>
      </List>
    </div>
  );
}
