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
import { Ellipsis, FlaskConical, KeyRound, Link2Off, Trash2, Upload } from 'lucide';

import {
  claimBackendScope,
  claimBackendScopeLabel,
  claimBackendSummary,
  claimBackendTestSummary,
} from '../claim-backends-model';
import type {
  ClaimBackendList,
  ClaimBackendScopeName,
  ClaimBackendTestReport,
} from '../claim-backends-response-schema';
import { CLAIM_BACKEND_ACTIONS } from '../interaction-attrs/claim-backends';

export interface ClaimBackendSettingsProps {
  /** Undefined until the first read answers. */
  list?: ClaimBackendList;
  error?: string;
  failed?: 'read' | 'write';
  /** Rows with an action running, as `kind:scope:name`. */
  busy?: readonly string[];
  tests?: Readonly<Partial<Record<string, ClaimBackendTestReport>>>;
  /** What the last add left to do on the server's machine (key import, the Upstash token). */
  nextSteps?: readonly string[];
}

const ACTIONS = CLAIM_BACKEND_ACTIONS;
const SCOPES: readonly ClaimBackendScopeName[] = ['project', 'machine'];

function busyRow(busy: readonly string[], kind: string, name: string) {
  return busy.some((key) => key.startsWith(`${kind}:`) && key.endsWith(`:${name}`));
}

