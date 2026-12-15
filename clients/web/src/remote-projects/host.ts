/** Same-machine remote-project workflow. All credential material stays in this Node process or
 * the OS private secret store; browser routes return only reviewed server/project metadata. */
import { randomUUID } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { resolve } from 'node:path';

import { spawn } from '../child-process';
import { hotsheetHome, type MachineHomeEnvironment, nonBlank } from '../machine-home';
import { developmentRepositoryRoot } from '../repository-root';
import { remoteRequest, type RemoteTls } from './transport';

export interface RemoteServerView {
  id: string;
  label: string;
  origin: string;
  identity: { server_id: string; ca_fingerprint: string | null };
  revision: number;
  revoked: boolean;
  last_failure: string | null;
  last_confirmed_checkouts: RemoteCheckoutView[];
  stale: boolean;
}

export interface RemoteCheckoutView {
  id: string;
  name: string;
  state: 'available' | 'inaccessible' | 'identity_changed';
  sources: Array<{ connection_id: string; provider: string }>;
}

export interface RemoteDiscoveryView {
  remote: RemoteServerView;
  checkouts: RemoteCheckoutView[] | null;
  /** The peer's live machine name (HS2-HGG426); older peers and failed probes omit it. */
  host_name?: string;
}

export interface PrivateRemoteCredential {
  bearer_secret: string;
  session_origin?: string | null;
  session_csrf?: string | null;
  ca_pem?: string | null;
  client_certificate_pem?: string | null;
  client_key_pem?: string | null;
}

export interface PrivateRemoteConnection {
  binding: RemoteServerView;
  credentials: PrivateRemoteCredential;
}

export interface SelectedRemoteProject {
  binding_id: string;
  checkout_id: string;
}

interface PendingPair {
  origin: string;
  browserOrigin: string;
  label: string;
  id: string;
  expectedServerId: string;
  challenge: string;
  expiresAt: number;
  tls: RemoteTls;
  review?: RemoteServerView;
}

export interface RemoteTlsFiles {
  caFile?: string;
  certificateFile?: string;
  keyFile?: string;
}

// A reserved entry counts toward the limit before a peer has issued a challenge (HS2-TY4B90).
const pendingPairs = new Map<string, PendingPair | undefined>();
const MAX_PENDING_PAIRINGS = 64;
const MAX_CLI_OUTPUT = 2 * 1024 * 1024;

/** `HOTSHEET_CLI_BIN`, else the checkout's debug CLI; a blank override counts as unset (HS2-GVSJ5Y). */
export function cliBinary(environment: MachineHomeEnvironment = process.env): string {
  return (
    nonBlank(environment.HOTSHEET_CLI_BIN) ??
    `${developmentRepositoryRoot(process.cwd(), environment)}/target/debug/hotsheet-cli`
  );
}

