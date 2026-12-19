import { describe, expect, it, vi } from 'vitest';

import { WorkerColumns } from './components/worker-columns';
import { WorkerGitStatusDialog, type WorkerGitStatusDialogState } from './components/worker-git-status-dialog';
import { createWorkerGitStatusController } from './features/worker-git-status';
import { errorText } from './json-value';
import { defined } from './test-defined';
import {
  parseWorkerGitStatus,
  parseWorkerLocation,
  workerFileChange,
  type WorkerGitStatus,
  type WorkerLocation,
  workerLocationLabel,
  workerLocationProblem,
  workerLocationSource,
} from './worker-location';
import { parseWorkerView, type WorkerRow, type WorkerView } from './worker-view-model';

const checkout: WorkerLocation = {
  state: 'checkout',
  folder: 'agent-a',
  path: '.claude/worktrees/agent-a',
  linked: true,
  branch: 'feature/a',
  detached_at: null,
};

const row = (id: string, location?: WorkerLocation | null): WorkerRow => ({
  id,
  role: 'worker',
  generation: 'g1',
  parent: null,
  label: id,
  tool: 'Codex',
  connection_kind: 'terminal',
  connection_id: id,
  connection_available: true,
  observed_alive: true,
  process_busy: false,
  availability: 'live',
  lease_expires_at: 2_000_000_000,
  tickets: [],
  planned: [],
  ...(location === undefined ? {} : { location }),
});
const view = (workers: WorkerRow[], source_id = 'git', cursor = 'c1'): WorkerView => ({
  cursor,
  project_id: 'p',
  source_id,
  connection_coverage: true,
  uncovered_sources: [],
  workers,
});

describe('HS2-F27PB6 worker location parsing', () => {
  it('reads each state and treats an absent location as none', () => {
    expect(parseWorkerLocation(undefined)).toBeNull();
    expect(parseWorkerLocation(null)).toBeNull();
    expect(parseWorkerLocation({ state: 'unknown' })).toEqual({ state: 'unknown' });
    expect(parseWorkerLocation({ state: 'missing', folder: null })).toEqual({ state: 'missing', folder: null });
    expect(parseWorkerLocation({ state: 'missing', folder: 'gone' })).toEqual({ state: 'missing', folder: 'gone' });
    expect(parseWorkerLocation({ ...checkout })).toEqual(checkout);
    expect(() => parseWorkerLocation({ state: 'checkout', folder: 'x' })).toThrow();
    expect(() => parseWorkerLocation({ state: 'elsewhere' })).toThrow();
  });

  it('keeps the worker view usable when one location is malformed', () => {
    const parsed = parseWorkerView({
      ...view([]),
      workers: [
        { ...row('good'), location: checkout },
        { ...row('bad'), location: { state: 'checkout' } },
        row('silent'),
      ],
    });
    expect(parsed.workers.map((worker) => worker.location)).toEqual([checkout, null, null]);
  });

  it('labels the branch first, then the folder, and each problem state', () => {
    expect(workerLocationLabel(checkout)).toBe('feature/a · agent-a');
    expect(workerLocationLabel({ ...checkout, branch: null, detached_at: 'abc1234' })).toBe(
      'Detached at abc1234 · agent-a',
    );
    expect(workerLocationLabel({ state: 'missing', folder: 'x' })).toBe('Worktree missing');
    expect(workerLocationLabel({ state: 'unknown' })).toBe('Location unknown');
    expect(workerLocationProblem(checkout)).toBeNull();
    expect(workerLocationProblem(null)).toContain('not reported');
    expect(workerLocationProblem({ state: 'unknown' })).toContain('could not be verified');
    expect(workerLocationProblem({ state: 'missing', folder: 'gone' })).toContain('gone');
  });

  it('parses the scoped status read and names file changes plainly', () => {
    const report = parseWorkerGitStatus({
      worker: 'w',
      location: checkout,
      status: {
        branch: 'feature/a',
        head: 'x',
        upstream: null,
        ahead: 0,
        behind: 0,
        staged: 1,
        unstaged: 1,
        untracked: 1,
        conflicted: 0,
        clean: false,
        files: [
          { path: 'a.ts', staged: 'modified', unstaged: 'modified', untracked: false, conflicted: false },
          { path: 'b.ts', untracked: true, conflicted: false, unstaged: 'untracked' },
          { path: 'c.ts', staged: 'type_changed', untracked: false, conflicted: false },
        ],
      },
      files_truncated: false,
      default_branch: 'main',
      default_ahead: 2,
      default_behind: 0,
    });
    expect(report.status?.upstream).toBeUndefined();
    expect(report.default_ahead).toBe(2);
    expect(report.status?.files?.map(workerFileChange)).toEqual([
      'Modified, partly staged',
      'Untracked',
      'Type changed, staged',
    ]);
    expect(() => parseWorkerGitStatus({ worker: 'w', default_ahead: -1 })).toThrow();
    expect(parseWorkerGitStatus({ worker: 'w', location: null, status: null })).toMatchObject({
      location: null,
      status: null,
      default_branch: null,
    });
  });

  it('finds the source whose view carries the location', () => {
    // Keyed by connection id; a view's own source_id is the store hash and is never used.
    const views = { a: view([row('w')], 'hash-a'), b: view([row('w', checkout)], 'hash-b') };
    expect(workerLocationSource(views, 'w')).toBe('b');
    expect(workerLocationSource({ a: view([row('w')], 'hash-a') }, 'w')).toBe('a');
    expect(workerLocationSource(views, 'nobody')).toBeUndefined();
  });
});

