import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { afterEach, describe, expect, it, vi } from 'vitest';

import { registerRemoteCredentials, type RemoteDiscoveryView } from './host';
import { createPairingBundleImport } from './pairing-bundle';

const serverId = '01ARZ3NDEKTSV4RRFFQ69G5FAW';
const suggestedOrigin = 'https://suggested.example.test';
const editedOrigin = 'https://alternate.example.test';
const input = {
  format: 'hotsheet-pairing-bundle/v1',
  device: 'synthetic-device',
  server_id: serverId,
  origin: suggestedOrigin,
  credentials: { client_key_pem: 'synthetic test data' },
};
const discovery: RemoteDiscoveryView = {
  remote: {
    id: 'synthetic-binding',
    label: 'Test device',
    origin: editedOrigin,
    identity: { server_id: serverId, ca_fingerprint: null },
    revision: 1,
    revoked: false,
    last_failure: null,
    last_confirmed_checkouts: [],
    stale: false,
  },
  checkouts: [],
};
const directories: string[] = [];

function fixture(contents: unknown) {
  const directory = mkdtempSync(join(tmpdir(), 'remote-bundle-test-'));
  directories.push(directory);
  const path = join(directory, 'bundle.json');
  writeFileSync(path, JSON.stringify(contents));
  return path;
}

afterEach(() => {
  for (const directory of directories.splice(0)) rmSync(directory, { recursive: true, force: true });
  vi.restoreAllMocks();
});

describe('HS2-P8N4H0 desktop pairing bundle', () => {
  it('exposes only metadata and sends the private bundle through CLI stdin at the edited address', async () => {
    const path = fixture(input);
    const run = vi.fn().mockResolvedValue(discovery);
    const importer = createPairingBundleImport({
      pick: async () => path,
      register: (origin, label, id, credentials, review) =>
        registerRemoteCredentials(origin, label, id, credentials, review, run),
    });
    const selected = await importer.choose();
    expect(selected).toEqual({ handle: expect.any(String), serverId, origin: suggestedOrigin });
    await expect(importer.connect(selected!.handle, editedOrigin, 'Test device')).resolves.toMatchObject({ discovery });
    expect(run).toHaveBeenCalledExactlyOnceWith(
      [
        'register',
        '--label',
        'Test device',
        '--origin',
        editedOrigin,
        '--expected-server-id',
        serverId,
        '--credentials-file',
        '-',
      ],
      input,
    );
    await expect(importer.connect(selected!.handle, editedOrigin, 'Test device')).rejects.toThrow('selection expired');
  });

  it('rejects a different server id on review before invoking the CLI', async () => {
    const path = fixture(input);
    const register = vi.fn();
    const importer = createPairingBundleImport({
      pick: async () => path,
      register,
      list: async () => [
        { ...discovery.remote, identity: { server_id: '01ARZ3NDEKTSV4RRFFQ69G5FAX', ca_fingerprint: null } },
      ],
    });
    await expect(importer.choose(discovery.remote.id)).rejects.toThrow('different server');
    expect(register).not.toHaveBeenCalled();
  });

  it('allows a corrected address after a refused connection and supports a bundle without a suggestion', async () => {
    const path = fixture({ ...input, origin: undefined });
    const register = vi.fn().mockRejectedValueOnce(new Error('The peer was refused.')).mockResolvedValueOnce(discovery);
    const importer = createPairingBundleImport({ pick: async () => path, register });
    const selected = await importer.choose();
    expect(selected).toEqual({ handle: expect.any(String), serverId, origin: undefined });
    await expect(importer.connect(selected!.handle, suggestedOrigin, 'Test device')).rejects.toThrow(
      'peer was refused',
    );
    await expect(importer.connect(selected!.handle, editedOrigin, 'Test device')).resolves.toMatchObject({ discovery });
    expect(register).toHaveBeenLastCalledWith(editedOrigin, 'Test device', serverId, expect.any(Object), undefined);
  });

  it('ignores a cancelled chooser, rejects malformed or oversized bundles, and expires selections', async () => {
    const wrong = fixture({ ...input, format: 'unknown-format' });
    const oversized = fixture('x'.repeat(400 * 1024 + 1));
    const valid = fixture(input);
    const pick = vi.fn().mockResolvedValueOnce(undefined).mockResolvedValueOnce(wrong).mockResolvedValueOnce(oversized);
    pick.mockResolvedValueOnce(valid);
    const importer = createPairingBundleImport({ pick });
    await expect(importer.choose()).resolves.toBeNull();
    await expect(importer.choose()).rejects.toThrow('supported format');
    await expect(importer.choose()).rejects.toThrow('Could not read the pairing bundle');
    const selected = await importer.choose();
    vi.spyOn(Date, 'now').mockReturnValueOnce(Date.now() + 11 * 60 * 1_000);
    await expect(importer.connect(selected!.handle, editedOrigin, 'Test device')).rejects.toThrow('selection expired');
  });
});
