import { foregroundColor, uiColor } from '@kerfjs/ui/css-values';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuEntry, type PopupMenuItem } from '@kerfjs/ui/popup-menu';
import {
  Archive,
  ArchiveRestore,
  BadgeCheck,
  CircleDot,
  CircleX,
  ClipboardCopy,
  Clock3,
  Copy,
  Flag,
  Gauge,
  GitBranch,
  Group,
  type IconNode,
  Plus,
  RotateCcw,
  Shapes,
  Sparkles,
  SquareArrowOutUpRight,
  Star,
  Tag,
  Tags,
  Trash2,
  Ungroup,
  XCircle,
} from 'lucide';

import { contextMenuAnchor } from '../context-menu-position';
import { featureAttribute, type FeatureId } from '../feature-areas';
import { DEFAULT_TICKET_CATEGORIES } from './category-presentation';
import type { TicketStatus } from './status-badge';
import { getPriorityPresentation, type TicketPriority } from './ticket-row';
import { TICKET_STATUS_CHOICES } from './ticket-status-menu';

interface TicketContextAction {
  action: string;
  icon: IconNode;
  iconName: string;
  danger?: boolean;
}

const OPEN_TICKET_CONTEXT_ACTION: TicketContextAction = {
    action: 'Open ticket',
    icon: SquareArrowOutUpRight,
    iconName: 'square-arrow-out-up-right',
  },
  TOGGLE_UP_NEXT_CONTEXT_ACTION: TicketContextAction = { action: 'Toggle Up Next', icon: Star, iconName: 'star' };

export const TICKET_CONTEXT_ACTIONS: readonly TicketContextAction[] = [
  OPEN_TICKET_CONTEXT_ACTION,
  { action: 'Change category', icon: Shapes, iconName: 'shapes' },
  { action: 'Change priority', icon: Gauge, iconName: 'gauge' },
  { action: 'Change Status', icon: CircleDot, iconName: 'circle-dot' },
  TOGGLE_UP_NEXT_CONTEXT_ACTION,
  { action: 'Add tag', icon: Tag, iconName: 'tag' },
  { action: 'Remove tag', icon: Tags, iconName: 'tags' },
  { action: 'Duplicate ticket', icon: Copy, iconName: 'copy' },
  { action: 'Create follow-up', icon: GitBranch, iconName: 'git-branch' },
  { action: 'Move to Backlog', icon: Clock3, iconName: 'clock-3' },
  { action: 'Archive ticket', icon: Archive, iconName: 'archive' },
  { action: 'Delete ticket', icon: Trash2, iconName: 'trash-2', danger: true },
];

export const COMPLETED_TICKET_CONTEXT_ACTIONS = [
  { action: 'Verify ticket', label: 'Verified', icon: BadgeCheck, iconName: 'badge-check' },
  // The caller offers it only while the Not Working reports feature is on (HS2-3GJZGG, HS2-0F8V45).
  { action: 'Report not working', label: 'Not Working…', icon: CircleX, iconName: 'circle-x', feature: 'not-working' },
] as const;

export const RESTORE_TICKET_CONTEXT_ACTION = {
  action: 'Restore ticket',
  label: 'Restore from Trash',
  icon: ArchiveRestore,
  iconName: 'archive-restore',
} as const;

export const REOPEN_TICKET_CONTEXT_ACTION = {
  action: 'Reopen ticket',
  label: 'Reopen Ticket',
  icon: RotateCcw,
  iconName: 'rotate-ccw',
} as const;

export const REOPEN_SELECTED_TICKETS_CONTEXT_ACTION = {
  ...REOPEN_TICKET_CONTEXT_ACTION,
  action: 'Reopen selected tickets',
  label: 'Reopen Tickets',
} as const;

export const CLOSE_TICKET_CONTEXT_ACTION = {
  action: 'Close ticket',
  label: 'Close ticket…',
  icon: XCircle,
  iconName: 'x-circle',
} as const;

export const SET_MILESTONE_CONTEXT_ACTION = {
  action: 'Set milestone',
  label: 'Set Milestone…',
  icon: Flag,
  iconName: 'flag',
} as const;

export const COPY_TICKET_IDS_CONTEXT_ACTION = {
  action: 'Copy ticket IDs',
  icon: ClipboardCopy,
  iconName: 'clipboard-copy',
} as const;

