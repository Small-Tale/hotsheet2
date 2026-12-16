import { afterEach, expect, it, vi } from 'vitest';

import type { ClientNotification } from './api';
import type { Project } from './interactions/types';
import { presentClientNotification, sendSystemNotification } from './native-notifications';

const native = vi.hoisted(() => ({
  isPermissionGranted: vi.fn<() => Promise<boolean>>(),
  requestPermission: vi.fn<() => Promise<'denied' | 'granted'>>(),
  sendNotification: vi.fn(),
}));
vi.mock('@tauri-apps/plugin-notification', () => native);

const project = (id: string): Project => ({
  id,
  root: `synthetic/${id}`,
  name: id,
  stores: [],
  apiPath: `/api/${id}`,
  compatibility: { kind: 'compatible', revisionMismatch: false, sourceStale: false, canRestartServer: false },
});
const notice: ClientNotification = {
  id: 'synthetic-notice',
  message: 'Synthetic attention',
  severity: 'info',
  checkout: null,
  store: null,
  ticket: null,
  recipient: null,
  dedupe_key: null,
  created_at_ms: 0,
  acknowledged: false,
};

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((next) => {
    resolve = next;
  });
  return { promise, resolve };
}

afterEach(() => vi.unstubAllGlobals());

it('shares one native permission attempt across projects in the same page (HS2-6TR64K)', async () => {
  vi.stubGlobal('window', { __TAURI_INTERNALS__: {} });
  const firstProject = project('Synthetic A'),
    otherProject = project('Synthetic B');
  const requesting = deferred<undefined>(),
    decision = deferred<'denied'>();
  native.isPermissionGranted.mockResolvedValue(false);
  native.requestPermission.mockResolvedValue('denied').mockImplementationOnce(() => {
    requesting.resolve(undefined);
    return decision.promise;
  });

  const first = sendSystemNotification(firstProject, notice);
  try {
    await Promise.race([requesting.promise, first]);
    expect(native.requestPermission).toHaveBeenCalledTimes(1);
    await sendSystemNotification(otherProject, notice);
    expect(native.requestPermission).toHaveBeenCalledTimes(1);
    expect(native.sendNotification).not.toHaveBeenCalled();
  } finally {
    decision.resolve('denied');
    await first;
  }

  await sendSystemNotification(otherProject, notice);
  expect(native.requestPermission).toHaveBeenCalledTimes(1);
  expect(native.sendNotification).not.toHaveBeenCalled();

  native.isPermissionGranted.mockResolvedValue(true);
  await sendSystemNotification(otherProject, notice);
  expect(native.requestPermission).toHaveBeenCalledTimes(1);
  expect(native.sendNotification).toHaveBeenCalledExactlyOnceWith({
    title: 'Hot Sheet · Synthetic B',
    body: notice.message,
  });
});

it('presents a toast while focused, a system notice otherwise, and falls back to the toast when that fails (HS2-2J1VE6)', async () => {
  const toast = vi.fn<(message: string) => void>();
  const sendSystem = vi.fn<(project: Project, item: ClientNotification) => Promise<void>>();
  const present = (overrides: Partial<{ paused: boolean; visible: boolean; focused: boolean }>) => {
    presentClientNotification(project('alpha'), notice, {
      paused: false,
      visible: true,
      focused: true,
      sendSystem,
      toast,
      ...overrides,
    });
  };

  present({});
  expect(toast).toHaveBeenLastCalledWith('alpha: Synthetic attention');
  expect(sendSystem).not.toHaveBeenCalled();

  sendSystem.mockResolvedValueOnce(undefined);
  present({ focused: false });
  await Promise.resolve();
  expect(sendSystem).toHaveBeenCalledTimes(1);
  expect(toast).toHaveBeenCalledTimes(1);

  sendSystem.mockRejectedValueOnce(new Error('denied by the platform'));
  present({ visible: false });
  await vi.waitFor(() => {
    expect(toast).toHaveBeenCalledTimes(2);
  });
  expect(toast).toHaveBeenLastCalledWith('alpha: Synthetic attention');

  present({ paused: true, visible: false });
  present({ paused: true });
  expect(sendSystem).toHaveBeenCalledTimes(2);
  expect(toast).toHaveBeenCalledTimes(2);
});