/** One scope's configurations, as a grouped list with each row's "…" menu. */
function Configurations({
  scope,
  list,
  busy,
  tests,
}: {
  scope: ClaimBackendScopeName;
  list: ClaimBackendList;
  busy: readonly string[];
  tests: Readonly<Partial<Record<string, ClaimBackendTestReport>>>;
}) {
  const { configurations } = claimBackendScope(list, scope);
  if (configurations.length === 0) {
    return (
      <Text tone="quiet" size="compact">
        {scope === 'project'
          ? 'No backends in this project. Add Backend… keeps one in the project, for everyone who has it.'
          : 'No backends on this machine.'}
      </Text>
    );
  }
  return (
    <List
      presentation="grouped"
      surface="base"
      landmark="group"
      ariaLabel={`${claimBackendScopeLabel(scope)} Backends`}
      rootAttributes={{ 'data-claim-backends': scope }}
    >
      {configurations.map((configuration) => {
        const attributes = { 'data-claim-scope': scope, 'data-claim-backend': configuration.id },
          report = tests[configuration.id],
          running = busyRow(busy, 'backend', configuration.id);
        return (
          <ListItem
            label={configuration.id}
            multiline
            description={
              <List gap="xs">
                <span>{claimBackendSummary(configuration)}</span>
                {report && (
                  <Text
                    size="compact"
                    tone={report.ok ? 'quiet' : 'danger'}
                    flush
                    rootAttributes={{ 'data-claim-backend-test': configuration.id }}
                  >
                    {claimBackendTestSummary(report)}
                  </Text>
                )}
              </List>
            }
            rootAttributes={{ 'data-key': `${scope}:${configuration.id}`, 'data-claim-backend-row': configuration.id }}
            trailing={
              <>
                {report && (
                  <Badge tone={report.ok ? 'success' : 'warning'} appearance="quiet" size="compact">
                    {report.ok ? 'Ready' : 'Not Ready'}
                  </Badge>
                )}
                <PopupMenu
                  label={`${configuration.id} Backend Actions`}
                  caret={false}
                  disabled={running}
                  icon={<LucideIcon icon={Ellipsis} name="ellipsis" />}
                  rootAttributes={{ 'data-claim-backend-menu': configuration.id }}
                  items={[
                    {
                      label: 'Test Backend',
                      icon: <LucideIcon name="flask-conical" icon={FlaskConical} />,
                      action: ACTIONS.testClaimBackend.value,
                      attributes,
                    },
                    ...(configuration.credential
                      ? [
                          {
                            label: 'Generate Key',
                            icon: <LucideIcon name="key-round" icon={KeyRound} />,
                            action: ACTIONS.generateClaimBackendKey.value,
                            attributes,
                          },
                          {
                            label: 'Import Key…',
                            icon: <LucideIcon name="upload" icon={Upload} />,
                            action: ACTIONS.importClaimBackendKey.value,
                            attributes,
                          },
                        ]
                      : []),
                    { kind: 'divider' as const },
                    {
                      label: 'Remove Backend…',
                      icon: <LucideIcon name="trash-2" icon={Trash2} color={uiColor('danger-on-quiet')} />,
                      tone: 'danger' as const,
                      action: ACTIONS.removeClaimBackend.value,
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

/** Both scopes' namespace and source bindings, each with Unbind in its "…" menu. */
function Bindings({ list, busy }: { list: ClaimBackendList; busy: readonly string[] }) {
  const rows = SCOPES.flatMap((scope) => {
    const { namespaces, sources } = claimBackendScope(list, scope);
    return [
      ...namespaces.map((binding) => ({
        scope,
        kind: 'namespace' as const,
        name: binding.namespace,
        configuration: binding.configuration,
      })),
      ...sources.map((binding) => ({
        scope,
        kind: 'source' as const,
        name: binding.source,
        configuration: binding.configuration,
      })),
    ];
  });
  if (rows.length === 0) {
    return (
      <Text tone="quiet" size="compact">
        Nothing is bound. Namespaces use this machine’s local backend, and ticket claims stay in each ticket.
      </Text>
    );
  }
  return (
    <List presentation="grouped" surface="base" landmark="group" ariaLabel="Claim Bindings">
      {rows.map((row) => {
        const attributes = {
          'data-claim-scope': row.scope,
          [row.kind === 'namespace' ? 'data-claim-namespace' : 'data-claim-source']: row.name,
        };
        const label = row.kind === 'namespace' ? `Namespace ${row.name}` : `Source ${row.name}`;
        return (
          <ListItem
            label={label}
            description={`${row.configuration} · ${claimBackendScopeLabel(row.scope)}`}
            rootAttributes={{ 'data-key': `${row.scope}:${row.kind}:${row.name}`, 'data-claim-binding': row.name }}
            trailing={
              <PopupMenu
                label={`${label} Actions`}
                caret={false}
                disabled={busyRow(busy, row.kind, row.name)}
                icon={<LucideIcon icon={Ellipsis} name="ellipsis" />}
                items={[
                  {
                    label: 'Unbind',
                    icon: <LucideIcon name="link-2-off" icon={Link2Off} />,
                    action:
                      row.kind === 'namespace' ? ACTIONS.unbindClaimNamespace.value : ACTIONS.unbindClaimSource.value,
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
 * Project Settings › Claim backends (HS2-VXGJTD, docs/36-resource-claims.md §36.13): the backends that
 * hold resource and ticket claims, for this project and this machine, and what each serves. Each
 * backend's "…" menu tests it, makes or imports its key (never shown), and removes it; each binding's
 * menu unbinds it. Add Backend… sits in the settings heading's action slot. The CLI's
 * `hotsheet-cli resource backend` commands make the same changes headlessly.
 */
export function ClaimBackendSettings({
  list,
  error,
  failed,
  busy = [],
  tests = {},
  nextSteps = [],
}: ClaimBackendSettingsProps) {
  return (
    <section class="claim-backend-settings" data-component="claim-backend-settings">
      <List gap="l">
        <Text tone="quiet" size="compact">
          Where resource and ticket claims are kept. A project binding wins over this machine’s.
        </Text>
        {!!error && (
          <StateBanner
            tone="danger"
            title={failed === 'read' ? 'Claim backends could not be loaded' : 'The change was not made'}
            detail={error}
            copyLayout="stacked"
            action={
              failed === 'read' ? (
                <Button size="compact" action={ACTIONS.retryClaimBackends.value}>
                  Retry
                </Button>
              ) : undefined
            }
          />
        )}
        {nextSteps.length > 0 && (
          <StateBanner
            tone="neutral"
            title="Finish on the Server’s Machine"
            detail={nextSteps.join(' ')}
            copyLayout="stacked"
            rootAttributes={{ 'data-claim-backend-next-steps': '' }}
          />
        )}
        {list === undefined ? (
          !error && <EmptyState title="Loading Claim Backends…" busy />
        ) : (
          <>
            {SCOPES.map((scope) => (
              <List gap="xs" rootAttributes={{ 'data-key': `claim-backends-${scope}` }}>
                <ListHeader label={claimBackendScopeLabel(scope)} />
                <Configurations scope={scope} list={list} busy={busy} tests={tests} />
              </List>
            ))}
            <List gap="xs" rootAttributes={{ 'data-key': 'claim-bindings' }}>
              <ListHeader label="Bindings" />
              <Bindings list={list} busy={busy} />
              {/* The control inset puts the buttons' edge on the grouped card's edge, as Restore Defaults
                  does under App Settings › Features (HS2-HYFS7V). */}
              <Row gap="xs" vAlign="middle" wrap controlInsets="rl">
                <Button type="button" emphasis="secondary" action={ACTIONS.bindClaimNamespace.value}>
                  Bind Namespace…
                </Button>
                <Button type="button" emphasis="secondary" action={ACTIONS.bindClaimSource.value}>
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
