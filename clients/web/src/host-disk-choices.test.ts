import { describe, expect, it, vi } from 'vitest';

import { createHostDiskChoices } from './host-disk-choices';

const transport = () => ({
  setHostHealthDisk: vi.fn(() => Promise.resolve({})),
  addHostHealthDisk: vi.fn(() => Promise.resolve({})),
  forgetHostHealthDisk: vi.fn(() => Promise.resolve({})),
});

describe('HS2-NHK8V8 host disk choices', () => {
  it('HS2-VJPVCG announces the choice and keeps a refusal inline until the next write', async () => {
    const setHostHealthDisk = vi.fn().mockRejectedValueOnce(new Error('offline')).mockResolvedValue({});
    const refresh = vi.fn(() => Promise.resolve());
    const notify = vi.fn(),
      restore = vi.fn();
    const choices = createHostDiskChoices(() => ({ ...transport(), setHostHealthDisk }), refresh, notify);
    expect(await choices.choose('uuid:A', true, restore)).toBe(false);
    expect(choices.message.value).toBe('offline');
    expect(refresh).not.toHaveBeenCalled();
    expect(restore).toHaveBeenCalledTimes(1);
    expect(notify.mock.calls).toEqual([['Could not monitor the disk. offline']]);
    expect(await choices.choose('uuid:A', false)).toBe(true);
    expect(setHostHealthDisk).toHaveBeenLastCalledWith('uuid:A', false);
    expect(refresh).toHaveBeenCalledTimes(1);
    expect(choices.message.value).toBeUndefined();
    expect(notify.mock.calls).toEqual([['Could not monitor the disk. offline'], ['Disk monitoring disabled.']]);
  });

  it('HS2-VJPVCG announces a successful PUT before a failed refresh', async () => {
    const notify = vi.fn();
    let noticesAtRefresh: unknown[][] = [];
    const refresh = vi.fn(async () => {
      noticesAtRefresh = [...notify.mock.calls];
      throw new Error('host health snapshot unavailable');
    });
    const choices = createHostDiskChoices(transport, refresh, notify);
    expect(await choices.choose('uuid:A', true)).toBe(true);
    expect(choices.message.value).toBeUndefined();
    expect(noticesAtRefresh).toEqual([['Disk monitoring enabled.']]);
    expect(notify.mock.calls).toEqual([['Disk monitoring enabled.']]);
  });

  it('HS2-VJPVCG keeps a stale result from replacing a newer outcome', async () => {
    let rejectFirst: (reason: unknown) => void = () => undefined;
    const setHostHealthDisk = vi
      .fn()
      .mockImplementationOnce(
        () =>
          new Promise((_, reject) => {
            rejectFirst = reject;
          }),
      )
      .mockResolvedValueOnce({});
    const notify = vi.fn();
    const choices = createHostDiskChoices(
      () => ({ ...transport(), setHostHealthDisk }),
      () => Promise.resolve(),
      notify,
    );
    const restoreOlder = vi.fn(),
      restoreNewer = vi.fn();
    const first = choices.choose('uuid:A', false, restoreOlder);
    await choices.choose('uuid:A', true, restoreNewer);
    rejectFirst(new Error('stale'));
    await first;
    expect(choices.message.value).toBeUndefined();
    expect(restoreOlder).not.toHaveBeenCalled();
    expect(restoreNewer).not.toHaveBeenCalled();
    expect(notify.mock.calls).toEqual([['Disk monitoring enabled.']]);
  });

  it('HS2-SCD68P restores the refused disk without replacing another disk outcome', async () => {
    let rejectFirst: (reason: unknown) => void = () => undefined;
    const setHostHealthDisk = vi
      .fn()
      .mockImplementationOnce(
        () =>
          new Promise((_, reject) => {
            rejectFirst = reject;
          }),
      )
      .mockResolvedValueOnce({});
    const notify = vi.fn(),
      restore = vi.fn();
    const choices = createHostDiskChoices(
      () => ({ ...transport(), setHostHealthDisk }),
      () => Promise.resolve(),
      notify,
    );
    const earlier = choices.choose('uuid:A', false, restore);
    expect(await choices.choose('uuid:B', true)).toBe(true);
    rejectFirst(new Error('Backup save refused'));
    expect(await earlier).toBe(false);
    expect(restore).toHaveBeenCalledTimes(1);
    expect(choices.message.value).toBeUndefined();
    expect(notify.mock.calls).toEqual([['Disk monitoring enabled.']]);
  });

  it('HS2-KBVZV1 forgets a disk, and the Add Disk dialog keeps the path until the disk is added', async () => {
    const api = transport();
    api.addHostHealthDisk.mockRejectedValueOnce(new Error('no volume holds /nowhere'));
    const refresh = vi.fn(() => Promise.resolve());
    const notify = vi.fn();
    const choices = createHostDiskChoices(() => api, refresh, notify);
    expect(await choices.forget('uuid:D')).toBe(true);
    expect(api.forgetHostHealthDisk).toHaveBeenCalledWith('uuid:D');
    choices.add.open();
    expect(choices.dialog.value).toEqual({ value: '', message: '', busy: false });
    await choices.add.submit();
    expect(choices.dialog.value?.message).toBe('Enter a path on the disk.');
    expect(api.addHostHealthDisk).not.toHaveBeenCalled();
    choices.add.input(' /nowhere ');
    expect(choices.dialog.value?.message).toBe('');
    await choices.add.submit();
    expect(choices.dialog.value).toEqual({ value: ' /nowhere ', message: 'no volume holds /nowhere', busy: false });
    choices.add.input('/Volumes/Share');
    const pending = choices.add.submit();
    expect(choices.dialog.value?.busy).toBe(true);
    await choices.add.submit(); // a second submit while busy is ignored
    await pending;
    expect(api.addHostHealthDisk).toHaveBeenLastCalledWith('/Volumes/Share');
    expect(api.addHostHealthDisk).toHaveBeenCalledTimes(2);
    expect(choices.dialog.value).toBeUndefined();
    expect(refresh).toHaveBeenCalledTimes(2);
    choices.add.open();
    choices.add.cancel();
    expect(choices.dialog.value).toBeUndefined();
    choices.add.input('ignored while closed');
    expect(choices.dialog.value).toBeUndefined();
    expect(notify).not.toHaveBeenCalled();
  });
});
