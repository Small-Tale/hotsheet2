export const REMEMBERED_OPEN_PROJECTS_KEY = 'hotsheet.open-projects';

/** Keep the current page usable when browser storage denies a write or runs out of space. */
export function trySetStorageItem(storage: Pick<Storage, 'setItem'>, key: string, value: string): void {
  try {
    storage.setItem(key, value);
  } catch {
    // The live state still applies. A later save can retry.
  }
}
