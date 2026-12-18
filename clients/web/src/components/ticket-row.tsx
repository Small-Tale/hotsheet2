import './ticket-row.css';

import { Badge, type SemanticTone } from '@kerfjs/ui/badge';
import { px } from '@kerfjs/ui/css-values';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Row } from '@kerfjs/ui/row';
import { SummaryRow, type SummaryRowSelectionPresentation } from '@kerfjs/ui/summary-row';
import { each } from 'kerfjs';
import { Bot, CircleAlert, Cloud, Goal, Star } from 'lucide';

import type { ClaimEtaPresentation, PhaseEstimatePresentation } from '../active-ticket-work';
import type { StartedPhase } from '../api';
import { featureOn } from '../feature-areas';
import { SEARCH_AND_COMPOSER_ACTIONS } from '../interaction-attrs/search-and-composer';
import { TICKET_SELECTION_ACTIONS } from '../interaction-attrs/ticket-selection';
import { ticketDisplayNumber } from '../ticket-display-number';
import type { TicketJobIndicatorPresentation } from '../ticket-jobs';
import { ActiveClaimIndicator } from './active-claim-indicator';
import { BlockedBadge } from './blocked-badge';
import {
  categoryAbbreviation,
  defaultCategoryPresentation,
  resolveCategoryIcon,
  resolveCategoryIconColor,
} from './category-presentation';
import { ClaimEta } from './claim-eta';
import { ConfidenceBadge } from './confidence-badge';
import { PhaseEstimate } from './phase-estimate';
import { priorityPresentation, type TicketPriority } from './priority-presentation';
import { StatusBadge, type TicketStatus } from './status-badge';
import { TagChip } from './tag-chip';
import { TicketJobIndicator } from './ticket-job-indicator';
import { TicketSourceIcon, type TicketSourceIdentity } from './ticket-source-icon';

export type { TicketPriority } from './priority-presentation';
export type TicketRowPresentation = 'list' | 'column';
/**
 * Where a list row sits against its rounded, clipping list container: its matching corners round so the
 * row's hover and selection border follows the container's curve (HS2-4APEJP).
 */
export type TicketRowListEdge = 'start' | 'end' | 'only';

export interface TicketRowProps {
  slug: string;
  /** Source-qualified identity for views that can show same-slug tickets from several providers. */
  qualifiedId?: string;
  title: string;
  status: TicketStatus;
  startedPhase?: StartedPhase;
  priority: TicketPriority;
  category: string;
  source?: TicketSourceIdentity;
  /** The provider mark helps distinguish cards only when this project has multiple ticket sources. */
  showSourceIcon?: boolean;
  tags: string[];
  upNext?: boolean;
  upNextEligible?: boolean;
  /**
   * Why the ticket's provider cannot change Up Next (HS2-Y32T8A): the star stays mounted, disabled,
   * with this reason as its tooltip. Absent means the star works.
   */
  upNextDisabledReason?: string;
  blocked?: boolean;
  needsReview?: boolean;
  /** The ticket has an unresolved `feedback_needed` note — it is waiting on the user. */
  feedbackNeeded?: boolean;
  selected?: boolean;
  /** An all-selected group can carry the selection highlight for its rows. */
  selectionPresentation?: SummaryRowSelectionPresentation;
  busy?: boolean;
  categoryIcon?: string;
  categoryColor?: string;
  categoryShortLabel?: string;
  agentName?: string;
  /** The live claim belongs to a separate Hot Sheet server seen through the synced store; its owner
   * shows as remote instead of a worker name local to that machine (HS2-DQJPW0). */
  remoteClaim?: boolean;
  /**
   * HS2-ZR8B4N: the live claim is provisional (taken offline, never exclusive), or a claim this machine held was lost
   * to another machine.
   */
  claimStanding?: 'provisional' | 'lost';
  /** Progress toward the live claim's ETA, shown beside the active-work indicator (HS2-XQMDQB). */
  claimEta?: ClaimEtaPresentation;
  /** Estimated time left in the current testing phase, beside the phase chip (HS2-YDGM04). */
  phaseEstimate?: PhaseEstimatePresentation;
  jobs?: TicketJobIndicatorPresentation;
  updatedLabel?: string;
  /**
   * Derived AI completion confidence (0-100) of a completed/verified ticket (HS2-A0Q6G6).
   * Shown as the compact pill among the row's other pills; ignored for any other status.
   */
  latestConfidence?: number;
  /**
   * Accessible label of an AI-created ticket (HS2-9FPHWY, from `aiCreatorLabel`): the title loses its
   * `<strong>` emphasis and a quiet Lucide `bot` glyph leads the tags. Absent keeps the prominent summary.
   */
  aiCreatorLabel?: string;
  pendingOperationCount?: number;
  pendingSyncState?: 'queued' | 'sending' | 'rate_limited' | 'needs_attention';
  cutPending?: boolean;
  presentation?: TicketRowPresentation;
  draggable?: boolean;
  listEdge?: TicketRowListEdge;
  /** The ticket's stored group value (HS2-PDSHNN, HS2-9KZSD4); the list and the board columns gather grouped rows. */
  group?: string;
  /** The group's display name from the project's group registry (HS2-9KZSD4). */
  groupName?: string;
  /** HS2-J89JC7, HS2-C8P3DQ: the card's context line; absent when the surface has nothing to add. */
  contextLine?: TicketRowContextLine;
}

