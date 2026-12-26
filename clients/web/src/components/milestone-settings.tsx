import '@awesome.me/webawesome/dist/styles/utilities/visually-hidden.css';
import './milestone-settings.css';

import { Button } from '@kerfjs/ui/button';
import { List } from '@kerfjs/ui/list';
import { ListHeader } from '@kerfjs/ui/list-header';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu } from '@kerfjs/ui/popup-menu';
import { Row } from '@kerfjs/ui/row';
import { Select } from '@kerfjs/ui/select';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { Text } from '@kerfjs/ui/text';
import { ArrowDown, ArrowUp, CloudAlert, Pencil, Pin, PinOff, Trash2 } from 'lucide';

import type { MilestoneSettingsListing, MilestoneSummary } from '../api';
import { WORK_FOCUS_FIELD, type WorkFocusView } from '../features/milestone-work-focus';
import { MILESTONE_SETTINGS_ACTIONS } from '../interaction-attrs/milestone-settings';
import { MILESTONE_ACTIONS } from '../interaction-attrs/milestones';
import { registrySyncNeedsAttention, registrySyncSentence } from '../registry-sync-display';
import type { RegistrySyncStatus } from '../server-response-parsers';
import { milestoneCard } from './milestone-card';

export interface MilestoneSettingsProps {
  projectKey?: string;
  listing?: MilestoneSettingsListing;
  /** The registry's milestone summaries, which the shared cards draw (HS2-0QGM8S). */
  summaries?: readonly MilestoneSummary[];
  /** The card the right sidebar inspects. */
  selectedId?: string;
  closedExpanded?: boolean;
  /** The registry's publication state, warned about when blocked or failed (HS2-BXKWB4, HS2-5528EM). */
  publication?: RegistrySyncStatus;
  /** A failed milestone change from the inspector or a dialog (HS2-5528EM). */
  operationError?: string;
  problem?: string;
  announcement?: string;
  /** HS2-6HP49D: shared AI admission, independent of the personal pins. */
  workFocus?: WorkFocusView;
}

type Neighbors = { before?: string; after?: string };

/**
 * A card's context menu, opened by a secondary click or the context-menu key (HS2-G39B4Y). Move Up and
 * Move Down sit beside dragging and Alt+Shift+Arrow (HS2-V89JFR) as the menu's named reorder commands.
 */
function cardMenu(milestone: MilestoneSummary, pinned: boolean, { before, after }: Neighbors) {
  const { id, title, state } = milestone,
    editable = state === 'open' || state === 'closed';
  return (
    <PopupMenu
      context
      label={`Actions for ${title}`}
      rootAttributes={{ 'data-milestone-order-menu': id }}
      items={[
        {
          label: pinned ? 'Unpin' : 'Pin',
          icon: pinned ? <LucideIcon name="pin-off" icon={PinOff} /> : <LucideIcon name="pin" icon={Pin} />,
          action: MILESTONE_SETTINGS_ACTIONS.pin.value,
          attributes: { 'data-settings-milestone': id, 'data-settings-pinned': String(pinned) },
        },
        // The shared Edit Milestone dialog (HS2-ZVFBV6).
        {
          label: 'Edit…',
          icon: <LucideIcon name="pencil" icon={Pencil} />,
          disabled: !editable,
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
            'data-milestone-order-target': before,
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
            'data-milestone-order-target': after,
            'data-milestone-order-placement': 'after',
          },
        },
        { kind: 'divider' },
        {
          label: 'Delete…',
          icon: <LucideIcon name="trash-2" icon={Trash2} />,
          tone: 'danger',
          disabled: !editable,
          action: MILESTONE_ACTIONS.delete.value,
          attributes: { 'data-milestone-command-id': id },
        },
      ]}
    />
  );
}

/** HS2-6HP49D: a whole scope change is applied once, so choosing another milestone never
 * publishes an intermediate unrestricted selection. Controls remain part of the existing pane. */
