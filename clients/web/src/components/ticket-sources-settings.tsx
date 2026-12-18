import './ticket-sources-settings.css';

import { Badge } from '@kerfjs/ui/badge';
import { rem } from '@kerfjs/ui/css-values';
import { Grid } from '@kerfjs/ui/grid';
import { List } from '@kerfjs/ui/list';
import { ListActionRow } from '@kerfjs/ui/list-action-row';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Select } from '@kerfjs/ui/select';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { Text } from '@kerfjs/ui/text';
import { Cable, ChevronRight, Database, Unlink } from 'lucide';

import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import { isNativeStoreSource, type NativeStoreSource } from '../new-ticket-source';
import { resolveTicketSourceColor } from './customization-palette';
import { DisabledBadge } from './disabled-badge';
import { type ExternalProviderKind, providerName } from './provider-setup-form';
import { Detail } from './settings-detail';
import { TicketSourceIcon } from './ticket-source-icon';

/** One ticket source this project's checkout owns (HS2-3SCH1K, HS2-SM9PM8). */
export interface ProjectTicketSource extends NativeStoreSource {
  connectionId: string;
  name: string;
  provider: string;
  locator: string;
  /** This checkout's default source. */
  default: boolean;
  color?: string;
  disabled?: boolean;
  unverifiedRecovery?: boolean;
  identityReviewRequired?: boolean;
  identityMismatch?: boolean;
  storeUnavailable?: boolean;
  /** A Git source's prefix for new ticket slugs, edited in the source's editor (HS2-8QJ6W3). */
  ticketPrefix?: string;
  /** Other projects that share this source (attached headlessly with `checkout add-source`). */
  sharedWith?: readonly string[];
}

export interface TicketSourcesSettingsProps {
  sources: readonly ProjectTicketSource[];
  error?: string;
  setupOpen?: boolean;
}

function sourceKind(provider: string, nativeStore: boolean) {
  return nativeStore ? 'Hot Sheet Git' : providerName(provider as ExternalProviderKind);
}

function RecoveryBadge({ state, label }: { state: string; label: string }) {
  return (
    <span class="ticket-provider-settings__recovery-badge" data-state={state}>
      <Badge tone="info" size="compact">
        {label}
      </Badge>
    </span>
  );
}

function ConnectionCopy({
  name,
  provider,
  nativeStore,
  locator,
  isDefault = false,
  disabled = false,
  unverifiedRecovery = false,
  identityReviewRequired = false,
  identityMismatch = false,
  storeUnavailable = false,
  sharedWith = [],
}: {
  name: string;
  provider: string;
  nativeStore: boolean;
  locator: string;
  isDefault?: boolean;
  disabled?: boolean;
  unverifiedRecovery?: boolean;
  identityReviewRequired?: boolean;
  identityMismatch?: boolean;
  storeUnavailable?: boolean;
  sharedWith?: readonly string[];
}) {
  return (
    <span class="ticket-provider-settings__connection-copy">
      <strong>
        {name}
        {isDefault ? (
          <Badge tone="info" size="compact">
            Default
          </Badge>
        ) : (
          <></>
        )}
        {disabled ? <DisabledBadge /> : <></>}
      </strong>
      {unverifiedRecovery && <RecoveryBadge state="unverified-recovery" label="Unverified recovery" />}
      {identityReviewRequired && <RecoveryBadge state="identity-review-required" label="Review required" />}
      {identityMismatch && <RecoveryBadge state="identity-mismatch" label="Identity mismatch" />}
      {storeUnavailable && <RecoveryBadge state="store-unavailable" label="Store unavailable" />}
      <Detail>
        {sourceKind(provider, nativeStore)} · {locator}
      </Detail>
      {sharedWith.length > 0 ? <Detail>Also used by {sharedWith.join(', ')}</Detail> : <></>}
      {unverifiedRecovery ? <Detail>The former repository identity could not be verified.</Detail> : <></>}
      {identityReviewRequired ? <Detail>Review this source location before opening its tickets.</Detail> : <></>}
      {identityMismatch ? (
        <Detail>
          This path contains a different Git store. Restore the original, or remove and add this source again.
        </Detail>
      ) : (
        <></>
      )}
      {storeUnavailable ? (
        <Detail>This Git store cannot be opened. Restore its location, or remove this source.</Detail>
      ) : (
        <></>
      )}
    </span>
  );
}

/**
 * Project Settings → Ticket sources (HS2-3SCH1K, HS2-SM9PM8): only the sources this project owns —
 * never another project's. The default-source choice, editing, Disable, and Remove act on this
 * project's sources; sign-ins are machine-wide and live under App Settings → Accounts.
 */
