import { describe, expect, it } from 'vitest';

import { quickTicketComposerHidden } from './quick-ticket-composer';

/** The composer's DialogSurface root as the app renders it: open while Kerf runs its exit motion. */
function closingComposer() {
  const parent = document.createElement('div'),
    dialog = document.createElement('dialog');
  dialog.setAttribute('data-dialog-component', 'quick-ticket-composer');
  dialog.setAttribute('data-controlled-open', 'false');
  dialog.setAttribute('open', '');
  parent.append(dialog);
  return { parent, dialog };
}

const settledAfterTasks = async (promise: Promise<void>) => {
  let settled = false;
  void promise.then(() => {
    settled = true;
  });
  return () =>
    new Promise<boolean>((resolve) => {
      setTimeout(() => {
        resolve(settled);
      }, 0);
    });
};

describe('quickTicketComposerHidden (HS2-3JR0ZH, HS2-CR912H)', () => {
  it('settles when Kerf closes the native dialog at the end of its exit motion', async () => {
    const { parent, dialog } = closingComposer();
    const settled = await settledAfterTasks(quickTicketComposerHidden(parent));
    expect(await settled()).toBe(false);
    dialog.removeAttribute('open');
    dialog.dispatchEvent(new Event('close'));
    expect(await settled()).toBe(true);
  });

  it('settles when the composer reopens, whose superseded close never fires', async () => {
    const { parent, dialog } = closingComposer();
    const settled = await settledAfterTasks(quickTicketComposerHidden(parent));
    // An unrelated attribute write is not a reopen.
    dialog.setAttribute('data-controlled-open', 'false');
    expect(await settled()).toBe(false);
    dialog.setAttribute('data-controlled-open', 'true');
    expect(await settled()).toBe(true);
  });

  it('settles at once for an open, a closed, or a missing composer', async () => {
    const { parent, dialog } = closingComposer();
    dialog.setAttribute('data-controlled-open', 'true');
    await expect(quickTicketComposerHidden(parent)).resolves.toBeUndefined();
    dialog.removeAttribute('open');
    dialog.setAttribute('data-controlled-open', 'false');
    await expect(quickTicketComposerHidden(parent)).resolves.toBeUndefined();
    await expect(quickTicketComposerHidden(document.createElement('div'))).resolves.toBeUndefined();
  });
});
