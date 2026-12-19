import { Button } from '@kerfjs/ui/button';
import { Chip } from '@kerfjs/ui/chip';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';
import { ListInsetText } from '@kerfjs/ui/list-inset-text';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Row } from '@kerfjs/ui/row';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { Text } from '@kerfjs/ui/text';
import { FolderKanban, FolderSync } from 'lucide';

import type { ContextMenuPosition } from '../context-menu-position';
import { SETTINGS_SELECTION_ACTIONS } from '../interaction-attrs/settings-selection';
import { TICKET_GROUP_SETTINGS_ACTIONS } from '../interaction-attrs/ticket-groups';
import type { CheckoutGroupSummary } from '../server-response-parsers';
import { TICKET_GROUP_BUSY_REASON } from '../ticket-group-state';
import { SettingsItemList } from './settings-item-list';
import { TicketGroupSettingsMenu } from './ticket-group-settings-menu';

/** The settings page id Ticket groups' selection is kept under (HS2-BR75V8). */
export const TICKET_GROUP_SETTINGS_PAGE = 'groups';

export interface TicketGroupSettingsProps {
  /** Every registry group of the project, empty ones included; undefined until the first read answers. */
  groups?: readonly CheckoutGroupSummary[];
  /** A failed read's message, shown with the last list. */
  error?: string;
  /** While a merge or delete runs, its groups are busy and every group action waits (HS2-4RBNTY). */
  busyGroups?: readonly string[];
  /** Why Merge and Delete wait while any project's group change runs (HS2-1S8MTK). Defaults to this
   * project's reason while its own `busyGroups` run. */
  busyReason?: string;
  /** The selected groups' ids (HS2-BR75V8). */
  selectedIds?: readonly string[];
  /** The open selection menu's anchor (HS2-CK4088, HS2-D66S3D); absent while it is closed. */
  menu?: ContextMenuPosition;
  /** Why the last Migrate Groups… failed (HS2-9MDX5N); shown below the legacy-group notice. */
  migrationError?: string;
}

/** The short id a duplicate name shows to tell its groups apart (the design's "01M7P6A"). */
export function ticketGroupShortId(id: string): string {
  return id.slice(0, 7);
}

const tickets = (count: number) => `${count} ticket${count === 1 ? '' : 's'}`;

/** The legacy-group notice's title: the one group by name, or how many (HS2-9MDX5N). */
export function legacyTicketGroupTitle(legacy: readonly CheckoutGroupSummary[]): string {
  return legacy.length === 1 && legacy[0]
    ? `“${legacy[0].name}” still uses a stored name`
    : `${legacy.length} groups still use stored names`;
}

const LEGACY_DETAIL =
  'Migrating gives each one a group id, so it can be renamed and merged like any other group. Tickets keep their groups.';

/**
 * HS2-9MDX5N: while any listed group is a legacy name (from before the group registry, HS2-9KZSD4),
 * a notice above the rows offers Migrate Groups…, which asks first. It is gone once a read lists no
 * legacy group. While any group change runs, the action stays put but waits, and the detail says why.
 */
function LegacyGroupNotice({
  legacy,
  busyReason,
  migrationError,
}: {
  legacy: readonly CheckoutGroupSummary[];
  busyReason?: string;
  migrationError?: string;
}) {
  return (
    <>
      <StateBanner
        title={legacyTicketGroupTitle(legacy)}
        detail={busyReason ? `${LEGACY_DETAIL} ${busyReason}` : LEGACY_DETAIL}
        tone="info"
        urgency="status"
        copyLayout="stacked"
        icon={<LucideIcon icon={FolderSync} name="folder-sync" />}
        rootAttributes={{ 'data-legacy-group-notice': String(legacy.length) }}
        action={
          <Button
            size="compact"
            shape="pill"
            disabled={busyReason !== undefined}
            action={TICKET_GROUP_SETTINGS_ACTIONS.migrateSettingsGroups.value}
          >
            Migrate Groups…
          </Button>
        }
      />
      {migrationError ? (
        <ListInsetText sides="rl">
          <Text tone="danger" role="alert" size="compact" flush>
            {migrationError}
          </Text>
        </ListInsetText>
      ) : (
        <></>
      )}
    </>
  );
}

