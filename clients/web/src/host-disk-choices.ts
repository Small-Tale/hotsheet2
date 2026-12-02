import { signal } from 'kerfjs';

type Transport = {
  setHostHealthDisk: (id: string, monitor: boolean) => Promise<unknown>;
  addHostHealthDisk: (path: string) => Promise<unknown>;
  forgetHostHealthDisk: (id: string) => Promise<unknown>;
};

type ChoiceFeedback = { success: string; failure: string; restore?: (() => void) | undefined };

/** The Add Disk dialog (HS2-KBVZV1) while it is open. */
export interface AddHostDiskDialogState {
  value: string;
  message: string;
  busy: boolean;
}

const reasonText = (reason: unknown) => (reason instanceof Error ? reason.message : String(reason));

/**
 * Disk choices for host health (HS2-NHK8V8, HS2-KBVZV1): include or ignore a detected disk, add one by
 * path, or forget a saved choice. The server saves each machine-wide and pushes a `host_health` event;
 * `refresh` re-reads the snapshot at once so the UI follows without waiting for the event. A failure
 * keeps the prompt, switch, or dialog in place and explains why. The app toast announces the latest
 * write outcome (HS2-VJPVCG, HS2-EMB33D).
 */
export function createHostDiskChoices(
  transport: () => Transport,
  refresh: () => Promise<void>,
  notify?: (message: string) => void,
) {
  const message = signal<string | undefined>(undefined);
  const dialog = signal<AddHostDiskDialogState | undefined>(undefined);
  const pendingByDisk = new Map<string, number>();
  let generation = 0;
  let dialogGeneration = 0;

  async function refreshAfterWrite(): Promise<void> {
    try {
      await refresh();
    } catch {
      // Host health owns the snapshot's read state once a write has settled.
    }
  }

  /** Restore the latest refused choice per disk. Only the latest action's feedback is shown. */
  async function run(
    id: string,
    change: (api: Transport) => Promise<unknown>,
    feedback: ChoiceFeedback,
  ): Promise<boolean> {
    const request = ++generation;
    pendingByDisk.set(id, request);
    message.value = undefined;
    try {
      await change(transport());
    } catch (reason) {
      if (pendingByDisk.get(id) === request) feedback.restore?.();
      if (request === generation) {
        const detail = reasonText(reason);
        message.value = detail;
        notify?.(`${feedback.failure} ${detail}`.trim());
      }
      return false;
    } finally {
      if (pendingByDisk.get(id) === request) pendingByDisk.delete(id);
    }
    if (request === generation) notify?.(feedback.success);
    await refreshAfterWrite();
    return true;
  }

  /** Include or ignore a detected disk (the Stats prompt and the settings switch). */
  const choose = (id: string, monitor: boolean, restore?: () => void) =>
    run(id, (api) => api.setHostHealthDisk(id, monitor), {
      success: monitor ? 'Disk monitoring enabled.' : 'Disk monitoring disabled.',
      failure: monitor ? 'Could not monitor the disk.' : 'Could not stop monitoring the disk.',
      restore,
    });
  /** Forget a saved choice (HS2-KBVZV1). */
  const forget = (id: string) =>
    run(id, (api) => api.forgetHostHealthDisk(id), {
      success: 'Disk choice forgotten.',
      failure: 'Could not forget the disk.',
    });

  /** The Add Disk dialog: open empty, keep the typed path, and close only once the disk is added. */
  const add = {
    open() {
      dialogGeneration++;
      dialog.value = { value: '', message: '', busy: false };
    },
    input(value: string) {
      const current = dialog.peek();
      if (current) dialog.value = { ...current, value, message: '' };
    },
    cancel() {
      dialog.value = undefined;
    },
    async submit(): Promise<void> {
      const current = dialog.peek();
      if (!current || current.busy) return;
      const path = current.value.trim();
      if (!path) {
        dialog.value = { ...current, message: 'Enter a path on the disk.' };
        return;
      }
      const request = ++generation;
      const openDialog = dialogGeneration;
      dialog.value = { ...current, busy: true, message: '' };
      try {
        await transport().addHostHealthDisk(path);
      } catch (reason) {
        const detail = reasonText(reason);
        const active = dialog.peek();
        if (dialogGeneration === openDialog && active) {
          dialog.value = { ...active, busy: false, message: detail };
        }
        if (request === generation) notify?.(`Could not add the disk. ${detail}`.trim());
        return;
      }
      if (dialogGeneration === openDialog) dialog.value = undefined;
      if (request === generation) {
        message.value = undefined;
        notify?.('Disk added.');
      }
      await refreshAfterWrite();
    },
  };

  return { message, dialog, choose, forget, add };
}

export type HostDiskChoices = ReturnType<typeof createHostDiskChoices>;