/**
 * HS2-J89JC7: the card's context line: state words with a tone, where the ticket runs, and the goal
 * ticket it serves. HS2-C8P3DQ named it for every surface that sets it: the Orchestration view's plan
 * cards, the Workers view's provisional state (HS2-5BNWVN) and the milestone inspector's signal
 * reasons (HS2-TB9YAR). List and Columns rows take the same prop, so the one ticket-summary contract
 * carries it everywhere.
 */
export interface TicketRowContextLine {
  /** State words, such as "Waits for permission"; absent when the status badge already says it. */
  state?: string;
  stateTone?: SemanticTone;
  /** Where it runs, such as "Build host · Claude". */
  placement?: string;
  /** The goal ticket's slug, such as "LCH-1". */
  goal?: string;
  /** The goal ticket's title, for the goal chip's tooltip. */
  goalTitle?: string;
}

export type TicketRowIndicator = 'needs-review' | 'blocked' | 'up-next' | undefined;

/** The confidence a summary shows: only a completed/verified ticket carries one. */
export function ticketRowConfidence(props: Pick<TicketRowProps, 'status' | 'latestConfidence'>): number | undefined {
  return props.status === 'completed' || props.status === 'verified' ? props.latestConfidence : undefined;
}

/** The row's priority indicator reads the shared priority presentation (HS2-8MT5KG). */
export function getPriorityPresentation(priority: TicketPriority) {
  const { icon, iconName, colorToken } = priorityPresentation(priority);
  return { icon, name: iconName, color: `var(${colorToken})` };
}

export function ticketRowIndicator(
  props: Pick<TicketRowProps, 'feedbackNeeded' | 'needsReview' | 'blocked' | 'upNext'>,
): TicketRowIndicator {
  if (props.feedbackNeeded || props.needsReview) return 'needs-review';
  if (props.blocked) return 'blocked';
  if (props.upNext) return 'up-next';
  return undefined;
}

function RowClaimIndicator({
  agentName = 'AI',
  claimEta,
  provisional,
}: {
  agentName?: string;
  claimEta?: ClaimEtaPresentation;
  provisional?: boolean;
}) {
  // HS2-ZR8B4N: a provisional claim is never announced as exclusive work.
  const label = provisional
    ? `${agentName} is working on this ticket under a provisional claim`
    : `${agentName} is actively working on this ticket`;
  return (
    <span class="ticket-list-row__claim" title={`${label} while it stays active`}>
      <ActiveClaimIndicator label={label} eta={claimEta} />
    </span>
  );
}

