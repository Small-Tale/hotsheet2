import '@kerfjs/ui/badge.css';
import '@kerfjs/ui/empty-state.css';
import '@kerfjs/ui/layout.css';
import '@kerfjs/ui/list-action-row.css';
import '@kerfjs/ui/nav-stack.css';
import '@kerfjs/ui/split-view.css';
import '@kerfjs/ui/state-banner.css';
import '@kerfjs/ui/surface-scaffold.css';

import { remify, space, uiColor } from '@kerfjs/ui/css-values';
import { ListHeader } from '@kerfjs/ui/list-header';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Pane } from '@kerfjs/ui/pane';
import { SplitView } from '@kerfjs/ui/split-view';
import { PopoverDialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Toolbar } from '@kerfjs/ui/toolbar';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { ToolbarText } from '@kerfjs/ui/toolbar-text';
import { CircleHelp, FileCode2, FileText, FlaskConical, GitCompare } from 'lucide';

import type { CodeReview, RepositoryStatus } from '../api';
import { hostActionsAvailableHere } from '../host-only-actions';
import { DiffToolMissingNotice } from './diff-tool-missing-notice';
import { RepositoryFileContextMenu } from './repository-file-context-menu';
import { RepositoryFileRows } from './repository-file-rows';
import type { RepositoryFileMenu } from './repository-status-popover';

export type ChangeEvidenceView = 'docs' | 'tests' | 'source' | 'other';

const evidenceViews = [
  { id: 'docs', label: 'Docs', icon: FileText, iconName: 'file-text' },
  { id: 'tests', label: 'Tests', icon: FlaskConical, iconName: 'flask-conical' },
  { id: 'source', label: 'Source', icon: FileCode2, iconName: 'file-code-2' },
  { id: 'other', label: 'Other', icon: CircleHelp, iconName: 'circle-help' },
] as const;

export function ChangeEvidenceDialog({
  review,
  view = 'docs',
  embedded = false,
  fileMenu,
  selectedFiles = [],
  platform,
  compact = false,
  hostActionsAvailable = hostActionsAvailableHere(),
}: {
  review?: CodeReview;
  view?: ChangeEvidenceView;
  embedded?: boolean;
  /** A compact device class stacks the views above the files in one column (HS2-B2MD8Z). */
  compact?: boolean;
  fileMenu?: RepositoryFileMenu;
  selectedFiles?: readonly string[];
  platform?: RepositoryStatus['platform'];
  /** False on a remote client: open, reveal, and diff-tool actions render disabled (HS2-TYS5SS). */
  hostActionsAvailable?: boolean;
}) {
  const files = review?.files ?? [],
    visible = files.filter((file) => file.category === view);
  const heading = (
    <Toolbar
      dividerSides=""
      leading={
        <>
          <ToolbarControlGroup single tileTone="brand">
            <LucideIcon color={uiColor('brand-on-quiet')} icon={GitCompare} name="git-compare" />
          </ToolbarControlGroup>
          <ToolbarText
            text="Change Evidence"
            id="change-evidence-title"
            size="xlarge"
            description="Files changed across the ticket's complete commit range"
          />
        </>
      }
    />
  );
  const navigation = (
    <nav aria-label="Change Evidence Views">
      {compact ? <ListHeader label="Views" /> : <></>}
      {evidenceViews.map((item) => (
        <ListItem
          action="select-change-evidence-view"
          itemId={item.id}
          selected={view === item.id}
          icon={<LucideIcon icon={item.icon} name={item.iconName} />}
          label={item.label}
          status={String(files.filter((file) => file.category === item.id).length)}
        />
      ))}
    </nav>
  );
  const fileRows = (
    <>
      {review && !review.difftool && <DiffToolMissingNotice />}
      <RepositoryFileRows
        files={visible}
        label={`${view} change evidence`}
        source="ticket"
        emptyMessage={`No ${view} files.`}
        selectedFiles={selectedFiles}
      />
    </>
  );
  return (
    <PopoverDialogSurface
      id={embedded ? undefined : 'change-evidence-dialog'}
      className="change-evidence-dialog"
      presentation={embedded ? 'embedded' : 'overlay'}
      preferredWidth={remify(832)}
      height={remify(512)}
      viewportGutter={space('xs')}
      bodyLayout="fill"
      rootAttributes={{ 'data-repository-surface': 'change-evidence', 'data-view': view }}
      labelledBy="change-evidence-title"
    >
      {compact ? (
        <Pane label="Change Evidence" header={heading} contentLabel={`${view} Change Evidence`}>
          {navigation}
          {fileRows}
        </Pane>
      ) : (
        <SplitView
          id="change-evidence-split"
          label="Change Evidence"
          listWidth={{ size: 240, maxFraction: 0.4 }}
          list={
            <Pane
              label="Change Evidence Views"
              header={<Toolbar label="Views" leading={<ToolbarText text="Views" />} />}
            >
              {navigation}
            </Pane>
          }
          detail={
            <Pane label="Change Evidence" header={heading} contentLabel={`${view} Change Evidence`}>
              {fileRows}
            </Pane>
          }
        />
      )}
      {fileMenu?.source === 'ticket' && (
        <RepositoryFileContextMenu menu={fileMenu} platform={platform} hostActionsAvailable={hostActionsAvailable} />
      )}
    </PopoverDialogSurface>
  );
}
