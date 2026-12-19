import '@kerfjs/ui/badge.css';
import '@kerfjs/ui/empty-state.css';
import '@kerfjs/ui/layout.css';
import '@kerfjs/ui/list-action-row.css';
import '@kerfjs/ui/nav-stack.css';
import '@kerfjs/ui/split-view.css';
import '@kerfjs/ui/state-banner.css';
import '@kerfjs/ui/surface-scaffold.css';

import { Badge } from '@kerfjs/ui/badge';
import { uiColor } from '@kerfjs/ui/css-values';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { ListActionRow } from '@kerfjs/ui/list-action-row';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Text } from '@kerfjs/ui/text';
import { CircleCheck, Ellipsis } from 'lucide';

import type { RepositoryFile, RepositoryFileChange } from '../api';
import { REPOSITORY_ACTIONS } from '../interaction-attrs/repository';

type RepositoryFileRow = Pick<RepositoryFile, 'path' | 'original_path'> & { change: RepositoryFileChange };

const changeTone = (change: RepositoryFileChange) =>
  change === 'added' ? 'success' : change === 'deleted' || change === 'unmerged' ? 'danger' : 'neutral';

/** The divided, selectable file rows shared by Repository Status and Change evidence. */
export function RepositoryFileRows({
  files,
  label,
  source,
  emptyMessage,
  selectedFiles,
}: {
  files: RepositoryFileRow[];
  label: string;
  source: 'repository' | 'ticket';
  /** Omit while the first page is still loading so no empty state flashes. */
  emptyMessage?: string;
  selectedFiles: readonly string[];
}) {
  if (files.length === 0)
    return emptyMessage ? (
      <EmptyState
        icon={<LucideIcon icon={CircleCheck} name="circle-check" size="l" color={uiColor('success-on-quiet')} />}
        title={emptyMessage}
      />
    ) : (
      <></>
    );
  return (
    <div role="list" aria-label={label} data-repository-file-list>
      {files.map((file, index) => (
        <ListActionRow
          action="select-repository-file"
          itemId={file.path}
          // Dividers only between rows, so Kerf rounds the last/only row's outer corners (KF-AQN4H7).
          divider={index < files.length - 1 ? 'after' : 'none'}
          state={file.change}
          pressed={selectedFiles.includes(file.path)}
          multiline
          title={`${file.path} — ${fileChangeLabel(file.change)}. Select; right-click for actions; double-click to open`}
          accessibleLabel={`${file.path}, ${fileChangeLabel(file.change)}. Select file`}
          icon={
            <Badge tone={changeTone(file.change)} shape="rounded" size="compact" ariaHidden>
              {repositoryFileStatusLetter(file.change)}
            </Badge>
          }
          label={middleEllipsisPath(file.path)}
          description={file.original_path ? <>from {middleEllipsisPath(file.original_path)}</> : undefined}
          trailingAction={REPOSITORY_ACTIONS.openRepositoryFileMenuTrigger.attrs['data-action']}
          trailingActionLabel={`Actions for ${file.path}`}
          trailingActionIcon={<LucideIcon size="s" icon={Ellipsis} name="ellipsis" />}
          trailingActionAttributes={{ 'data-file-menu-source': source, 'aria-haspopup': 'menu' }}
        />
      ))}
    </div>
  );
}

export function repositoryFileStatusLetter(change: RepositoryFileChange): string {
  return change === 'untracked'
    ? '?'
    : change === 'type_changed'
      ? 'T'
      : change === 'unmerged'
        ? 'U'
        : change.charAt(0).toUpperCase();
}

function fileChangeLabel(change: RepositoryFileChange): string {
  return change === 'type_changed' ? 'Type changed' : change.charAt(0).toUpperCase() + change.slice(1);
}

/** A path truncated in the middle, keeping its file name visible (Kerf Text, KF-XYA6VR). */
function middleEllipsisPath(path: string) {
  return (
    <Text variant="span" border="none" wrap="truncate" truncate="middle" truncateKeep="segment">
      {path}
    </Text>
  );
}
