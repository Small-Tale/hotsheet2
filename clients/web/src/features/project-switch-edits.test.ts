import { describe, expect, it, vi } from 'vitest';

import { createFocusLossAutosave } from '../debounced-autosave';
import { leaveProjectTicketEdits } from './project-switch-edits';

/** A selected-ticket autosave whose saves write through the active project and selection when they run. */
function editingSurface() {
  const active = { project: 'alpha', ticket: 'alpha-1' as string | undefined };
  const writes: Array<{ project: string; ticket: string; value: string }> = [];
  const recovered: Array<{ project: string; ticket: string | undefined; value: string }> = [];
  let pendingValue: string | undefined;
  let hold: Promise<void> | undefined;
  const autosave = createFocusLossAutosave<string>(
    async (value) => {
      // The save resolves its destination as it starts, like updateSelectedTracked.
      const { project, ticket } = active;
      if (!ticket) return false;
      await hold;
      writes.push({ project, ticket, value });
      return true;
    },
    {
      prepareRecovery: (value) => ({
        destination: `${active.project}/${active.ticket ?? ''}`,
        capture: () => {
          recovered.push({ project: active.project, ticket: active.ticket, value });
        },
      }),
    },
  );
  const schedule = (value: string) => {
    pendingValue = value;
    autosave.schedule(value);
  };
  const edits = {
    flushSelectedTicketEdits: () => (autosave.pending() ? autosave.flush() : undefined),
    captureTicketDraftRecovery: () => {
      autosave.captureRecovery();
    },
    cancelTicketDrafts: () => {
      autosave.cancel();
    },
  };
  const switchTo = (project: string) => {
    const leaving = leaveProjectTicketEdits(edits);
    active.project = project;
    active.ticket = undefined;
    return leaving;
  };
  return {
    active,
    writes,
    recovered,
    autosave,
    edits,
    schedule,
    switchTo,
    pendingValue: () => pendingValue,
    holdSaves: () => {
      let release!: () => void;
      hold = new Promise((resolve) => {
        release = resolve;
      });
      return release;
    },
  };
}

describe('leaveProjectTicketEdits (HS2-6DN83Q)', () => {
  it('saves a queued edit to its own project and ticket', async () => {
    const surface = editingSurface();
    surface.schedule('alpha title');
    await expect(surface.switchTo('beta')).resolves.toBe(true);
    expect(surface.writes).toEqual([{ project: 'alpha', ticket: 'alpha-1', value: 'alpha title' }]);
    expect(surface.autosave.pending()).toBe(false);
  });

  it('never writes text typed during an in-flight save to the next project, and keeps its recovery copy', async () => {
    const surface = editingSurface();
    const release = surface.holdSaves();
    surface.schedule('first');
    const first = surface.autosave.flush();
    surface.schedule('second');
    const leaving = surface.switchTo('beta');
    expect(surface.recovered).toEqual([{ project: 'alpha', ticket: 'alpha-1', value: 'second' }]);
    surface.active.ticket = 'beta-1';
    release();
    await first;
    await leaving;
    expect(surface.writes).toEqual([{ project: 'alpha', ticket: 'alpha-1', value: 'first' }]);
    await surface.autosave.flush();
    expect(surface.writes.some((write) => write.project === 'beta')).toBe(false);
  });

  it('starts the saves, keeps the recovery copies, then cancels, in that order', () => {
    const order: string[] = [];
    void leaveProjectTicketEdits({
      flushSelectedTicketEdits: () => {
        order.push('flush');
        return undefined;
      },
      captureTicketDraftRecovery: () => order.push('capture'),
      cancelTicketDrafts: () => order.push('cancel'),
    });
    expect(order).toEqual(['flush', 'capture', 'cancel']);
  });

  it('does nothing visible with no edit open, and saves a new edit after switching back', async () => {
    const surface = editingSurface();
    expect(surface.switchTo('beta')).toBeUndefined();
    expect(surface.writes).toEqual([]);
    surface.active.project = 'alpha';
    surface.active.ticket = 'alpha-1';
    surface.schedule('after return');
    await expect(surface.switchTo('beta')).resolves.toBe(true);
    expect(surface.writes).toEqual([{ project: 'alpha', ticket: 'alpha-1', value: 'after return' }]);
  });

  it('swallows a rejected save and a failed recovery capture, and still cancels', async () => {
    const report = vi.fn(),
      cancel = vi.fn();
    const leaving = leaveProjectTicketEdits({
      flushSelectedTicketEdits: () => Promise.reject(new Error('offline')),
      captureTicketDraftRecovery: () => {
        throw new Error('storage full');
      },
      cancelTicketDrafts: cancel,
      report,
    });
    expect(cancel).toHaveBeenCalledOnce();
    expect(report).toHaveBeenCalledWith(expect.objectContaining({ message: 'storage full' }));
    await expect(leaving).resolves.toBe(false);
  });
});