export function TicketSourcesSettings({ sources, error = '', setupOpen = false }: TicketSourcesSettingsProps) {
  const defaultSource = sources.find((source) => source.default) ?? sources.at(0);
  const duplicates = sources.filter(
    (source, index) =>
      sources.findIndex(
        (candidate) =>
          candidate.provider === source.provider &&
          resolveTicketSourceColor(candidate.color) === resolveTicketSourceColor(source.color),
      ) < index,
  );
  return (
    <div class="ticket-provider-settings ticket-sources-settings" data-component="ticket-sources-settings">
      <List gap="l">
        <List gap="m">
          {/* The workspace toolbar titles the page (HS2-FV538C) and carries its "+ Data Source…"
              action (HS2-G9J35B). */}
          <Text tone="quiet">
            This project uses {sources.length} ticket source{sources.length === 1 ? '' : 's'}. New tickets go to the
            default source unless you choose another when creating one.
          </Text>
          {duplicates.length > 0 ? (
            <StateBanner
              title="Some ticket sources look alike."
              detail="Choose a different color for sources from the same provider to tell their tickets apart."
              tone="warning"
              urgency="status"
              copyLayout="stacked"
              icon={<LucideIcon icon={Cable} name="cable" />}
            />
          ) : (
            <></>
          )}
          {sources.length > 1 ? (
            <Grid minColumnWidth={rem(22)} autoFill>
              <Select
                name="project-default-source"
                label="Default Source"
                value={defaultSource?.connectionId ?? ''}
                choices={sources.map((source) => ({
                  value: source.connectionId,
                  label: source.name,
                  icon: isNativeStoreSource(source) ? Database : Cable,
                  iconName: isNativeStoreSource(source) ? 'database' : 'cable',
                }))}
              />
            </Grid>
          ) : (
            <></>
          )}
          {sources.length > 0 ? (
            <div class="ticket-provider-settings__connections">
              <List>
                {sources.map((source, index) => {
                  const copy = (
                    <ConnectionCopy
                      name={source.name}
                      provider={source.provider}
                      nativeStore={isNativeStoreSource(source)}
                      locator={source.locator}
                      isDefault={source.connectionId === defaultSource?.connectionId}
                      disabled={source.disabled}
                      unverifiedRecovery={source.unverifiedRecovery}
                      identityReviewRequired={source.identityReviewRequired}
                      identityMismatch={source.identityMismatch}
                      storeUnavailable={source.storeUnavailable}
                      sharedWith={source.sharedWith}
                    />
                  );
                  const row = {
                    action: 'edit-provider-connection',
                    itemId: source.connectionId,
                    multiline: true as const,
                    divider: index > 0 ? ('before' as const) : ('none' as const),
                    accessibleLabel: `Edit ${source.name}`,
                    icon: (
                      <TicketSourceIcon
                        source={{ provider: source.provider, name: source.name, color: source.color }}
                        size="compact"
                      />
                    ),
                    label: copy,
                    // The source hooks ride on the Kerf row root itself, so no app wrapper (or CSS)
                    // has to size that root (HS2-Y49C09).
                    rootAttributes: {
                      'data-source-row': '',
                      'data-source-id': source.connectionId,
                      'data-source-provider': source.provider,
                    },
                  };
                  return isNativeStoreSource(source) ? (
                    <ListItem {...row} trailing={<LucideIcon icon={ChevronRight} name="chevron-right" size={16} />} />
                  ) : (
                    <ListActionRow
                      {...row}
                      trailingAction="remove-project-source"
                      trailingActionLabel={`Remove ${source.name} from this project`}
                      trailingActionTitle="Remove from this project"
                      trailingActionIcon={<LucideIcon icon={Unlink} name="unlink" />}
                      trailingActionAttributes={{ 'data-source-id': source.connectionId }}
                    />
                  );
                })}
              </List>
            </div>
          ) : (
            <></>
          )}
        </List>
        {error && !setupOpen ? (
          <Text tone="danger" role="alert">
            {error}
          </Text>
        ) : (
          <></>
        )}
        <Text tone="quiet" class="ticket-provider-settings__footnote">
          Sources belong to this project; other projects never see them. GitHub, GitLab, and Jira sign-ins are shared by
          every project on this computer under{' '}
          <button
            type="button"
            class="ticket-provider-settings__link"
            {...COMMANDS_AND_AI_ACTIONS.selectSettingsCategory.attrs}
            data-item-id="accounts"
          >
            App Settings → Accounts
          </button>
          .
        </Text>
      </List>
    </div>
  );
}
