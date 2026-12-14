export const READER_LARGE_TEXT_STORAGE_KEY = 'hotsheet.reader.large-text';
export const REMEMBERED_OPEN_PROJECTS_KEY = 'hotsheet.open-projects';
export const SHOW_LOADING_ACTIVITY_STORAGE_KEY = 'hotsheet.show-loading-activity';
export const TERMINAL_DRAWER_OPEN_STORAGE_KEY = 'hotsheet.terminals.drawer-open';
export const TERMINAL_NAMES_STORAGE_KEY = 'hotsheet.terminals.names';
export const TERMINAL_FIT_STORAGE_KEYS = {
  across: 'hotsheet.terminals.fit-across',
  high: 'hotsheet.terminals.fit-high',
  phone: 'hotsheet.terminals.fit-phone',
  drawerAcross: 'hotsheet.terminals.drawer-fit-across',
  drawerHigh: 'hotsheet.terminals.drawer-fit-high',
} as const;

/** Keep the current page usable when browser storage denies a write or runs out of space. */
export function trySetStorageItem(storage: Pick<Storage, 'setItem'>, key: string, value: string): void {
  try {
    storage.setItem(key, value);
  } catch {
    // The live state still applies. A later save can retry.
  }
}
