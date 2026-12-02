import { describe, expect, it, vi } from 'vitest';

import { createProjectSwitchSetting } from './project-switch-setting';

const desktop = { id: 'repairs', apiPath: '/projects/repairs' };
const other = { id: 'layout', apiPath: '/projects/layout' };

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((done, fail) => {
    resolve = done;
    reject = fail;
  });
  return { promise, resolve, reject };
}

describe('HS2-Q9PNG0 instant-apply Settings switches', () => {
  it('announces one refused write and keeps it visible across a successful read until a retry', async () => {
    const read = vi.fn<() => Promise<boolean>>().mockResolvedValue(false);
    const write = vi
      .fn<() => Promise<boolean>>()
      .mockRejectedValueOnce(new Error('The setting is locked.'))
      .mockResolvedValueOnce(true);
    const notifyFailure = vi.fn();
    const setting = createProjectSwitchSetting({ defaultChecked: true, read, write, notifyFailure });
    await setting.refresh(desktop);
    const refused = setting.save(desktop, true);
    expect(setting.view(desktop.id).checked).toBe(true);
    await refused;
    expect(setting.view(desktop.id)).toEqual({ checked: false, readError: '', saveError: 'The setting is locked.' });
    expect(notifyFailure).toHaveBeenCalledExactlyOnceWith('The setting is locked.');
    read.mockRejectedValueOnce(new Error('Read unavailable.'));
    await setting.refresh(desktop, true);
    expect(setting.view(desktop.id)).toEqual({
      checked: false,
      readError: 'Read unavailable.',
      saveError: 'The setting is locked.',
    });
    await setting.refresh(desktop, true);
    expect(setting.view(desktop.id).saveError).toBe('The setting is locked.');
    await setting.save(desktop, true);
    expect(setting.view(desktop.id)).toEqual({ checked: true, readError: '', saveError: '' });
    expect(notifyFailure).toHaveBeenCalledTimes(1);
  });

  it('keeps a failed read inline and isolates the other project', async () => {
    const notifyFailure = vi.fn();
    const setting = createProjectSwitchSetting({
      defaultChecked: false,
      read: vi.fn().mockRejectedValueOnce(new Error('Server unreachable.')).mockResolvedValueOnce(true),
      write: vi.fn(),
      notifyFailure,
    });
    await setting.refresh(desktop);
    await setting.refresh(other);
    expect(setting.view(desktop.id)).toEqual({ checked: false, readError: 'Server unreachable.', saveError: '' });
    expect(setting.view(other.id)).toEqual({ checked: true, readError: '', saveError: '' });
    expect(notifyFailure).not.toHaveBeenCalled();
  });

  it('serializes overlapping writes and restores the most recent confirmed choice', async () => {
    const first = deferred<boolean>();
    const second = deferred<boolean>();
    const firstStarted = deferred<undefined>();
    const secondStarted = deferred<undefined>();
    const write = vi
      .fn()
      .mockImplementationOnce(() => {
        firstStarted.resolve(undefined);
        return first.promise;
      })
      .mockImplementationOnce(() => {
        secondStarted.resolve(undefined);
        return second.promise;
      });
    const notifyFailure = vi.fn();
    const setting = createProjectSwitchSetting({
      defaultChecked: false,
      read: vi.fn(),
      write,
      notifyFailure,
    });
    const sent = setting.save(desktop, true);
    await firstStarted.promise;
    const queued = setting.save(desktop, false);
    const superseded = setting.save(desktop, true);
    const latest = setting.save(desktop, false);
    expect(setting.view(desktop.id).checked).toBe(false);
    expect(write).toHaveBeenCalledTimes(1);
    first.resolve(true);
    await secondStarted.promise;
    expect(write.mock.calls).toEqual([
      [desktop, true],
      [desktop, false],
    ]);
    second.reject(new Error('Second write refused.'));
    await Promise.all([sent, queued, superseded, latest]);
    expect(setting.view(desktop.id)).toEqual({ checked: true, readError: '', saveError: 'Second write refused.' });
    expect(notifyFailure).toHaveBeenCalledExactlyOnceWith('Second write refused.');
  });

  it('ignores a read that predates a save and current answers from a disposed app', async () => {
    const read = deferred<boolean>();
    const lateWrite = deferred<boolean>();
    const writeStarted = deferred<undefined>();
    const notifyFailure = vi.fn();
    const setting = createProjectSwitchSetting({
      defaultChecked: false,
      read: () => read.promise,
      write: vi
        .fn()
        .mockResolvedValueOnce(true)
        .mockImplementationOnce(() => {
          writeStarted.resolve(undefined);
          return lateWrite.promise;
        }),
      notifyFailure,
    });
    const initial = setting.refresh(desktop);
    await setting.save(desktop, true);
    read.resolve(false);
    await initial;
    expect(setting.view(desktop.id).checked).toBe(true);
    const obsolete = setting.save(desktop, false);
    await writeStarted.promise;
    setting.reset();
    lateWrite.reject(new Error('Previous app closed.'));
    await obsolete;
    expect(setting.view(desktop.id)).toEqual({ checked: false, readError: '', saveError: '' });
    expect(notifyFailure).not.toHaveBeenCalled();
  });
});
