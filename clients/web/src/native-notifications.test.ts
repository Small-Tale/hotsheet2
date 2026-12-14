import { afterEach, expect, it, vi } from 'vitest';

import type { ClientNotification } from './api';
import type { Project } from './interactions/types';
import { sendSystemNotification } from './native-notifications';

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
