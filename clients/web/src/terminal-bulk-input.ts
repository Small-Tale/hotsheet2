/** The editable text stays with the exact project and terminal that opened the dialog. */
export interface TerminalBulkInputState {
  open: boolean;
  title: string;
  text: string;
  savedText: string;
  error?: string;
}

type DraftStorage = Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>;

export function terminalBulkDraftKey(projectId: string, terminalId: string): string {
  return `hotsheet.terminal-bulk-draft:${JSON.stringify([projectId, terminalId])}`;
}

export function loadTerminalBulkDraft(storage: DraftStorage | undefined, key: string): string {
  try {
    return storage?.getItem(key) ?? '';
  } catch {
    return '';
  }
}

export function storeTerminalBulkDraft(storage: DraftStorage | undefined, key: string, text: string): boolean {
  if (!storage) return false;
  try {
    if (text) storage.setItem(key, text);
    else storage.removeItem(key);
    return true;
  } catch {
    return false;
  }
}