function ContextLine({ line }: { line: TicketRowContextLine }) {
  const { state, placement, goal } = line;
  return (
    <span class="ticket-list-row__context-line" data-row-context-line="true">
      <Row wrap gap="xs" vAlign="middle">
        {state ? (
          <Badge
            tone={line.stateTone ?? 'neutral'}
            size="compact"
            rootAttributes={{ 'data-context-line-part': 'state' }}
          >
            {state}
          </Badge>
        ) : undefined}
        {placement ? (
          <Badge
            tone="neutral"
            appearance="quiet"
            size="compact"
            maxWidth={px(220)}
            rootAttributes={{ 'data-context-line-part': 'placement' }}
          >
            {placement}
          </Badge>
        ) : undefined}
        {goal ? (
          <Badge
            tone="neutral"
            appearance="outline"
            size="compact"
            maxWidth={px(160)}
            title={line.goalTitle ? `Goal ${goal}: ${line.goalTitle}` : `Goal ${goal}`}
            icon={<LucideIcon icon={Goal} name="goal" />}
            rootAttributes={{ 'data-context-line-part': 'goal' }}
          >
            {goal}
          </Badge>
        ) : undefined}
      </Row>
    </span>
  );
}

export function normalizeTicketRowProps(props: TicketRowProps): TicketRowProps {
  const category = props.category.trim() || 'issue';
  const categoryPresentation = defaultCategoryPresentation(category);
  return {
    ...props,
    slug: props.slug.trim() || 'HS2-UNKNOWN',
    title: props.title.trim() || 'Untitled ticket',
    category,
    categoryIcon: props.categoryIcon === undefined ? categoryPresentation?.iconName : props.categoryIcon,
    categoryColor: props.categoryColor ?? categoryPresentation?.color,
    tags: props.tags.map((tag) => tag.trim()).filter(Boolean),
    upNext: props.upNext ?? false,
    upNextEligible: props.upNextEligible ?? (props.status === 'not_started' || props.status === 'started'),
    blocked: props.blocked ?? false,
    needsReview: props.needsReview ?? false,
    feedbackNeeded: props.feedbackNeeded ?? false,
    selected: props.selected ?? false,
    busy: props.busy ?? false,
    agentName: props.agentName?.trim() || 'AI',
    updatedLabel: props.updatedLabel?.trim() || 'Recently',
    presentation: props.presentation ?? 'list',
  };
}

/**
 * HS2-49RW6Q: a collection's rows. With an `eachKey` they render through a keyed Kerf `each()`, so
 * they leave the mount's static markup and an app render that changed none of them neither re-runs
 * their templates nor morphs them. `rows` must already be interned (`ticketRowItemInterners`): an
 * unchanged ticket keeps its object, and a changed one gets a new object and renders again. The
 * confidence feature flag is the one signal a row reads, so it is the list's cache key. Without a key
 * the rows render as plain mapped markup, for surfaces that may show the same collection twice.
 */
export function ticketRows(rows: readonly TicketRowProps[], eachKey?: string) {
  if (eachKey === undefined) return rows.map((row) => <TicketRow {...row} />);
  const confidence = featureOn('confidence');
  return each(rows, (row) => <TicketRow {...row} />, { key: eachKey, cacheKey: () => confidence });
}

