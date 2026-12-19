import { delegate, type Signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { type ContextMenuPosition, menuTriggerAnchor, viewportSafePointerPosition } from '../context-menu-position';
import { REPOSITORY_ACTIONS, REPOSITORY_TARGETS } from '../interaction-attrs/repository';
import { keyboardMenuTrigger, wireKeyboardContextMenu } from '../keyboard-context-menu';
import { updateRepositoryFileSelection } from '../repository-file-selection';
import type { ChangeEvidenceView } from './change-evidence-dialog';
import type { RepositoryFileMenu, RepositoryStatusView } from './repository-status-popover';
import type { CodeReviewComparison } from './ticket-code-review';

/** Where a repository file menu was opened: the repository browser or a ticket's change evidence. */
export type RepositoryFileSource = 'repository' | 'ticket';
/** The diff a file menu's Show Diff action opens. */
export type RepositoryFileDiff = NonNullable<RepositoryFileMenu['diff']>;

/**
 * State and side effects for the shared repository browser and change-evidence interactions
 * (HS2-RWY78R). Production passes live signals and API calls; the UX demo passes fixture signals
 * and callbacks that report what would happen, so both run the same handlers.
 */
export interface RepositoryBrowserBindings {
  readonly view: Signal<RepositoryStatusView>;
  readonly detailActive: Signal<boolean>;
  readonly fileMenu: Signal<RepositoryFileMenu | undefined>;
  readonly selectedFiles: Signal<string[]>;
  readonly selectionAnchor: { get(): string | undefined; set(path: string | undefined): void };
  readonly comparison: Signal<CodeReviewComparison>;
  readonly expandedCommits: Signal<string[]>;
  readonly changeEvidenceView: Signal<ChangeEvidenceView>;
  /** A repository view was chosen and its detail should load. */
  readonly onViewSelected: (view: RepositoryStatusView) => void;
  readonly onMilestoneSelected?: (id: string) => void;
  /** Comparison mode started on the commits view. */
  readonly onComparisonStarted: () => void;
  /** Whether a diff tool is available for files from this source. */
  readonly canDiff: (source: RepositoryFileSource) => boolean;
  /** The absolute path for a repository-relative path, when the root is known. */
  readonly absolutePath: (path: string) => string | undefined;
  readonly onFileAction: (path: string, action: 'open' | 'reveal') => void;
  readonly onFileDiff: (paths: string[], diff: RepositoryFileDiff) => void;
  readonly onCopyPaths: (values: string[], action: 'copy-path' | 'copy-absolute-path') => void;
}

const fileSelector = '[data-action="select-repository-file"]';
const triggerSelector = REPOSITORY_ACTIONS.openRepositoryFileMenuTrigger.selector;
const datasetOf = (element: Element) => (element as HTMLElement).dataset;

/**
 * Wire repository view navigation, commit comparison/expansion, file selection, the file context
 * menu and its actions, and change-evidence view selection under `root`.
 */
export function wireRepositoryBrowser(root: HTMLElement, bindings: RepositoryBrowserBindings): () => void {
  const lifetime = createScope();
  const {
    view,
    detailActive,
    fileMenu,
    selectedFiles,
    selectionAnchor,
    comparison,
    expandedCommits,
    changeEvidenceView,
  } = bindings;
  lifetime.add(
    delegate(root, 'click', REPOSITORY_ACTIONS.selectRepositoryView.selector, (_event, target) => {
      const next = datasetOf(target).itemId as RepositoryStatusView;
      view.value = next;
      detailActive.value = true;
      fileMenu.value = undefined;
      selectedFiles.value = [];
      selectionAnchor.set(undefined);
      bindings.onViewSelected(next);
    }),
  );
  if (bindings.onMilestoneSelected)
    lifetime.add(
      delegate(root, 'change', REPOSITORY_TARGETS.milestoneFilter.selector, (_event, target) => {
        bindings.onMilestoneSelected?.((target as HTMLElement & { value: string }).value);
      }),
    );
  function selectComparisonCommit(sha: string) {
    const current = comparison.value;
    comparison.value = current.side === 'a' ? { ...current, a: sha, side: 'b' } : { ...current, b: sha };
  }
  function toggleExpandedCommit(sha: string) {
    expandedCommits.value = expandedCommits.value.includes(sha)
      ? expandedCommits.value.filter((item) => item !== sha)
      : [...expandedCommits.value, sha];
  }
  lifetime.add(
    delegate(root, 'click', REPOSITORY_ACTIONS.toggleRepositoryComparison.selector, () => {
      if (comparison.value.active) {
        comparison.value = { active: false, side: 'a' };
        return;
      }
      view.value = 'commits';
      detailActive.value = true;
      comparison.value = { active: true, side: 'a' };
      bindings.onComparisonStarted();
    }),
  );
  lifetime.add(
    delegate(root, 'click', REPOSITORY_ACTIONS.setRepositoryComparisonSide.selector, (_event, target) => {
      comparison.value = { ...comparison.value, side: datasetOf(target).comparisonSide as 'a' | 'b' };
    }),
  );
  lifetime.add(
    delegate(root, 'click', REPOSITORY_ACTIONS.selectRepositoryComparisonCommit.selector, (_event, target) => {
      selectComparisonCommit(datasetOf(target).commitSha!);
    }),
  );
  lifetime.add(
    delegate(root, 'click', REPOSITORY_ACTIONS.toggleCodeReviewCommit.selector, (_event, target) => {
      toggleExpandedCommit(datasetOf(target).commitSha!);
    }),
  );
  lifetime.add(
    delegate(
      root,
      'keydown',
      '[data-action="select-repository-comparison-commit"],[data-action="toggle-code-review-commit"]',
      (event, target) => {
        const key = (event as KeyboardEvent).key;
        if (key !== 'Enter' && key !== ' ') return;
        event.preventDefault();
        const { action, commitSha } = datasetOf(target);
        if (action === 'select-repository-comparison-commit') selectComparisonCommit(commitSha!);
        else toggleExpandedCommit(commitSha!);
      },
    ),
  );
  function visibleFilePaths(target: Element) {
    return [
      ...(target.closest('[data-repository-file-list]')?.querySelectorAll<HTMLElement>(fileSelector) ?? []),
    ].flatMap((item) => (item.dataset.itemId ? [item.dataset.itemId] : []));
  }
  function selectFile(target: Element, event: MouseEvent | KeyboardEvent) {
    const path = datasetOf(target).itemId;
    if (!path) return;
    selectedFiles.value = updateRepositoryFileSelection(selectedFiles.value, visibleFilePaths(target), path, {
      additive: event.metaKey || event.ctrlKey,
      range: event.shiftKey,
      anchor: selectionAnchor.get(),
    });
    if (!event.shiftKey) selectionAnchor.set(path);
    fileMenu.value = undefined;
  }
  /**
   * Open the file menu at `anchor`: a pointer point, or the row's menu button (HS2-52JZA3) or focused
   * control (HS2-JJQNTW). Return whether a file menu opened.
   */
  function openFileMenu(target: Element, anchor: ContextMenuPosition): boolean {
    const row = target.closest<HTMLElement>(fileSelector) ?? (target as HTMLElement),
      path = row.dataset.itemId;
    if (!path) return false;
    const source: RepositoryFileSource = target.closest('[data-repository-surface="change-evidence"]')
        ? 'ticket'
        : 'repository',
      selected = selectedFiles.value.includes(path) ? selectedFiles.value : [path];
    selectedFiles.value = selected;
    selectionAnchor.set(path);
    const current = view.value,
      diff: RepositoryFileDiff | undefined = bindings.canDiff(source)
        ? source === 'ticket'
          ? 'ticket'
          : current === 'staged' || current === 'unstaged'
            ? current
            : current === 'conflicted'
              ? 'unstaged'
              : undefined
        : undefined,
      absolutePaths = selected.flatMap((item) => {
        const absolute = bindings.absolutePath(item);
        return absolute ? [absolute] : [];
      });
    fileMenu.value = {
      path,
      paths: selected,
      absolutePath: absolutePaths[0],
      absolutePaths,
      diff,
      source,
      ...anchor,
    };
    return true;
  }
  lifetime.add(
    delegate(root, 'click', triggerSelector, (event, target) => {
      event.preventDefault();
      event.stopImmediatePropagation();
      openFileMenu(target, menuTriggerAnchor(target as HTMLElement));
    }),
  );
  lifetime.add(
    delegate(root, 'keydown', triggerSelector, (event, target) => {
      const key = (event as KeyboardEvent).key;
      if (key !== 'Enter' && key !== ' ') return;
      event.preventDefault();
      event.stopImmediatePropagation();
      openFileMenu(target, menuTriggerAnchor(target as HTMLElement));
    }),
  );
  lifetime.add(
    delegate(root, 'click', fileSelector, (event, target) => {
      selectFile(target, event as MouseEvent);
    }),
  );
  lifetime.add(
    delegate(root, 'dblclick', fileSelector, (event, target) => {
      if ((event.target as Element).closest(triggerSelector)) return;
      fileMenu.value = undefined;
      bindings.onFileAction(datasetOf(target).itemId!, 'open');
    }),
  );
  lifetime.add(
    delegate(root, 'keydown', fileSelector, (event, target) => {
      const key = (event as KeyboardEvent).key;
      if (key !== 'Enter' && key !== ' ') return;
      event.preventDefault();
      selectFile(target, event as KeyboardEvent);
    }),
  );
  lifetime.add(
    delegate(root, 'contextmenu', fileSelector, (event, target) => {
      event.preventDefault();
      const pointer = event as MouseEvent;
      openFileMenu(
        target,
        viewportSafePointerPosition(pointer.clientX, pointer.clientY, window.innerWidth, window.innerHeight),
      );
    }),
  );
  // HS2-JJQNTW: Shift+F10 or the context-menu key on a file row or its "…" button opens the same menu
  // below that control, which gets focus back on dismissal. WebKit sends no keyboard `contextmenu` to the
  // path above.
  lifetime.add(
    wireKeyboardContextMenu(root, `${fileSelector},${triggerSelector}`, (target, keyboard) =>
      openFileMenu(target, keyboardMenuTrigger(target, keyboard)),
    ),
  );
  lifetime.add(
    delegate(root, 'click', '[data-repository-file-action]', (event, target) => {
      event.stopPropagation();
      const menu = fileMenu.value,
        action = datasetOf(target).repositoryFileAction;
      if (!menu) return;
      const paths = menu.paths ?? [menu.path];
      fileMenu.value = undefined;
      if (action === 'show-diff') {
        if (menu.diff) bindings.onFileDiff(paths, menu.diff);
        return;
      }
      if (action === 'copy-path' || action === 'copy-absolute-path') {
        bindings.onCopyPaths(
          action === 'copy-path' ? paths : (menu.absolutePaths ?? (menu.absolutePath ? [menu.absolutePath] : [])),
          action,
        );
        return;
      }
      if ((action === 'open' || action === 'reveal') && paths.length === 1 && paths[0] !== undefined)
        bindings.onFileAction(paths[0], action);
    }),
  );
  lifetime.add(
    delegate(root, 'click', REPOSITORY_ACTIONS.selectChangeEvidenceView.selector, (_event, target) => {
      changeEvidenceView.value = datasetOf(target).itemId as ChangeEvidenceView;
      selectedFiles.value = [];
      selectionAnchor.set(undefined);
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
