/**
 * HS2-F27PB6: where a worker works. The server validates each session's reported checkout against
 * the project's repository (its own checkout or a linked worktree, through the Git common
 * directory) and sends only that verdict; an unvalidated report arrives as `unknown`, without a
 * path. Pure: parsers, labels and the scoped Git status read's shape.
 */
import type { RepositoryFile, RepositoryFileChange, RepositoryStatus } from './api';
import { ServerResponseShapeError } from './server-response-parsers';

export type WorkerLocation =
  | {
      state: 'checkout';
      /** The worktree folder's name. */
      folder: string;
      /** Relative to the project checkout; `.` is the checkout itself. */
      path: string;
      linked: boolean;
      branch: string | null;
      detached_at: string | null;
    }
  | { state: 'missing'; folder: string | null }
  | { state: 'unknown' };

/** One worker's scoped, read-only Git status (`GET /checkouts/{c}/workers/{w}/git-status`). */
export interface WorkerGitStatus {
  worker: string;
  location: WorkerLocation | null;
  status: RepositoryStatus | null;
  files_truncated: boolean;
  default_branch: string | null;
  default_ahead: number | null;
  default_behind: number | null;
}

const invalid = (): never => {
  throw new ServerResponseShapeError('worker location');
};
const text = (value: unknown): string => (typeof value === 'string' ? value : invalid());
const optionalText = (value: unknown): string | null => (value === undefined || value === null ? null : text(value));
const optionalCount = (value: unknown): number | null =>
  value === undefined || value === null
    ? null
    : Number.isSafeInteger(value) && (value as number) >= 0
      ? (value as number)
      : invalid();
const record = (value: unknown): Record<string, unknown> =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, unknown>) : invalid();

/** Absent (an older server, or a session that reported nothing) reads `null`. */
export function parseWorkerLocation(value: unknown): WorkerLocation | null {
  if (value === undefined || value === null) return null;
  const item = record(value);
  if (item.state === 'unknown') return { state: 'unknown' };
  if (item.state === 'missing') return { state: 'missing', folder: optionalText(item.folder) };
  if (item.state !== 'checkout' || typeof item.linked !== 'boolean') return invalid();
  return {
    state: 'checkout',
    folder: text(item.folder),
    path: text(item.path),
    linked: item.linked,
    branch: optionalText(item.branch),
    detached_at: optionalText(item.detached_at),
  };
}

const fileChanges = new Set<RepositoryFileChange>([
  'added',
  'copied',
  'deleted',
  'modified',
  'renamed',
  'type_changed',
  'unmerged',
  'untracked',
]);
const change = (value: unknown): RepositoryFileChange | undefined =>
  value === undefined || value === null
    ? undefined
    : fileChanges.has(value as RepositoryFileChange)
      ? (value as RepositoryFileChange)
      : invalid();

function repositoryFile(value: unknown): RepositoryFile {
  const item = record(value);
  if (typeof item.untracked !== 'boolean' || typeof item.conflicted !== 'boolean') return invalid();
  const staged = change(item.staged),
    unstaged = change(item.unstaged),
    original = optionalText(item.original_path);
  return {
    path: text(item.path),
    ...(original === null ? {} : { original_path: original }),
    ...(staged ? { staged } : {}),
    ...(unstaged ? { unstaged } : {}),
    untracked: item.untracked,
    conflicted: item.conflicted,
  };
}

function repositoryStatus(value: unknown): RepositoryStatus | null {
  if (value === undefined || value === null) return null;
  const item = record(value),
    count = (key: string) => optionalCount(item[key]) ?? invalid();
  const branch = optionalText(item.branch),
    upstream = optionalText(item.upstream);
  return {
    ...(branch === null ? {} : { branch }),
    ...(upstream === null ? {} : { upstream }),
    ahead: count('ahead'),
    behind: count('behind'),
    staged: count('staged'),
    unstaged: count('unstaged'),
    untracked: count('untracked'),
    conflicted: count('conflicted'),
    files: Array.isArray(item.files) ? item.files.map(repositoryFile) : [],
  };
}

export function parseWorkerGitStatus(value: unknown): WorkerGitStatus {
  const item = record(value);
  return {
    worker: text(item.worker),
    location: parseWorkerLocation(item.location),
    status: repositoryStatus(item.status),
    files_truncated: item.files_truncated === true,
    default_branch: optionalText(item.default_branch),
    default_ahead: optionalCount(item.default_ahead),
    default_behind: optionalCount(item.default_behind),
  };
}

/** The worker card's one-line location: the branch first, so a narrow card truncates the folder. */
export function workerLocationLabel(location: WorkerLocation): string {
  if (location.state === 'unknown') return 'Location unknown';
  if (location.state === 'missing') return 'Worktree missing';
  const head = location.branch ?? (location.detached_at ? `Detached at ${location.detached_at}` : 'No branch');
  return `${head} · ${location.folder}`;
}

/** Why a location shows no status; `null` when the dialog can read one. */
export function workerLocationProblem(location: WorkerLocation | null): string | null {
  if (!location)
    return 'This worker has not reported a checkout. Workers report one when they register from their worktree.';
  if (location.state === 'unknown')
    return "This worker's checkout could not be verified as this project's repository or one of its worktrees.";
  if (location.state === 'missing')
    return location.folder
      ? `The worktree ${location.folder} no longer exists.`
      : "The worker's reported checkout no longer exists.";
  return null;
}

/** Plain change names for the dialog's file rows. */
export function workerFileChange(file: RepositoryFile): string {
  if (file.conflicted) return 'Conflicted';
  if (file.untracked) return 'Untracked';
  const kind = file.staged ?? file.unstaged ?? 'modified';
  const label = kind === 'type_changed' ? 'Type changed' : `${kind.charAt(0).toUpperCase()}${kind.slice(1)}`;
  return file.staged && file.unstaged ? `${label}, partly staged` : file.staged ? `${label}, staged` : label;
}

/**
 * The linked source (its connection id, the key of the source-scoped views) whose view carries
 * `worker`, preferring one with a location: the source the status read names. A view's own
 * `source_id` is the pool's store hash, not the connection id the route resolves.
 */
export function workerLocationSource(
  views: Readonly<Record<string, { workers: ReadonlyArray<{ id: string; location?: WorkerLocation | null }> }>>,
  worker: string,
): string | undefined {
  const entries = Object.entries(views),
    carries = (location: boolean) =>
      entries.find(([, view]) => view.workers.some((row) => row.id === worker && (!location || row.location)))?.[0];
  return carries(true) ?? carries(false);
}
