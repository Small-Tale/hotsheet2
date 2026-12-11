import type { ConversationActivity, ConversationMessage, ConversationState } from './ai-conversation';

export const CONVERSATION_DATABASE = 'hotsheet-conversations-v1';
export const CONVERSATION_RECORDS = 'conversations';
const LEGACY_CONVERSATION_KEY = 'hotsheet.ai-conversations.v1';

export interface StoredConversation {
  id: string;
  state?: ConversationState;
  draft?: string;
}

interface RecoveredConversations {
  states: Record<string, ConversationState>;
  drafts: Record<string, string>;
}

export interface ConversationStorage {
  recovered: RecoveredConversations;
  write(records: readonly StoredConversation[]): Promise<void>;
}

function message(value: unknown): value is ConversationMessage {
  if (!value || typeof value !== 'object') return false;
  const item = value as Partial<ConversationMessage>;
  return (
    typeof item.id === 'string' &&
    (item.role === 'user' || item.role === 'assistant') &&
    typeof item.content === 'string'
  );
}

function activity(value: unknown): value is ConversationActivity {
  if (!value || typeof value !== 'object') return false;
  const item = value as Partial<ConversationActivity>;
  return (
    typeof item.id === 'string' &&
    typeof item.tool === 'string' &&
    typeof item.kind === 'string' &&
    typeof item.summary === 'string' &&
    ['low', 'normal', 'high'].includes(item.importance ?? '')
  );
}

function state(value: unknown): value is ConversationState {
  if (!value || typeof value !== 'object') return false;
  const item = value as Partial<ConversationState>;
  return (
    Array.isArray(item.messages) &&
    item.messages.every(message) &&
    (!item.activity || (Array.isArray(item.activity) && item.activity.every(activity)))
  );
}

/** Drop a corrupt skipped-message map instead of the whole conversation (HS2-BZB93V). */
function withValidSkips(value: ConversationState): ConversationState {
  const skips: unknown = value.skippedBefore;
  if (skips === undefined) return value;
  const valid =
    skips !== null &&
    typeof skips === 'object' &&
    !Array.isArray(skips) &&
    Object.values(skips).every((count) => typeof count === 'number' && Number.isSafeInteger(count) && count > 0);
  if (valid) return value;
  const rest = { ...value };
  delete rest.skippedBefore;
  return rest;
}

const optionalFinite = (value: unknown) => value === undefined || (typeof value === 'number' && Number.isFinite(value));

/** Drop corrupt running-turn timing instead of the whole conversation (HS2-XV1VCR). */
function withValidTurnTiming(value: ConversationState): ConversationState {
  const timing: unknown = value.turnTiming;
  if (timing === undefined) return value;
  const record =
      timing !== null && typeof timing === 'object' && !Array.isArray(timing)
        ? (timing as Record<string, unknown>)
        : undefined,
    tool: unknown = record?.inFlightTool,
    fields = tool !== null && typeof tool === 'object' ? (tool as Record<string, unknown>) : undefined,
    validTool =
      tool === undefined ||
      (fields !== undefined &&
        typeof fields.name === 'string' &&
        typeof fields.startedAt === 'number' &&
        Number.isFinite(fields.startedAt) &&
        typeof fields.count === 'number' &&
        Number.isFinite(fields.count));
  if (
    record &&
    (record.turnId === undefined || typeof record.turnId === 'string') &&
    optionalFinite(record.startedAt) &&
    optionalFinite(record.lastEventAt) &&
    (record.serverStamped === undefined || typeof record.serverStamped === 'boolean') &&
    validTool
  )
    return value;
  const rest = { ...value };
  delete rest.turnTiming;
  return rest;
}

export function recoverConversationRecords(records: readonly unknown[]): RecoveredConversations {
  const states = new Map<string, ConversationState>();
  const drafts = new Map<string, string>();
  for (const value of records) {
    if (!value || typeof value !== 'object') continue;
    const record = value as Partial<StoredConversation>;
    if (typeof record.id !== 'string' || !record.id) continue;
    if (state(record.state)) states.set(record.id, withValidTurnTiming(withValidSkips(record.state)));
    if (typeof record.draft === 'string' && record.draft) drafts.set(record.id, record.draft);
  }
  return { states: Object.fromEntries(states), drafts: Object.fromEntries(drafts) };
}

