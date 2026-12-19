import { isRecord, parseJson } from './json-value';

/**
 * The draft attachment collection lifecycle (HS2-9J99CX), shared by every storage engine.
 *
 * A staged file record is kept while anything can still reference it: a reference in any
 * project's saved workspace session, or a key held by a live owner (a browser tab, proven live
 * by the lock manager). An owner registers a key in the same transaction that writes or reads
 * its bytes. An unreferenced record is first marked, and only a later collection that proves it
 * unreferenced again, at least `DRAFT_FILE_SWEEP_DELAY_MS` after the mark, deletes it. The
 * delay never authorizes deletion on its own. Any unreadable, malformed, partial, or
 * unknown-version input aborts the whole collection, and keys of an unknown shape are kept.
 *
 * This module is pure: an engine adapter reads its records inside one transaction, calls
 * `planDraftFileCollection`, and applies the plan in that same transaction. The browser adapter
 * is `browser-draft-ownership.ts`; the desktop bridge adapter is `desktop-draft-ownership.ts`
 * (HS2-K17CD0), whose owners are bridge processes proven gone by their process ids.
 */

/** The saved workspace session of each project, one entry per project (`workspace-session.ts`). */
export const PROJECT_SESSION_PREFIX = 'hotsheet.workspace.project-session.v1.';
/** Any project session key; one outside the `v1` prefix is an unknown session version. */
const PROJECT_SESSION_FAMILY = 'hotsheet.workspace.project-session.';
/** How long a mark must stand, re-proved at deletion, before an unreferenced record goes. */
export const DRAFT_FILE_SWEEP_DELAY_MS = 24 * 60 * 60 * 1000;
export const DRAFT_HOLDER_SCHEMA = 'hotsheet-draft-holder';
export const DRAFT_HOLDER_VERSION = 1;
export const DRAFT_MARK_VERSION = 1;

/**
 * A live owner's registration. `web-lock` owners (browser tabs) are live exactly while the lock
 * manager holds their lock. `process` owners (desktop bridges, HS2-K17CD0) are live while any of
 * their `pids` may still run. A `none` owner could not take a proof and is never presumed gone.
 */
export type DraftHolderProof = 'web-lock' | 'process' | 'none';
export interface DraftHolderRecord {
  schema: typeof DRAFT_HOLDER_SCHEMA;
  version: typeof DRAFT_HOLDER_VERSION;
  id: string;
  proof: DraftHolderProof;
  /** The processes a `process` owner lives in; it is gone only when every one is. */
  pids?: number[];
  keys: string[];
}
export interface DraftMarkRecord {
  version: typeof DRAFT_MARK_VERSION;
  since: number;
}

/** What one collection did, in any engine. */
export type DraftCollectionResult =
  | { status: 'collected'; deleted: string[]; marked: string[]; kept: number; removedOwners: number }
  | { status: 'skipped'; reason: string }
  | { status: 'aborted'; reason: string };

export type DraftCensus = { ok: true; ids: Set<string> } | { ok: false; reason: string };

/** A collectable staged-file key: `<kind>:<project>:<attachment id>`; anything else is kept. */
export function parseDraftFileKey(key: unknown): { kind: string; project: string; id: string } | undefined {
  if (typeof key !== 'string') return undefined;
  const match = /^(composer|not-working):(.+):([^:]+)$/.exec(key);
  const [, kind, project, id] = match ?? [];
  return kind && project && id ? { kind, project, id } : undefined;
}

function strictReferences(value: unknown, where: string): string[] | string {
  if (value === undefined) return [];
  if (!Array.isArray(value)) return `${where} attachments are not a list`;
  const ids: string[] = [];
  for (const item of value) {
    if (!isRecord(item) || typeof item.id !== 'string' || !item.id || typeof item.name !== 'string')
      return `${where} holds a malformed attachment reference`;
    ids.push(item.id);
  }
  return ids;
}

/**
 * The attachment ids one saved session references, or the reason it cannot be trusted. Unlike
 * the forgiving restore parser, a partial or malformed reference fails here: it may name a file
 * whose id can no longer be read, so it cannot prove anything is unreferenced.
 */
