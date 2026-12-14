import { afterEach, describe, expect, it, vi } from 'vitest';

import {
  AUTOSAVE_DELAY_MS,
  createCoalescedInput,
  createDebouncedAutosave,
  createFocusLossAutosave,
  createKeyedCoalescedInput,
} from './debounced-autosave';

afterEach(() => {
  vi.useRealTimers();
});

describe('debounced autosave', () => {
  it('coalesces rapid edits and saves the latest value after 150 ms', async () => {
    vi.useFakeTimers();
    const save = vi.fn(async () => true);
    const autosave = createDebouncedAutosave(save);
    autosave.schedule('a');
    autosave.schedule('ab');
    autosave.schedule('abc');
    await vi.advanceTimersByTimeAsync(AUTOSAVE_DELAY_MS - 1);
    expect(save).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(save).toHaveBeenCalledOnce();
    expect(save).toHaveBeenCalledWith('abc');
  });

  it('flushes the latest edit immediately and supports cancelling a pending edit', async () => {
    vi.useFakeTimers();
    const save = vi.fn(async () => true);
    const autosave = createDebouncedAutosave(save);
    autosave.schedule('flush me');
    expect(await autosave.flush()).toBe(true);
    expect(save).toHaveBeenCalledWith('flush me');
    autosave.schedule('discard me');
    autosave.cancel();
    await vi.runAllTimersAsync();
    expect(save).toHaveBeenCalledOnce();
  });

  it('serializes a newer edit behind an active save', async () => {
    vi.useFakeTimers();
    let resolveFirst: (saved: boolean) => void = () => undefined;
    const first = new Promise<boolean>((resolve) => {
      resolveFirst = resolve;
    });
    const save = vi
      .fn<(value: string) => Promise<boolean>>()
      .mockImplementationOnce(() => first)
      .mockResolvedValue(true);
    const autosave = createDebouncedAutosave(save);
    autosave.schedule('partial');
    await vi.advanceTimersByTimeAsync(AUTOSAVE_DELAY_MS);
    autosave.schedule('complete');
    await vi.advanceTimersByTimeAsync(AUTOSAVE_DELAY_MS);
    expect(save).toHaveBeenCalledOnce();
    expect(autosave.pending()).toBe(true);
    resolveFirst(true);
    await vi.runAllTimersAsync();
    expect(save).toHaveBeenCalledTimes(2);
    expect(save).toHaveBeenLastCalledWith('complete');
    expect(autosave.pending()).toBe(false);
  });

  it('HS2-YA6D31 reports a rejected timer save once and still serves the next edit', async () => {
    vi.useFakeTimers();
    const unhandled = vi.fn();
    process.on('unhandledRejection', unhandled);
    try {
      const save = vi
        .fn<(value: string) => Promise<boolean>>()
        .mockRejectedValueOnce(new Error('tags rejected'))
        .mockResolvedValue(true);
      const onError = vi.fn();
      const autosave = createDebouncedAutosave(save, AUTOSAVE_DELAY_MS, onError);
      autosave.schedule('first');
      await vi.advanceTimersByTimeAsync(AUTOSAVE_DELAY_MS);
      expect(onError).toHaveBeenCalledOnce();
      expect(onError).toHaveBeenCalledWith(expect.objectContaining({ message: 'tags rejected' }));
      expect(autosave.pending()).toBe(false);
      autosave.schedule('second');
      await vi.advanceTimersByTimeAsync(AUTOSAVE_DELAY_MS);
      expect(save).toHaveBeenLastCalledWith('second');
      expect(onError).toHaveBeenCalledOnce();
      // A flush has a caller, so its rejection reaches that caller rather than onError.
      save.mockRejectedValueOnce(new Error('flush rejected'));
      autosave.schedule('third');
      await expect(autosave.flush()).rejects.toThrow('flush rejected');
      expect(onError).toHaveBeenCalledOnce();
      vi.useRealTimers();
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(unhandled).not.toHaveBeenCalled();
    } finally {
      process.off('unhandledRejection', unhandled);
    }
  });

  it('HS2-YA6D31 logs a rejected timer save when no handler is given', async () => {
    vi.useFakeTimers();
    const logged = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    try {
      const autosave = createDebouncedAutosave(() => Promise.reject(new Error('down')));
      autosave.schedule('value');
      await vi.advanceTimersByTimeAsync(AUTOSAVE_DELAY_MS);
      expect(logged).toHaveBeenCalledWith('Autosave failed', expect.objectContaining({ message: 'down' }));
    } finally {
      logged.mockRestore();
    }
  });
});

