import { Api, type ProviderDescriptor } from './api';
import { opensProjectsRemotely } from './client-origin';
import type { Project, UnhealthyServerRecovery } from './interactions/types';
import { errorText, isRecord } from './json-value';
import { localBridge, LocalBridgeHttpError, parseUnhealthyServerRecovery } from './local-bridge-client';

export type ProjectOpenResult =
  | { ok: true; project: Project; providers: ProviderDescriptor[] }
  | { ok: false; error: string; recovery?: UnhealthyServerRecovery };

/** Transport and metadata preparation only: safe to run concurrently without changing UI state. */
export async function openProjectFetch(
  root: string,
  ticketStore?: string,
  request: typeof fetch = fetch,
  providers: (project: Project) => Promise<ProviderDescriptor[]> = (project) => new Api(project.apiPath).providers(),
  remote: boolean = opensProjectsRemotely(),
  projectType: (project: Project) => Promise<Project['projectType']> = async (project) =>
    (await new Api(project.apiPath).projectType(project.id)).project_type,
): Promise<ProjectOpenResult> {
  try {
    // A remote browser may only open a checkout the host registered; it never names a ticket store (HS2-3HC9HT).
    const project = remote
      ? await localBridge.openRemoteProject(root, 'Could not open project.', request)
      : await localBridge.openProject(root, 'Could not open project.', request, ticketStore);
    // HS2-AMCSKS: the type is read with the providers, before the project's first paint, so the toolbar
    // and Settings never insert Orchestration entries under the pointer. A failed read leaves it unknown.
    const [sources, type] = await Promise.all([
      providers(project).catch(() => []),
      projectType(project).catch(() => undefined),
    ]);
    return { ok: true, project: type ? { ...project, projectType: type } : project, providers: sources };
  } catch (reason) {
    if (reason instanceof LocalBridgeHttpError) {
      const recovery = isRecord(reason.body) ? parseUnhealthyServerRecovery(reason.body.recovery) : undefined;
      return { ok: false, error: reason.message, ...(recovery ? { recovery } : {}) };
    }
    return { ok: false, error: errorText(reason) };
  }
}

interface RestoreProjectsOptions {
  roots: readonly string[];
  activeRoot?: string;
  fetch: (root: string) => Promise<ProjectOpenResult>;
  /** Register one opened project; `index` is its root's position in `roots` (for stable tab order). */
  wire: (root: string, opened: Extract<ProjectOpenResult, { ok: true }>, index: number) => Promise<void>;
  retainFailure: (root: string, failure: Extract<ProjectOpenResult, { ok: false }>) => void;
  activate: (project: Project) => Promise<void>;
  selectFailure: (root: string) => void;
  /** Called once the active project (or its failure) is presented; the rest may still be restoring. */
  activeReady?: () => void;
  /** Called once per root when it is registered or has failed its bounded retry (HS2-2BEJXD). */
  /** A root finished restoring; `project` is its registered project when the open succeeded. */
  settled?: (root: string, project?: Project) => void;
  waitForRetry?: () => Promise<void>;
}

/**
 * Fetch every remembered project together. When the remembered active root opens on its first
 * attempt, register and activate it immediately so the app is usable without waiting for every other
 * project and its retries; the rest are then registered in remembered order (HS2-X74D4B). Otherwise
 * (no remembered active root, a checkout alias, or a failed first attempt) wait for the full pass and
 * its one bounded retry, then restore exactly one active project as before.
 */
export async function restoreRememberedProjects(options: RestoreProjectsOptions): Promise<void> {
  const roots = [...new Set(options.roots)];
  const results = new Map<string, ProjectOpenResult>();
  const pending = new Map(roots.map((root) => [root, options.fetch(root)]));
  const record = (root: string, result: ProjectOpenResult) => {
    results.set(root, result);
    if (!result.ok) options.retainFailure(root, result);
  };
  let announced = false;
  const announce = () => {
    if (announced) return;
    announced = true;
    options.activeReady?.();
  };
  const registered = new Map<string, Project>();
  const openedByRoot = new Map<string, Project>();
  const wired = new Set<string>();
  const wire = async (root: string) => {
    const result = results.get(root);
    if (!result?.ok || wired.has(root)) return;
    wired.add(root);
    await options.wire(root, result, roots.indexOf(root));
    registered.set(result.project.id, result.project);
    openedByRoot.set(root, registered.get(result.project.id)!);
    options.settled?.(root, registered.get(result.project.id));
  };

  let activated: Project | undefined;
  const early = options.activeRoot && pending.has(options.activeRoot) ? options.activeRoot : undefined;
  if (early) {
    const result = await pending.get(early)!;
    record(early, result);
    if (result.ok) {
      await wire(early);
      activated = registered.get(result.project.id);
      await options.activate(activated!);
      announce();
    }
  }
  if (activated) {
    // The active project is already presented: register each other project as soon as its open
    // succeeds (its tab replaces its placeholder in place), serialized so wiring never interleaves,
    // instead of letting the slowest open hold every other tab back (HS2-2BEJXD).
    let wiring = Promise.resolve();
    await Promise.all(
      roots
        .filter((root) => !results.has(root))
        .map(async (root) => {
          const result = await pending.get(root)!;
          record(root, result);
          if (result.ok) wiring = wiring.then(() => wire(root));
        }),
    );
    await wiring;
  } else {
    const firstPass = await Promise.all(roots.map((root) => pending.get(root)!));
    for (const [index, root] of roots.entries()) {
      const result = firstPass[index];
      if (result && !results.has(root)) record(root, result);
    }
  }
  const failed = roots.filter((root) => results.get(root)?.ok === false);
  if (failed.length) {
    await (options.waitForRetry ?? (() => new Promise<void>((resolve) => setTimeout(resolve, 500))))();
    const retried = await Promise.all(failed.map(async (root) => ({ root, result: await options.fetch(root) })));
    for (const { root, result } of retried) record(root, result);
  }
  for (const root of roots) {
    if (results.get(root)?.ok) await wire(root);
    else options.settled?.(root);
  }
  if (activated) return;
  const requestedActive = options.activeRoot ? openedByRoot.get(options.activeRoot) : undefined;
  const active = requestedActive
    ? registered.get(requestedActive.id)
    : [...registered.values()].find((project) => project.root === options.activeRoot);
  if (active) await options.activate(active);
  else if (options.activeRoot && results.get(options.activeRoot)?.ok === false)
    options.selectFailure(options.activeRoot);
  else {
    // Preserve the historical fallback when there is no remembered active tab.
    const fallback = [...registered.values()].at(-1);
    if (fallback) await options.activate(fallback);
    else if (roots[0] !== undefined) options.selectFailure(roots[0]);
  }
  announce();
}
