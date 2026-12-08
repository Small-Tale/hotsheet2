import './project-tab.css';

import { uiColor } from '@kerfjs/ui/css-values';
import { LoadingSpinner } from '@kerfjs/ui/loading-spinner';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Row } from '@kerfjs/ui/row';
import { TabBarItem } from '@kerfjs/ui/tab-bar-item';
import { ArchiveRestore, Bell, CircleAlert, Cloud, WifiOff, X } from 'lucide';

export type ProjectTabLocation = 'local' | 'remote';

/** The busy/opening spinner's pixel size in the tab's 16px trailing slot, sized by Kerf's LoadingSpinner `size` (HS2-JVPPVV). */
export const PROJECT_TAB_SPINNER_SIZE = 12.8;

export interface ProjectTabProps {
  id: string;
  name: string;
  location: ProjectTabLocation;
  selected?: boolean;
  busy?: boolean;
  disconnected?: boolean;
  attention?: boolean;
  /** Why the project needs attention; names the alert icon (for example a halted AI session). */
  attentionLabel?: string;
  restoreFailure?: boolean;
  /**
   * A remembered project that is still opening in the background after startup revealed the active
   * one (HS2-2BEJXD): Kerf's named `pending` TabBarItem (HS2-XGSSK1) keeps the dimmed name as the visible and
   * accessible name with a decorative opening spinner; it stays selectable (the app shows an opening panel)
   * while close and drag are off.
   */
  pending?: boolean;
  closable?: boolean;
  draggable?: boolean;
  notificationCount?: number;
  upNextCount?: number;
  activeTicketCount?: number;
  countsPartial?: boolean;
  operation?: { label: string; state: 'running' | 'failed' | 'succeeded' | 'interrupted'; percent?: number };
  /** A drag over this tab would copy tickets or stage files here; rendered, never set on the node (HS2-6KNWYT). */
  dropTarget?: 'ticket' | 'file';
}

export function projectTabUpNextLabel(count: number): string {
  return Math.max(0, Math.trunc(count)) > 99 ? '99+' : String(Math.max(0, Math.trunc(count)));
}

/** The pending-notification bell's name, shared by the tab and the phone Project select (HS2-90JEXX). */
export function projectTabNotificationLabel(count: number): string {
  return `${count} pending notification${count === 1 ? '' : 's'}`;
}

/** The activity ring caps its drawn segments here to stay legible; beyond this the count grows but the ring does not. */
export const PROJECT_TAB_MAX_ACTIVITY_SEGMENTS = 8;

export function projectTabActivitySegments(count: number): number {
  return Math.min(PROJECT_TAB_MAX_ACTIVITY_SEGMENTS, Math.max(1, Math.trunc(count)));
}

export function projectTabActivityDash(count: number): string {
  const segments = projectTabActivitySegments(count),
    round = (value: number) => Number(value.toFixed(4)),
    circumference = 2 * Math.PI * 9;
  return `${round((circumference * 0.75) / segments)} ${round((circumference * 0.25) / segments)}`;
}

function ProjectTabActivityRing({ count }: { count: number }) {
  return (
    <svg
      class="project-tab__activity-ring"
      data-segments={String(projectTabActivitySegments(count))}
      viewBox="0 0 24 24"
      aria-hidden="true"
    >
      <circle class="project-tab__activity-track" cx="12" cy="12" r="9" />
      <circle
        class="project-tab__activity-segments"
        cx="12"
        cy="12"
        r="9"
        stroke-dasharray={projectTabActivityDash(count)}
      />
    </svg>
  );
}

/** The project status a tab draws; the Restore Project menu draws the same fields for a minimized project (HS2-R64JXA). */
export type ProjectStatusProps = Pick<
  ProjectTabProps,
  | 'location'
  | 'busy'
  | 'disconnected'
  | 'attention'
  | 'attentionLabel'
  | 'pending'
  | 'notificationCount'
  | 'upNextCount'
  | 'activeTicketCount'
  | 'countsPartial'
  | 'operation'
>;

/**
 * The location icon a project tab leads with: the cloud for a remote project, nothing for a local one.
 * Shared with the Restore Project menu so a minimized remote project reads the same (HS2-R64JXA).
 */
export function projectLocationIcon(location: ProjectTabLocation) {
  return location === 'remote' ? <LucideIcon icon={Cloud} name="cloud" /> : undefined;
}

/**
 * The project tab's trailing status: the operation chip, attention and disconnected icons, the
 * notification bell, the Up Next badge with its active-ticket ring, and the busy/opening spinner. The
 * tab and the Restore Project menu row render this one presentation so they cannot drift (HS2-R64JXA).
 */