describe('HS2-F27PB6 worker card location control', () => {
  const render = (workers: WorkerRow[]) =>
    String(
      WorkerColumns({
        views: [view(workers)],
        details: {},
        ticketRow: () => ({ slug: '', title: '', status: 'started', priority: 'default', category: 'task', tags: [] }),
        loading: false,
        sourceErrors: [],
        sources: [{ connectionId: 'git', name: 'Git tickets', capabilities: { native_store: true } }],
        layout: 'grid',
      }),
    );
  // HS2-10TFR7: the control sits inside its worker's card header, which alone carries `data-worker-id`.
  const button = (markup: string, worker: string) => {
    const start = markup.indexOf(`data-worker-id="${worker}"`);
    if (start < 0) return undefined;
    const card = markup.slice(start, markup.indexOf('</header>', start));
    return /<button[^>]*data-action="open-worker-git-status"[^>]*>/u.exec(card)?.[0];
  };

  it('renders one dialog-opening control per located worker, and none without a location', () => {
    const markup = render([
      row('located', checkout),
      row('missing', { state: 'missing', folder: null }),
      row('unknown', { state: 'unknown' }),
      row('silent'),
    ]);
    expect(button(markup, 'located')).toContain('data-action="open-worker-git-status"');
    expect(button(markup, 'located')).toContain('aria-haspopup="dialog"');
    expect(markup).toContain('feature/a · agent-a…');
    expect(markup).toContain('git-branch');
    expect(button(markup, 'missing')).toContain('data-worker-location="missing"');
    expect(markup).toContain('Worktree missing…');
    expect(markup).toContain('folder-x');
    expect(markup).toContain('Location unknown…');
    expect(markup).toContain('map-pin-off');
    expect(button(markup, 'silent')).toBeUndefined();
  });

  it('HS2-10TFR7 keeps one data-worker-id element per worker card, located or not', () => {
    const markup = render([
      row('located', checkout),
      row('missing', { state: 'missing', folder: null }),
      row('silent'),
    ]);
    for (const worker of ['located', 'missing', 'silent'])
      expect(markup.split(`data-worker-id="${worker}"`)).toHaveLength(2);
    expect(markup).not.toMatch(/<button[^>]*data-worker-id=/u);
  });
});

describe('HS2-F27PB6 Worker Git Status dialog', () => {
  const state = (overrides: Partial<WorkerGitStatusDialogState> = {}): WorkerGitStatusDialogState => ({
    projectId: 'p',
    sourceId: 'git',
    worker: 'w',
    label: 'Worker W',
    location: checkout,
    loading: false,
    error: '',
    ...overrides,
  });
  const report: WorkerGitStatus = {
    worker: 'w',
    location: checkout,
    status: {
      branch: 'feature/a',
      ahead: 1,
      behind: 0,
      staged: 0,
      unstaged: 0,
      untracked: 1,
      conflicted: 0,
      files: [{ path: 'new.txt', untracked: true, conflicted: false, unstaged: 'untracked' }],
    },
    files_truncated: false,
    default_branch: 'main',
    default_ahead: 3,
    default_behind: 1,
  };

  it('renders nothing while closed', () => {
    expect(String(WorkerGitStatusDialog({}))).toBe('');
  });

  it('shows branch, worktree, upstream and default-branch divergence and the changed files', () => {
    const markup = String(WorkerGitStatusDialog({ state: state({ report }) }));
    expect(markup).toContain('Worker W Git Status');
    expect(markup).toContain('data-controlled-open="true"');
    expect(markup).toContain('data-worker-worktree=".claude/worktrees/agent-a"');
    expect(markup).toContain('No upstream');
    expect(markup).toContain('3 / 1');
    expect(markup).toContain('data-worker-change="new.txt"');
    expect(markup).toContain('Working Tree Changes · 1');
    expect(markup).toContain('data-action="refresh-worker-git-status"');
    expect(markup).not.toContain('data-presentation="fullscreen"');
  });

  it('explains each state without a status, loading, a read error and a clean tree', () => {
    expect(String(WorkerGitStatusDialog({ state: state({ location: { state: 'unknown' } }) }))).toContain(
      'could not be verified',
    );
    expect(
      String(WorkerGitStatusDialog({ state: state({ location: { state: 'missing', folder: 'gone' } }) })),
    ).toContain('Worktree Missing');
    expect(String(WorkerGitStatusDialog({ state: state({ loading: true }) }))).toContain('Loading Git Status');
    expect(String(WorkerGitStatusDialog({ state: state({ error: 'Synthetic failure' }) }))).toContain(
      'Synthetic failure',
    );
    const clean = String(
      WorkerGitStatusDialog({
        state: state({ report: { ...report, status: { ...report.status!, untracked: 0, files: [] } } }),
      }),
    );
    expect(clean).toContain('Working Tree Is Clean');
    // A report replaces the view's location: a worktree deleted since the view arrived reads missing.
    expect(
      String(
        WorkerGitStatusDialog({
          state: state({ report: { ...report, location: { state: 'missing', folder: null }, status: null } }),
        }),
      ),
    ).toContain('data-location-state="missing"');
  });

  it('fills the screen on a phone', () => {
    expect(String(WorkerGitStatusDialog({ state: state({ report }), compact: true }))).toContain('fullscreen');
  });
});

