import { Button } from '@kerfjs/ui/button';
import { rem } from '@kerfjs/ui/css-values';
import { Grid } from '@kerfjs/ui/grid';
import { List } from '@kerfjs/ui/list';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu } from '@kerfjs/ui/popup-menu';
import { Row } from '@kerfjs/ui/row';
import { Spacer } from '@kerfjs/ui/spacer';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';
import { Ban, Ellipsis, ShieldCheck, Star } from 'lucide';

import type { IntegrationStrategy, IntegrationStrategyReport } from '../api';
import { COMMANDS_AND_AI_ACTIONS, INTEGRATION_ALLOW_DIALOG } from '../interaction-attrs/commands-and-ai';
import { INTEGRATION_LABELS } from './development-strategy-settings-interactions';
import {
  type IntegrationAllowDraft,
  integrationHasCircuitBreaker,
  integrationModeStatus,
} from './integration-policy-interactions';
import { SettingsItemList } from './settings-item-list';

export interface IntegrationPolicySettingsProps {
  /** The project's integration policy; undefined while unread. */
  report?: IntegrationStrategyReport;
  /** A policy write is in flight; every action waits for it. */
  busy?: boolean;
  /** The last refused write, shown until the next action (HS2-NJZ495). */
  message?: string;
  /** The open Allow dialog's draft. */
  allow?: IntegrationAllowDraft;
}

const MODES: readonly IntegrationStrategy[] = ['serial', 'batch', 'ci-staged', 'pr-review'];

function allowanceDetail(entry: {
  staging_branch?: string;
  circuit_breaker?: { max_red_batches?: number; max_red_minutes?: number };
}): string {
  const parts = [
    entry.staging_branch ? `staging branch ${entry.staging_branch}` : '',
    entry.circuit_breaker?.max_red_batches ? `stops after ${entry.circuit_breaker.max_red_batches} red batches` : '',
    entry.circuit_breaker?.max_red_minutes ? `or ${entry.circuit_breaker.max_red_minutes} red minutes` : '',
  ].filter(Boolean);
  return parts.join(' · ');
}

/**
 * Project Settings › Development workflow › Integration policy (HS2-NJZ495, HS2-SVD5WA): the project's
 * default integration mode and the modes it allows, edited through `PUT /checkouts/{id}/integration-strategies`
 * with the same validation as `coordination strategy-allow`, `strategy-disallow` and `strategy-default`.
 *
 * Each of the four fixed modes is a static Kerf ListItem; its commands (Allow…, Make Default, Withdraw…)
 * sit in one trailing "…" PopupMenu, as Settings › Automation's rows do and the ListItem contract allows on
 * a row without an action. One compact trigger keeps the mode's name and description readable at phone width.
 */
