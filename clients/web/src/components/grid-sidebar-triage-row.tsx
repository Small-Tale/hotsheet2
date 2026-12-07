import { uiColor } from '@kerfjs/ui/css-values';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Text } from '@kerfjs/ui/text';

import { statsOpenerEnabled } from '../feature-areas';
import {
  type GridSidebarLive,
  LIVE_WORD_LABELS,
  liveStateTitle,
  liveWordColor,
  liveWorkSummary,
} from '../grid-sidebar-live';
import { NAVIGATION_AND_TABS_ACTIONS } from '../interaction-attrs/navigation-and-tabs';
import { LIVE_STATE_ICONS } from '../live-state-icons';

export interface GridSidebarTriageRowProps {
  projectId: string;
  /** The project name, for the hover title. */
  name: string;
  /** The project's live numbers; absent while no store reports live state. */
  live?: GridSidebarLive;
}

/**
 * The triage page's group body (HS2-E1AQE8, mock `m2-grid-sidebar-projects`): the state glyph and
 * state word, then the current ticket and phase. Durations and causes live only in the hover title
 * (§34.4). A stopped project renders quiet (dark cockpit, §34.1). The row opens the project's
 * statistics, like the other pages' bodies. While that statistics feature is off the row is Kerf's
 * full-contrast display row, which keeps its live state undimmed (HS2-CB0QBX, HS2-YJQWXX, KF-0JPY4R).
 */
export function GridSidebarTriageRow({ projectId, name, live }: GridSidebarTriageRowProps) {
  const opener = statsOpenerProps(projectId);
  if (!live) {
    const title = `${name}: no live state from this project's server yet`;
    return (
      <ListItem
        rootAttributes={{ 'data-project-id': projectId, 'data-live-word': 'none' }}
        label={
          <Text variant="span" tone="quiet">
            No live state
          </Text>
        }
        title={title}
        {...opener(title)}
      />
    );
  }
  const icon = LIVE_STATE_ICONS[live.state];
  const title = liveStateTitle(name, live);
  const stopped = live.state === 'stopped';
  const work = liveWorkSummary(live);
  return (
    <ListItem
      rootAttributes={{ 'data-project-id': projectId, 'data-live-word': live.state }}
      icon={<LucideIcon icon={icon.icon} name={icon.name} color={liveWordColor(live.state)} />}
      label={
        <Text variant="span" color={stopped ? uiColor('text-quiet') : liveWordColor(live.state)}>
          {LIVE_WORD_LABELS[live.state]}
        </Text>
      }
      {...(work ? { description: work } : {})}
      title={title}
      {...opener(title)}
    />
  );
}

/**
 * The opener half of a triage row's props: the open-project-stats action and its "Open project
 * statistics" name while the statistics feature for `projectId` is on, otherwise no action, so Kerf
 * renders an undimmed, non-interactive display row named by its title alone (HS2-CB0QBX, HS2-YJQWXX).
 */
export function statsOpenerProps(projectId: string) {
  const enabled = statsOpenerEnabled(projectId);
  const action = NAVIGATION_AND_TABS_ACTIONS.openProjectStats.value;
  return (title: string): { action?: string; accessibleLabel: string } =>
    enabled ? { action, accessibleLabel: `Open project statistics. ${title}` } : { accessibleLabel: title };
}
