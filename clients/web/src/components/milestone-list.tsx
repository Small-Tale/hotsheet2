import './milestone-list.css';

import { Badge } from '@kerfjs/ui/badge';
import { Button } from '@kerfjs/ui/button';
import { ContentItem } from '@kerfjs/ui/content-item';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';
import { ListHeader } from '@kerfjs/ui/list-header';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu } from '@kerfjs/ui/popup-menu';
import { ProgressBar } from '@kerfjs/ui/progress-bar';
import { Row } from '@kerfjs/ui/row';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { Text } from '@kerfjs/ui/text';
import { Ban, CircleHelp, CloudAlert, Flag, FlagOff, Pencil, Pin, RotateCcw, TriangleAlert } from 'lucide';

import type { MilestoneListing, MilestoneSummary } from '../api';
import { contextMenuAnchor } from '../context-menu-position';
import { MILESTONE_ACTIONS } from '../interaction-attrs/milestones';
import {
  milestoneDate,
  milestoneHealth,
  milestoneProgressText,
  milestoneSignals,
  splitMilestones,
  uniqueSignalTickets,
} from '../milestone-display';
import { registrySyncNeedsAttention, registrySyncSentence } from '../registry-sync-display';

export type MilestoneContext = { id: string; x: number; y: number };

export interface MilestoneListProps {
  listing?: MilestoneListing;
  selectedId?: string;
  closedExpanded: boolean;
  error?: string;
  operationError?: string;
  contextMenu?: MilestoneContext;
}

/** How Settings › Milestones presents the shared card (HS2-0QGM8S). */
export interface MilestoneCardSettings {
  /** The card's delegated selection action. */
  action: string;
  /** The person's own pin, toggled by the card's top-right button (HS2-YJSB09). */
  pinned: boolean;
  /** The pin toggle's delegated action. */
  pinAction: string;
}

/**
 * One milestone card, shared by the Milestones view and Settings › Milestones (HS2-0QGM8S). The view's
 * card is a pressed toggle. The Settings card is a single-selected row of a Kerf multi-select card grid,
 * the documented host for a nested control, so its pin toggle can sit in the top-right corner.
 */
export function milestoneCard(milestone: MilestoneSummary, selectedId?: string, settings?: MilestoneCardSettings) {
  const { id, title, due_on, duplicate, state, rollup } = milestone,
    { progress } = rollup,
    health = milestoneHealth(milestone),
    signals = milestoneSignals(milestone),
    blocked = uniqueSignalTickets(signals.blocked),
    risk = uniqueSignalTickets(signals.atRisk),
    clarity = uniqueSignalTickets(signals.clarity),
    selected = id === selectedId;
  return (
    <ContentItem
      frame="framed"
      appearance={selected ? 'info' : 'surface'}
      interactive
      selectionMode={settings ? 'multiple' : 'toggle'}
      selected={selected}
      action={settings?.action ?? MILESTONE_ACTIONS.select.value}
      itemId={id}
      // Settings cards reorder the shared project order by drag or Alt+Shift+Arrow (HS2-V89JFR, KF-74KN6X).
      draggable={settings !== undefined}
      // Settings cards carry their own identity, so the Milestones view's double-click and menu skip them.
      rootAttributes={
        settings ? { 'data-key': id, 'data-settings-card-id': id } : { 'data-key': id, 'data-milestone-id': id }
      }
    >
      <List gap="xs">
        <Row vAlign="middle" gap="xs">
          <Row vAlign="middle" gap="xs" wrap flex>
            <LucideIcon icon={Flag} name="flag" size="s" />
            <Text variant="span" weight="strong" wrap="anywhere">
              {title}
            </Text>
            <Badge tone={health.badge} shape="pill">
              {health.label}
            </Badge>
            {duplicate && (
              <Badge tone="warning" shape="pill">
                Duplicate Title
              </Badge>
            )}
            {state === 'unknown' && (
              <Badge tone="neutral" shape="pill">
                Unknown
              </Badge>
            )}
            {state === 'conflicted' && (
              <Badge tone="danger" shape="pill">
                Conflicted
              </Badge>
            )}
          </Row>
          {settings && (
            <Button
              size="compact"
              tone={settings.pinned ? 'brand' : 'neutral'}
              emphasis={settings.pinned ? 'secondary' : 'plain'}
              icon={<LucideIcon name="pin" icon={Pin} />}
              ariaLabel={`Pin ${title}`}
              title={settings.pinned ? 'Unpin from my milestones' : 'Pin to my milestones'}
              pressed={settings.pinned}
              action={settings.pinAction}
              rootAttributes={{ 'data-settings-milestone': id, 'data-settings-pinned': String(settings.pinned) }}
            />
          )}
        </Row>
        <Text size="compact" tone="quiet" flush>
          {due_on ? `Due ${milestoneDate(due_on)}${rollup.overdue ? ' · overdue' : ''}` : 'No due date'}
        </Text>
        <ProgressBar
          value={progress.finished}
          max={Math.max(progress.members, 1)}
          ariaLabel={`${title} progress`}
          valueText={milestoneProgressText(progress)}
          showValue
          tone={health.progress}
          size="compact"
        />
        {(blocked > 0 || risk > 0 || clarity > 0) && (
          <Row gap="xs" wrap>
            {blocked > 0 && (
              <Badge
                tone="danger"
                shape="pill"
                icon={<LucideIcon icon={Ban} name="ban" />}
              >{`${blocked} blocked`}</Badge>
            )}
            {risk > 0 && (
              <Badge
                tone="warning"
                shape="pill"
                icon={<LucideIcon icon={TriangleAlert} name="triangle-alert" />}
              >{`${risk} at risk`}</Badge>
            )}
            {clarity > 0 && (
              <Badge
                tone="info"
                shape="pill"
                icon={<LucideIcon icon={CircleHelp} name="circle-help" />}
              >{`${clarity} ${clarity === 1 ? 'question' : 'questions'}`}</Badge>
            )}
          </Row>
        )}
      </List>
    </ContentItem>
  );
}