export function projectStatusIndicators({
  busy = false,
  disconnected = false,
  attention = false,
  attentionLabel,
  pending = false,
  notificationCount = 0,
  upNextCount = 0,
  activeTicketCount = 0,
  countsPartial = false,
  operation,
}: ProjectStatusProps) {
  const normalizedUpNextCount = Math.max(0, Math.trunc(upNextCount)),
    normalizedActiveTicketCount = Math.max(0, Math.trunc(activeTicketCount));
  const workLabel = [
    normalizedUpNextCount > 0
      ? `${countsPartial ? 'At least ' : ''}${normalizedUpNextCount} Up Next ticket${normalizedUpNextCount === 1 ? '' : 's'}`
      : '',
    normalizedActiveTicketCount > 0
      ? `${countsPartial ? 'at least ' : ''}${normalizedActiveTicketCount} active ticket${normalizedActiveTicketCount === 1 ? '' : 's'}`
      : '',
  ]
    .filter(Boolean)
    .join(', ');
  const work = workLabel ? (
    <span
      class="project-tab__work"
      data-active={String(normalizedActiveTicketCount > 0)}
      data-active-count={String(normalizedActiveTicketCount)}
      data-up-next-count={String(normalizedUpNextCount)}
      aria-label={workLabel}
      title={workLabel}
    >
      {normalizedActiveTicketCount > 0 && <ProjectTabActivityRing count={normalizedActiveTicketCount} />}
      <span class="project-tab__work-count" aria-hidden="true">
        {projectTabUpNextLabel(normalizedUpNextCount)}
      </span>
    </span>
  ) : undefined;
  const notification =
    notificationCount > 0 ? (
      <span
        class="project-tab__notification"
        aria-label={projectTabNotificationLabel(notificationCount)}
        title={projectTabNotificationLabel(notificationCount)}
      >
        <LucideIcon size={11.52} icon={Bell} name="bell" />
        <span aria-hidden="true">{notificationCount}</span>
      </span>
    ) : undefined;
  const attentionIcon = (
    <span
      class="project-tab__state project-tab__state--attention"
      // Clicking the icon on a project tab presents the waiting session's popup again (HS2-BM4Y6J).
      data-project-attention=""
      role={attentionLabel ? 'img' : undefined}
      aria-label={attentionLabel}
      title={attentionLabel}
    >
      <LucideIcon icon={CircleAlert} name="circle-alert" color={uiColor('danger-on-quiet')} />
    </span>
  );
  const disconnectedIcon = (
    <span class="project-tab__state" role="img" aria-label="Server disconnected" title="Server disconnected">
      <LucideIcon icon={WifiOff} name="wifi-off" color={uiColor('neutral-on-quiet')} />
    </span>
  );
  const trailing = pending ? (
    <span class="project-tab__busy">
      <LoadingSpinner size={PROJECT_TAB_SPINNER_SIZE} />
    </span>
  ) : work || notification ? (
    <Row gap="2xs" vAlign="middle" className="project-tab__indicators">
      {/* Attention stays visible beside counts, so a halted AI session is never hidden (HS2-HJ4D1H). */}
      {attention && attentionIcon}
      {disconnected && disconnectedIcon}
      {notification}
      {work}
    </Row>
  ) : busy ? (
    <span class="project-tab__busy">
      <LoadingSpinner label="Project busy" size={PROJECT_TAB_SPINNER_SIZE} />
    </span>
  ) : disconnected ? (
    disconnectedIcon
  ) : attention ? (
    attentionIcon
  ) : undefined;
  return operation ? (
    <Row gap="2xs" vAlign="middle" className="project-tab__indicators">
      <span
        class="project-tab__operation"
        data-state={operation.state}
        aria-label={operation.label}
        title={operation.label}
      >
        <LucideIcon icon={ArchiveRestore} name="archive-restore" />
        {operation.percent !== undefined && <small aria-hidden="true">{Math.floor(operation.percent)}%</small>}
      </span>
      {trailing}
    </Row>
  ) : (
    trailing
  );
}

export function ProjectTab({
  id,
  name,
  location,
  selected = false,
  busy = false,
  disconnected = false,
  attention = false,
  attentionLabel,
  restoreFailure = false,
  pending = false,
  closable = true,
  draggable = true,
  notificationCount,
  upNextCount,
  activeTicketCount,
  countsPartial,
  operation,
  dropTarget,
}: ProjectTabProps) {
  return (
    <TabBarItem
      id={id}
      name={name}
      selected={selected}
      attention={attention}
      dropTarget={dropTarget !== undefined}
      closable={closable && !pending}
      draggable={draggable && !pending}
      pending={pending}
      // Kerf ellipsizes a local name before the strip scrolls (HS2-A7QPW4). A remote name
      // (`<host> · <project>`) keeps its full width and the strip scrolls instead; only a remote tab
      // wider than the whole strip fits the strip with an ellipsis and a full-name title (HS2-08P0V5,
      // KF-0M3ZPT). Kerf also paints the drop-target state the drag handler marks
      // (HS2-T67Z3N); no app class on the root.
      nameOverflow={location === 'remote' ? 'visible' : 'ellipsis'}
      selectAction="select-project-tab"
      closeAction="close-project-tab"
      closeIcon={<LucideIcon icon={X} name="x" />}
      leading={projectLocationIcon(location)}
      trailing={projectStatusIndicators({
        location,
        busy,
        disconnected,
        attention,
        attentionLabel,
        pending,
        notificationCount,
        upNextCount,
        activeTicketCount,
        countsPartial,
        operation,
      })}
      rootAttributes={{
        'data-tab-kind': 'project',
        'data-project-id': id,
        'data-ticket-drop-project': id,
        'data-location': location,
        'data-busy': String(busy),
        'data-disconnected': String(disconnected),
        'data-restore-failure': String(restoreFailure),
        // Kerf's TabBarItem owns `data-pending` (its named-pending state); the project's opening state is app-owned.
        'data-project-pending': String(pending),
        'data-dragging-ticket': dropTarget === 'ticket' ? 'true' : undefined,
        'data-dragging-file': dropTarget === 'file' ? 'true' : undefined,
      }}
    />
  );
}
