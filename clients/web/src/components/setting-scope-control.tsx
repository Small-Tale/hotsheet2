import { Badge } from '@kerfjs/ui/badge';
import { Button } from '@kerfjs/ui/button';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuEntry } from '@kerfjs/ui/popup-menu';
import { Row } from '@kerfjs/ui/row';
import { Text } from '@kerfjs/ui/text';
import { AppWindow, type IconNode, Laptop, MonitorSmartphone, Package, RotateCcw, Users } from 'lucide';

import type { SettingProvenance, SettingScope } from '../api';
import { SETTINGS_SCOPE_ACTIONS } from '../interaction-attrs/settings-scope';
import {
  type SettingScopeKind,
  settingScopeLabel,
  settingScopeState,
  settingScopeWhere,
  settingValueText,
} from '../setting-scopes';

const ICONS: Record<SettingScopeKind, { icon: IconNode; name: string }> = {
  shared: { icon: Users, name: 'users' },
  local: { icon: Laptop, name: 'laptop' },
  global: { icon: MonitorSmartphone, name: 'monitor-smartphone' },
  browser: { icon: AppWindow, name: 'app-window' },
  builtin: { icon: Package, name: 'package' },
};
const TONES: Record<SettingScopeKind, 'info' | 'warning' | 'neutral'> = {
  shared: 'info',
  local: 'warning',
  global: 'neutral',
  browser: 'neutral',
  builtin: 'neutral',
};

export type SettingScopeControlProps = {
  /** The setting's visible name, for the chip's accessible name ("Time zone"). */
  label: string;
  /** This machine's name for `Only on …` and `All projects on …`; `this machine` when unknown. */
  machine?: string;
  /** The value cannot change right now, such as while a save runs. */
  disabled?: boolean;
} & (
  | {
      /** A core setting's provenance from the registry (HS2-Y3D3SW). */
      provenance: SettingProvenance;
      browser?: never;
    }
  | {
      /** A setting stored only in this browser: a chip with nothing to choose. */
      browser: true;
      provenance?: never;
    }
);

function scopeIcon(kind: SettingScopeKind) {
  const { icon, name } = ICONS[kind];
  return <LucideIcon icon={icon} name={name} />;
}

/**
 * A scope's chip face (icon, tone and text), shared with views that show where an entry comes from without
 * the chip's menu, such as Settings › Ticket guidance (HS2-6HNKGA).
 */
export function settingScopeBadge(kind: SettingScopeKind, text: string, title: string) {
  return (
    <Badge tone={TONES[kind]} appearance="outline" size="compact" icon={scopeIcon(kind)} title={title}>
      {text}
    </Badge>
  );
}

/**
 * One settings row's scope line (HS2-8D5S9E, HS2-BDW1BN concept A): a chip naming the scope that
 * supplies the value, which opens a menu of only the scopes the setting allows, each naming where it is
 * stored. An overridden value shows `Overrides <wider scope> (<value>)` and an inline Reset. A
 * browser-only setting shows a plain `This browser` chip. Until Kerf fields take a label accessory
 * (KF-CTDQ42) the line sits under the control's hint.
 */
export function SettingScopeControl(props: SettingScopeControlProps) {
  const { label, machine, disabled = false } = props;
  if (props.browser)
    return (
      <Row gap="xs" vAlign="middle" wrap rootAttributes={{ 'data-setting-scope': 'browser' }}>
        {settingScopeBadge('browser', settingScopeLabel('browser'), settingScopeWhere('browser'))}
      </Row>
    );
  const provenance = props.provenance,
    state = settingScopeState(provenance),
    chipText = `${state.inherited ? 'From ' : ''}${settingScopeLabel(state.kind, machine)}`,
    key = provenance.key,
    target = (scope: SettingScope) => ({ 'data-setting-key': key, 'data-setting-scope': scope }),
    resetTo = state.overrides ? settingScopeLabel(state.overrides.scope, machine) : settingScopeLabel('builtin'),
    settable = state.kind !== 'builtin' && !state.inherited,
    items: PopupMenuEntry[] = [
      { kind: 'heading', label: settable ? 'Store this setting in' : 'Set a value for' },
      ...provenance.scopes.map((scope) => ({
        kind: 'radio' as const,
        label: settingScopeLabel(scope, machine),
        description: settingScopeWhere(scope, machine),
        icon: scopeIcon(scope),
        action: SETTINGS_SCOPE_ACTIONS.moveSettingScope.value,
        checked: settable && scope === provenance.source,
        attributes: target(scope),
      })),
      ...(settable
        ? [
            { kind: 'divider' as const },
            {
              label: `Reset to ${resetTo}`,
              icon: <LucideIcon icon={RotateCcw} name="rotate-ccw" />,
              action: SETTINGS_SCOPE_ACTIONS.resetSettingScope.value,
              attributes: target(provenance.source!),
            },
          ]
        : []),
    ];
  return (
    <Row gap="xs" vAlign="middle" wrap rootAttributes={{ 'data-setting-scope': state.kind, 'data-setting-key': key }}>
      <PopupMenu
        label={`${label} Storage: ${chipText}`}
        triggerContent={settingScopeBadge(state.kind, chipText, settingScopeWhere(state.kind, machine))}
        placement="bottom-start"
        disabled={disabled}
        items={items}
      />
      {state.overrides && (
        <>
          <Text tone="quiet" size="compact" flush>
            {`Overrides ${settingScopeLabel(state.overrides.scope, machine)} (${settingValueText(state.overrides.value)})`}
          </Text>
          <Button
            size="compact"
            emphasis="plain"
            disabled={disabled}
            icon={<LucideIcon icon={RotateCcw} name="rotate-ccw" />}
            action={SETTINGS_SCOPE_ACTIONS.resetSettingScope.value}
            ariaLabel={`Reset ${label} to ${resetTo}`}
            rootAttributes={target(provenance.source!)}
          >
            Reset
          </Button>
        </>
      )}
    </Row>
  );
}