export function MilestoneList({
  listing,
  selectedId,
  closedExpanded,
  error,
  operationError,
  contextMenu,
}: MilestoneListProps) {
  const { open, closed } = splitMilestones(listing?.milestones ?? []),
    menuItem = contextMenu && listing?.milestones.find(({ id }) => id === contextMenu.id),
    publication = listing?.registrySync;
  return (
    <section class="milestone-list" aria-label="Milestones">
      <List gap="m">
        {Boolean(error) && (
          <StateBanner
            title="Couldn’t Load Milestones"
            copyLayout="stacked"
            detail={error}
            tone="danger"
            action={
              <Button action={MILESTONE_ACTIONS.refresh.value} emphasis="secondary">
                Retry
              </Button>
            }
          />
        )}
        {Boolean(operationError) && (
          <StateBanner title="Milestone Change Failed" copyLayout="stacked" detail={operationError} tone="danger" />
        )}
        {registrySyncNeedsAttention(publication) && (
          <StateBanner
            title="Milestone Publication Needs Attention"
            copyLayout="stacked"
            detail={[
              registrySyncSentence(publication.detail),
              'Local milestone changes become visible to other clones after publishing.',
              publication.state === 'failed' ? 'Hot Sheet retries on its next sync.' : undefined,
            ]
              .filter(Boolean)
              .join(' ')}
            tone="warning"
            icon={<LucideIcon icon={CloudAlert} name="cloud-alert" />}
            rootAttributes={{ 'data-milestone-registry-sync': publication.state }}
          />
        )}
        {!listing && !error && <StateBanner title="Loading Milestones…" tone="neutral" />}
        {listing && open.length === 0 && <EmptyState title="No Open Milestones" />}
        {open.length > 0 && (
          <List gap="xs">
            <ListHeader label="Open Milestones" count={open.length} countLabel={`${open.length} open milestones`} />
            {open.map((milestone) => milestoneCard(milestone, selectedId))}
          </List>
        )}
        {closed.length > 0 && (
          <>
            <ListHeader
              label="Closed Milestones"
              count={closed.length}
              countLabel={`${closed.length} closed milestones`}
              action={MILESTONE_ACTIONS.toggleClosed.value}
              toggle
              controls="closed-milestones"
              expanded={closedExpanded}
            />
            <div id="closed-milestones" hidden={!closedExpanded}>
              {closedExpanded && (
                <List gap="xs">{closed.map((milestone) => milestoneCard(milestone, selectedId))}</List>
              )}
            </div>
          </>
        )}
      </List>
      {contextMenu && menuItem && (menuItem.state === 'open' || menuItem.state === 'closed') && (
        <PopupMenu
          context
          anchor={contextMenuAnchor(contextMenu.x, contextMenu.y)}
          label="Milestone Actions"
          rootAttributes={{ 'data-context-menu': 'milestone', 'data-milestone-command-id': menuItem.id }}
          items={[
            { label: 'Edit…', action: MILESTONE_ACTIONS.edit.value, icon: <LucideIcon icon={Pencil} name="pencil" /> },
            menuItem.state === 'closed'
              ? {
                  label: 'Reopen Milestone',
                  action: MILESTONE_ACTIONS.reopen.value,
                  icon: <LucideIcon icon={RotateCcw} name="rotate-ccw" />,
                }
              : {
                  label: 'Close Milestone…',
                  action: MILESTONE_ACTIONS.close.value,
                  tone: 'danger',
                  icon: <LucideIcon icon={FlagOff} name="flag-off" />,
                },
          ]}
        />
      )}
    </section>
  );
}