function contextEntry(
  item: { action: string; label?: string; icon: IconNode; iconName: string; danger?: boolean; feature?: FeatureId },
  disabled = false,
  disabledTitle?: string,
): PopupMenuItem {
  return {
    label: item.label ?? item.action,
    tone: item.danger ? 'danger' : 'default',
    disabled,
    disabledReason: disabled
      ? (disabledTitle ?? 'One or more selected ticket providers do not support updates.')
      : undefined,
    icon: (
      <LucideIcon
        size="s"
        icon={item.icon}
        name={item.iconName}
        color={item.danger ? uiColor('danger-on-quiet') : uiColor('neutral-on-quiet')}
      />
    ),
    attributes: { 'data-context-action': item.action, ...(item.feature ? featureAttribute(item.feature) : {}) },
  };
}

const PRIORITIES: readonly { value: TicketPriority; label: string }[] = [
  { value: 'urgent', label: 'Urgent' },
  { value: 'high', label: 'High' },
  { value: 'default', label: 'Default' },
  { value: 'low', label: 'Low' },
];
function metadataSubmenu({
  field,
  label,
  icon,
  iconName,
  choices,
  selected,
  disabled = false,
}: {
  field: 'category' | 'priority' | 'status';
  label: string;
  icon: IconNode;
  iconName: string;
  choices: readonly {
    value: string;
    label: string;
    icon?: IconNode;
    iconName?: string;
    color?: string;
    separatorBefore?: boolean;
  }[];
  selected?: string;
  disabled?: boolean;
}): PopupMenuItem {
  return {
    label,
    disabled,
    disabledReason: disabled ? 'One or more selected ticket providers do not support updates.' : undefined,
    icon: <LucideIcon size="s" icon={icon} name={iconName} color={uiColor('neutral-on-quiet')} />,
    // PopupMenu submenus hold items only, so a choice's `separatorBefore` has no counterpart here
    // (Kerf gap KF-7KR1BC).
    submenu: choices.map((choice) => ({
      label: choice.label,
      value: choice.value,
      checked: choice.value === selected,
      icon:
        choice.icon && choice.iconName ? (
          <LucideIcon
            size="s"
            icon={choice.icon}
            name={choice.iconName}
            color={choice.color ? foregroundColor(choice.color) : uiColor('neutral-on-quiet')}
          />
        ) : undefined,
      attributes: { 'data-context-field': field, 'data-context-value': choice.value },
    })),
  };
}

/** The value a New Group… submenu choice reports; no group can have an empty name. */
export const NEW_TICKET_GROUP_CHOICE = '';
/**
 * The value the Automatic submenu choice reports (HS2-4C32A0). Group names are trimmed and ids are
 * base32, so no group can be stored with a leading space.
 */
export const AUTOMATIC_TICKET_GROUP_CHOICE = ' automatic';

/** What the ticket menu offers for groups (HS2-TX17CM). */
export interface TicketGroupMenuModel {
  /** Existing groups in the project, sorted by name: each stored value and its menu label (HS2-9KZSD4). */
  groups: readonly { id: string; label: string }[];
  /** The stored value of the one group every target ticket is in, shown checked. */
  current?: string;
  /** Some target ticket is in a group, so Remove from Group applies. */
  removable: boolean;
  /** Why grouping is unavailable for the targets, such as a provider without group support. */
  disabledReason?: string;
  /** An Automatic request is already running, so another one waits (HS2-4C32A0). */
  automaticBusy?: boolean;
  /** Offer the Automatic choice; false while the Automatic ticket grouping feature is off (HS2-3GJZGG). */
  automatic?: boolean;
}

export const ADD_TO_GROUP_CONTEXT_ACTION = { label: 'Add to Group', icon: Group, iconName: 'group' } as const;
export const REMOVE_FROM_GROUP_CONTEXT_ACTION = {
  action: 'Remove from group',
  label: 'Remove from Group',
  icon: Ungroup,
  iconName: 'ungroup',
  feature: 'ticket-groups',
} as const;

/**
 * **Add to Group ›**: New Group… and Automatic first (HS2-TX17CM, HS2-4C32A0), then a divider, then
 * the existing groups.
 */