/**
 * Project Settings › Ticket groups (HS2-GXKX1Q): every group of the project, including groups with no
 * tickets, which ticket views leave out, in the shared white settings list (HS2-MM4VN2). Rows select
 * like any desktop list: click, Cmd/Ctrl-click, Shift-click (HS2-BR75V8). The selection's actions open
 * from right-click, the keyboard menu key, and the workspace toolbar's "…" (HS2-CK4088, HS2-D66S3D);
 * double-click views a group's tickets. Each row shows the group's live ticket count as a chip after
 * its name, and a name several groups share also shows each group's short id. The page's New group
 * action sits in the workspace toolbar, as "+ Data Source…" does for ticket sources. While legacy group
 * names remain, a notice above the rows offers Migrate Groups… (HS2-9MDX5N).
 */
export function TicketGroupSettings({
  groups,
  error,
  busyGroups = [],
  busyReason = busyGroups.length > 0 ? TICKET_GROUP_BUSY_REASON : undefined,
  selectedIds = [],
  menu,
  migrationError,
}: TicketGroupSettingsProps) {
  const selected = new Set(selectedIds),
    selectedGroups = (groups ?? []).filter((group) => selected.has(group.id)),
    legacy = (groups ?? []).filter((group) => group.legacy);
  return (
    <div class="ticket-group-settings" data-component="ticket-group-settings">
      <List gap="l">
        {/* Bare text takes the rows' content edge, so it lines up with each row's icon (Design v6). */}
        <ListInsetText sides="rl">
          <Text tone="quiet" size="compact" flush>
            All project groups appear here, including empty ones. Ticket views show groups with active tickets.
          </Text>
        </ListInsetText>
        {legacy.length > 0 ? (
          <LegacyGroupNotice legacy={legacy} busyReason={busyReason} migrationError={migrationError} />
        ) : (
          <></>
        )}
        {error ? (
          <ListInsetText sides="rl">
            <Text tone="danger" role="alert" size="compact" flush>
              {error}
            </Text>
          </ListInsetText>
        ) : (
          <></>
        )}
        {groups === undefined ? (
          <EmptyState title="Loading Ticket Groups…" busy />
        ) : groups.length === 0 ? (
          <EmptyState
            title="No Ticket Groups Yet"
            detail="Create a group here, or group tickets from a ticket's menu."
            icon={<LucideIcon icon={FolderKanban} name="folder-kanban" />}
          />
        ) : (
          <SettingsItemList rootAttributes={{ 'data-ticket-group-list': '' }}>
            {groups.map((group) => (
              <ListItem
                action={SETTINGS_SELECTION_ACTIONS.selectSettingsItem.value}
                itemId={group.id}
                accessibleLabel={`${group.name}, ${tickets(group.count)}`}
                pressed={selected.has(group.id)}
                busy={busyGroups.includes(group.id)}
                icon={<LucideIcon icon={FolderKanban} name="folder-kanban" />}
                label={
                  <Row gap="xs" vAlign="middle" wrap={false}>
                    <span>{group.name}</span>
                    <Chip size="compact" rootAttributes={{ 'data-group-count': String(group.count) }}>
                      {group.count}
                    </Chip>
                    {group.duplicate && (
                      <Text tone="quiet" size="compact" flush>
                        {ticketGroupShortId(group.id)}
                      </Text>
                    )}
                  </Row>
                }
                rootAttributes={{
                  'data-group-row': '',
                  'data-group-id': group.id,
                  'data-settings-selectable': 'true',
                  'data-settings-page': TICKET_GROUP_SETTINGS_PAGE,
                  'data-settings-item-id': group.id,
                }}
              />
            ))}
          </SettingsItemList>
        )}
        <ListInsetText sides="rl">
          <Text tone="quiet" size="compact" flush>
            Deleting a group keeps its tickets and removes their group assignment. Merging moves members into another
            group.
          </Text>
        </ListInsetText>
      </List>
      {menu && selectedGroups.length > 0 ? (
        <TicketGroupSettingsMenu
          x={menu.x}
          y={menu.y}
          groups={groups ?? []}
          selected={selectedGroups}
          busyReason={busyReason}
        />
      ) : (
        <></>
      )}
    </div>
  );
}