export function IntegrationPolicySettings({
  report,
  busy = false,
  message = '',
  allow,
}: IntegrationPolicySettingsProps) {
  if (!report) return null;
  const { policy } = report;
  return (
    <List
      gap="m"
      className="development-strategy-settings__integration"
      rootAttributes={{ 'data-integration-policy': '' }}
    >
      <List gap="xs">
        <Text variant="h3">Integration policy</Text>
        <Text tone="quiet" size="compact">
          How finished work reaches main. Allowing a mode never changes the default or a running integrator; CI gates
          still decide what reaches main.
        </Text>
      </List>
      <SettingsItemList density="multiline" rootAttributes={{ 'data-integration-modes': '' }}>
        {MODES.map((mode) => {
          const status = integrationModeStatus(policy, mode),
            registry = report.registry.find((item) => item.name === mode),
            implemented = registry?.implemented ?? mode === 'serial',
            label = INTEGRATION_LABELS[mode],
            reason = mode !== 'serial' && status.entry?.reason ? `Reason: ${status.entry.reason}.` : '',
            detail = status.entry ? allowanceDetail(status.entry) : '',
            statusText =
              status.kind === 'default'
                ? 'Project default'
                : status.kind === 'allowed'
                  ? mode === 'serial'
                    ? 'Always allowed'
                    : 'Allowed'
                  : implemented
                    ? 'Not allowed'
                    : 'Not implemented';
          const items = [
            ...(status.kind === 'not-allowed' && implemented && mode !== 'serial'
              ? [
                  {
                    label: 'Allow…',
                    icon: <LucideIcon icon={ShieldCheck} name="shield-check" />,
                    action: COMMANDS_AND_AI_ACTIONS.allowIntegrationMode.value,
                    attributes: { 'data-integration-mode-action': mode },
                  },
                ]
              : []),
            ...(status.kind === 'allowed'
              ? [
                  {
                    label: 'Make Default',
                    icon: <LucideIcon icon={Star} name="star" />,
                    action: COMMANDS_AND_AI_ACTIONS.makeIntegrationDefault.value,
                    attributes: { 'data-integration-mode-action': mode },
                  },
                ]
              : []),
            ...(status.kind === 'allowed' && mode !== 'serial'
              ? [
                  {
                    label: 'Withdraw…',
                    icon: <LucideIcon icon={Ban} name="ban" />,
                    tone: 'danger' as const,
                    action: COMMANDS_AND_AI_ACTIONS.withdrawIntegrationMode.value,
                    attributes: { 'data-integration-mode-action': mode },
                  },
                ]
              : []),
          ];
          return (
            <ListItem
              label={label}
              description={[registry?.summary ?? '', reason, detail].filter(Boolean).join(' ')}
              status={statusText}
              multiline
              accessibleLabel={`${label}, ${statusText}`}
              rootAttributes={{ 'data-integration-mode': mode, 'data-integration-status': status.kind }}
              trailing={
                items.length ? (
                  <PopupMenu
                    label={`Actions for ${label}`}
                    caret={false}
                    icon={<LucideIcon icon={Ellipsis} name="ellipsis" />}
                    disabled={busy}
                    rootAttributes={{ 'data-integration-mode-menu': mode }}
                    items={items}
                  />
                ) : undefined
              }
            />
          );
        })}
      </SettingsItemList>
      {message && !allow ? (
        <Text tone="danger" role="alert">
          {message}
        </Text>
      ) : null}
      {allow && <IntegrationAllowDialog draft={allow} busy={busy} message={message} />}
    </List>
  );
}

function IntegrationAllowDialog({
  draft,
  busy,
  message,
}: {
  draft: IntegrationAllowDraft;
  busy: boolean;
  message: string;
}) {
  const mode = INTEGRATION_LABELS[draft.strategy];
  return (
    <DialogSurface
      label={`Allow ${mode} Integration`}
      size="small"
      rootAttributes={{
        ...INTEGRATION_ALLOW_DIALOG.attrs,
        'data-key': 'integration-allow',
        'data-controlled-open': 'true',
      }}
      footer={
        <Row vAlign="middle" gap="xs" flex wrap>
          <Button type="button" emphasis="secondary" action={COMMANDS_AND_AI_ACTIONS.cancelIntegrationAllow.value}>
            Cancel
          </Button>
          <Spacer flex />
          <Button
            type="button"
            emphasis="primary"
            loading={busy}
            disabled={busy}
            action={COMMANDS_AND_AI_ACTIONS.saveIntegrationAllow.value}
          >
            {`Allow ${mode}`}
          </Button>
        </Row>
      }
    >
      <List gap="m">
        <Text tone="quiet" size="compact">
          {`Allowing ${mode} lets a development strategy or an integrator choose it. The project default stays the same.`}
        </Text>
        <TextField
          name="integration-allow-reason"
          label="Reason"
          value={draft.reason}
          maxLength={500}
          required
          hint="Shared with everyone working on this project."
        />
        {draft.strategy === 'ci-staged' && (
          <TextField
            name="integration-allow-staging_branch"
            label="Staging Branch (Optional)"
            value={draft.staging_branch}
            hint="Leave blank for the default staging branch."
          />
        )}
        {integrationHasCircuitBreaker(draft.strategy) && (
          <Grid minColumnWidth={rem(12)} gap="m">
            <TextField
              name="integration-allow-max_red_batches"
              label="Stop After Red Batches (Optional)"
              type="number"
              min={1}
              value={draft.max_red_batches}
            />
            <TextField
              name="integration-allow-max_red_minutes"
              label="Stop After Red Minutes (Optional)"
              type="number"
              min={1}
              value={draft.max_red_minutes}
            />
          </Grid>
        )}
        {message ? (
          <Text tone="danger" role="alert">
            {message}
          </Text>
        ) : null}
      </List>
    </DialogSurface>
  );
}