function groupSubmenu(model: TicketGroupMenuModel): PopupMenuItem {
  const disabled = Boolean(model.disabledReason);
  return {
    label: ADD_TO_GROUP_CONTEXT_ACTION.label,
    disabled,
    disabledReason: model.disabledReason,
    icon: (
      <LucideIcon
        size="s"
        icon={ADD_TO_GROUP_CONTEXT_ACTION.icon}
        name={ADD_TO_GROUP_CONTEXT_ACTION.iconName}
        color={uiColor('neutral-on-quiet')}
      />
    ),
    // The caller passes a group model only while Ticket groups is on (HS2-3GJZGG, HS2-0F8V45).
    attributes: { 'data-context-submenu': 'group', ...featureAttribute('ticket-groups') },
    submenu: [
      {
        label: 'New Group…',
        icon: <LucideIcon size="s" icon={Plus} name="plus" color={uiColor('neutral-on-quiet')} />,
        attributes: {
          'data-context-group': NEW_TICKET_GROUP_CHOICE,
          'data-context-group-new': 'true',
          ...featureAttribute('ticket-groups'),
        },
      },
      ...(model.automatic === false
        ? []
        : [
            {
              label: 'Automatic',
              disabled: model.automaticBusy === true,
              disabledReason: model.automaticBusy === true ? 'The AI is already choosing a group.' : undefined,
              icon: <LucideIcon size="s" icon={Sparkles} name="sparkles" color={uiColor('neutral-on-quiet')} />,
              attributes: {
                'data-context-group': AUTOMATIC_TICKET_GROUP_CHOICE,
                'data-context-group-automatic': 'true',
                'data-feature': 'auto-grouping',
              },
            } satisfies PopupMenuItem,
          ]),
      ...(model.groups.length ? [{ kind: 'divider' } as const] : []),
      ...model.groups.map((group): PopupMenuItem => ({
        label: group.label,
        checked: group.id === model.current,
        attributes: { 'data-context-group': group.id },
      })),
    ],
  };
}

export interface TicketRowContextMenuProps {
  x: number;
  y: number;
  category?: string;
  priority?: TicketPriority;
  status?: TicketStatus;
  upNextEligible?: boolean;
  /** Why the targets' providers cannot change Up Next (HS2-Y32T8A); the entry stays, disabled with it. */
  upNextDisabledReason?: string;
  hideUpNext?: boolean;
  /** HS2-9WXBGF: why Duplicate is unavailable, such as a menu outside the ticket list; absent enables it. */
  duplicateDisabledReason?: string;
  verifyAction?: boolean;
  notWorkingAction?: boolean;
  reopenAction?: boolean;
  bulkReopenAction?: boolean;
  closeAction?: boolean;
  selectionCount?: number;
  canBulkUpdate?: boolean;
  canCreateFollowUp?: boolean;
  milestone?: { disabledReason?: string };
  allInBacklog?: boolean;
  allInArchive?: boolean;
  allInTrash?: boolean;
  /** Group choices for the targets; absent hides the group entries (HS2-TX17CM). */
  group?: TicketGroupMenuModel;
}

/** Shadow-DOM-safe containment check for capture-phase context-menu dismissal. */
export function eventTargetsContextMenu(
  event: { composedPath(): unknown[] },
  selector = '[data-context-menu="ticket"]',
): boolean {
  return event.composedPath().some((node) => {
    const candidate = node as { matches?: (value: string) => boolean };
    return typeof candidate.matches === 'function' && candidate.matches(selector);
  });
}

