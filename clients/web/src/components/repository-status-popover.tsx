import '@kerfjs/ui/badge.css';
import '@kerfjs/ui/empty-state.css';
import '@kerfjs/ui/layout.css';
import '@kerfjs/ui/list-action-row.css';
import '@kerfjs/ui/nav-stack.css';
import '@kerfjs/ui/split-view.css';
import '@kerfjs/ui/state-banner.css';
import '@kerfjs/ui/surface-scaffold.css';

import { remify, space, uiColor } from '@kerfjs/ui/css-values';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';
import { ListHeader } from '@kerfjs/ui/list-header';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Pane } from '@kerfjs/ui/pane';
import { Select } from '@kerfjs/ui/select';
import { SplitView } from '@kerfjs/ui/split-view';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { PopoverDialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { Toolbar } from '@kerfjs/ui/toolbar';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { ToolbarText } from '@kerfjs/ui/toolbar-text';
import { ValueTable, ValueTableRow } from '@kerfjs/ui/value-table';
import {
  ArrowDown,
  ArrowUp,
  CircleCheck,
  GitBranch,
  GitCommitHorizontal,
  GitCompare,
  RefreshCw,
  SquareMinus,
  SquarePen,
  SquarePlus,
  SquareX,
  TriangleAlert,
} from 'lucide';

import type {
  CodeReview,
  MilestoneCommitPage,
  MilestoneSearchSummary,
  RepositoryFile,
  RepositoryFileChange,
  RepositoryStatus,
} from '../api';
import { type TriggeredMenuState } from '../context-menu-position';
import { hostActionsAvailableHere } from '../host-only-actions';
import { REPOSITORY_ACTIONS, REPOSITORY_TARGETS } from '../interaction-attrs/repository';
import { remoteFreshnessCopy } from '../repository-freshness';
import type { RepositoryStatusView } from '../repository-state';
import { RepositoryFileContextMenu } from './repository-file-context-menu';
import { RepositoryFileRows } from './repository-file-rows';
import { RepositorySetup, type RepositorySetupStep } from './repository-setup';
import { type CodeReviewComparison, TicketCodeReview } from './ticket-code-review';

export type RepositoryStatusState =
  'clean' | 'dirty' | 'ahead' | 'behind' | 'diverged' | 'conflicted' | 'uninitialized' | 'error';
export type { RepositoryStatusView } from '../repository-state';
/** A repository file's menu: at the pointer, or anchored to the row's menu button (HS2-52JZA3). */
export interface RepositoryFileMenu extends TriggeredMenuState {
  path: string;
  paths?: string[];
  absolutePath?: string;
  absolutePaths?: string[];
  diff?: 'ticket' | 'staged' | 'unstaged';
  /** The surface that opened the menu; only that surface renders it (one live context menu). */
  source?: 'repository' | 'ticket';
}

export function repositoryStatusState(
  status: RepositoryStatus | null,
  error = '',
  initialized = true,
): RepositoryStatusState {
  if (error) return 'error';
  if (!initialized) return 'uninitialized';
  if (!status) return 'error';
  if (status.conflicted > 0) return 'conflicted';
  if (status.ahead > 0 && status.behind > 0) return 'diverged';
  if (status.behind > 0) return 'behind';
  if (status.ahead > 0) return 'ahead';
  if (status.staged + status.unstaged + status.untracked > 0) return 'dirty';
  return 'clean';
}

const stateCopy: Record<RepositoryStatusState, string> = {
  clean: 'Working tree is clean',
  dirty: 'Local changes have not been committed',
  ahead: 'Local commits have not been pushed',
  behind: 'Remote commits have not been integrated',
  diverged: 'Local and remote histories have diverged',
  conflicted: 'Repository has unresolved conflicts',
  uninitialized: 'Git has not been initialized for this folder',
  error: 'Repository status is unavailable',
};

/** A behavior-only hook (no CSS) on the detail Pane's scroll owner: the pagination observer's root. */
export const DETAIL_SCROLL_OWNER = 'repository-status-popover__detail';

const viewDefinitions = [
  { id: 'staged', label: 'Staged', icon: SquarePlus },
  { id: 'unstaged', label: 'Unstaged', icon: SquareMinus },
  { id: 'untracked', label: 'Untracked', icon: SquarePen },
  { id: 'conflicted', label: 'Conflicted', icon: SquareX },
  { id: 'commits', label: 'Commits', icon: GitCommitHorizontal },
] as const;

const milestoneCommitState = {
  merged: 'Merged',
  unmerged: 'Unmerged',
  unknown: 'Unknown',
} as const;

function milestoneCommitRows(report: MilestoneCommitPage | undefined, loading: boolean, error: string) {
  if (!report)
    return error ? undefined : (
      <EmptyState busy={loading} title={loading ? 'Finding Milestone Commits…' : 'No Milestone Commits Found'} />
    );
  return (
    <List gap="m" textInsets="rl">
      <Text size="compact" tone="quiet" flush>
        {report.default_branch ? `Default branch: ${report.default_branch}` : 'Default branch unavailable'}
      </Text>
      {(report.history_truncated || report.unavailable_sources > 0) && (
        <StateBanner
          tone="warning"
          title="Some Commit Evidence Is Unavailable"
          copyLayout="stacked"
          detail={
            report.history_truncated
              ? 'The local history is shallow or exceeded the scan limit.'
              : 'Some ticket sources could not be read.'
          }
        />
      )}
      {report.items.length === 0 && <EmptyState title="No Linked Commits Found" />}
      {report.items.length > 0 && (
        <ValueTable label="Milestone Commit Reachability">
          {report.items.map((commit) => (
            <ValueTableRow
              label={
                <List gap="none">
                  <Text size="compact" wrap="anywhere" flush>
                    {commit.subject}
                  </Text>
                  <Text size="compact" tone="quiet" wrap="anywhere" flush>
                    {commit.short_sha} · {commit.tickets.join(', ')}
                  </Text>
                </List>
              }
              value={milestoneCommitState[commit.default_branch_state]}
              icon={<LucideIcon icon={GitCommitHorizontal} name="git-commit-horizontal" />}
              rootAttributes={{ 'data-key': commit.sha, 'data-milestone-commit': commit.sha }}
            />
          ))}
        </ValueTable>
      )}
    </List>
  );
}

/**
 * HS2-QFCZFM: the upstream's remote tip against the last fetch, from the server's last read-only
 * check. The explicit Refresh runs a new check; the time is absolute, so no clock ticks here.
 */
function remoteRow(current: RepositoryStatus) {
  const copy = remoteFreshnessCopy(current.remote_freshness);
  return (
    <ValueTableRow
      label="Remote"
      rootAttributes={{ 'data-remote-freshness': current.remote_freshness?.state ?? 'none' }}
      value={
        <List gap="none">
          <Text flush>{copy.summary}</Text>
          {copy.detail ? (
            <Text size="compact" tone="quiet" wrap="anywhere" flush>
              {copy.detail}
            </Text>
          ) : undefined}
        </List>
      }
    />
  );
}

export function RepositoryStatusPopover({
  status,
  error = '',
  initialized = true,
  setupStep,
  setupBusy = false,
  setupError = '',
  refreshing = false,
  view = 'unstaged',
  fileMenu,
  selectedFiles = [],
  embedded = false,
  comparison,
  expandedCommits,
  detailFiles,
  detailCommits,
  detailLoading = false,
  detailError = '',
  detailHasMore = false,
  milestoneFilter,
  compact = false,
  detailActive = false,
  hostActionsAvailable = hostActionsAvailableHere(),
}: {
  status: RepositoryStatus | null;
  error?: string;
  initialized?: boolean;
  setupStep?: RepositorySetupStep;
  setupBusy?: boolean;
  setupError?: string;
  refreshing?: boolean;
  view?: RepositoryStatusView;
  fileMenu?: RepositoryFileMenu;
  selectedFiles?: readonly string[];
  embedded?: boolean;
  comparison?: CodeReviewComparison;
  expandedCommits?: readonly string[];
  detailFiles?: RepositoryFile[];
  detailCommits?: CodeReview['commits'];
  detailLoading?: boolean;
  detailError?: string;
  detailHasMore?: boolean;
  milestoneFilter?: { value: string; choices: readonly MilestoneSearchSummary[]; report?: MilestoneCommitPage };
  /** A compact device class: the list-detail layout becomes a NavStack drill-down (HS2-3B8345). */
  compact?: boolean;
  /** In compact mode, whether the selected view's detail is pushed over the list. */
  detailActive?: boolean;
  /** False on a remote client: open, reveal, and diff-tool actions render disabled (HS2-TYS5SS). */
  hostActionsAvailable?: boolean;
}) {
  const recoveryStep = error ? undefined : (setupStep ?? (!initialized ? 'initialize' : undefined)),
    state = repositoryStatusState(status, error, initialized),
    branch = status?.branch || 'No branch',
    upstream = status?.upstream || 'No upstream';
  const files = repositoryFilesForView(detailFiles ?? status?.files ?? [], view);
  const review: CodeReview | undefined = status
    ? {
        commits: detailCommits ?? status.commits ?? [],
        ranges: status.ranges ?? [],
        difftool: status.difftool,
        truncated: Boolean(status.truncated),
      }
    : undefined;
  const actions = (
    <>
      {comparison && !recoveryStep && (
        <ToolbarControlGroup label="Repository Comparison" buttonAppearance="push" single>
          <button
            type="button"
            {...REPOSITORY_ACTIONS.toggleRepositoryComparison.attrs}
            aria-label="Compare Two Commits"
            title="Compare two commits"
            aria-pressed={String(comparison.active)}
          >
            <LucideIcon icon={GitCompare} name="git-compare" />
          </button>
        </ToolbarControlGroup>
      )}
      <ToolbarControlGroup label="Repository Refresh" single>
        <button
          type="button"
          {...REPOSITORY_ACTIONS.refreshRepositoryStatus.attrs}
          disabled={refreshing}
          aria-label={refreshing ? 'Refreshing repository status' : 'Refresh repository status'}
        >
          <LucideIcon icon={RefreshCw} name="refresh-cw" />
        </button>
      </ToolbarControlGroup>
    </>
  );
  // The heading (icon, title, summary, and actions) belongs to the detail column of the list-detail
  // layout, not to a header spanning both columns (HS2-3B8345, Kerf recipe-list-detail-dialog).
  const troubled = state === 'error' || state === 'conflicted',
    stateColor =
      state === 'clean'
        ? uiColor('success-on-quiet')
        : troubled
          ? uiColor('danger-on-quiet')
          : uiColor('brand-on-quiet'),
    stateIcon = state === 'clean' ? CircleCheck : troubled ? TriangleAlert : GitBranch,
    stateIconName = state === 'clean' ? 'circle-check' : troubled ? 'triangle-alert' : 'git-branch',
    summary =
      recoveryStep === 'initialize'
        ? 'Initialize Git here to enable repository status'
        : recoveryStep === 'remote'
          ? 'Git is ready; add an origin remote or skip for now'
          : stateCopy[state];
  const heading = (
    <Toolbar
      dividerSides=""
      leading={
        <>
          <ToolbarControlGroup single tileTone={state === 'clean' ? 'success' : troubled ? 'danger' : 'brand'}>
            <LucideIcon color={stateColor} icon={stateIcon} name={stateIconName} />
          </ToolbarControlGroup>
          <ToolbarText
            text={recoveryStep === 'initialize' ? 'This folder is not a Git repository' : 'Repository Status'}
            id="repository-status-title"
            size="xlarge"
            description={summary}
          />
        </>
      }
      trailing={actions}
    />
  );
  const sidebar = (current: RepositoryStatus) => (
    <>
      {/* Each table keeps its content height when the compact drill-down runs out of room; the
          pane scrolls instead (HS2-QFCZFM; upstream KF-J95ADH, removal HS2-EJ97YH). */}
      <List flex="none">
        <ValueTable label="Repository identity">
          <ValueTableRow label="Branch" value={branch} />
          <ValueTableRow label="Upstream" value={upstream} />
        </ValueTable>
      </List>
      <List flex="none">
        <ValueTable label="Repository synchronization">
          <ValueTableRow
            label="Ahead"
            value={
              <>
                <LucideIcon icon={ArrowUp} name="arrow-up" size={14.4} color={uiColor('text-quiet')} />
                {current.ahead}
              </>
            }
          />
          <ValueTableRow
            label="Behind"
            value={
              <>
                <LucideIcon icon={ArrowDown} name="arrow-down" size={14.4} color={uiColor('text-quiet')} />
                {current.behind}
              </>
            }
          />
          {remoteRow(current)}
        </ValueTable>
      </List>
      <nav aria-label="Repository Views">
        <ListHeader label="Views" />
        {viewDefinitions.map((item) => (
          <ListItem
            action="select-repository-view"
            itemId={item.id}
            selected={view === item.id}
            icon={
              <LucideIcon
                icon={item.icon}
                name={
                  item.id === 'commits'
                    ? 'git-commit-horizontal'
                    : item.id === 'untracked'
                      ? 'square-pen'
                      : item.id === 'conflicted'
                        ? 'square-x'
                        : item.id === 'staged'
                          ? 'square-plus'
                          : 'square-minus'
                }
              />
            }
            label={item.label}
            status={String(repositoryViewCount(current, item.id))}
          />
        ))}
      </nav>
    </>
  );
  const detail = (
    <>
      {view === 'commits' && milestoneFilter && (
        <List controlInsets="rl">
          <Select
            name={REPOSITORY_TARGETS.milestoneFilter.value}
            label="Milestone"
            value={milestoneFilter.value}
            choices={[
              { value: '', label: 'All Commits' },
              ...milestoneFilter.choices.map((item) => ({
                value: item.id,
                label: item.integration_branch ? `${item.title} · ${item.integration_branch}` : item.title,
              })),
            ]}
          />
        </List>
      )}
      {view === 'commits' ? (
        milestoneFilter?.value ? (
          milestoneCommitRows(milestoneFilter.report, detailLoading, detailError)
        ) : (
          <TicketCodeReview
            embedded
            title="Commits"
            emptyMessage="No commits were found in this repository."
            loadingMessage="Finding commits…"
            action="open-repository-review"
            review={review}
            comparison={comparison}
            expandedCommits={expandedCommits}
            hostActionsAvailable={hostActionsAvailable}
            loading={detailLoading && review?.commits.length === 0}
          />
        )
      ) : (
        <RepositoryFileRows
          files={files.map((file) => ({ ...file, change: repositoryFileChange(file, view) }))}
          label={`${view} files`}
          source="repository"
          emptyMessage={detailLoading ? undefined : `No ${view} files.`}
          selectedFiles={selectedFiles}
        />
      )}
      {detailError && <StateBanner tone="danger" urgency="alert" title={detailError} />}
      {(detailHasMore || detailLoading) && (
        <div data-repository-pagination-sentinel="true">
          <EmptyState busy={detailLoading} title={detailLoading ? 'Loading more…' : 'Load more'} />
        </div>
      )}
    </>
  );
  const compactSplit = compact && Boolean(status) && !recoveryStep;
  const viewLabel = viewDefinitions.find((item) => item.id === view)?.label ?? 'Changes';
  return (
    // Kerf's PopoverDialogSurface owns the chrome, viewport-bounded size, fill, and embedded flow
    // (KF-XHECB9, HS2-5242DR).
    <PopoverDialogSurface
      id={embedded ? undefined : 'repository-status-popover'}
      className="repository-status-popover"
      presentation={embedded ? 'embedded' : 'overlay'}
      preferredWidth={remify(1024)}
      height={remify(640)}
      viewportGutter={space('xs')}
      bodyLayout="fill"
      rootAttributes={{
        'data-repository-surface': 'repository-status',
        'data-state': state,
        'data-view': view,
        ...(recoveryStep ? { 'data-setup-step': recoveryStep } : {}),
      }}
      {...(compactSplit ? { label: 'Repository Status' } : { labelledBy: 'repository-status-title' })}
    >
      {status && !recoveryStep ? (
        <SplitView
          id="repository-status-split"
          label="Repository status"
          className="repository-status-popover__split"
          listWidth={{ size: 432, maxFraction: 0.5 }}
          compact={compact}
          detailActive={detailActive}
          listTitle={compact ? 'Repository Status' : 'Repository'}
          detailTitle={viewLabel}
          backLabel="Back to Repository Views"
          compactStack={{ list: { toolbar: { trailing: actions } }, detail: { toolbar: { trailing: actions } } }}
          list={
            compact ? (
              <Pane label="Repository">
                {/* The stack toolbar carries the title and actions on compact devices; the state stays visible. */}
                <StateBanner
                  tone={state === 'clean' ? 'success' : troubled ? 'danger' : 'info'}
                  icon={<LucideIcon icon={stateIcon} name={stateIconName} color={stateColor} size="s" />}
                  title={summary}
                />
                {sidebar(status)}
              </Pane>
            ) : (
              <Pane
                label="Repository"
                header={<Toolbar label="Repository" leading={<ToolbarText text="Repository" />} />}
              >
                {sidebar(status)}
              </Pane>
            )
          }
          detail={
            compact ? (
              <Pane label={viewLabel} contentLabel={viewLabel} contentClassName={DETAIL_SCROLL_OWNER}>
                {detail}
              </Pane>
            ) : (
              <Pane
                label="Repository Status"
                header={heading}
                contentLabel={viewLabel}
                contentClassName={DETAIL_SCROLL_OWNER}
              >
                {detail}
              </Pane>
            )
          }
        />
      ) : (
        <Pane label="Repository Status" header={heading}>
          {recoveryStep && <RepositorySetup step={recoveryStep} busy={setupBusy} error={setupError} />}
          {!recoveryStep && !status && !error && <EmptyState busy title="Loading Repository Status…" />}
          {!recoveryStep && Boolean(error) && <StateBanner tone="danger" urgency="alert" title={error} />}
        </Pane>
      )}
      {fileMenu && fileMenu.source !== 'ticket' && (
        <RepositoryFileContextMenu
          menu={fileMenu}
          platform={status?.platform}
          hostActionsAvailable={hostActionsAvailable}
        />
      )}
    </PopoverDialogSurface>
  );
}

export function repositoryFilesForView(files: RepositoryFile[], view: RepositoryStatusView): RepositoryFile[] {
  if (view === 'commits') return [];
  return files.filter((file) =>
    view === 'staged'
      ? Boolean(file.staged) && !file.conflicted
      : view === 'unstaged'
        ? Boolean(file.unstaged) && !file.untracked && !file.conflicted
        : view === 'untracked'
          ? file.untracked
          : file.conflicted,
  );
}

export function repositoryAbsolutePath(
  root: string | undefined,
  path: string,
  platform: RepositoryStatus['platform'],
): string | undefined {
  if (!root) return undefined;
  const separator = platform === 'windows' ? '\\' : '/';
  return `${root.replace(/[\\/]+$/, '')}${separator}${platform === 'windows' ? path.replaceAll('/', '\\') : path}`;
}

function repositoryViewCount(status: RepositoryStatus, view: RepositoryStatusView): number {
  if (view === 'commits') return status.commit_count ?? status.commits?.length ?? 0;
  return status[view];
}

function repositoryFileChange(
  file: RepositoryFile,
  view: Exclude<RepositoryStatusView, 'commits'>,
): RepositoryFileChange {
  if (view === 'conflicted') return 'unmerged';
  if (view === 'untracked') return 'untracked';
  return file[view] ?? 'modified';
}
