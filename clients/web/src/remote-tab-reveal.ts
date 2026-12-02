/**
 * HS2-A3J61P: with no local project to show, startup reveals the first remote tab: an opened
 * project, else a remote placeholder still reconnecting. A project whose open is still in flight
 * is left to that open, which activates it itself; revealing it too would activate it twice and
 * repeat every activation refresh.
 */
export type RemoteTabReveal<Project> =
  { kind: 'project'; project: Project } | { kind: 'placeholder'; placeholderId: string } | undefined;

export function remoteTabToReveal<Project extends { id: string }>(state: {
  restoreSettled: boolean;
  selectedProjectId: string;
  selectedRestoreRoot: string;
  projects: readonly Project[];
  opening: (projectId: string) => boolean;
  placeholderIds: readonly string[];
}): RemoteTabReveal<Project> {
  if (!state.restoreSettled || state.selectedProjectId || state.selectedRestoreRoot) return undefined;
  const first = state.projects.at(0);
  if (first) return state.opening(first.id) ? undefined : { kind: 'project', project: first };
  const placeholderId = state.placeholderIds.at(0);
  return placeholderId === undefined ? undefined : { kind: 'placeholder', placeholderId };
}
