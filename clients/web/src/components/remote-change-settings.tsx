import { Badge } from '@kerfjs/ui/badge';
import { Button } from '@kerfjs/ui/button';
import { uiColor } from '@kerfjs/ui/css-values';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';
import { ListHeader } from '@kerfjs/ui/list-header';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu } from '@kerfjs/ui/popup-menu';
import { Row } from '@kerfjs/ui/row';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { Text } from '@kerfjs/ui/text';
import { Ellipsis, FlaskConical, KeyRound, Link2Off, Trash2 } from 'lucide';

import { REMOTE_CHANGE_ACTIONS } from '../interaction-attrs/remote-change';
import {
  projectRemoteChangeBindings,
  remoteChangeBindingSummary,
  remoteChangeConnectionSummary,
  remoteChangeHealthBadge,
  remoteChangeHealthDetail,
  remoteChangeSourceLabel,
  remoteChangeTestSummary,
} from '../remote-change-model';
import type { RemoteChangeHealth, RemoteChangeList, RemoteChangeTestReport } from '../remote-change-response-schema';

export interface RemoteChangeSettingsProps {
  /** Undefined until the first read answers. */
  list?: RemoteChangeList;
  /** The newest pushed health; the read's when nothing was pushed yet. */
  health?: RemoteChangeHealth;
  error?: string;
  failed?: 'read' | 'write';
  /** Rows with an action running (`connection:<id>`, `binding:<source> <connection> <channel>`). */
  busy?: readonly string[];
  tests?: Readonly<Partial<Record<string, RemoteChangeTestReport>>>;
  /** The time relative labels count from. */
  now?: number;
}

const ACTIONS = REMOTE_CHANGE_ACTIONS;

function Connections({
  list,
  health,
  busy,
  tests,
  now,
}: {
  list: RemoteChangeList;
  health: RemoteChangeHealth | undefined;
  busy: readonly string[];
  tests: Readonly<Partial<Record<string, RemoteChangeTestReport>>>;
  now: number;
}) {
  if (list.connections.length === 0) {
    return (
      <Text tone="quiet" size="compact">
        No connections on this machine. Add Connection… sets one up once for every project here.
      </Text>
    );
  }
  return (
    <List
      presentation="grouped"
      surface="base"
      landmark="group"
      ariaLabel="Remote Change Connections"
      rootAttributes={{ 'data-remote-change-connections': '' }}
    >
      {list.connections.map((connection) => {
        const attributes = { 'data-remote-change-connection': connection.id },
          state = health?.connections[connection.id],
          badge = remoteChangeHealthBadge(state),
          report = tests[connection.id],
          running = busy.includes(`connection:${connection.id}`),
          plugin = list.plugins.find((entry) => entry.id === connection.plugin);
        return (
          <ListItem
            label={connection.id}
            multiline
            description={
              <List gap="xs">
                <span>{remoteChangeConnectionSummary(connection, list.plugins)}</span>
                <Text size="compact" tone="quiet" flush rootAttributes={{ 'data-remote-change-health': connection.id }}>
                  {remoteChangeHealthDetail(state, now)}
                </Text>
                {report && (
                  <Text
                    size="compact"
                    tone={report.ok ? 'quiet' : 'danger'}
                    flush
                    rootAttributes={{ 'data-remote-change-test': connection.id }}
                  >
                    {remoteChangeTestSummary(report)}
                  </Text>
                )}
              </List>
            }
            rootAttributes={{ 'data-key': `connection:${connection.id}`, 'data-remote-change-row': connection.id }}
            trailing={
              <>
                <Badge
                  tone={badge.tone}
                  appearance="quiet"
                  size="compact"
                  rootAttributes={{ 'data-remote-change-state': state?.state ?? 'idle' }}
                >
                  {badge.label}
                </Badge>
                <PopupMenu
                  label={`${connection.id} Connection Actions`}
                  caret={false}
                  disabled={running}
                  icon={<LucideIcon icon={Ellipsis} name="ellipsis" />}
                  rootAttributes={{ 'data-remote-change-menu': connection.id }}
                  items={[
                    {
                      label: 'Test Connection',
                      icon: <LucideIcon name="flask-conical" icon={FlaskConical} />,
                      action: ACTIONS.testRemoteChangeConnection.value,
                      attributes,
                    },
                    ...(plugin?.credential !== false
                      ? [
                          {
                            label: connection.credential === 'stored' ? 'Replace Credential…' : 'Store Credential…',
                            icon: <LucideIcon name="key-round" icon={KeyRound} />,
                            action: ACTIONS.storeRemoteChangeCredential.value,
                            attributes,
                          },
                        ]
                      : []),
                    { kind: 'divider' as const },
                    {
                      label: 'Remove Connection…',
                      icon: <LucideIcon name="trash-2" icon={Trash2} color={uiColor('danger-on-quiet')} />,
                      tone: 'danger' as const,
                      action: ACTIONS.removeRemoteChangeConnection.value,
                      attributes,
                    },
                  ]}
                />
              </>
            }
          />
        );
      })}
    </List>
  );
}

