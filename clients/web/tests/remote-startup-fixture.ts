import assert from 'node:assert/strict';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { execFileAsync } from '../src/child-process';
import { openReviewedRemoteProject, projectSessionRegistry } from '../src/project-bridge';
import { type RemoteDiscoveryView, useRemoteRegistryServer } from '../src/remote-projects/host';
import { defined } from '../src/test-defined';
import { realTicketServer } from './real-ticket-server';

export async function pairedStartupFixture(checkoutCount = 5) {
  const peer = await realTicketServer({ features: 'defaults' });
  const home = await mkdtemp(join(tmpdir(), 'hs2-discovery-'));
  const previousHome = process.env.HOTSHEET_HOME;
  const binding = '01ARZ3NDEKTSV4RRFFQ69G5FAV';
  const browserOrigin = 'http://127.0.0.1:4271';
  const opened: string[] = [];
  process.env.HOTSHEET_HOME = home;
  const cli = async (args: string[]) => {
    const result = await execFileAsync(peer.cli, ['--test-fixture-credentials', 'remote', ...args], {
      cwd: peer.root,
      env: { ...peer.env, HOTSHEET_HOME: home },
    });
    return JSON.parse(result.stdout) as unknown;
  };
  const close = async () => {
    useRemoteRegistryServer(undefined);
    for (const id of opened) projectSessionRegistry().delete(id);
    if (previousHome === undefined) delete process.env.HOTSHEET_HOME;
    else process.env.HOTSHEET_HOME = previousHome;
    await peer.stop();
    await rm(home, { recursive: true, force: true });
  };
  try {
    const pairing = await fetch(`${peer.url}/remote-auth/pair`, {
      method: 'POST',
      headers: { origin: browserOrigin, 'content-type': 'application/json' },
      body: JSON.stringify({ label: 'Synthetic startup peer' }),
    });
    assert.equal(pairing.status, 201);
    const pair = (await pairing.json()) as { id: string; challenge: string; server_id: string };
    const approved = await fetch(`${peer.url}/remote-auth/owner/approve`, {
      method: 'POST',
      headers: { 'x-hotsheet-secret': peer.secret, 'content-type': 'application/json' },
      body: JSON.stringify({ id: pair.id, role: 'read_write' }),
    });
    assert.equal(approved.status, 204);
    const redeemed = await fetch(`${peer.url}/remote-auth/redeem`, {
      method: 'POST',
      headers: { origin: browserOrigin, 'content-type': 'application/json' },
      body: JSON.stringify({ id: pair.id, challenge: pair.challenge }),
    });
    assert.equal(redeemed.status, 200);
    const cookies = redeemed.headers.getSetCookie().map((value) => value.split(';')[0]);
    const cookie = (name: string) =>
      cookies.find((value) => defined(value).startsWith(`${name}=`))?.slice(name.length + 1);
    const credentials = join(home, 'synthetic-credentials.json');
    await writeFile(
      credentials,
      JSON.stringify({
        bearer_secret: `session:${cookie('hs2_remote_session')}`,
        session_origin: browserOrigin,
        session_csrf: cookie('hs2_remote_csrf'),
      }),
      { mode: 0o600 },
    );
    const checkouts = [peer.checkoutId];
    for (let index = 1; index < checkoutCount; index++) {
      const root = join(home, `project-${index}`);
      await mkdir(root);
      const checkout = await peer.request<{ id: string }>('/checkouts', 'POST', { root, stores: [peer.store] });
      checkouts.push(checkout.id);
    }
    await cli([
      'register',
      '--id',
      binding,
      '--label',
      'Synthetic host',
      '--origin',
      peer.url,
      '--expected-server-id',
      pair.server_id,
      '--credentials-file',
      credentials,
    ]);
    let discoveries = 0;
    let revokeBeforeConnection = false;
    // The production host adapter is exercised with the real headless registry workflow.
    // Only its local HTTP-to-CLI seam changes, to explicitly enable disposable credentials.
    useRemoteRegistryServer(async (_method, path) => {
      if (path.endsWith('/checkouts')) {
        discoveries++;
        return Response.json(await cli(['checkouts', binding]));
      }
      if (path.endsWith('/bridge-connection')) {
        if (revokeBeforeConnection) {
          revokeBeforeConnection = false;
          await cli(['revoke', binding, '--expected-revision', '1']);
          return Response.json({ error: 'revoked' }, { status: 409 });
        }
        return Response.json(await cli(['bridge-connection', binding]));
      }
      throw new Error('Unexpected registry route');
    });
    return {
      peer,
      binding,
      checkouts,
      discoveries: () => discoveries,
      registry: () => cli(['checkouts', binding]) as Promise<RemoteDiscoveryView>,
      list: () => cli(['list']),
      revokeOnNextConnection: () => {
        revokeBeforeConnection = true;
      },
      open: async (checkout: string) => {
        const session = await openReviewedRemoteProject(binding, checkout);
        opened.push(session.id);
        return session;
      },
      close,
    };
  } catch (error) {
    await close();
    throw error;
  }
}