export function sessionDraftReferences(text: string): string[] | { reason: string } {
  let value: unknown;
  try {
    value = parseJson(text);
  } catch {
    return { reason: 'a project session is not valid JSON' };
  }
  if (!isRecord(value) || !isRecord(value.composer)) return { reason: 'a project session has no composer' };
  const composer = strictReferences(value.composer.attachments, 'a composer draft');
  if (typeof composer === 'string') return { reason: composer };
  if (value.notWorking === undefined || value.notWorking === null) return composer;
  if (!isRecord(value.notWorking)) return { reason: 'a project session has a malformed reopen draft' };
  const notWorking = strictReferences(value.notWorking.attachments, 'a reopen draft');
  if (typeof notWorking === 'string') return { reason: notWorking };
  return [...composer, ...notWorking];
}

/** One saved preference: its key and value (`null` is a desktop tombstone). */
export interface SavedPreference {
  key: string;
  value: string | null;
}

/**
 * Every attachment id the given saved preferences' project sessions reference, or why they cannot
 * be trusted. A session key outside the `v1` prefix is an unknown version.
 */
export function draftReferenceCensusOf(preferences: Iterable<SavedPreference>): DraftCensus {
  const ids = new Set<string>();
  for (const { key, value } of preferences) {
    if (!key.startsWith(PROJECT_SESSION_FAMILY)) continue;
    if (!key.startsWith(PROJECT_SESSION_PREFIX))
      return { ok: false, reason: 'a project session has an unknown version' };
    // A removed session (a desktop tombstone) references nothing.
    if (value === null) continue;
    const references = sessionDraftReferences(value);
    if (!Array.isArray(references)) return { ok: false, reason: references.reason };
    for (const id of references) ids.add(id);
  }
  return { ok: true, ids };
}

/** Every attachment id any saved project session references, or why the census failed. */
export function draftReferenceCensus(storage: Pick<Storage, 'length' | 'key' | 'getItem'>): DraftCensus {
  const preferences: SavedPreference[] = [];
  try {
    for (let index = 0; index < storage.length; index += 1) {
      const key = storage.key(index);
      if (key === null) return { ok: false, reason: 'the session list changed while it was read' };
      if (!key.startsWith(PROJECT_SESSION_FAMILY)) continue;
      const value = storage.getItem(key);
      if (value === null) return { ok: false, reason: 'a project session disappeared while it was read' };
      preferences.push({ key, value });
    }
  } catch {
    return { ok: false, reason: 'saved sessions could not be read' };
  }
  return draftReferenceCensusOf(preferences);
}

/** A stored owner record, or `undefined` when it is malformed or of an unknown version. */
export function parseDraftHolder(value: unknown): DraftHolderRecord | undefined {
  if (
    !isRecord(value) ||
    value.schema !== DRAFT_HOLDER_SCHEMA ||
    value.version !== DRAFT_HOLDER_VERSION ||
    typeof value.id !== 'string' ||
    !value.id ||
    (value.proof !== 'web-lock' && value.proof !== 'process' && value.proof !== 'none') ||
    !Array.isArray(value.keys) ||
    !value.keys.every((key) => typeof key === 'string')
  )
    return undefined;
  const holder: DraftHolderRecord = {
    schema: DRAFT_HOLDER_SCHEMA,
    version: DRAFT_HOLDER_VERSION,
    id: value.id,
    proof: value.proof,
    keys: value.keys,
  };
  if (value.proof !== 'process') return value.pids === undefined ? holder : undefined;
  // A process owner without a usable process id could never be proven gone.
  const pids = value.pids;
  if (
    !Array.isArray(pids) ||
    !pids.length ||
    !pids.every((pid) => typeof pid === 'number' && Number.isSafeInteger(pid) && pid > 0)
  )
    return undefined;
  return { ...holder, pids: pids as number[] };
}

/** A stored mark, or `undefined` when it is malformed (the planner then marks afresh). */
export function parseDraftMark(value: unknown): DraftMarkRecord | undefined {
  return isRecord(value) &&
    value.version === DRAFT_MARK_VERSION &&
    typeof value.since === 'number' &&
    Number.isFinite(value.since)
    ? { version: DRAFT_MARK_VERSION, since: value.since }
    : undefined;
}