function workFocusSection(view: WorkFocusView) {
  const invalid = view.malformed || view.unavailable.length > 0;
  const { draftUnavailable } = view;
  const disabled = view.saving || view.conflict || view.registryUnavailable || Boolean(view.readError);
  return (
    <List gap="xs" rootAttributes={{ 'data-key': 'ai-work-focus', 'data-milestone-work-focus': '' }}>
      <ListHeader label="AI Work Focus" />
      {view.loading ? (
        <Text tone="quiet" role="status">
          Loading work focus…
        </Text>
      ) : null}
      {Boolean(view.readError) && (
        <StateBanner
          title="AI Work Focus Unavailable"
          tone="warning"
          copyLayout="stacked"
          detail={view.readError}
          action={
            <Button size="compact" shape="pill" action={MILESTONE_SETTINGS_ACTIONS.focusRetry.value}>
              Retry
            </Button>
          }
        />
      )}
      {view.applied !== undefined && (
        <>
          {invalid && !view.registryUnavailable && !view.readError && (
            <StateBanner
              title="AI Work Focus Needs Attention"
              tone="warning"
              copyLayout="stacked"
              detail={
                view.malformed
                  ? 'The shared setting contains invalid milestone values. AI work cannot start until it is repaired.'
                  : `Unavailable milestones: ${view.unavailableNames.join(', ')}. AI work cannot start until the selection is repaired.`
              }
              action={
                !disabled && (!view.dirty || draftUnavailable) ? (
                  <Button size="compact" shape="pill" action={MILESTONE_SETTINGS_ACTIONS.focusRepair.value}>
                    Repair Selection
                  </Button>
                ) : undefined
              }
              rootAttributes={{ 'data-key': 'work-focus-invalid' }}
            />
          )}
          {view.registryUnavailable && !view.readError && (
            <StateBanner
              tone="warning"
              copyLayout="stacked"
              title="Milestones Unavailable"
              detail="The work focus cannot be changed until the project’s milestones are available."
              action={
                <Button size="compact" shape="pill" action={MILESTONE_SETTINGS_ACTIONS.focusRetry.value}>
                  Retry
                </Button>
              }
              rootAttributes={{ 'data-key': 'work-focus-registry' }}
            />
          )}
          {view.conflict && (
            <StateBanner
              tone="warning"
              title="Work Focus Changed Elsewhere"
              detail="Review the current focus before applying another change."
              copyLayout="stacked"
              rootAttributes={{ 'data-key': 'work-focus-conflict' }}
            />
          )}
          <Select
            ariaLabel="Focused Milestones"
            name={WORK_FOCUS_FIELD}
            choices={view.choices}
            multiple
            value={view.draft}
            placeholderText={view.malformed && !view.dirty ? 'Unavailable' : 'Unrestricted'}
            hint="Shared for this project. New AI work uses the selected milestones. An empty selection permits all tickets."
            clearLabel="Clear Selection"
            disabled={disabled}
            error={draftUnavailable ? 'The selection contains unavailable milestones.' : undefined}
          />
          {(view.dirty || view.conflict || view.readError) && (
            <Text size="compact" tone="quiet" flush>
              {invalid
                ? `${view.readError ? 'Last confirmed focus' : 'Current focus'}: unavailable`
                : `${view.readError ? 'Last confirmed focus' : 'Current focus'}: ${view.appliedNames.join(', ') || 'Unrestricted'}`}
            </Text>
          )}
          {view.writeError && (
            <StateBanner
              title="Work Focus Could Not Be Saved"
              tone="danger"
              detail={view.writeError}
              copyLayout="stacked"
              rootAttributes={{ 'data-key': 'work-focus-save-error' }}
            />
          )}
          <Row gap="xs" wrap>
            <Button action={MILESTONE_SETTINGS_ACTIONS.focusApply.value} disabled={!view.canApply}>
              {view.saving ? 'Applying…' : 'Apply Focus'}
            </Button>
            {(view.dirty || view.conflict) && (
              <Button
                emphasis="secondary"
                action={MILESTONE_SETTINGS_ACTIONS.focusDiscard.value}
                disabled={view.saving}
              >
                Discard Changes
              </Button>
            )}
          </Row>
        </>
      )}
    </List>
  );
}

