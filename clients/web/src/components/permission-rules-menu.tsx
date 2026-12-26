import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuEntry } from '@kerfjs/ui/popup-menu';
import { Clock3, Copy, Pencil, Pin, ShieldCheck, ShieldX, Trash2 } from 'lucide';

import { contextMenuAnchor } from '../context-menu-position';
import { NOTIFICATIONS_AND_LINKS_ACTIONS } from '../interaction-attrs/notifications-and-links';
import { type PermissionRule, permissionRuleKey } from '../permission-notifications';
import { SETTINGS_SELECTION_MENU_SURFACE } from '../settings-selection-state';

/** Where a remembered answer is listed: the page's three most recent answers, or the all-answers dialog. */
export type PermissionRulesSurface = 'preview' | 'dialog';

/**
 * The settings page id Project Settings › Permissions' recent remembered answers are selected under
 * (HS2-KEMJYW). It is the Permissions category itself, so the workspace toolbar's "…" acts on it.
 */
export const PERMISSION_RULES_SETTINGS_PAGE = 'permissions';

/**
 * The selection page id of the all-answers dialog (HS2-KEMJYW). The dialog is modal, so its own "…"
 * opens the selection menu in place of the workspace toolbar's.
 */
export const PERMISSION_RULES_DIALOG_PAGE = 'permission-answers';

/** The selection page id a surface's answers are kept under. */
export function permissionRulesPage(surface: PermissionRulesSurface): string {
  return surface === 'preview' ? PERMISSION_RULES_SETTINGS_PAGE : PERMISSION_RULES_DIALOG_PAGE;
}

/** The surface a selection page id belongs to, or undefined for any other page. */
export function permissionRulesSurfaceOf(page: string): PermissionRulesSurface | undefined {
  return page === PERMISSION_RULES_SETTINGS_PAGE
    ? 'preview'
    : page === PERMISSION_RULES_DIALOG_PAGE
      ? 'dialog'
      : undefined;
}

/**
 * The remembered answers selection menu (HS2-KEMJYW), opened by right-click, Shift+F10 or the keyboard
 * menu key on a row, the workspace toolbar's "…" (the page's recent answers), or the dialog's own "…"
 * (all answers). Its verbs are the bulk verbs the surfaces already had (HS2-JK2XD0, beta lock): copy the
 * selected actions, edit one answer's match, allow or deny, change how long the answers are remembered,
 * and delete, which asks for confirmation in the surface. An orchestrator answer keeps its decision and
 * lifetime and matches its key exactly (HS2-XHQ1EH), so it can only be copied or deleted.
 */
export function PermissionRulesMenu({
  x,
  y,
  selected,
  surface,
}: {
  x: number;
  y: number;
  /** The selected answers, newest first. */
  selected: readonly PermissionRule[];
  surface: PermissionRulesSurface;
}) {
  const [only] = selected,
    single = selected.length === 1 && only !== undefined,
    editKey = single && only.exact_action && !only.orchestrator ? permissionRuleKey(only) : undefined,
    changeable = !selected.some((rule) => rule.orchestrator),
    attributes = { 'data-permission-selection-surface': surface };
  const items: PopupMenuEntry[] = [
    {
      label: 'Copy Selected Actions',
      action: NOTIFICATIONS_AND_LINKS_ACTIONS.copySelectedPermissionRuleActions.value,
      icon: <LucideIcon icon={Copy} name="copy" />,
      disabled: !selected.some((rule) => rule.exact_action),
      attributes,
    },
    {
      label: 'Edit Match',
      action: NOTIFICATIONS_AND_LINKS_ACTIONS.openPermissionRuleEditor.value,
      icon: <LucideIcon icon={Pencil} name="pencil" />,
      disabled: !editKey,
      attributes: { ...attributes, 'data-rule-key': editKey ?? '' },
    },
    { kind: 'divider' },
    {
      label: 'Allow Selected',
      action: NOTIFICATIONS_AND_LINKS_ACTIONS.editSelectedPermissionRules.value,
      icon: <LucideIcon icon={ShieldCheck} name="shield-check" />,
      disabled: !changeable,
      attributes: { ...attributes, 'data-decision': 'allow' },
    },
    {
      label: 'Deny Selected',
      action: NOTIFICATIONS_AND_LINKS_ACTIONS.editSelectedPermissionRules.value,
      icon: <LucideIcon icon={ShieldX} name="shield-x" />,
      disabled: !changeable,
      attributes: { ...attributes, 'data-decision': 'deny' },
    },
    { kind: 'divider' },
    {
      label: 'Remember Until Hot Sheet Restarts',
      action: NOTIFICATIONS_AND_LINKS_ACTIONS.changeSelectedPermissionRuleScope.value,
      icon: <LucideIcon icon={Clock3} name="clock-3" />,
      disabled: !changeable,
      attributes: { ...attributes, 'data-scope': 'session' },
    },
    {
      label: 'Set Selected to Persistent',
      action: NOTIFICATIONS_AND_LINKS_ACTIONS.changeSelectedPermissionRuleScope.value,
      icon: <LucideIcon icon={Pin} name="pin" />,
      disabled: !changeable,
      attributes: { ...attributes, 'data-scope': 'always' },
    },
    { kind: 'divider' },
    {
      label: 'Delete Selected',
      action: NOTIFICATIONS_AND_LINKS_ACTIONS.requestDeleteSelectedPermissionRules.value,
      tone: 'danger',
      icon: <LucideIcon icon={Trash2} name="trash-2" />,
      attributes,
    },
  ];
  return (
    <PopupMenu
      context
      anchor={contextMenuAnchor(x, y)}
      label={single ? `Actions for ${only.tool}` : `Actions for ${String(selected.length)} Selected Answers`}
      // The shell reveals and dismisses this menu as its settings selection surface.
      rootAttributes={{
        'data-context-menu': SETTINGS_SELECTION_MENU_SURFACE,
        'data-permission-rules-menu': '',
        'data-permission-selection-surface': surface,
      }}
      items={items}
    />
  );
}
