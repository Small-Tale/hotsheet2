import { signal } from 'kerfjs';

type SwitchProject = { id: string; apiPath: string };

export type ProjectSwitchFeedback = {
  checked: boolean;
  readError: string;
  saveError: string;
};

type Dependencies = {
  defaultChecked: boolean;
  read: (project: SwitchProject, quiet: boolean) => Promise<boolean>;
  write: (project: SwitchProject, checked: boolean) => Promise<boolean>;
  notifyFailure: (error: string) => void;
};

type RequestState = {
  confirmed: boolean;
  readVersion: number;
  pending?: boolean;
  active?: Promise<void>;
};

const errorText = (reason: unknown) => (reason instanceof Error ? reason.message : String(reason));

/** Project-scoped feedback and ordered writes for an instant-apply Settings switch. */
export function createProjectSwitchSetting({ defaultChecked, read, write, notifyFailure }: Dependencies) {
  const views = signal<Record<string, ProjectSwitchFeedback>>({});
  const requests = new Map<string, RequestState>();
  const fallback: ProjectSwitchFeedback = { checked: defaultChecked, readError: '', saveError: '' };
  const view = (projectId: string) => views.value[projectId] ?? fallback;

  function state(projectId: string): RequestState {
    let request = requests.get(projectId);
    if (!request) {
      request = { confirmed: defaultChecked, readVersion: 0 };
      requests.set(projectId, request);
    }
    return request;
  }

  function patch(projectId: string, values: Partial<ProjectSwitchFeedback>) {
    views.value = { ...views.value, [projectId]: { ...view(projectId), ...values } };
  }

  async function refresh(project: SwitchProject, quiet = false) {
    const request = state(project.id);
    if (request.active) return;
    const version = ++request.readVersion;
    const current = () => requests.get(project.id) === request && version === request.readVersion;
    try {
      const checked = await read(project, quiet);
      if (current()) {
        request.confirmed = checked;
        patch(project.id, { checked, readError: '' });
      }
    } catch (reason) {
      if (current()) patch(project.id, { readError: errorText(reason) });
    }
  }

  async function drain(project: SwitchProject, request: RequestState) {
    try {
      while (requests.get(project.id) === request && request.pending !== undefined) {
        const checked = request.pending;
        const version = request.readVersion;
        request.pending = undefined;
        try {
          request.confirmed = await write(project, checked);
          if (requests.get(project.id) === request && request.readVersion === version)
            patch(project.id, { checked: request.confirmed, readError: '', saveError: '' });
        } catch (reason) {
          if (requests.get(project.id) !== request) return;
          const saveError = errorText(reason);
          if (request.readVersion === version) patch(project.id, { checked: request.confirmed, saveError });
          notifyFailure(saveError);
        }
      }
    } finally {
      request.active = undefined;
    }
  }

  function save(project: SwitchProject, checked: boolean) {
    const request = state(project.id);
    request.readVersion++;
    request.pending = checked;
    patch(project.id, { checked, saveError: '' });
    request.active ??= Promise.resolve().then(() => drain(project, request));
    return request.active;
  }

  function reset() {
    requests.clear();
    views.value = {};
  }

  return { view, refresh, save, reset };
}
