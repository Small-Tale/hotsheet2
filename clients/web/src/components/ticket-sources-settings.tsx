import './ticket-sources-settings.css';

import { Badge } from '@kerfjs/ui/badge';
import { rem } from '@kerfjs/ui/css-values';
import { Grid } from '@kerfjs/ui/grid';
import { List } from '@kerfjs/ui/list';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Select } from '@kerfjs/ui/select';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { Text } from '@kerfjs/ui/text';
import { Cable, Database } from 'lucide';

import type { ContextMenuPosition } from '../context-menu-position';
import { COMMANDS_AND_AI_ACTIONS } from '../interaction-attrs/commands-and-ai';
import { SETTINGS_SELECTION_ACTIONS } from '../interaction-attrs/settings-selection';
import { isNativeStoreSource, type NativeStoreSource } from '../new-ticket-source';
import { resolveTicketSourceColor } from './customization-palette';
import { DisabledBadge } from './disabled-badge';
import { type ExternalProviderKind, providerName } from './provider-setup-form';
import { Detail } from './settings-detail';
import { SettingsItemList } from './settings-item-list';
import { TicketSourceIcon } from './ticket-source-icon';
import { TICKET_SOURCES_SETTINGS_PAGE, TicketSourcesSettingsMenu } from './ticket-sources-settings-menu';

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
  /** The selected sources' connection ids (HS2-PWVG2Q). */
  selectedIds?: readonly string[];
  /** The open selection menu's anchor; absent while it is closed. */
  menu?: ContextMenuPosition;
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
 * project's sources; sign-ins are machine-wide and live under App Settings → Accounts. Rows sit in the
 * shared settings list and select like any desktop list (HS2-JK2XD0, HS2-PWVG2Q): double-click edits,
 * and right-click, the keyboard menu key, and the workspace toolbar's "…" open the selection menu.
 */
export function TicketSourcesSettings({
  sources,
  error = '',
  setupOpen = false,
  selectedIds = [],
  menu,
}: TicketSourcesSettingsProps) {
  const selected = new Set(selectedIds),
    selectedSources = sources.filter((source) => selected.has(source.connectionId));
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
            <SettingsItemList density="multiline" rootAttributes={{ 'data-ticket-source-list': '' }}>
              {sources.map((source) => (
                <ListItem
                  action={SETTINGS_SELECTION_ACTIONS.selectSettingsItem.value}
                  itemId={source.connectionId}
                  multiline
                  pressed={selected.has(source.connectionId)}
                  accessibleLabel={source.name}
                  icon={
                    <TicketSourceIcon
                      source={{ provider: source.provider, name: source.name, color: source.color }}
                      size="compact"
                    />
                  }
                  label={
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
                  }
                  // The source hooks ride on the Kerf row root itself, so no app wrapper (or CSS)
                  // has to size that root (HS2-Y49C09).
                  rootAttributes={{
                    'data-source-row': '',
                    'data-source-id': source.connectionId,
                    'data-source-provider': source.provider,
                    'data-settings-selectable': 'true',
                    'data-settings-page': TICKET_SOURCES_SETTINGS_PAGE,
                    'data-settings-item-id': source.connectionId,
                  }}
                />
              ))}
            </SettingsItemList>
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
      {menu && selectedSources.length > 0 ? (
        <TicketSourcesSettingsMenu
          x={menu.x}
          y={menu.y}
          selected={selectedSources.map((source) => ({
            connectionId: source.connectionId,
            name: source.name,
            provider: source.provider,
            nativeStore: isNativeStoreSource(source),
          }))}
        />
      ) : (
        <></>
      )}
    </div>
  );
}