export function TicketRowContextMenu({
  x,
  y,
  category,
  priority,
  status,
  upNextEligible = true,
  upNextDisabledReason,
  hideUpNext = false,
  duplicateDisabledReason,
  verifyAction = false,
  notWorkingAction = false,
  reopenAction = false,
  bulkReopenAction = false,
  closeAction = false,
  selectionCount = 1,
  canBulkUpdate = true,
  canCreateFollowUp = false,
  milestone,
  allInBacklog = false,
  allInArchive = false,
  allInTrash = false,
  group,
}: TicketRowContextMenuProps) {
  const priorityChoices = PRIORITIES.map((choice) => {
    const option = getPriorityPresentation(choice.value);
    return { ...choice, icon: option.icon, iconName: option.name, color: option.color };
  });
  const entries: PopupMenuEntry[] = [];
  if (allInTrash) entries.push(contextEntry(RESTORE_TICKET_CONTEXT_ACTION, !canBulkUpdate), { kind: 'divider' });
  if (bulkReopenAction) {
    entries.push(
      contextEntry(
        REOPEN_SELECTED_TICKETS_CONTEXT_ACTION,
        !canBulkUpdate || Boolean(upNextDisabledReason),
        upNextDisabledReason,
      ),
      { kind: 'divider' },
    );
  } else if (reopenAction) {
    entries.push(contextEntry(REOPEN_TICKET_CONTEXT_ACTION, !canBulkUpdate), { kind: 'divider' });
  }
  if (verifyAction || notWorkingAction) {
    if (verifyAction) entries.push(contextEntry(COMPLETED_TICKET_CONTEXT_ACTIONS[0]));
    if (notWorkingAction) entries.push(contextEntry(COMPLETED_TICKET_CONTEXT_ACTIONS[1]));
    entries.push({ kind: 'divider' });
  }
  // Keep the Up Next toggle at the top of the first action section (HS2-R3ZS3V).
  if (upNextEligible && !hideUpNext)
    entries.push(
      contextEntry(
        TOGGLE_UP_NEXT_CONTEXT_ACTION,
        !canBulkUpdate || Boolean(upNextDisabledReason),
        upNextDisabledReason,
      ),
    );
  // "Open ticket" opens one ticket; the copy action follows the full selection (HS2-F0XZAX).
  if (selectionCount <= 1) entries.push(contextEntry(OPEN_TICKET_CONTEXT_ACTION));
  entries.push(
    contextEntry({
      ...COPY_TICKET_IDS_CONTEXT_ACTION,
      label: selectionCount <= 1 ? 'Copy ticket ID' : 'Copy ticket IDs',
    }),
    { kind: 'divider' },
  );
  if (milestone)
    entries.push(
      contextEntry(SET_MILESTONE_CONTEXT_ACTION, Boolean(milestone.disabledReason), milestone.disabledReason),
    );
  if (group) {
    entries.push(groupSubmenu(group));
    if (group.removable)
      entries.push(contextEntry(REMOVE_FROM_GROUP_CONTEXT_ACTION, Boolean(group.disabledReason), group.disabledReason));
  }
  entries.push(
    metadataSubmenu({
      field: 'category',
      label: 'Change category',
      icon: Shapes,
      iconName: 'shapes',
      choices: DEFAULT_TICKET_CATEGORIES,
      selected: category,
      disabled: !canBulkUpdate,
    }),
    metadataSubmenu({
      field: 'priority',
      label: 'Change priority',
      icon: Gauge,
      iconName: 'gauge',
      choices: priorityChoices,
      selected: priority,
      disabled: !canBulkUpdate,
    }),
    metadataSubmenu({
      field: 'status',
      label: 'Change Status',
      icon: CircleDot,
      iconName: 'circle-dot',
      choices: TICKET_STATUS_CHOICES,
      selected: status,
      disabled: !canBulkUpdate,
    }),
  );
  entries.push({ kind: 'divider' });
  if (closeAction) entries.push(contextEntry(CLOSE_TICKET_CONTEXT_ACTION), { kind: 'divider' });
  for (const item of TICKET_CONTEXT_ACTIONS.slice(5)) {
    if (item.action === 'Create follow-up' && (selectionCount !== 1 || !canCreateFollowUp)) continue;
    const alreadyThere =
      (item.action === 'Move to Backlog' && allInBacklog) || (item.action === 'Archive ticket' && allInArchive);
    const duplicateBlocked = item.action === 'Duplicate ticket' ? duplicateDisabledReason : undefined;
    entries.push(
      contextEntry(
        item,
        alreadyThere || duplicateBlocked !== undefined || (!canBulkUpdate && item.action !== 'Duplicate ticket'),
        alreadyThere
          ? `Every selected ticket is already in ${allInBacklog ? 'Backlog' : 'Archive'}.`
          : duplicateBlocked,
      ),
    );
  }
  return (
    <PopupMenu
      context
      anchor={contextMenuAnchor(x, y)}
      label="Ticket Actions"
      rootAttributes={{ 'data-context-menu': 'ticket' }}
      items={entries}
    />
  );
}
