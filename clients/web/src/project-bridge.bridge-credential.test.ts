import { afterEach, describe, expect, it, vi } from 'vitest';

import { projectSessionRegistry, proxyProjectRequest } from './project-bridge';
import { remoteProjectId } from './remote-projects/identity';
import { remoteRequest } from './remote-projects/transport';
import { defined } from './test-defined';

vi.mock('./remote-projects/host', async (importOriginal) => ({
  ...(await importOriginal<typeof import('./remote-projects/host')>()),
  requireCurrentRemoteBinding: vi.fn(),
}));
vi.mock('./remote-projects/transport', () => ({ remoteRequest: vi.fn() }));

const registry = projectSessionRegistry();
const local = 'hs2-5nh6e4-local';
const remote = remoteProjectId('01ARZ3NDEKTSV4RRFFQ69G5FAV', 'same');

afterEach(() => {
  registry.delete(local);
  registry.delete(remote);
  vi.restoreAllMocks();
  vi.mocked(remoteRequest).mockReset();
});

/** A page asking through the bridge's proxy for a pairing credential (HS2-5NH6E4). */
const asking = (path: string) =>
  new Request(`http://bridge.invalid${path}`, { headers: { 'x-hotsheet-bridge-credential': '1' } });

describe('HS2-5NH6E4 bridge credential header', () => {
  it('never forwards the bridge-only header from a page to the local server', async () => {
    registry.set(local, { url: 'http://127.0.0.1:9', secret: 'synthetic-local-secret' });
    const fetched = vi.spyOn(globalThis, 'fetch').mockResolvedValue(Response.json({}));
    await proxyProjectRequest(local, '/remotes/01ARZ3NDEKTSV4RRFFQ69G5FAV/bridge-connection', asking('/x'));
    expect(fetched).toHaveBeenCalledOnce();
    const headers = new Headers(defined(fetched.mock.calls[0])[1]?.headers);
    expect(headers.has('x-hotsheet-bridge-credential')).toBe(false);
  });

  it('never forwards it to a remote host either', async () => {
    registry.set(remote, {
      url: 'https://host.test',
      secret: '',
      remote: {
        bindingId: '01ARZ3NDEKTSV4RRFFQ69G5FAV',
        bindingRevision: 1,
        checkoutId: 'same',
        root: '/synthetic',
        stores: ['/synthetic.hs2'],
        connection: {
          credentials: { bearer_secret: 'session:approved' },
          binding: { identity: { server_id: '01ARZ3NDEKTSV4RRFFQ69G5FAV' } },
        } as never,
      },
    });
    vi.mocked(remoteRequest).mockResolvedValue(Response.json({}));
    await proxyProjectRequest(remote, '/tickets', asking('/tickets'));
    expect(remoteRequest).toHaveBeenCalledOnce();
    const headers = new Headers(defined(vi.mocked(remoteRequest).mock.calls[0])[1].headers);
    expect(headers.has('x-hotsheet-bridge-credential')).toBe(false);
  });
});