/**
 * Project Settings › Milestones: milestone cards (`milestone-card.tsx`) in the shared project order,
 * each with a personal pin toggle, a context menu, and double-click to edit; the selected card fills the right
 * sidebar's milestone inspector (HS2-0QGM8S). The project Settings pane owns scrolling.
 */
export function MilestoneSettings({
  projectKey = '',
  listing,
  summaries = [],
  selectedId,
  closedExpanded = false,
  publication,
  operationError,
  problem,
  announcement,
  workFocus,
}: MilestoneSettingsProps) {
  const pins = new Set(listing?.pinned_ids),
    byId = new Map(summaries.map((summary) => [summary.id, summary])),
    listed = new Set(listing?.milestones.map(({ id }) => id)),
    // A milestone the registry has but the order listing has not caught up with yet comes last, where the
    // server ranks unordered milestones (HS2-5528EM).
    ordered = [
      ...(listing?.milestones ?? []).flatMap(({ id }) => byId.get(id) ?? []),
      ...(listing ? summaries.filter(({ id }) => !listed.has(id)) : []),
    ],
    open = ordered.filter((item) => item.state !== 'closed'),
    closed = ordered.filter((item) => item.state === 'closed'),
    loaded = listing !== undefined && (listing.milestones.length === 0 || summaries.length > 0);
  const cards = (items: readonly MilestoneSummary[]) =>
    items.map((milestone) =>
      milestoneCard(milestone, selectedId, {
        action: MILESTONE_SETTINGS_ACTIONS.select.value,
        pinned: pins.has(milestone.id),
        pinAction: MILESTONE_SETTINGS_ACTIONS.pin.value,
      }),
    );
  // A move lands beside the neighbor in the same section; the shared order keeps the two adjacent.
  const menus = (items: readonly MilestoneSummary[]) =>
    items.map((milestone, index) =>
      cardMenu(milestone, pins.has(milestone.id), {
        before: index > 0 ? items.at(index - 1)?.id : undefined,
        after: items.at(index + 1)?.id,
      }),
    );
  return (
    <section
      class="milestone-settings"
      data-component="milestone-settings"
      data-milestone-settings-project={projectKey}
    >
      <List gap="m">
        {workFocus && workFocusSection(workFocus)}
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
        {loaded && open.length > 0 && (
          <List gap="xs">
            <ListHeader label="Open Milestones" count={open.length} countLabel={`${open.length} open milestones`} />
            <List selectionMode="multiple" ariaLabel="Open Milestones" gap="xs">
              {cards(open)}
            </List>
          </List>
        )}
        {loaded && closed.length > 0 && (
          <List gap="xs">
            <ListHeader
              label="Closed Milestones"
              count={closed.length}
              countLabel={`${closed.length} closed milestones`}
              action={MILESTONE_ACTIONS.toggleClosed.value}
              toggle
              controls="settings-closed-milestones"
              expanded={closedExpanded}
            />
            <div id="settings-closed-milestones" hidden={!closedExpanded}>
              {closedExpanded && (
                <List selectionMode="multiple" ariaLabel="Closed Milestones" gap="xs">
                  {cards(closed)}
                </List>
              )}
            </div>
          </List>
        )}
        {listing && listing.milestones.length === 0 && <Text tone="quiet">No milestones in this project.</Text>}
        {!loaded && !problem && <Text role="status">Loading milestones…</Text>}
        <span class="wa-visually-hidden" role="status" aria-atomic="true">
          {announcement}
        </span>
      </List>
      {menus(open)}
      {/* A collapsed Closed section keeps its menus, so the toolbar's "…" still reaches a selected closed
          milestone the inspector shows (HS2-S0AC2V). */}
      {menus(closed)}
    </section>
  );
}