describe('createFocusLossAutosave (HS2-RE1PS6)', () => {
  it('HS2-E0H7S0 binds predecessor authority to an exact destination even when another owner has the same text', async () => {
    vi.useFakeTimers();
    let owner = 'project-a:git:1:details',
      release!: (saved: boolean) => void;
    const copies: { destination: string; draft: string; predecessor?: string }[] = [],
      autosave = createFocusLossAutosave<string>(
        () =>
          new Promise((resolve) => {
            release = resolve;
          }),
        {
          prepareRecovery: (draft, previous) => {
            const destination = owner;
            return {
              destination,
              capture: () => {
                copies.push({
                  destination,
                  draft,
                  ...(previous?.destination === destination ? { predecessor: previous.value } : {}),
                });
              },
            };
          },
        },
      );
    autosave.schedule('same submitted text');
    const pending = autosave.flush();
    owner = 'project-b:git:1:details';
    autosave.schedule('new draft');
    owner = 'project-a:git:1:details';
    autosave.captureRecovery();
    expect(copies).toEqual([{ destination: 'project-b:git:1:details', draft: 'new draft' }]);
    autosave.schedule('new draft');
    autosave.captureRecovery();
    expect(copies.at(-1)).toEqual({ destination: owner, draft: 'new draft', predecessor: 'same submitted text' });
    release(true);
    await pending;
    autosave.captureRecovery();
    expect(copies.at(-1)?.draft).toBe('new draft');
    autosave.cancel();
  });
  it('HS2-E0H7S0 captures the latest owned copy behind an active save without awaiting the server', async () => {
    vi.useFakeTimers();
    let release!: (saved: boolean) => void;
    const first = new Promise<boolean>((resolve) => {
        release = resolve;
      }),
      save = vi.fn<(value: string) => Promise<boolean>>().mockReturnValueOnce(first).mockResolvedValue(false),
      copies: string[] = [];
    let owner = 'first';
    const autosave = createFocusLossAutosave(save, {
      prepareRecovery: (value) => {
        const capturedOwner = owner;
        return {
          destination: capturedOwner,
          capture: () => {
            copies.push(`${capturedOwner}:${value}`);
          },
        };
      },
    });
    autosave.schedule('old');
    const pending = autosave.flush();
    autosave.schedule('new');
    owner = 'other';
    autosave.captureRecovery();
    expect(copies).toEqual(['first:new']);
    expect(save).toHaveBeenCalledExactlyOnceWith('old');
    release(true);
    await pending;
    autosave.captureRecovery();
    expect(copies).toEqual(['first:new', 'first:new']);
    await autosave.flush(); // failed server save still needs local recovery
    autosave.captureRecovery();
    expect(copies.at(-1)).toBe('first:new');
    autosave.cancel();
    autosave.captureRecovery();
    autosave.schedule('refill');
    autosave.captureRecovery();
    expect(copies.at(-1)).toBe('other:refill');
    autosave.cancel();
  });

  it('HS2-E0H7S0 retries a failed strict copy and fences cancel/replacement from stale server success', async () => {
    vi.useFakeTimers();
    let fail = true,
      release!: (saved: boolean) => void;
    const predecessors: (string | undefined)[] = [],
      copies: string[] = [],
      autosave = createFocusLossAutosave<string>(
        () =>
          new Promise((resolve) => {
            release = resolve;
          }),
        {
          prepareRecovery: (value, predecessor) => {
            predecessors.push(predecessor?.value);
            return {
              destination: 'owned',
              capture: () => {
                if (fail) throw new Error('Synthetic quota');
                copies.push(value);
              },
            };
          },
        },
      );
    autosave.schedule('first');
    const pending = autosave.flush();
    expect(() => {
      autosave.captureRecovery();
    }).toThrow('Synthetic quota');
    autosave.cancel();
    autosave.schedule('replacement');
    expect(predecessors).toEqual([undefined, undefined]);
    release(true);
    await pending;
    fail = false;
    autosave.captureRecovery();
    expect(copies).toEqual(['replacement']);
    autosave.cancel();
    autosave.schedule('saved');
    const success = autosave.flush();
    release(true);
    await success;
    autosave.captureRecovery();
    expect(copies).toEqual(['replacement']);
  });

  it('persists locally while typing and saves to the server only on flush', async () => {
    vi.useFakeTimers();
    const persisted: string[] = [],
      saved: string[] = [];
    const autosave = createFocusLossAutosave(
      async (value: string) => {
        saved.push(value);
        return true;
      },
      { persist: (value) => persisted.push(value), delay: 150 },
    );
    autosave.schedule('a');
    autosave.schedule('ab');
    await vi.advanceTimersByTimeAsync(149);
    expect(persisted).toEqual([]);
    await vi.advanceTimersByTimeAsync(1);
    expect(persisted).toEqual(['ab']);
    autosave.schedule('abc');
    await vi.advanceTimersByTimeAsync(5_000);
    expect(persisted).toEqual(['ab', 'abc']);
    expect(saved).toEqual([]);
    expect(autosave.pending()).toBe(true);
    // Focus leaves: the latest value is persisted once more and sent exactly once.
    autosave.schedule('abcd');
    await expect(autosave.flush()).resolves.toBe(true);
    expect(persisted).toEqual(['ab', 'abc', 'abcd']);
    expect(saved).toEqual(['abcd']);
    expect(autosave.pending()).toBe(false);
    await expect(autosave.flush()).resolves.toBe(true);
    expect(saved).toEqual(['abcd']);
    vi.useRealTimers();
  });

  it('serializes a flush behind an in-flight save and cancels a queued value', async () => {
    let release: (value: boolean) => void = () => {};
    const saved: string[] = [];
    const autosave = createFocusLossAutosave(
      (value: string) =>
        new Promise<boolean>((resolve) => {
          saved.push(value);
          release = resolve;
        }),
      { delay: 10 },
    );
    autosave.schedule('one');
    const first = autosave.flush();
    expect(saved).toEqual(['one']);
    autosave.schedule('two');
    const second = autosave.flush();
    expect(saved).toEqual(['one']);
    release(true);
    await expect(first).resolves.toBe(true);
    // The queued flush waited for the first save and then sent the newer value.
    await vi.waitFor(() => {
      expect(saved).toEqual(['one', 'two']);
    });
    release(true);
    await expect(second).resolves.toBe(true);
    autosave.schedule('three');
    autosave.cancel();
    expect(autosave.pending()).toBe(false);
    await expect(autosave.flush()).resolves.toBe(true);
    expect(saved).toEqual(['one', 'two']);
  });

  it('HS2-7D3MPP leaves text typed behind an in-flight save for the next flush, in either order', async () => {
    vi.useFakeTimers();
    let release: (value: boolean) => void = () => {};
    const saved: string[] = [];
    const autosave = createFocusLossAutosave(
      (value: string) =>
        new Promise<boolean>((resolve) => {
          saved.push(value);
          release = resolve;
        }),
      { delay: 10 },
    );
    autosave.schedule('first');
    const blur = autosave.flush();
    // A second focus-loss flush (another listener, page hide) arrives with nothing queued.
    const echo = autosave.flush();
    // The user goes back into the editor and types before the first save answers.
    autosave.schedule('first second');
    release(true);
    await expect(blur).resolves.toBe(true);
    await expect(echo).resolves.toBe(true);
    // Neither flush sends the newer typing: it waits for the next focus loss.
    expect(saved).toEqual(['first']);
    expect(autosave.pending()).toBe(true);
    const next = autosave.flush();
    expect(saved).toEqual(['first', 'first second']);
    release(true);
    await expect(next).resolves.toBe(true);
    // After the save answered, an edit is likewise held until the next flush.
    autosave.schedule('first second third');
    await vi.advanceTimersByTimeAsync(30);
    expect(saved).toEqual(['first', 'first second']);
    const last = autosave.flush();
    release(true);
    await expect(last).resolves.toBe(true);
    expect(saved).toEqual(['first', 'first second', 'first second third']);
    expect(autosave.pending()).toBe(false);
  });

  it('HS2-7D3MPP still sends a value that was waiting when a flush began behind an active save', async () => {
    let release: (value: boolean) => void = () => {};
    const saved: string[] = [];
    const autosave = createFocusLossAutosave(
      (value: string) =>
        new Promise<boolean>((resolve) => {
          saved.push(value);
          release = resolve;
        }),
    );
    autosave.schedule('one');
    const first = autosave.flush();
    autosave.schedule('two');
    // Page hide flushes while 'one' is in flight: 'two' was already waiting, so it is sent after.
    const hide = autosave.flush();
    autosave.schedule('two and three');
    release(true);
    await expect(first).resolves.toBe(true);
    await vi.waitFor(() => {
      expect(saved).toEqual(['one', 'two and three']);
    });
    release(true);
    await expect(hide).resolves.toBe(true);
  });

  it('HS2-7D3MPP reports a failed save, keeps the local copy, and does not resend without new typing', async () => {
    const persisted: string[] = [],
      saved: string[] = [];
    let ok = false;
    const autosave = createFocusLossAutosave(
      async (value: string) => {
        saved.push(value);
        return ok;
      },
      { persist: (value) => persisted.push(value), delay: 10 },
    );
    autosave.schedule('draft');
    await expect(autosave.flush()).resolves.toBe(false);
    expect(saved).toEqual(['draft']);
    expect(persisted).toEqual(['draft']);
    expect(autosave.pending()).toBe(false);
    // A second focus loss with no typing has nothing to send; the caller's local copy is the retry.
    await expect(autosave.flush()).resolves.toBe(true);
    expect(saved).toEqual(['draft']);
    // Restoring the copy schedules it again, and the next flush retries it.
    ok = true;
    autosave.schedule('draft');
    await expect(autosave.flush()).resolves.toBe(true);
    expect(saved).toEqual(['draft', 'draft']);
  });

  it('HS2-7D3MPP cancel during an in-flight save drops queued text but lets the save finish', async () => {
    let release: (value: boolean) => void = () => {};
    const saved: string[] = [];
    const autosave = createFocusLossAutosave(
      (value: string) =>
        new Promise<boolean>((resolve) => {
          saved.push(value);
          release = resolve;
        }),
    );
    autosave.schedule('mine');
    const flushing = autosave.flush();
    // The selection changes: the editor's owner cancels while the blur save is still running.
    autosave.schedule('mine plus');
    autosave.cancel();
    expect(autosave.pending()).toBe(true);
    release(true);
    await expect(flushing).resolves.toBe(true);
    expect(saved).toEqual(['mine']);
    expect(autosave.pending()).toBe(false);
    await expect(autosave.flush()).resolves.toBe(true);
    expect(saved).toEqual(['mine']);
  });
});

