import { remify } from '@kerfjs/ui/css-values';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';
import { ListHeader } from '@kerfjs/ui/list-header';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { ValueTable, ValueTableRow } from '@kerfjs/ui/value-table';
import { RefreshCw } from 'lucide';

import { VIEWS_AND_SAVED_VIEWS_ACTIONS } from '../interaction-attrs/views-and-saved-views';
import { workerFileChange, type WorkerGitStatus, type WorkerLocation, workerLocationProblem } from '../worker-location';

/** HS2-F27PB6: the open Worker Git Status dialog. `location` is the view's, until the read answers. */
export interface WorkerGitStatusDialogState {
  projectId: string;
  sourceId: string;
  worker: string;
  label: string;
  location: WorkerLocation | null;
  loading: boolean;
  error: string;
  report?: WorkerGitStatus;
}

const count = (value: number | null | undefined) => (value === null || value === undefined ? 'Unknown' : String(value));

/**
 * HS2-F27PB6: one worker's branch, worktree, working-tree changes and default-branch relationship,
 * read from the checkout the server validated. Inspection only: Refresh and Close are its controls.
 */
export function WorkerGitStatusDialog({
  state,
  compact = false,
}: {
  state?: WorkerGitStatusDialogState;
  /** Phone width: the dialog fills the screen (the region plan's full-screen sheet). */
  compact?: boolean;
}) {
  if (!state) return <></>;
  const location = state.report ? state.report.location : state.location,
    status = state.report?.status ?? null,
    problem = workerLocationProblem(location),
    files = status?.files ?? [];
  const checkout = location?.state === 'checkout' ? location : undefined;
  return (
    <DialogSurface
      label={`${state.label} Git Status`}
      presentation={compact ? 'fullscreen' : 'modal'}
      preferredWidth={remify(640)}
      viewportGutter={remify(16)}
      headerActions={
        <ToolbarControlGroup label="Worker Git Status Refresh" single>
          <button
            type="button"
            {...VIEWS_AND_SAVED_VIEWS_ACTIONS.refreshWorkerGitStatus.attrs}
            disabled={state.loading}
            aria-label={state.loading ? 'Refreshing Git status' : 'Refresh Git status'}
          >
            <LucideIcon icon={RefreshCw} name="refresh-cw" />
          </button>
        </ToolbarControlGroup>
      }
      rootAttributes={{
        'data-key': 'worker-git-status-dialog',
        'data-worker-git-status': state.worker,
        'data-location-state': location?.state ?? 'none',
        'data-controlled-open': 'true',
      }}
    >
      <List gap="l">
        {problem !== null && (
          <StateBanner
            tone={location?.state === 'missing' ? 'warning' : 'neutral'}
            title={
              !location ? 'Location Unknown' : location.state === 'missing' ? 'Worktree Missing' : 'Location Unknown'
            }
            detail={problem}
            copyLayout="stacked"
            rootAttributes={{ 'data-key': 'worker-git-status-problem' }}
          />
        )}
        {state.error !== '' && (
          <StateBanner
            tone="danger"
            urgency="alert"
            title={state.error}
            rootAttributes={{ 'data-key': 'worker-git-status-error' }}
          />
        )}
        {checkout && (
          <ValueTable label="Worker Location" stackBelow="compact" rootAttributes={{ 'data-worker-location': '' }}>
            <ValueTableRow
              label="Branch"
              value={checkout.branch ?? (checkout.detached_at ? `Detached at ${checkout.detached_at}` : 'No branch')}
            />
            <ValueTableRow
              label="Worktree"
              value={checkout.path === '.' ? 'Project checkout' : checkout.path}
              rootAttributes={{ 'data-worker-worktree': checkout.path }}
            />
            {status && <ValueTableRow label="Upstream" value={status.upstream ?? 'No upstream'} />}
            {status && <ValueTableRow label="Ahead / Behind Upstream" value={`${status.ahead} / ${status.behind}`} />}
          </ValueTable>
        )}
        {checkout && state.report && (
          <ValueTable label="Default Branch" stackBelow="compact" rootAttributes={{ 'data-worker-default-branch': '' }}>
            <ValueTableRow label="Default Branch" value={state.report.default_branch ?? 'Unavailable'} />
            <ValueTableRow
              label="Ahead / Behind Default Branch"
              value={`${count(state.report.default_ahead)} / ${count(state.report.default_behind)}`}
              rootAttributes={{ 'data-worker-default-divergence': '' }}
            />
          </ValueTable>
        )}
        {checkout && !state.report && state.loading && <EmptyState busy title="Loading Git Status…" />}
        {status && (
          <List gap="xs">
            <ListHeader
              label={`Working Tree Changes · ${status.staged + status.unstaged + status.untracked + status.conflicted}`}
            />
            {files.length === 0 ? (
              <EmptyState title="Working Tree Is Clean" />
            ) : (
              <ValueTable label="Working Tree Changes" density="compact" rootAttributes={{ 'data-worker-changes': '' }}>
                {files.map((file) => (
                  <ValueTableRow
                    label={file.original_path ? `${file.path} (from ${file.original_path})` : file.path}
                    value={workerFileChange(file)}
                    rootAttributes={{ 'data-key': file.path, 'data-worker-change': file.path }}
                  />
                ))}
              </ValueTable>
            )}
            {state.report?.files_truncated && (
              <StateBanner
                tone="info"
                title="Only the First 500 Changed Files Are Listed"
                rootAttributes={{ 'data-key': 'worker-git-status-truncated' }}
              />
            )}
          </List>
        )}
      </List>
    </DialogSurface>
  );
}
