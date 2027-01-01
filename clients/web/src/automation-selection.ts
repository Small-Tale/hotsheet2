import type { AutomationBuiltInRule, AutomationRule } from './api';

/**
 * Project Settings › Automation's selection (HS2-549969): the settings page id it is kept under, and the
 * ids its rows select by. Hot Sheet's built-in rules and the project's own rules share one list, so each
 * id carries its kind (`built-in:<id>`, `rule:<id>`), as Devices and Notifications do (HS2-JK2XD0).
 * The Group new tickets row is a project setting with its own Switch and scope control; it is not selected.
 */
export const AUTOMATION_SETTINGS_PAGE = 'automation';

export type AutomationSelectionKind = 'built-in' | 'rule';

export interface AutomationSelectionItem {
  readonly kind: AutomationSelectionKind;
  readonly id: string;
}

export function automationSelectionId(kind: AutomationSelectionKind, id: string): string {
  return `${kind}:${id}`;
}

/** The kind and rule id a selection id names, or undefined for an id of neither kind. */
export function automationSelectionItem(selectionId: string): AutomationSelectionItem | undefined {
  const colon = selectionId.indexOf(':'),
    kind = selectionId.slice(0, colon),
    id = selectionId.slice(colon + 1);
  if (colon < 0 || !id || (kind !== 'built-in' && kind !== 'rule')) return undefined;
  return { kind, id };
}

/** The page's selectable ids in display order: the built-in rules, then the project's own. */
export function automationSelectionIds(
  builtIns: readonly AutomationBuiltInRule[] | undefined,
  rules: readonly AutomationRule[] | undefined,
): string[] {
  return [
    ...(builtIns ?? []).map((rule) => automationSelectionId('built-in', rule.id)),
    ...(rules ?? []).map((rule) => automationSelectionId('rule', rule.id)),
  ];
}

/** One selected rule as its menu needs it. */
export interface AutomationSelectedRule {
  readonly kind: AutomationSelectionKind;
  readonly id: string;
  readonly name: string;
  readonly enabled: boolean;
}

/** The listed rules a selection names, in display order; ids no longer listed drop out. */
export function automationSelectedRules(
  selectedIds: readonly string[],
  builtIns: readonly AutomationBuiltInRule[] | undefined,
  rules: readonly AutomationRule[] | undefined,
): AutomationSelectedRule[] {
  const selected = new Set(selectedIds);
  return [
    ...(builtIns ?? []).map((rule) => ({
      kind: 'built-in' as const,
      id: rule.id,
      name: rule.name,
      enabled: rule.enabled,
    })),
    ...(rules ?? []).map((rule) => ({ kind: 'rule' as const, id: rule.id, name: rule.name, enabled: rule.enabled })),
  ].filter((rule) => selected.has(automationSelectionId(rule.kind, rule.id)));
}

/** Split selection ids into built-in and project rule ids, for Turn On / Turn Off's two writes. */
export function automationIdsByKind(selectionIds: readonly string[]): { builtIns: string[]; rules: string[] } {
  const builtIns: string[] = [],
    rules: string[] = [];
  for (const selectionId of selectionIds) {
    const item = automationSelectionItem(selectionId);
    if (item?.kind === 'built-in') builtIns.push(item.id);
    else if (item) rules.push(item.id);
  }
  return { builtIns, rules };
}