function openConversationDatabase(): Promise<IDBDatabase | undefined> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(CONVERSATION_DATABASE, 1);
    let blocked = false;
    request.onupgradeneeded = () => {
      request.result.createObjectStore(CONVERSATION_RECORDS, { keyPath: 'id' });
    };
    request.onblocked = () => {
      blocked = true;
      resolve(undefined);
    };
    request.onsuccess = () => {
      const db = request.result;
      if (blocked) db.close();
      else {
        db.onversionchange = () => {
          db.close();
        };
        resolve(db);
      }
    };
    request.onerror = () => {
      reject(request.error ?? new Error('Could not access conversation storage.'));
    };
  });
}

function readConversationRecords(db: IDBDatabase): Promise<unknown[]> {
  return new Promise((resolve, reject) => {
    const request = db.transaction(CONVERSATION_RECORDS).objectStore(CONVERSATION_RECORDS).getAll();
    request.onsuccess = () => {
      resolve(request.result);
    };
    request.onerror = () => {
      reject(request.error ?? new Error('Could not access conversation storage.'));
    };
  });
}

function writeConversationRecords(db: IDBDatabase, records: readonly StoredConversation[]): Promise<void> {
  return new Promise((resolve, reject) => {
    const tx = db.transaction(CONVERSATION_RECORDS, 'readwrite');
    tx.oncomplete = () => {
      resolve();
    };
    tx.onabort = () => {
      reject(tx.error ?? new Error('Conversation writes were aborted.'));
    };
    const store = tx.objectStore(CONVERSATION_RECORDS);
    for (const record of records) {
      if (record.state || record.draft) store.put(record);
      else store.delete(record.id);
    }
  });
}

/** HS2-QZYZEB: retain new records, and retire only the superseded LocalStorage key. */
export async function openConversationStorage(): Promise<ConversationStorage | undefined> {
  try {
    localStorage.removeItem(LEGACY_CONVERSATION_KEY);
  } catch {
    // Browser settings can deny access to the old storage.
  }
  try {
    const db = await openConversationDatabase();
    if (!db) return undefined;
    const recovered = recoverConversationRecords(await readConversationRecords(db).catch(() => []));
    return { recovered, write: (records) => writeConversationRecords(db, records) };
  } catch {
    // Live conversations remain usable when browser storage is unavailable.
    return undefined;
  }
}

/** Keep writes off the event path and bound the recovery lag for each changed conversation. */
export function createConversationPersistence(flushLatest: (ids: readonly string[]) => Promise<void>) {
  const dirty = new Set<string>();
  let quietTimer: ReturnType<typeof setTimeout> | undefined;
  let deadlineTimer: ReturnType<typeof setTimeout> | undefined;
  let writing = Promise.resolve();
  const flush = () => {
    if (quietTimer !== undefined) clearTimeout(quietTimer);
    if (deadlineTimer !== undefined) clearTimeout(deadlineTimer);
    quietTimer = undefined;
    deadlineTimer = undefined;
    if (dirty.size === 0) return writing;
    const ids = [...dirty];
    dirty.clear();
    // Open the transaction now, even on page hide. The browser orders writes to this store.
    const save = flushLatest(ids).catch(() => {
      for (const id of ids) dirty.add(id);
    });
    writing = Promise.all([writing, save]).then(() => undefined);
    return writing;
  };
  const schedule = (...ids: string[]) => {
    if (ids.length === 0) return;
    for (const id of ids) dirty.add(id);
    if (quietTimer !== undefined) clearTimeout(quietTimer);
    quietTimer = setTimeout(() => void flush(), 250);
    deadlineTimer ??= setTimeout(() => void flush(), 1_000);
  };
  return { schedule, flush };
}
