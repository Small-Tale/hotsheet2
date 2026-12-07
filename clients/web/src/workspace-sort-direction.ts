/**
 * Workspace sort keys and direction, kept free of component and CSS imports so pure modules
 * (`workspace-ticket-sort.ts`, reached from `api.ts`) stay loadable in Node test runners.
 */
export type WorkspaceSort = 'updated' | 'priority' | 'title' | 'status';
export type WorkspaceSortDirection = 'ascending' | 'descending';

export function applyWorkspaceSortDirection(comparison: number, direction: WorkspaceSortDirection): number {
  return direction === 'ascending' ? comparison : -comparison;
}