export function normalizeRemoteAddress(value: string): string {
  if (value !== value.trim() || /[\\\s]/.test(value))
    throw new Error('Enter an explicit HTTP or HTTPS server address.');
  let parsed: URL;
  try {
    parsed = new URL(value);
  } catch {
    throw new Error('Enter an explicit HTTP or HTTPS server address.');
  }
  // HS2-H4REBS: the port may be omitted (`https://host.ts.net` is 443); the origin drops a default port.
  if (
    !/^https?:\/\/(?:\[[^\]]+\]|[^/:?#]+)(?::[0-9]{1,5})?\/?$/.test(value) ||
    !['http:', 'https:'].includes(parsed.protocol) ||
    !parsed.hostname ||
    parsed.username ||
    parsed.password ||
    parsed.pathname !== '/' ||
    parsed.search ||
    parsed.hash
  )
    throw new Error('Use a protocol and host, with an optional port, and no path or credentials.');
  return parsed.origin;
}

async function readTlsFiles(files: RemoteTlsFiles): Promise<RemoteTls> {
  if (Boolean(files.certificateFile) !== Boolean(files.keyFile))
    throw new Error('A client certificate and key must be selected together.');
  const pem = async (path: string | undefined) => {
    if (!path) return undefined;
    const bytes = await readFile(path);
    if (bytes.length > 128 * 1024) throw new Error('Remote TLS file is too large.');
    const value = bytes.toString('utf8');
    if (!value.includes('-----BEGIN ')) throw new Error('Remote TLS file is not PEM.');
    return value;
  };
  return {
    ca_pem: await pem(files.caFile),
    client_certificate_pem: await pem(files.certificateFile),
    client_key_pem: await pem(files.keyFile),
  };
}

/** CLI output is captured, bounded, and never written to a log. The only command returning a
 * credential is `bridge-connection`, which callers must keep in Node memory. */
export function privateRemoteCli<T>(args: string[], input?: unknown): Promise<T> {
  return new Promise((resolve, reject) => {
    const child = spawn(cliBinary(), ['remote', ...args], { stdio: ['pipe', 'pipe', 'pipe'] });
    const chunks: Buffer[] = [];
    let size = 0;
    child.stdout.on('data', (chunk: Buffer) => {
      size += chunk.length;
      if (size > MAX_CLI_OUTPUT) child.kill();
      else chunks.push(chunk);
    });
    // CLI errors can contain private input paths or peer details. Keep browser errors generic.
    child.stderr.resume();
    child.once('error', () => {
      reject(new Error('Remote registry CLI is unavailable.'));
    });
    child.once('close', (code) => {
      if (size > MAX_CLI_OUTPUT) {
        reject(new Error('Remote registry reply exceeded its limit.'));
        return;
      }
      if (code !== 0) {
        reject(new Error('Remote registry request failed. Check the server identity and pairing.'));
        return;
      }
      try {
        resolve(JSON.parse(Buffer.concat(chunks).toString('utf8')) as T);
      } catch {
        reject(new Error('Remote registry returned an invalid response.'));
      }
    });
    child.stdin.end(input === undefined ? undefined : JSON.stringify(input));
  });
}

/** HS2-5NH6E4: a request to this machine's own Hot Sheet server, authenticated with its local
 * secret. Answers the response as received. */
export type RemoteRegistryServer = (
  method: string,
  path: string,
  init?: { headers?: Record<string, string>; body?: string },
) => Promise<Response>;

let registryServer: RemoteRegistryServer | undefined;
// HS2-XYNRBG: concurrent tab opens share one observation, never a completed cache.
const pendingDiscoveries = new Map<string, Promise<RemoteDiscoveryView>>();

/** HS2-5NH6E4: send the registry operations that read a pairing credential to the long-running
 * machine server instead of a new CLI process per operation. macOS approves Keychain access per
 * process build, so every CLI process asked again after each rebuild, and concurrent ones each
 * showed a dialog; the server reads the store once and remembers a refusal. `undefined` restores
 * the CLI (the headless path, and tests). */
export function useRemoteRegistryServer(server: RemoteRegistryServer | undefined): void {
  if (server !== registryServer) pendingDiscoveries.clear();
  registryServer = server;
}

async function registryServerJson<T>(
  server: RemoteRegistryServer,
  method: string,
  path: string,
  init?: { headers?: Record<string, string>; body?: string },
): Promise<T> {
  let response: Response;
  try {
    response = await server(method, path, init);
  } catch {
    throw new Error('Remote registry server is unavailable.');
  }
  const body = await response.text();
  // Server errors can name peer details. Keep browser errors generic, as for the CLI.
  if (!response.ok) throw new Error('Remote registry request failed. Check the server identity and pairing.');
  if (body.length > MAX_CLI_OUTPUT) throw new Error('Remote registry reply exceeded its limit.');
  try {
    return JSON.parse(body) as T;
  } catch {
    throw new Error('Remote registry returned an invalid response.');
  }
}

/** One credential-reading registry operation: through the machine server when configured, else
 * the CLI. */
function credentialRegistry<T>(
  cli: string[],
  method: string,
  path: string,
  init?: { headers?: Record<string, string>; body?: string },
): Promise<T> {
  const server = registryServer;
  return server ? registryServerJson<T>(server, method, path, init) : privateRemoteCli<T>(cli);
}

const registryPath = (id: string, rest = '') => `/remotes/${encodeURIComponent(id)}${rest}`;

export const listRemoteServers = () => privateRemoteCli<RemoteServerView[]>(['list']);
export const selectedRemoteProjects = () => privateRemoteCli<SelectedRemoteProject[]>(['selected-projects']);
export function discoverRemoteProjects(id: string): Promise<RemoteDiscoveryView> {
  const pending = pendingDiscoveries.get(id);
  if (pending) return pending;
  const discovery = credentialRegistry<RemoteDiscoveryView>(
    ['checkouts', id],
    'GET',
    registryPath(id, '/checkouts'),
  ).finally(() => {
    // A previous host's completion cannot clear its replacement's in-flight request.
    if (pendingDiscoveries.get(id) === discovery) pendingDiscoveries.delete(id);
  });
  pendingDiscoveries.set(id, discovery);
  return discovery;
}
export const privateRemoteConnection = (id: string) =>
  credentialRegistry<PrivateRemoteConnection>(
    ['bridge-connection', id],
    'GET',
    registryPath(id, '/bridge-connection'),
    {
      headers: { 'x-hotsheet-bridge-credential': '1' },
    },
  );
/** This machine's paired session as the peer sees it (HS2-4B0KSD). `failure` names an expired or
 * revoked approval apart from an unreachable host. */
export interface RemotePeerSessionView {
  binding_id: string;
  device?: {
    renewed_at: number;
    expires_at: number;
    idle_expires_at: number;
    reminder_day: number | null;
    renewal_requested_at: number | null;
    /** This computer's role on the remote server: public metadata from its `/remote-auth/me` (HS2-NHB2XF). */
    role?: 'read_only' | 'read_write';
  };
  failure?: string;
}
export const remotePeerSession = (id: string) =>
  credentialRegistry<RemotePeerSessionView>(['session', id], 'GET', registryPath(id, '/session'));
export const requestRemoteRenewal = (id: string) =>
  credentialRegistry<RemotePeerSessionView>(['renew', id], 'POST', registryPath(id, '/renew'));
export const selectRemoteProject = (id: string, checkout: string) =>
  privateRemoteCli<{ selected: boolean }>(['select-project', id, checkout]);
export const unselectRemoteProject = (id: string, checkout: string) =>
  privateRemoteCli<{ selected: boolean }>(['unselect-project', id, checkout]);
export const removeRemoteServer = (id: string, revision: number) =>
  credentialRegistry<RemoteServerView>(
    ['revoke', id, '--expected-revision', String(revision)],
    'DELETE',
    registryPath(id),
    { headers: { 'content-type': 'application/json' }, body: JSON.stringify({ expected_revision: revision }) },
  );

/** An opened tab must stop forwarding immediately when this machine revokes or reviews the
 * binding. The registry contains no credential; the secret remains in the private store. */
export async function requireCurrentRemoteBinding(connection: PrivateRemoteConnection): Promise<void> {
  const home = hotsheetHome();
  const file = JSON.parse(await readFile(resolve(home, 'remotes.json'), 'utf8')) as {
    servers?: Array<{
      id: string;
      revision: number;
      revoked: boolean;
      origin: string;
      identity: { server_id: string };
    }>;
  };
  const current = file.servers?.find((item) => item.id === connection.binding.id);
  if (
    !current ||
    current.revoked ||
    current.revision !== connection.binding.revision ||
    current.origin !== connection.binding.origin ||
    current.identity.server_id !== connection.binding.identity.server_id
  )
    throw new Error('Remote server approval changed. Review and reconnect this server.');
}

async function remoteJson<T>(origin: string, path: string, options: RequestInit = {}, tls: RemoteTls = {}): Promise<T> {
  const response = await remoteRequest(
    new URL(path, origin),
    {
      ...options,
      redirect: 'manual',
      signal: AbortSignal.timeout(10_000),
    },
    tls,
  );
  if (!response.ok) throw new Error(`Remote server returned ${response.status}; check its address and approval.`);
  const size = Number(response.headers.get('content-length'));
  if (Number.isFinite(size) && size > MAX_CLI_OUTPUT) throw new Error('Remote server reply exceeded its limit.');
  const body = await response.text();
  if (body.length > MAX_CLI_OUTPUT) throw new Error('Remote server reply exceeded its limit.');
  return JSON.parse(body) as T;
}

function reservePendingPair(): string {
  const now = Date.now();
  for (const [handle, pending] of pendingPairs) {
    if (pending && pending.expiresAt * 1_000 <= now) pendingPairs.delete(handle);
  }
  if (pendingPairs.size >= MAX_PENDING_PAIRINGS) {
    throw new Error('Too many pairings are waiting. Try again after one finishes or expires.');
  }
  const handle = randomUUID();
  pendingPairs.set(handle, undefined);
  return handle;
}

export async function beginRemotePairing(
  address: string,
  label: string,
  browserOrigin: string,
  tlsFiles: RemoteTlsFiles = {},
  reviewId?: string,
) {
  const origin = normalizeRemoteAddress(address);
  const handle = reservePendingPair();
  try {
    const review = reviewId
      ? (await listRemoteServers()).find((server) => server.id === reviewId && !server.revoked)
      : undefined;
    if (reviewId && !review) throw new Error('The server binding is no longer approved.');
    const tls = await readTlsFiles(tlsFiles);
    // Without a CA path the peer must present a publicly trusted certificate, such as a Tailscale
    // Serve name; a CA path pins its private authority instead (HS2-H4REBS).
    // The pairing answer names the server it came from. `/remote-identity` stays behind
    // authentication (docs/08 §8.2.1): the CLI's registration reads it with the approved session and
    // refuses a peer whose authenticated id differs from this one (HS2-H4REBS).
    const pairing = await remoteJson<{ id: string; challenge: string; server_id: string; expires_at: number }>(
      origin,
      '/remote-auth/pair',
      {
        method: 'POST',
        headers: { origin: browserOrigin, 'content-type': 'application/json' },
        body: JSON.stringify({ label }),
      },
      tls,
    );
    if (
      typeof pairing.server_id !== 'string' ||
      !/^[0-9A-HJKMNP-TV-Z]{26}$/.test(pairing.server_id) ||
      !pairing.id ||
      !pairing.challenge ||
      !Number.isSafeInteger(pairing.expires_at) ||
      pairing.expires_at * 1_000 <= Date.now()
    )
      throw new Error('This server is not a compatible Hot Sheet 2 peer.');
    pendingPairs.set(handle, {
      origin,
      browserOrigin,
      label,
      id: pairing.id,
      expectedServerId: pairing.server_id,
      challenge: pairing.challenge,
      expiresAt: pairing.expires_at,
      tls,
      review,
    });
    return { handle, approvalId: pairing.id, serverId: pairing.server_id, origin, label };
  } catch (error) {
    pendingPairs.delete(handle);
    throw error;
  }
}

export async function finishRemotePairing(handle: string) {
  const pending = pendingPairs.get(handle);
  if (!pending || pending.expiresAt * 1_000 <= Date.now()) {
    if (pending) pendingPairs.delete(handle);
    throw new Error('Pairing expired. Start again.');
  }
  const response = await remoteRequest(
    new URL('/remote-auth/redeem', pending.origin),
    {
      method: 'POST',
      headers: { origin: pending.browserOrigin, 'content-type': 'application/json' },
      body: JSON.stringify({ id: pending.id, challenge: pending.challenge }),
      redirect: 'manual',
      signal: AbortSignal.timeout(10_000),
    },
    pending.tls,
  );
  if (!response.ok) throw new Error('Approval is pending or expired on the host Mac.');
  const issued = (await response.json()) as { server_id: string };
  if (issued.server_id !== pending.expectedServerId) throw new Error('The remote server identity changed.');
  const cookies = response.headers.getSetCookie();
  const session = cookies
    .find((cookie) => cookie.startsWith('hs2_remote_session='))
    ?.split(';')[0]
    ?.split('=')[1];
  const csrf = cookies
    .find((cookie) => cookie.startsWith('hs2_remote_csrf='))
    ?.split(';')[0]
    ?.split('=')[1];
  if (!session || !csrf) throw new Error('The remote server did not issue a complete session.');
  pendingPairs.delete(handle);
  const discovery = await registerRemoteCredentials(
    pending.origin,
    pending.label,
    pending.expectedServerId,
    {
      bearer_secret: `session:${session}`,
      session_origin: pending.browserOrigin,
      session_csrf: csrf,
      ...pending.tls,
    },
    pending.review,
  );
  return { discovery, revisedId: pending.review?.id };
}

/** The only registration boundary for approvals and imported bundles. Credential input stays on stdin. */
export function registerRemoteCredentials(
  origin: string,
  label: string,
  serverId: string,
  input: object,
  review?: RemoteServerView,
  run: (args: string[], input: object) => Promise<RemoteDiscoveryView> = privateRemoteCli,
) {
  const args = review
    ? [
        'review',
        review.id,
        '--expected-revision',
        String(review.revision),
        '--previous-server-id',
        review.identity.server_id,
        ...(review.identity.ca_fingerprint ? ['--previous-ca-fingerprint', review.identity.ca_fingerprint] : []),
        '--label',
        label,
        '--origin',
        origin,
        '--expected-server-id',
        serverId,
        '--credentials-file',
        '-',
      ]
    : ['register', '--label', label, '--origin', origin, '--expected-server-id', serverId, '--credentials-file', '-'];
  return run(args, input);
}
