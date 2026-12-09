import { Badge } from '@kerfjs/ui/badge';
import { Button } from '@kerfjs/ui/button';
import { ContentItem } from '@kerfjs/ui/content-item';
import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { ProgressBar } from '@kerfjs/ui/progress-bar';
import { Row } from '@kerfjs/ui/row';
import { Text } from '@kerfjs/ui/text';
import { Ban, CircleHelp, Flag, Pin, TriangleAlert } from 'lucide';

import type { MilestoneSummary } from '../api';
import {
  milestoneDate,
  milestoneHealth,
  milestoneProgressText,
  milestoneSignals,
  uniqueSignalTickets,
} from '../milestone-display';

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
 * One milestone card in Settings › Milestones (HS2-0QGM8S): a single-selected row of a Kerf multi-select
 * card grid, the documented host for a nested control, so its pin toggle can sit in the top-right corner.
 * The standalone Milestones view that also drew it is gone (HS2-5528EM, HS2-CJF9MW).
 */
export function milestoneCard(
  milestone: MilestoneSummary,
  selectedId: string | undefined,
  settings: MilestoneCardSettings,
) {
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
      selectionMode="multiple"
      selected={selected}
      action={settings.action}
      itemId={id}
      // Cards reorder the shared project order by drag or Alt+Shift+Arrow (HS2-V89JFR, KF-74KN6X).
      draggable
      rootAttributes={{ 'data-key': id, 'data-settings-card-id': id }}
    >
      <List gap="xs">
        {/* The title row and due line take the 8px left control inset so they line up with the ProgressBar, which
            owns the 9px block-content inset (HS2-C3F826); KF-SKK87D asks Kerf for the exact 9px column. */}
        <Row vAlign="middle" gap="xs" controlInsets="l" rootAttributes={{ 'data-milestone-card-header': '' }}>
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
        </Row>
        <Text size="compact" tone="quiet" flush controlMargins="l" rootAttributes={{ 'data-milestone-card-due': '' }}>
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