describe('createCoalescedInput (HS2-9CWDSB)', () => {
  it('walks schedule, pause, flush, cancel, and refill transitions with one publish per pause', () => {
    vi.useFakeTimers();
    try {
      const published: string[] = [];
      const input = createCoalescedInput<string>((value) => published.push(value));
      // idle -> flush / cancel: nothing to publish.
      input.flush();
      input.cancel();
      expect([published, input.pending()]).toEqual([[], false]);
      // idle -> pending -> repeated schedule -> pause publishes only the latest value.
      for (const value of ['a', 'ab', 'abc']) input.schedule(value);
      expect(input.pending()).toBe(true);
      vi.advanceTimersByTime(149);
      expect(published).toEqual([]);
      vi.advanceTimersByTime(1);
      expect([published, input.pending()]).toEqual([['abc'], false]);
      // pending -> flush publishes synchronously, exactly once, and cancels the timer.
      input.schedule('abcd');
      input.flush();
      input.flush();
      vi.advanceTimersByTime(500);
      expect(published).toEqual(['abc', 'abcd']);
      // pending -> cancel drops the draft.
      input.schedule('dropped');
      input.cancel();
      vi.advanceTimersByTime(500);
      expect(published).toEqual(['abc', 'abcd']);
      // Empty-then-refill: an empty draft is a real value, then the refill publishes.
      input.schedule('');
      vi.advanceTimersByTime(150);
      input.schedule('x');
      input.flush();
      expect(published).toEqual(['abc', 'abcd', '', 'x']);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe('createKeyedCoalescedInput (HS2-2YW8R3)', () => {
  it('publishes a pending field before another field queues, and coalesces within one field', () => {
    vi.useFakeTimers();
    try {
      const published: string[] = [];
      const input = createKeyedCoalescedInput<{ key: string; text: string }>(
        (value) => value.key,
        (value) => published.push(`${value.key}=${value.text}`),
      );
      // Same field: repeated keys coalesce to one publish per pause.
      input.schedule({ key: 'a', text: 'h' });
      input.schedule({ key: 'a', text: 'hi' });
      vi.advanceTimersByTime(150);
      expect(published).toEqual(['a=hi']);
      // Field switch mid-pause publishes the old field synchronously, then the new one after its pause.
      input.schedule({ key: 'a', text: 'hi!' });
      input.schedule({ key: 'b', text: 'x' });
      expect(published).toEqual(['a=hi', 'a=hi!']);
      vi.advanceTimersByTime(150);
      expect(published).toEqual(['a=hi', 'a=hi!', 'b=x']);
      // Switch after an idle pause publishes nothing extra; cancel drops; refill after cancel publishes.
      input.schedule({ key: 'a', text: 'gone' });
      input.cancel();
      input.schedule({ key: 'b', text: 'y' });
      input.flush();
      input.flush();
      expect([published, input.pending()]).toEqual([['a=hi', 'a=hi!', 'b=x', 'b=y'], false]);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe('createFocusLossAutosave failed-save retry (HS2-Y0VRXR)', () => {
  interface Edit {
    ticket: string;
    value: string;
  }
  const destinationOf = ({ ticket }: Edit) => `p1\u0000${ticket}\u0000details`;
  function harness(outcomes: boolean[]) {
    const sent: Edit[] = [],
      committed = new Map([
        ['A', 'old A'],
        ['B', 'old B'],
      ]),
      conflicts = new Set<string>();
    const autosave = createFocusLossAutosave(
      async (value: Edit) => {
        sent.push(value);
        const saved = outcomes.shift() ?? true;
        if (saved) committed.set(value.ticket, value.value);
        return saved;
      },
      {
        delay: 10,
        prepareRecovery: (value) => ({ destination: destinationOf(value), capture: () => {} }),
        retry: {
          text: ({ value }) => value,
          committed: ({ ticket }) => committed.get(ticket),
          conflictOwns: (destination) => conflicts.has(destination),
        },
      },
    );
    return { autosave, sent, committed, conflicts };
  }

  it('retries the failed edit on the next focus loss until it commits, then sends nothing', async () => {
    const { autosave, sent } = harness([false, false, true]);
    const edit = { ticket: 'A', value: 'typed' };
    autosave.schedule(edit);
    await expect(autosave.flush()).resolves.toBe(false);
    // An empty flush never retries on its own; only the focus-loss retry re-queues the text.
    await expect(autosave.flush()).resolves.toBe(true);
    expect(sent).toHaveLength(1);
    expect(autosave.retryFailedSave(edit)).toBe(true);
    await expect(autosave.flush()).resolves.toBe(false);
    expect(autosave.retryFailedSave(edit)).toBe(true);
    await expect(autosave.flush()).resolves.toBe(true);
    expect(autosave.retryFailedSave(edit)).toBe(false);
    expect(sent).toEqual([edit, edit, edit]);
  });

  it('keeps a failure from a page-hide flush for the next focus loss', async () => {
    const { autosave, sent } = harness([false]);
    autosave.schedule({ ticket: 'A', value: 'hidden' });
    // Page hide flushes directly and nobody awaits a retry decision.
    await expect(autosave.flush()).resolves.toBe(false);
    expect(autosave.retryFailedSave({ ticket: 'A', value: 'hidden' })).toBe(true);
    await expect(autosave.flush()).resolves.toBe(true);
    expect(sent.map((edit) => edit.value)).toEqual(['hidden', 'hidden']);
  });

  it('never retries into another destination, after cancel, or behind newer typing', async () => {
    const { autosave, sent } = harness([false, false]);
    autosave.schedule({ ticket: 'A', value: 'typed' });
    await autosave.flush();
    expect(autosave.retryFailedSave({ ticket: 'B', value: 'typed' })).toBe(false);
    // Newer typing replaces the failure; its own flush sends it.
    autosave.schedule({ ticket: 'A', value: 'typed more' });
    expect(autosave.retryFailedSave({ ticket: 'A', value: 'typed more' })).toBe(false);
    await expect(autosave.flush()).resolves.toBe(false);
    // A selection change cancels the edit and forgets the failure.
    autosave.cancel();
    expect(autosave.retryFailedSave({ ticket: 'A', value: 'typed more' })).toBe(false);
    await expect(autosave.flush()).resolves.toBe(true);
    expect(sent.map((edit) => edit.value)).toEqual(['typed', 'typed more']);
  });

  it('keeps no failure for a save cancelled while in flight', async () => {
    let release: (value: boolean) => void = () => {};
    const autosave = createFocusLossAutosave(
      () =>
        new Promise<boolean>((resolve) => {
          release = resolve;
        }),
      {
        prepareRecovery: () => ({ destination: 'd', capture: () => {} }),
        retry: { text: (value: string) => value, committed: () => 'old', conflictOwns: () => false },
      },
    );
    autosave.schedule('typed');
    const flushing = autosave.flush();
    autosave.cancel();
    release(false);
    await expect(flushing).resolves.toBe(false);
    expect(autosave.retryFailedSave('typed')).toBe(false);
  });

  it('hands a conflicted edit to its owner and has nothing to send once the text matches the ticket', async () => {
    const { autosave, sent, committed, conflicts } = harness([false, false]);
    const edit = { ticket: 'A', value: 'mine' };
    // The save raises a conflict: the card (or a linked reader's error) owns it, so nothing is kept.
    conflicts.add(destinationOf(edit));
    autosave.schedule(edit);
    await autosave.flush();
    conflicts.clear();
    expect(autosave.retryFailedSave(edit)).toBe(false);
    // A plain failure is kept, but not retried while a conflict opens over it.
    autosave.schedule(edit);
    await autosave.flush();
    conflicts.add(destinationOf(edit));
    expect(autosave.retryFailedSave(edit)).toBe(false);
    conflicts.clear();
    // Use Theirs: the draft now matches the ticket, so the focus loss writes nothing.
    committed.set('A', 'theirs');
    expect(autosave.retryFailedSave({ ticket: 'A', value: 'theirs' })).toBe(false);
    expect(autosave.retryFailedSave(edit)).toBe(true);
    expect(sent).toHaveLength(2);
  });

  it('keeps the flush-only behavior for an autosave without retry options', async () => {
    const autosave = createFocusLossAutosave(async () => false, {
      prepareRecovery: () => ({ destination: 'd', capture: () => {} }),
    });
    autosave.schedule('typed');
    await expect(autosave.flush()).resolves.toBe(false);
    expect(autosave.retryFailedSave('typed')).toBe(false);
  });
});
