import '@awesome.me/webawesome/dist/styles/utilities/visually-hidden.css';
import './milestone-settings.css';

import { Button } from '@kerfjs/ui/button';
import { List } from '@kerfjs/ui/list';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu } from '@kerfjs/ui/popup-menu';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { Text } from '@kerfjs/ui/text';
import { ArrowDown, ArrowUp, Pencil, Pin } from 'lucide';

import type { MilestoneSettingsListing } from '../api';
import { MILESTONE_SETTINGS_ACTIONS, milestoneOrderListId } from '../interaction-attrs/milestone-settings';
import { MILESTONE_ACTIONS } from '../interaction-attrs/milestones';

export interface MilestoneSettingsProps {
  projectKey?: string;
  listing?: MilestoneSettingsListing;
  problem?: string;
  announcement?: string;
}

/** The project Settings pane owns scrolling. The leading pin and draggable row are siblings. */
export function MilestoneSettings({ projectKey = '', listing, problem, announcement }: MilestoneSettingsProps) {
  const milestones = listing?.milestones ?? [];
  const pins = new Set(listing?.pinned_ids);
  return (
    <section
      class="milestone-settings"
      data-component="milestone-settings"
      data-milestone-settings-project={projectKey}
    >
      <List gap="m">
        <Text tone="quiet" size="compact" flush>
          Order is shared across the project. Pins are personal.
        </Text>
        {!!problem && (
          <StateBanner
            tone="danger"
            title={listing ? 'Milestone settings could not be updated' : 'Milestone settings could not be loaded'}
            detail={problem}
            copyLayout="stacked"
            action={
              <Button size="compact" action={MILESTONE_SETTINGS_ACTIONS.retry.value}>
                Retry
              </Button>
            }
          />
        )}
        {!!milestones.length && (
          <List frame surface="base" rootAttributes={{ 'data-list-id': milestoneOrderListId(projectKey) }}>
            {milestones.map(({ id, title }, index) => {
              const pinned = pins.has(id);
              const before = index > 0 ? milestones.at(index - 1) : undefined;
              const after = milestones.at(index + 1);
              return (
                <div class="milestone-settings__row" data-key={id}>
                  <Button
                    size="compact"
                    tone={pinned ? 'brand' : 'neutral'}
                    emphasis={pinned ? 'secondary' : 'plain'}
                    icon={<LucideIcon name="pin" icon={Pin} />}
                    ariaLabel={`Pin ${title}`}
                    title={pinned ? 'Unpin from my milestones' : 'Pin to my milestones'}
                    pressed={pinned}
                    action={MILESTONE_SETTINGS_ACTIONS.pin.value}
                    rootAttributes={{ 'data-settings-milestone': id, 'data-settings-pinned': String(pinned) }}
                  />
                  <ListItem
                    label={title}
                    action={MILESTONE_SETTINGS_ACTIONS.showOrder.value}
                    itemId={id}
                    accessibleLabel={`Reorder ${title}`}
                    title="Reorder with Option or Alt + Shift + Arrow Up or Down"
                    draggable={milestones.length > 1}
                    disabled={milestones.length < 2}
                  />
                  <PopupMenu
                    context
                    label="Milestone Actions"
                    rootAttributes={{ 'data-milestone-order-menu': '' }}
                    items={[
                      // The Milestones view's own Edit Milestone dialog (HS2-ZVFBV6).
                      {
                        label: 'Edit…',
                        icon: <LucideIcon name="pencil" icon={Pencil} />,
                        action: MILESTONE_ACTIONS.edit.value,
                        attributes: { 'data-milestone-command-id': id },
                      },
                      { kind: 'divider' },
                      {
                        label: 'Move Up',
                        icon: <LucideIcon name="arrow-up" icon={ArrowUp} />,
                        disabled: before === undefined,
                        action: MILESTONE_SETTINGS_ACTIONS.move.value,
                        attributes: {
                          'data-settings-milestone': id,
                          'data-milestone-order-target': before?.id,
                          'data-milestone-order-placement': 'before',
                        },
                      },
                      {
                        label: 'Move Down',
                        icon: <LucideIcon name="arrow-down" icon={ArrowDown} />,
                        disabled: after === undefined,
                        action: MILESTONE_SETTINGS_ACTIONS.move.value,
                        attributes: {
                          'data-settings-milestone': id,
                          'data-milestone-order-target': after?.id,
                          'data-milestone-order-placement': 'after',
                        },
                      },
                    ]}
                  />
                </div>
              );
            })}
          </List>
        )}
        {listing && milestones.length === 0 && <Text tone="quiet">No milestones in this project.</Text>}
        {!listing && !problem && <Text role="status">Loading milestones…</Text>}
        <span class="wa-visually-hidden" role="status" aria-atomic="true">
          {announcement}
        </span>
      </List>
    </section>
  );
}
