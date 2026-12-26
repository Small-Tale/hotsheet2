import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { deviceClass } from '@kerfjs/ui/device-class';
import { Select } from '@kerfjs/ui/select';
import { wireNavStack } from '@kerfjs/ui/wire-nav-stack';
import { computed, delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { MilestoneSearchSummary, RemoteFreshness, RepositoryStatus } from '../api';
import type { ChangeEvidenceView } from '../components/change-evidence-dialog';
import { wireRepositoryBrowser } from '../components/repository-status-interactions';
import {
  repositoryAbsolutePath,
  type RepositoryFileMenu,
  RepositoryStatusPopover,
  type RepositoryStatusView,
} from '../components/repository-status-popover';
import type { CodeReviewComparison } from '../components/ticket-code-review';
import { DemoEvent } from './components/demo-event';
import { type DemoDevice, DeviceSetting } from './components/device-setting';
import { DEMO_ACTIONS } from './demo-actions';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import { syncSettingsControls } from './settings-controls';

export type RepositoryDemoScenario = 'clean' | 'dirty' | 'ahead' | 'behind' | 'diverged' | 'conflicted' | 'error';
/** HS2-QFCZFM: the Remote row's states, from the server's read-only remote-tip check. */
export type RepositoryDemoRemote = 'changed' | 'current' | 'unknown' | 'unchecked' | 'no_upstream';
const remoteDemoChoices: readonly { value: RepositoryDemoRemote; label: string }[] = [
  { value: 'changed', label: 'Changed Since Last Fetch' },
  { value: 'current', label: 'Matches Last Fetch' },
  { value: 'unknown', label: 'Check Failed' },
  { value: 'unchecked', label: 'Not Checked Yet' },
  { value: 'no_upstream', label: 'No Upstream' },
];

const repositoryDemoMilestone = signal('');
const repositoryDemoMilestones = [
  { id: 'release', title: 'Release 1', state: 'open', named: true, integration_branch: 'release/stable' },
] as const satisfies readonly MilestoneSearchSummary[];

export const repositoryDemoView = signal<RepositoryStatusView>('unstaged');
export const repositoryDemoEvent = signal('Choose a view or open a file or commit.');
export const repositoryDemoComparison = signal<CodeReviewComparison>({ active: false, side: 'a' });
export const repositoryDemoExpandedCommits = signal<string[]>([]);
export const repositoryDemoScenario = signal<RepositoryDemoScenario>('conflicted');
export const repositoryDemoRemote = signal<RepositoryDemoRemote>('changed');
export const changeEvidenceDemoView = signal<ChangeEvidenceView>('tests');
export const repositoryDemoFileMenu = signal<RepositoryFileMenu | undefined>(undefined);
export const repositoryDemoSelectedFiles = signal<string[]>([]);
/** Compact devices drill from the repository list into a view's detail, as in production (HS2-3B8345). */
export const repositoryDemoDetailActive = signal(false);
/** Remote clients disable the host-only diff-tool and file actions (HS2-NWWF1Z). */
export const repositoryDemoClient = signal<DemoDevice>('host');
const repositoryDemoDevice = deviceClass(),
  repositoryDemoCompact = computed(() => repositoryDemoDevice.value.compact);

const status: RepositoryStatus = {
  branch: 'feature/repository-dialog',
  upstream: 'origin/main',
  ahead: 2,
  behind: 1,
  staged: 2,
  unstaged: 2,
  untracked: 1,
  conflicted: 1,
  clean: false,
  root: '/work/hotsheet2',
  platform: 'macos',
  commit_count: 24,
  difftool: 'Glassbox',
  truncated: false,
  files: [
    {
      path: 'clients/web/src/components/repository-status-popover.tsx',
      staged: 'modified',
      untracked: false,
      conflicted: false,
    },
    {
      path: 'clients/web/src/ux-demo/repository-status-demo.tsx',
      staged: 'added',
      untracked: false,
      conflicted: false,
    },
    { path: 'clients/web/src/main.tsx', unstaged: 'modified', untracked: false, conflicted: false },
    { path: 'docs/06-clients.md', unstaged: 'modified', untracked: false, conflicted: false },
    { path: 'notes/repository-review.md', untracked: true, conflicted: false },
    {
      path: 'clients/web/src/hot-sheet-tokens.css',
      staged: 'unmerged',
      unstaged: 'unmerged',
      untracked: false,
      conflicted: true,
    },
  ],
  ranges: [{ from: 'aaa1111', to: 'bbb2222', count: 2 }],
  commits: [
    {
      sha: 'bbb2222',
      short_sha: 'bbb2222',
      subject: 'Refine repository status composition',
      body: 'Use the shared menu primitives.\n\n- Align status icons\n- Preserve native file actions',
      committed_at: '2026-09-04T10:00:00Z',
    },
    {
      sha: 'aaa1111',
      short_sha: 'aaa1111',
      subject: 'Build repository status browser',
      body: 'Add the initial master-detail repository browser.\nIncludes **Markdown** commit details.',
      committed_at: '2026-09-04T09:00:00Z',
    },
  ],
};

/** A fixed check time keeps the demo's copy stable. */
const demoCheckedAt = new Date(2026, 11, 26, 14, 5).getTime();

export function remoteFreshnessForDemo(remote: RepositoryDemoRemote): RemoteFreshness {
  const base: RemoteFreshness = {
    state: 'current',
    reason: null,
    remote: 'origin',
    remote_ref: 'refs/heads/main',
    remote_tip: 'c'.repeat(40),
    tracking_tip: 'c'.repeat(40),
    checked_at_ms: demoCheckedAt,
    last_success_ms: demoCheckedAt,
    error: null,
  };
  if (remote === 'changed') return { ...base, state: 'changed', remote_tip: 'd'.repeat(40) };
  if (remote === 'unknown')
    return {
      ...base,
      state: 'unknown',
      checked_at_ms: demoCheckedAt + 30 * 60_000,
      error: "fatal: unable to access 'https://example.invalid/repo.git/': Could not resolve host",
    };
  if (remote === 'unchecked')
    return { ...base, state: 'unchecked', remote_tip: null, checked_at_ms: null, last_success_ms: null };
  if (remote === 'no_upstream')
    return {
      ...base,
      state: 'unavailable',
      reason: 'no_upstream',
      remote: null,
      remote_ref: null,
      remote_tip: null,
      tracking_tip: null,
      checked_at_ms: null,
      last_success_ms: null,
    };
  return base;
}

export function repositoryStatusForScenario(scenario: RepositoryDemoScenario): RepositoryStatus | null {
  if (scenario === 'error') return null;
  if (scenario === 'conflicted') return status;
  const withoutChanges = { ...status, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, files: [], clean: true };
  if (scenario === 'dirty')
    return {
      ...status,
      ahead: 0,
      behind: 0,
      conflicted: 0,
      clean: false,
      files: status.files?.filter((file) => !file.conflicted),
    };
  if (scenario === 'ahead') return { ...withoutChanges, ahead: 2, behind: 0 };
  if (scenario === 'behind') return { ...withoutChanges, ahead: 0, behind: 2 };
  if (scenario === 'diverged') return { ...withoutChanges, ahead: 2, behind: 1 };
  return { ...withoutChanges, ahead: 0, behind: 0 };
}

function withDemoRemote(status: RepositoryStatus | null, remote: RepositoryDemoRemote): RepositoryStatus | null {
  return status && { ...status, remote_freshness: remoteFreshnessForDemo(remote) };
}

export function resetRepositoryStatusDemo(root?: ParentNode): void {
  repositoryDemoScenario.value = 'conflicted';
  repositoryDemoRemote.value = 'changed';
  repositoryDemoMilestone.value = '';
  repositoryDemoDetailActive.value = false;
  repositoryDemoSelectedFiles.value = [];
  repositoryDemoFileMenu.value = undefined;
  repositoryDemoClient.value = 'host';
  if (root)
    syncSettingsControls(root, 'repository-status-popover', {
      values: { scenario: 'conflicted', remote: 'changed', device: 'host' },
    });
}

export function RepositoryStatusPopoverDemo() {
  const scenario = repositoryDemoScenario.value;
  return (
    <CatalogExample
      label="Interactive"
      viewport={{ width: 'full' }}
      rootAttributes={{ 'data-repository-status-demo': '' }}
    >
      <RepositoryStatusPopover
        embedded
        status={withDemoRemote(repositoryStatusForScenario(scenario), repositoryDemoRemote.value)}
        error={scenario === 'error' ? 'git status failed: repository is unavailable' : ''}
        view={repositoryDemoView.value}
        compact={repositoryDemoCompact.value}
        detailActive={repositoryDemoDetailActive.value}
        comparison={repositoryDemoMilestone.value ? undefined : repositoryDemoComparison.value}
        milestoneFilter={{
          value: repositoryDemoMilestone.value,
          choices: repositoryDemoMilestones,
          report: repositoryDemoMilestone.value
            ? {
                default_branch: 'origin/main',
                history_truncated: false,
                unavailable_sources: 0,
                items: (status.commits ?? []).map((commit, index) => ({
                  ...commit,
                  tickets: ['HS2-DEMO'],
                  default_branch_state: index === 0 ? 'unmerged' : 'merged',
                })),
              }
            : undefined,
        }}
        expandedCommits={repositoryDemoExpandedCommits.value}
        fileMenu={repositoryDemoFileMenu.value}
        selectedFiles={repositoryDemoSelectedFiles.value}
        hostActionsAvailable={repositoryDemoClient.value === 'host'}
      />
      <DemoEvent>{repositoryDemoEvent.value}</DemoEvent>
    </CatalogExample>
  );
}

export function RepositoryStatusPopoverSettings() {
  return (
    <DemoSettingsForm settings="repository-status-popover">
      <Select
        name="scenario"
        label="Repository Scenario"
        value={repositoryDemoScenario.value}
        choices={(['clean', 'dirty', 'ahead', 'behind', 'diverged', 'conflicted', 'error'] as const).map((value) => ({
          value,
          label: value.charAt(0).toUpperCase() + value.slice(1),
        }))}
      />
      <Select name="remote" label="Remote" value={repositoryDemoRemote.value} choices={remoteDemoChoices} />
      <DeviceSetting value={repositoryDemoClient.value} />
      <Button type="button" action={'reset-settings'}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** Install this file's demo interactions on the catalog root (HS2-HMVBZW). */
function wireRepositoryStatusDemo(root: HTMLElement): () => void {
  const demoListeners = createScope();
  // The compact Repository Status drill-down pops back to its list the same way (HS2-3B8345).
  let demoRepositoryNavStack: { section: Element; dispose: () => void } | undefined;
  function syncDemoRepositoryNavStack() {
    const section = root.querySelector('[data-repository-status-demo] [data-component="nav-stack"]');
    if (section === (demoRepositoryNavStack?.section ?? null)) return;
    demoRepositoryNavStack?.dispose();
    demoRepositoryNavStack = section
      ? {
          section,
          dispose: wireNavStack(section, {
            onBack: () => {
              repositoryDemoDetailActive.value = false;
              repositoryDemoEvent.value = 'Back to repository views.';
            },
          }),
        }
      : undefined;
  }
  new MutationObserver(syncDemoRepositoryNavStack).observe(root, { childList: true, subtree: true });
  queueMicrotask(syncDemoRepositoryNavStack);
  // The production repository browser handlers, with fixture side effects (HS2-RWY78R).
  let selectionAnchor: string | undefined;
  demoListeners.add(
    wireRepositoryBrowser(root, {
      view: repositoryDemoView,
      detailActive: repositoryDemoDetailActive,
      fileMenu: repositoryDemoFileMenu,
      selectedFiles: repositoryDemoSelectedFiles,
      selectionAnchor: {
        get: () => selectionAnchor,
        set: (path) => {
          selectionAnchor = path;
        },
      },
      comparison: repositoryDemoComparison,
      expandedCommits: repositoryDemoExpandedCommits,
      changeEvidenceView: changeEvidenceDemoView,
      onMilestoneSelected: (id) => {
        repositoryDemoMilestone.value = id;
      },
      onViewSelected: (view) => {
        repositoryDemoEvent.value = `${view.charAt(0).toUpperCase()}${view.slice(1)} selected.`;
      },
      onComparisonStarted: () => undefined,
      canDiff: () => true,
      absolutePath: (path) => repositoryAbsolutePath('/work/hotsheet2', path, 'macos'),
      onFileAction: (path, action) => {
        repositoryDemoEvent.value = `Would ${action} ${path}.`;
      },
      onFileDiff: (paths) => {
        repositoryDemoEvent.value = `Would review ${paths.join(', ')} in Glassbox.`;
      },
      onCopyPaths: (values, action) => {
        repositoryDemoEvent.value = `Would ${action} ${values.join(', ')}.`;
      },
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.refreshRepositoryStatus.selector, () => {
      repositoryDemoEvent.value = 'Repository status refreshed.';
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.openRepositoryReview.selector, (_event, target) => {
      repositoryDemoEvent.value = `Would open ${(target as HTMLElement).dataset.reviewMode} review in Glassbox.`;
    }),
  );
  demoListeners.add(
    delegate(root, 'change', '[data-settings="repository-status-popover"] [name="remote"]', (_event, target) => {
      repositoryDemoRemote.value = (target as FormControl).value as RepositoryDemoRemote;
    }),
  );
  demoListeners.add(
    delegate(root, 'change', '[data-settings="repository-status-popover"] [name="scenario"]', (_event, target) => {
      repositoryDemoScenario.value = (target as FormControl).value as typeof repositoryDemoScenario.value;
    }),
  );
  demoListeners.add(
    delegate(
      root,
      'change',
      '[data-settings="repository-status-popover"] [name="device"], [data-settings="change-evidence-dialog"] [name="device"]',
      (_event, target) => {
        repositoryDemoClient.value = (target as FormControl).value as DemoDevice;
      },
    ),
  );
  return () => {
    demoListeners.dispose();
  };
}

/** The catalog entry this file renders (HS2-HMVBZW); its wiring also drives change-evidence-dialog-demo.tsx. */
export const demoModule: DemoModule = {
  entries: {
    'repository-status-popover': {
      catalogExamples: true,
      Demo: RepositoryStatusPopoverDemo,
      Settings: RepositoryStatusPopoverSettings,
      reset: resetRepositoryStatusDemo,
    },
  },
  wire: wireRepositoryStatusDemo,
};
