import { signal } from 'kerfjs';

import { Api, type CodeReview, type RepositoryFile, type RepositoryStatus } from '../api';
import type { Project } from '../interactions/types';
import { errorText } from '../json-value';
import type { RepositoryDetailState, RepositorySetupStep, RepositoryStatusView } from '../repository-state';

type RepositoryApi = Pick<
  Api,
  | 'repositoryStatus'
  | 'checkRepositoryFreshness'
  | 'initializeRepository'
  | 'configureRepositoryRemote'
  | 'repositoryCommits'
  | 'repositoryFiles'
  | 'milestoneCommitPage'
>;

export interface RepositoryWorkflowDependencies {
  project: () => Project | undefined;
  api?: (path: string) => RepositoryApi;
}

/** API-consumer state only; browser visibility, forms, observers, and rendering stay in the adapter. */
export function createRepositoryWorkflow({ project, api = (path) => new Api(path) }: RepositoryWorkflowDependencies) {
  const repository = signal<RepositoryStatus | null>(null),
    repositoryError = signal(''),
    repositoryRefreshing = signal(false),
    repositorySetupStep = signal<RepositorySetupStep | undefined>(undefined),
    repositorySetupBusy = signal(false),
    repositorySetupError = signal(''),
    repositoryDetail = signal<RepositoryDetailState>({
      view: 'unstaged',
      files: [],
      commits: [],
      loading: false,
      loaded: false,
      error: '',
    });
  let repositoryDetailGeneration = 0,
    detailProjectId: string | undefined,
    detailMilestoneId: string | undefined,
    refreshingProjectId: string | undefined,
    setupProjectId: string | undefined;

  /**
   * Read the repository status. With `remote`, an explicit Refresh first asks the server to check
   * the upstream's remote tip (HS2-QFCZFM, event-driven only: no timer ever calls this). A failed
   * check still reads the status, which carries the server's last result and its error.
   */
  async function refreshRepositoryStatus({ remote = false }: { remote?: boolean } = {}): Promise<boolean> {
    const current = project();
    if (!current || (repositoryRefreshing.value && refreshingProjectId === current.id)) return false;
    refreshingProjectId = current.id;
    repositoryRefreshing.value = true;
    try {
      if (remote)
        await api(current.apiPath)
          .checkRepositoryFreshness(current.id)
          .catch(() => undefined);
      const status = await api(current.apiPath).repositoryStatus(current.id);
      if (project()?.id !== current.id) return false;
      repository.value = status;
      repositoryError.value = '';
      repositorySetupError.value = '';
      if (status.initialized === false) repositorySetupStep.value = 'initialize';
      else if (repositorySetupStep.value !== 'remote') repositorySetupStep.value = undefined;
      return status.initialized !== false;
    } catch (reason) {
      if (project()?.id === current.id) {
        repository.value = null;
        repositoryError.value = errorText(reason);
      }
      return false;
    } finally {
      if (refreshingProjectId === current.id) {
        repositoryRefreshing.value = false;
        refreshingProjectId = undefined;
      }
    }
  }

  async function initializeRepository() {
    const current = project();
    if (!current || (repositorySetupBusy.value && setupProjectId === current.id)) return;
    setupProjectId = current.id;
    repositorySetupBusy.value = true;
    repositorySetupError.value = '';
    try {
      const status = await api(current.apiPath).initializeRepository(current.id);
      if (project()?.id !== current.id) return;
      repository.value = status;
      repositoryError.value = '';
      repositorySetupStep.value = 'remote';
    } catch (reason) {
      if (project()?.id === current.id) repositorySetupError.value = errorText(reason);
    } finally {
      if (setupProjectId === current.id) {
        repositorySetupBusy.value = false;
        setupProjectId = undefined;
      }
    }
  }

  async function connectRepositoryRemote(remoteValue: string): Promise<boolean> {
    const current = project();
    if (!current || (repositorySetupBusy.value && setupProjectId === current.id)) return false;
    const remote = remoteValue.trim();
    if (!remote) {
      repositorySetupError.value = 'Enter a remote URL.';
      return false;
    }
    setupProjectId = current.id;
    repositorySetupBusy.value = true;
    repositorySetupError.value = '';
    try {
      const status = await api(current.apiPath).configureRepositoryRemote(current.id, remote);
      if (project()?.id !== current.id) return false;
      repository.value = status;
      repositoryError.value = '';
      repositorySetupStep.value = undefined;
      return true;
    } catch (reason) {
      if (project()?.id === current.id) repositorySetupError.value = errorText(reason);
      return false;
    } finally {
      if (setupProjectId === current.id) {
        repositorySetupBusy.value = false;
        setupProjectId = undefined;
      }
    }
  }

  function skipRepositoryRemote() {
    repositorySetupStep.value = undefined;
    repositorySetupError.value = '';
  }

  async function loadRepositoryDetail(view: RepositoryStatusView, reset = false, milestoneId?: string) {
    const current = project(),
      previous = repositoryDetail.value;
    if (!current) return;
    const sameSelection = detailProjectId === current.id && detailMilestoneId === milestoneId;
    if (
      !reset &&
      sameSelection &&
      previous.view === view &&
      (previous.loading || (previous.loaded && previous.nextCursor === undefined))
    )
      return;
    const generation = ++repositoryDetailGeneration,
      cursor = !reset && sameSelection && previous.view === view ? (previous.nextCursor ?? 0) : 0,
      base =
        !reset && sameSelection && previous.view === view
          ? previous
          : { view, files: [], commits: [], loading: false, loaded: false, error: '' };
    detailProjectId = current.id;
    detailMilestoneId = milestoneId;
    repositoryDetail.value = { ...base, view, loading: true, error: '' };
    try {
      const client = api(current.apiPath);
      if (view === 'commits' && milestoneId) {
        const page = await client.milestoneCommitPage(current.id, milestoneId, cursor);
        if (generation !== repositoryDetailGeneration || project()?.id !== current.id) return;
        repositoryDetail.value = {
          ...base,
          view,
          milestoneCommits: { ...page, items: [...(base.milestoneCommits?.items ?? []), ...page.items] },
          nextCursor: page.next_cursor ?? undefined,
          loading: false,
          loaded: true,
          error: '',
        };
        return;
      }
      const page =
        view === 'commits'
          ? await client.repositoryCommits(current.id, cursor)
          : await client.repositoryFiles(current.id, view, cursor);
      if (generation !== repositoryDetailGeneration || project()?.id !== current.id) return;
      repositoryDetail.value = {
        view,
        files: view === 'commits' ? base.files : [...base.files, ...(page.items as RepositoryFile[])],
        commits: view === 'commits' ? [...base.commits, ...(page.items as CodeReview['commits'])] : base.commits,
        nextCursor: page.next_cursor ?? undefined,
        loading: false,
        loaded: true,
        error: '',
      };
    } catch (reason) {
      if (generation !== repositoryDetailGeneration || project()?.id !== current.id) return;
      repositoryDetail.value = {
        ...base,
        view,
        loading: false,
        loaded: true,
        error: errorText(reason),
      };
    }
  }

  return {
    repository,
    repositoryError,
    repositoryRefreshing,
    repositorySetupStep,
    repositorySetupBusy,
    repositorySetupError,
    repositoryDetail,
    refreshRepositoryStatus,
    initializeRepository,
    connectRepositoryRemote,
    skipRepositoryRemote,
    loadRepositoryDetail,
  };
}
