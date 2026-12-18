/**
 * The effective-first settings scope chip's model (HS2-8D5S9E, part of HS2-BDW1BN concept A): which scope
 * supplies a setting's value, how each scope is named and where it is stored, and which writes a scope
 * move or a Reset makes. Pure, so the chip, its demo and the settings views share one vocabulary.
 *
 * Scope names follow the approved design: say who a value affects, not the file (HS2-8SNGHH wording).
 */
import type { SettingProvenance, SettingScope } from './api';

/** What a chip can name: a core layer, this browser's own storage, or the built-in default. */
export type SettingScopeKind = SettingScope | 'browser' | 'builtin';

/** Precedence order, widest first: a later layer overrides an earlier one. */
export const SETTING_SCOPE_ORDER: readonly SettingScope[] = ['global', 'shared', 'local'];

const machineName = (machine?: string) => machine?.trim() || 'this machine';

/** The person-facing name of a scope (`Shared with project`, `Only on studio-mac`, …). */
export function settingScopeLabel(kind: SettingScopeKind, machine?: string): string {
  switch (kind) {
    case 'shared':
      return 'Shared with project';
    case 'local':
      return `Only on ${machineName(machine)}`;
    case 'global':
      return `All projects on ${machineName(machine)}`;
    case 'browser':
      return 'This browser';
    case 'builtin':
      return 'Built-in default';
    default:
      return kind satisfies never;
  }
}

/** Where a scope stores its value, as the menu explains it. */
export function settingScopeWhere(kind: SettingScopeKind, machine?: string): string {
  switch (kind) {
    case 'shared':
      return '.hotsheet2/settings.json, committed';
    case 'local':
      return '.hotsheet2/settings.local.json, not committed';
    case 'global':
      return `~/.hotsheet2/settings.json on ${machineName(machine)}`;
    case 'browser':
      return 'This browser only';
    case 'builtin':
      return 'Hot Sheet default';
    default:
      return kind satisfies never;
  }
}

const rank = (scope: SettingScope) => SETTING_SCOPE_ORDER.indexOf(scope);

/** What the chip shows for one registered setting. */
export interface SettingScopeState {
  /** The scope that supplies the value. */
  readonly kind: SettingScopeKind;
  /**
   * The value comes from a wider layer than the setting's own default scope, so no value is set here
   * (for example `From All projects on studio-mac`).
   */
  readonly inherited: boolean;
  /** The next wider layer the source overrides, and its value, when it has one. */
  readonly overrides?: { readonly scope: SettingScope; readonly value: unknown };
}

export function settingScopeState(provenance: SettingProvenance): SettingScopeState {
  const source = provenance.source;
  if (!source) return { kind: 'builtin', inherited: false };
  const wider = SETTING_SCOPE_ORDER.slice(0, rank(source))
    .filter((scope) => provenance.layers[scope] !== null && provenance.layers[scope] !== undefined)
    .at(-1);
  return {
    kind: source,
    inherited: rank(source) < rank(provenance.default_scope),
    ...(wider ? { overrides: { scope: wider, value: provenance.layers[wider] } } : {}),
  };
}

/** The writes one menu choice makes. */
export interface SettingScopeWrites {
  /** Write the effective value to this scope. */
  readonly set?: SettingScope;
  /** Remove the value from this scope. */
  readonly unset?: SettingScope;
}

/**
 * Store the setting in `target` (HS2-8D5S9E). The effective value is written there. When the current
 * source is narrower than the target it is removed, so the new value takes effect; a wider source is
 * kept, because it still serves other projects or teammates and the new value overrides it here.
 * Choosing the current source writes nothing.
 */
export function planSettingScopeMove(provenance: SettingProvenance, target: SettingScope): SettingScopeWrites {
  const source = provenance.source;
  if (!provenance.scopes.includes(target) || source === target) return {};
  if (source && rank(source) > rank(target)) return { set: target, unset: source };
  return { set: target };
}

/** Reset: remove the value from its source, so the next wider layer or the built-in default applies. */
export function planSettingScopeReset(provenance: SettingProvenance): SettingScopeWrites {
  return provenance.source && provenance.scopes.includes(provenance.source) ? { unset: provenance.source } : {};
}

/** A compact rendering of a setting value for an `Overrides … (value)` note. */
export function settingValueText(value: unknown): string {
  if (value === true) return 'On';
  if (value === false) return 'Off';
  if (typeof value === 'string') return value;
  if (typeof value === 'number') return String(value);
  return 'set';
}

/** Registered keys the settings views show scope chips for (HS2-KGAA88, the HS2-Y3D3SW registry). */
export const AUTO_GROUP_NEW_TICKETS_KEY = 'auto_group_new_tickets';
export const TIME_ZONE_KEY = 'time_zone';
export const TRASH_CLEANUP_DAYS_KEY = 'trash_cleanup_days';
/** The keys Project Settings › General reads provenance for. */
export const PROJECT_GENERAL_SCOPED_KEYS: readonly string[] = [TIME_ZONE_KEY];
/** The keys Project Settings › Automation reads provenance for: its built-in rule (HS2-Q60S9A). */
export const AUTOMATION_SCOPED_KEYS: readonly string[] = [AUTO_GROUP_NEW_TICKETS_KEY];
/** Project Settings › Terminals: shell history is personal, this machine or all its projects (HS2-BDW1BN). */
export const TERMINAL_SHELL_HISTORY_KEY = 'terminal.inherit_global_shell_history';
export const TERMINALS_SCOPED_KEYS: readonly string[] = [TERMINAL_SHELL_HISTORY_KEY];
/** Project Settings › Permissions: the automatic decision, stored only on this machine (HS2-BDW1BN). */
export const PERMISSION_AUTOMATION_KEY = 'permissions.automation';
export const PERMISSIONS_SCOPED_KEYS: readonly string[] = [PERMISSION_AUTOMATION_KEY];
/**
 * Project Settings › Project guidance: whether opening a project updates Hot Sheet's generated AI tool files
 * (HS2-K99RB5). An app setting (every project on this machine) with a per-project override on this machine.
 */
export const REFRESH_ON_OPEN_KEY = 'ai_setup.refresh_on_open';
export const GUIDANCE_SCOPED_KEYS: readonly string[] = [REFRESH_ON_OPEN_KEY];
export type RefreshOnOpen = 'automatic' | 'ask' | 'off';
export const REFRESH_ON_OPEN_CHOICES: readonly { value: RefreshOnOpen; label: string }[] = [
  { value: 'automatic', label: 'Automatically' },
  { value: 'ask', label: 'Ask First' },
  { value: 'off', label: 'Never' },
];
export function isRefreshOnOpen(value: unknown): value is RefreshOnOpen {
  return value === 'automatic' || value === 'ask' || value === 'off';
}
/** The effective mode a provenance names; automatic when nothing (or nothing valid) sets it. */
export function refreshOnOpenMode(provenance: SettingProvenance | undefined): RefreshOnOpen {
  const value = provenance?.effective ?? provenance?.built_in;
  return isRefreshOnOpen(value) ? value : 'automatic';
}
/** The toast after a write to the committed shared settings (HS2-BDW1BN: toast after a shared write). */
export const SHARED_SETTING_WRITE_TOAST = 'Saved to Shared with project. Teammates get it after you commit and push.';