export interface DraftCollectionInput {
  /** Every staged-file record key, read in the collecting transaction. */
  fileKeys: readonly unknown[];
  /** Every owner record, by its stored key, read in the collecting transaction. */
  holders: readonly { key: unknown; value: unknown }[];
  /** Every mark record, by its file key, read in the collecting transaction. */
  marks: readonly { key: unknown; value: unknown }[];
  /** Owner ids read before the liveness query; only these can be proven gone. */
  holdersBeforeQuery: ReadonlySet<string>;
  /** Owner ids the liveness query could not prove gone (held or queued locks, running pids). */
  liveHolders: ReadonlySet<string>;
  /** The proof this engine's owners take (default `web-lock`); another engine's proof aborts. */
  holderProof?: Exclude<DraftHolderProof, 'none'>;
  census: DraftCensus;
  now: number;
  sweepDelayMs?: number;
}

export type DraftCollectionPlan =
  | {
      ok: true;
      deleteFiles: string[];
      putMarks: { key: string; value: DraftMarkRecord }[];
      deleteMarks: string[];
      deleteHolders: string[];
      /** Collectable records kept because a session or a live owner references them. */
      referenced: string[];
      /** Records kept because they are not a known staged-file key. */
      unknown: string[];
    }
  | { ok: false; reason: string };

/** What one collection does; see the module comment for the lifecycle it enforces. */
export function planDraftFileCollection(input: DraftCollectionInput): DraftCollectionPlan {
  if (!input.census.ok) return { ok: false, reason: input.census.reason };
  if (!Number.isFinite(input.now)) return { ok: false, reason: 'the clock is unavailable' };
  const delay = input.sweepDelayMs ?? DRAFT_FILE_SWEEP_DELAY_MS,
    proof = input.holderProof ?? 'web-lock';
  const heldKeys = new Set<string>(),
    deleteHolders: string[] = [];
  for (const { key, value } of input.holders) {
    const holder = parseDraftHolder(value);
    if (!holder || key !== holder.id || (holder.proof !== 'none' && holder.proof !== proof))
      return { ok: false, reason: 'an owner record is malformed or of an unknown version' };
    // Gone only when it existed before the liveness query, took a proof, and that proof is over.
    const gone = holder.proof === proof && input.holdersBeforeQuery.has(holder.id) && !input.liveHolders.has(holder.id);
    if (gone) deleteHolders.push(holder.id);
    else for (const held of holder.keys) heldKeys.add(held);
  }
  const marks = new Map<string, DraftMarkRecord | undefined>();
  for (const { key, value } of input.marks) {
    if (typeof key !== 'string') return { ok: false, reason: 'a collection mark has an unknown key' };
    marks.set(key, parseDraftMark(value));
  }
  const files = new Set<string>(),
    deleteFiles: string[] = [],
    putMarks: { key: string; value: DraftMarkRecord }[] = [],
    deleteMarks: string[] = [],
    referenced: string[] = [],
    unknown: string[] = [];
  for (const key of input.fileKeys) {
    const parsed = parseDraftFileKey(key);
    if (!parsed || typeof key !== 'string') {
      unknown.push(String(key));
      continue;
    }
    files.add(key);
    if (heldKeys.has(key) || input.census.ids.has(parsed.id)) {
      referenced.push(key);
      if (marks.has(key)) deleteMarks.push(key);
      continue;
    }
    const mark = marks.get(key);
    // A missing, malformed, or future mark (the clock moved back) restarts the wait.
    if (!mark || mark.since > input.now)
      putMarks.push({ key, value: { version: DRAFT_MARK_VERSION, since: input.now } });
    else if (input.now - mark.since >= delay) {
      deleteFiles.push(key);
      deleteMarks.push(key);
    }
  }
  // A mark whose record is gone (removed, submitted, or of an unknown key) has nothing to guard.
  for (const key of marks.keys()) if (!files.has(key) && !deleteMarks.includes(key)) deleteMarks.push(key);
  return { ok: true, deleteFiles, putMarks, deleteMarks, deleteHolders, referenced, unknown };
}