describe('HS2-F27PB6 Worker Git Status controller', () => {
  const setup = () => {
    let views: Record<string, WorkerView> = { git: view([row('w', checkout)], 'store-hash') };
    let project: string | undefined = 'p';
    const pending: Array<{ resolve: (value: WorkerGitStatus) => void; reject: (reason: unknown) => void }> = [];
    const read = vi.fn(
      () =>
        new Promise<WorkerGitStatus>((resolve, reject) => {
          pending.push({ resolve, reject });
        }),
    );
    const controller = createWorkerGitStatusController({
      projectId: () => project,
      workerViews: () => views,
      read,
      errorText,
    });
    return {
      controller,
      read,
      pending,
      setViews: (next: Record<string, WorkerView>) => {
        views = next;
      },
      setProject: (next: string | undefined) => {
        project = next;
      },
    };
  };
  const report = (branch: string): WorkerGitStatus => ({
    worker: 'w',
    location: { ...checkout, branch },
    status: null,
    files_truncated: false,
    default_branch: null,
    default_ahead: null,
    default_behind: null,
  });

  it('opens loading with the view location, then shows the read', async () => {
    const { controller, read, pending } = setup();
    controller.open('w');
    expect(controller.dialog.value).toMatchObject({ worker: 'w', sourceId: 'git', loading: true, location: checkout });
    expect(read).toHaveBeenCalledWith('p', 'git', 'w', expect.any(AbortSignal));
    defined(pending[0]).resolve(report('feature/a'));
    await Promise.resolve();
    await Promise.resolve();
    expect(controller.dialog.value).toMatchObject({ loading: false, report: report('feature/a') });
  });

  it('re-reads on a pushed view of its source only, and drops a superseded read', async () => {
    const { controller, read, pending } = setup();
    controller.open('w');
    controller.viewChanged('other-source');
    expect(read).toHaveBeenCalledTimes(1);
    controller.viewChanged('git');
    expect(read).toHaveBeenCalledTimes(2);
    defined(pending[1]).resolve(report('second'));
    defined(pending[0]).resolve(report('first'));
    for (let i = 0; i < 4; i += 1) await Promise.resolve();
    expect(controller.dialog.value?.report?.location).toMatchObject({ branch: 'second' });
  });

  it('reports a failed read, refreshes on demand, closes, and closes on a project switch', async () => {
    const { controller, read, pending, setProject } = setup();
    controller.open('w');
    defined(pending[0]).reject(new Error('Synthetic failure'));
    for (let i = 0; i < 4; i += 1) await Promise.resolve();
    expect(controller.dialog.value).toMatchObject({ loading: false, error: 'Synthetic failure' });
    controller.refresh();
    expect(read).toHaveBeenCalledTimes(2);
    expect(controller.dialog.value?.error).toBe('');
    controller.close();
    expect(controller.dialog.value).toBeUndefined();
    defined(pending[1]).resolve(report('late'));
    for (let i = 0; i < 4; i += 1) await Promise.resolve();
    expect(controller.dialog.value).toBeUndefined();
    controller.open('w');
    setProject('q');
    controller.viewChanged('git');
    expect(controller.dialog.value).toBeUndefined();
  });

  it('ignores an unknown worker or a closed project', () => {
    const { controller, read, setProject } = setup();
    controller.open('nobody');
    expect(controller.dialog.value).toBeUndefined();
    setProject(undefined);
    controller.open('w');
    expect(controller.dialog.value).toBeUndefined();
    expect(read).not.toHaveBeenCalled();
  });
});