export function TicketRow(raw: TicketRowProps) {
  const props = normalizeTicketRowProps(raw);
  const cardSource = props.showSourceIcon !== false && props.source;
  const needsReview = props.needsReview || props.feedbackNeeded;
  const indicator = ticketRowIndicator(props);
  const rowSelection = props.selected && props.selectionPresentation !== 'group';
  const quietAiSurface = Boolean(props.aiCreatorLabel) && !rowSelection && !indicator && !props.cutPending;
  const categoryIcon = resolveCategoryIcon(props.categoryIcon);
  const priority = getPriorityPresentation(props.priority);
  const confidence = ticketRowConfidence(props);
  // An AI-created ticket's quiet creator glyph leads its tags, wrapping with them (HS2-9FPHWY).
  const aiCreator = props.aiCreatorLabel ? (
    <span class="ticket-list-row__ai-creator" role="img" aria-label={props.aiCreatorLabel} title={props.aiCreatorLabel}>
      <LucideIcon icon={Bot} name="bot" size={14.4} />
    </span>
  ) : undefined;
  const rail =
    indicator === 'needs-review'
      ? 'pop'
      : indicator === 'blocked'
        ? 'neutral'
        : indicator === 'up-next'
          ? 'warning'
          : undefined;
  const category = categoryIcon ? (
    <span
      class="ticket-list-row__category"
      style={`color: ${resolveCategoryIconColor(props.categoryColor)}`}
      aria-label={`${props.category} category`}
    >
      <span class="ticket-list-row__category-icon">
        <LucideIcon icon={categoryIcon} name={props.categoryIcon!} size={15.2} />
      </span>
    </span>
  ) : (
    <span
      class="ticket-list-row__category ticket-list-row__category--label"
      style={`color: ${resolveCategoryIconColor(props.categoryColor)}`}
      aria-label={`${props.category} category`}
      title={props.category}
    >
      {categoryAbbreviation(props.category, props.categoryShortLabel)}
    </span>
  );
  return (
    <div
      class="ticket-row ticket-list-row-container"
      data-key={`ticket:${props.qualifiedId ?? props.slug}`}
      data-component="ticket-list-row-container"
      data-row-presentation={props.presentation}
      data-row-selected={String(props.selected)}
      data-row-painted-selected={rowSelection ? 'true' : undefined}
      data-row-cut-pending={String(Boolean(props.cutPending))}
      data-row-quiet-ai-surface={String(quietAiSurface)}
    >
      <SummaryRow
        className="ticket-list-row"
        presentation={props.presentation === 'column' ? 'card' : 'row'}
        // A narrow (260px or less) list row gives the title a third line, since its number, priority,
        // and timestamp can fill the first two; cards keep Kerf's four (HS2-W5GA81, KF-WC3YC4).
        titleLines={props.presentation === 'column' ? undefined : { default: 2, narrow: 3 }}
        listEdge={props.listEdge}
        selected={props.selected}
        selectionPresentation={props.selectionPresentation}
        dimmed={props.presentation === 'list' && (props.status === 'completed' || props.status === 'verified')}
        rail={rail}
        draggable={props.draggable ?? true}
        ariaLabel={`${props.slug}: ${props.title}`}
        rootAttributes={{
          'data-status': props.status,
          'data-ticket-slug': props.slug,
          // The selection key (HS2-0SB96H): the source-qualified id, so two sources' same-slug
          // tickets select apart; the slug stays for display and ticket links.
          'data-ticket-key': props.qualifiedId ?? props.slug,
          'data-ticket-qualified-id': props.qualifiedId,
          'data-attachment-drop-target': 'true',
          'data-busy': String(props.busy),
          'data-cut-pending': String(Boolean(props.cutPending)),
          ...TICKET_SELECTION_ACTIONS.selectTicketRow.attrs,
        }}
        trailingMeta={props.updatedLabel}
        title={
          <span class="ticket-list-row__identity">
            {/* List rows and column cards share this inline identity layout (HS2-J5ZESX). */}
            <span class="ticket-list-row__identifier">
              {category}
              {cardSource && (
                <span class="ticket-list-row__source">
                  <TicketSourceIcon source={cardSource} size="compact" />
                </span>
              )}
              <span class="ticket-list-row__slug">{ticketDisplayNumber(props.slug, props.source?.provider)}</span>
            </span>
            <span
              class="ticket-list-row__priority"
              style={`color: ${priority.color}`}
              aria-label={`${props.priority} priority`}
              title={`${props.priority} priority`}
            >
              <span class="ticket-list-row__priority-icon">
                <LucideIcon icon={priority.icon} name={priority.name} size="s" />
              </span>
            </span>
            {props.aiCreatorLabel ? (
              <span class="ticket-list-row__title" title={props.title}>
                {props.title}
              </span>
            ) : (
              <strong class="ticket-list-row__title" title={props.title}>
                {props.title}
              </strong>
            )}
          </span>
        }
        metadata={
          <>
            {props.upNextEligible && (
              <button
                type="button"
                class={`ticket-list-row__up-next${props.upNext ? ' ticket-list-row__up-next--active' : ''}`}
                {...SEARCH_AND_COMPOSER_ACTIONS.toggleRowUpNext.attrs}
                disabled={Boolean(props.upNextDisabledReason)}
                aria-label={props.upNext ? 'Remove from Up Next' : 'Add to Up Next'}
                title={props.upNextDisabledReason ?? (props.upNext ? 'Remove from Up Next' : 'Add to Up Next')}
              >
                <LucideIcon icon={Star} name="star" size="s" appearance={props.upNext ? 'solid' : 'outline'} />
              </button>
            )}
            {(props.presentation === 'list' ||
              (props.presentation === 'column' && props.status === 'started' && props.startedPhase)) && (
              <StatusBadge status={props.status} startedPhase={props.startedPhase} compact />
            )}
            {props.status === 'started' && props.startedPhase && props.phaseEstimate && (
              <PhaseEstimate estimate={props.phaseEstimate} compact />
            )}
            {props.busy && (
              <RowClaimIndicator
                agentName={props.agentName}
                claimEta={props.claimEta}
                provisional={props.claimStanding === 'provisional'}
              />
            )}
            {props.jobs && <TicketJobIndicator indicator={props.jobs} />}
            {needsReview && (
              <span class="ticket-list-row__feedback" role="img" aria-label="Needs review" title="Needs review">
                <Badge tone="warning" appearance="outline" size="compact" ariaHidden>
                  <Row gap="2xs" vAlign="middle">
                    <LucideIcon icon={CircleAlert} name="circle-alert" size={12.8} />
                    <span>Needs review</span>
                  </Row>
                </Badge>
              </span>
            )}
            {props.blocked && <BlockedBadge compact />}
            {Boolean(props.pendingOperationCount) && (
              <span
                class="ticket-list-row__pending-sync"
                data-state={props.pendingSyncState ?? 'queued'}
                title={`${props.pendingOperationCount} local edit${props.pendingOperationCount === 1 ? '' : 's'} awaiting Jira confirmation`}
              >
                <Badge tone={props.pendingSyncState === 'needs_attention' ? 'danger' : 'warning'} size="compact">
                  {`${
                    props.pendingSyncState === 'needs_attention'
                      ? 'Sync needs attention'
                      : props.pendingSyncState === 'sending'
                        ? 'Sending…'
                        : props.pendingSyncState === 'rate_limited'
                          ? 'Waiting for Jira'
                          : 'Pending sync'
                  }${props.pendingOperationCount! > 1 ? ` (${props.pendingOperationCount})` : ''}`}
                </Badge>
              </span>
            )}
            {props.busy &&
              (props.remoteClaim ? (
                <Badge
                  tone="neutral"
                  appearance="quiet"
                  size="compact"
                  label="Remote claim"
                  title="Claimed on another Hot Sheet server. Its worker names are local to that machine."
                  icon={<LucideIcon icon={Cloud} name="cloud" />}
                  rootAttributes={{ 'data-claim-origin': 'remote' }}
                >
                  Remote
                </Badge>
              ) : (
                <span class="ticket-list-row__owner" aria-label={props.agentName} title={props.agentName}>
                  {props.agentName}
                </span>
              ))}
            {props.busy && props.claimStanding === 'provisional' && (
              <Badge
                tone="warning"
                appearance="quiet"
                size="compact"
                title="Claimed while the claim service could not be reached; another machine may hold it."
                rootAttributes={{ 'data-claim-standing': 'provisional' }}
              >
                Provisional
              </Badge>
            )}
            {props.claimStanding === 'lost' && (
              <Badge
                tone="danger"
                appearance="quiet"
                size="compact"
                title="A claim this machine held was lost to another machine."
                rootAttributes={{ 'data-claim-standing': 'lost' }}
              >
                Claim lost
              </Badge>
            )}
            {props.busy && props.claimEta && <ClaimEta eta={props.claimEta} />}
            {confidence !== undefined && featureOn('confidence') && <ConfidenceBadge value={confidence} />}
            {props.contextLine && <ContextLine line={props.contextLine} />}
            {props.tags.length > 0 ? (
              <Row wrap gap="xs" vAlign="middle" rootAttributes={{ 'data-row-tags': 'true' }}>
                {aiCreator}
                {props.tags.map((tag, index) => TagChip({ id: `row-tag-${index}`, label: tag }))}
              </Row>
            ) : (
              aiCreator
            )}
          </>
        }
      />
    </div>
  );
}