function Bindings({
  list,
  health,
  busy,
  now,
}: {
  list: RemoteChangeList;
  health: RemoteChangeHealth | undefined;
  busy: readonly string[];
  now: number;
}) {
  const rows = projectRemoteChangeBindings(list);
  if (rows.length === 0) {
    return (
      <Text tone="quiet" size="compact">
        Nothing in this project is bound. Its code and ticket stores sync on their regular schedule.
      </Text>
    );
  }
  return (
    <List presentation="grouped" surface="base" landmark="group" ariaLabel="Remote Change Bindings">
      {rows.map(({ binding, source }) => {
        const attributes = {
            'data-remote-change-source': binding.source,
            'data-remote-change-connection': binding.connection,
            'data-remote-change-channel': binding.channel,
          },
          label = remoteChangeSourceLabel(source),
          key = `binding:${binding.source} ${binding.connection} ${binding.channel}`,
          summary = remoteChangeBindingSummary(binding, source, health?.sources[binding.source]?.last_event_ms, now);
        return (
          <ListItem
            label={label}
            multiline
            description={
              <List gap="xs">
                <span>{summary.follows}</span>
                <Text size="compact" tone="quiet" flush>
                  {summary.activity}
                </Text>
              </List>
            }
            rootAttributes={{ 'data-key': key, 'data-remote-change-binding': binding.source }}
            trailing={
              <PopupMenu
                label={`${label} on ${binding.channel} Actions`}
                caret={false}
                disabled={busy.includes(key)}
                icon={<LucideIcon icon={Ellipsis} name="ellipsis" />}
                items={[
                  {
                    label: 'Unbind',
                    icon: <LucideIcon name="link-2-off" icon={Link2Off} />,
                    action: ACTIONS.unbindRemoteChangeSource.value,
                    attributes,
                  },
                ]}
              />
            }
          />
        );
      })}
    </List>
  );
}

/**
 * Project Settings › Remote changes (HS2-9DHKTF, docs/37-remote-change-notifications.md): this
 * machine's connections to an event service and this project's bindings of its code checkout and Git
 * ticket stores. Each connection's "…" menu tests it, stores or replaces its credential (never shown),
 * and removes it; each binding's menu unbinds it. Add Connection… sits in the settings heading's action
 * slot. `hotsheet-cli remote-change` makes the same changes headlessly.
 */
export function RemoteChangeSettings({
  list,
  health,
  error,
  failed,
  busy = [],
  tests = {},
  now = Date.now(),
}: RemoteChangeSettingsProps) {
  const shown = health ?? list?.health;
  return (
    <section class="remote-change-settings" data-component="remote-change-settings">
      <List gap="l">
        <Text tone="quiet" size="compact">
          Optional hints that a Git remote moved, so this project’s code and ticket stores sync sooner; regular sync
          continues without them. A service hears about a push only through an incoming webhook set up on the service
          itself.
        </Text>
        {!!error && (
          <StateBanner
            tone="danger"
            title={failed === 'read' ? 'Remote changes could not be loaded' : 'The change was not made'}
            detail={error}
            copyLayout="stacked"
            action={
              failed === 'read' ? (
                <Button size="compact" action={ACTIONS.retryRemoteChange.value}>
                  Retry
                </Button>
              ) : undefined
            }
          />
        )}
        {list === undefined ? (
          !error && <EmptyState title="Loading Remote Changes…" busy />
        ) : (
          <>
            <List gap="xs" rootAttributes={{ 'data-key': 'remote-change-connections' }}>
              <ListHeader label="This Machine" />
              <Connections list={list} health={shown} busy={busy} tests={tests} now={now} />
            </List>
            <List gap="xs" rootAttributes={{ 'data-key': 'remote-change-bindings' }}>
              <ListHeader label="This Project" />
              <Bindings list={list} health={shown} busy={busy} now={now} />
              {/* The control inset puts the button's edge on the grouped card's edge, as Claim backends does. */}
              <Row gap="xs" vAlign="middle" wrap controlInsets="rl">
                <Button type="button" emphasis="secondary" action={ACTIONS.bindRemoteChangeSource.value}>
                  Bind Source…
                </Button>
              </Row>
            </List>
          </>
        )}
      </List>
    </section>
  );
}
