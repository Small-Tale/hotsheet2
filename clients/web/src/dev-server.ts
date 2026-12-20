import { type Context, Hono } from 'hono';

import type { Checkout } from './api';
import {
  CHANGE_MUX_PATH,
  type ChangeMuxForward,
  multiplexChangePolls,
  parseChangeMuxRequest,
} from './change-mux-bridge';
import type { ConversationExportPayload } from './conversation-export';
import { createConversationExportBridge } from './conversation-export-bridge';
import { createDevLatencyLog } from './dev-latency-log';
import { traceDevBridgeRequest } from './dev-request-timing';
import { errorText, isRecord } from './json-value';
import { REMOTE_MIGRATION_JOBS_PATH, REMOTE_PROJECT_OPEN_PATH } from './local-bridge-client';
import { type MigrationJobApi, migrationJobApi } from './migration-job-bridge';
import type { MigrationStart } from './migration-progress';
import {
  browserAuthRequest,
  chooseLocalFolder,
  chooseLocalPairingBundle,
  closeRemoteServerSessions,
  connectStandaloneGitTicketStoreRemote,
  gitTicketStoreConnectionId,
  listRegisteredProjects,
  listServerCheckouts,
  machineServerRequest,
  openLocalProject,
  openRegisteredProject,
  openReviewedRemoteProject,
  prepareLocalGitTicketStore,
  proxyProjectRequest,
  recoverUnhealthyServer,
  remoteBrowserAuthRequired,
  remoteCsrfCookie,
  removeImportedHs1Data,
  removeRegisteredProject,
  revealCorruptTicket,
  serverStartStatus,
  type UnhealthyServerRecovery,
  unhealthyServerRecovery,
  UnregisteredRemoteProjectError,
  watchStartupCredentialAccess,
} from './project-bridge';
import { PROJECT_SESSION_LOST_MESSAGE } from './project-session-recovery';
import { REGISTERED_PROJECTS_PATH, type RegisteredProject } from './registered-projects-model';
import { CREDENTIAL_ACCESS_WAIT_MS, parseCredentialAccessQuery } from './remote-projects/credential-access';
import {
  beginRemotePairing,
  discoverRemoteProjects,
  finishRemotePairing,
  listRemoteServers,
  privateRemoteConnection,
  remotePeerSession,
  removeRemoteServer,
  requestRemoteRenewal,
  requireCurrentRemoteBinding,
  selectedRemoteProjects,
  selectRemoteProject,
  unselectRemoteProject,
  useRemoteRegistryServer,
} from './remote-projects/host';
import { isRemoteProjectId, remoteProjectId } from './remote-projects/identity';
import { createRemoteMachineBridge, type RemoteMachineBridge } from './remote-projects/machine';
import { createPairingBundleImport } from './remote-projects/pairing-bundle';
import { desktopPairingBundleBridge } from './remote-projects/pairing-bundle-bridge';
import { remoteRequest } from './remote-projects/transport';
import { parseServerStartQuery } from './server-start-status';
import { NATIVE_UI_REFUSED_CODE, nativeUiRefusalUnderTest } from './test-native-ui-guard';
import { refuseRepositoryProjectUnderTest } from './test-project-root-guard';

/** A remote session's polls ride the browser's own session cookie, as its project-api requests
 * do; the proxy adds the CSRF header from it and never forwards a loopback secret (HS2-ZVSMTZ). */
export function changePollSessionHeaders(browser: Headers): Headers {
  const headers = new Headers();
  const cookie = browser.get('cookie');
  if (cookie) headers.set('cookie', cookie);
  return headers;
}

/** Which grant a remote-mode bridge route needs (HS2-85W6BE, HS2-DXM0YN): any live session
 * (`session`), the admin grant (`management`), or the local grant (`host`). */
export function remoteRouteKind(path: string): 'session' | 'management' | 'host' {
  if (path.startsWith('/__hotsheet/remote-auth/owner')) return 'management';
  // A cross-server tab rides this host owner's peer credentials, so it needs the local grant
  // (HS2-F04J42).
  const project = /^\/__hotsheet\/project-api\/([^/]+)/.exec(path)?.[1];
  if (project !== undefined && isRemoteProjectId(project)) return 'host';
  const remote =
    path === '/__hotsheet/checkouts' ||
    path === REMOTE_PROJECT_OPEN_PATH ||
    path === REMOTE_MIGRATION_JOBS_PATH ||
    path === CHANGE_MUX_PATH ||
    path.startsWith('/__hotsheet/project-api/') ||
    ['/__hotsheet/remote-auth/me', '/__hotsheet/remote-auth/rotate', '/__hotsheet/remote-auth/logout'].includes(path);
  return remote ? 'session' : 'host';
}

/** The local grant the bridge middleware verified for a request on a remote-mode host (HS2-F04J42). */
const verifiedLocalGrant = new WeakSet<Request>();
const credentialAccessSignals = new WeakMap<Request, AbortSignal>();
const credentialAccessPath = /^\/__hotsheet\/remotes\/[^/]+\/projects\/[^/]+\/credential-access$/;

/** Whether this request may reach a cross-server tab: always on a local-mode host, otherwise only
 * when its session carries the local grant. */
export function mayUseRemoteProjects(request: Request): boolean {
  return !remoteBrowserAuthRequired() || verifiedLocalGrant.has(request);
}

/** The server's `/remote-auth/*` routes the bridge forwards; anything else 404s here. Certificate rows
 * renew, change role, revoke and (HS2-6GZ1XX) export by their checked device name. */
export function forwardsRemoteAuthPath(path: string): boolean {
  return /^\/remote-auth\/(?:pair|redeem|me|rotate|logout|renewal|owner(?:\/approve|\/reject|\/changes|\/revoke-all|\/devices\/[A-Za-z0-9]+(?:\/renew)?|\/certificates\/[A-Za-z0-9][A-Za-z0-9._-]{0,63}(?:\/renew|\/export|\/export-p12)?|\/host-certificate\/renew)?)$/.test(
    path,
  );
}

/** Remote-auth routes a browser reaches without a live session: pairing, and a renewal request from an
 * expired session, whose proof the server checks (HS2-4B0KSD). */
export function remoteAuthOpenPath(path: string): boolean {
  return [
    '/__hotsheet/remote-auth/mode',
    '/__hotsheet/remote-auth/pair',
    '/__hotsheet/remote-auth/redeem',
    '/__hotsheet/remote-auth/renewal',
  ].includes(path);
}

/** The launch screen's server start route (HS2-BMZV1D). */
export const SERVER_START_PATH = '/__hotsheet/server-start';

/** Whether a remote-mode request skips the session check because checking it would wait for the very
 * server start it reports (HS2-EVNG66). The session check asks the machine server, so while that server
 * starts, every gated request waits for the whole start. The start route answers only a revision and a
 * phase: no credential, store or ticket data. */
export function remoteSessionExemptPath(path: string): boolean {
  return path === SERVER_START_PATH || remoteAuthOpenPath(path);
}

/** The answer for a remote-mode request whose host server did not answer (HS2-4B0KSD). */
const HOST_UNAVAILABLE = { error: 'The Hot Sheet host is not answering.', code: 'host_unavailable' };

/** The session failure the server named, by its stable code; anything else is an invalid session
 * (HS2-4B0KSD). */
export function remoteSessionFailureCode(body: unknown): 'session_expired' | 'session_revoked' | 'session_invalid' {
  const code = isRecord(body) ? body.code : undefined;
  return code === 'session_expired' || code === 'session_revoked' ? code : 'session_invalid';
}

/** The grants the bridge reads from a `/remote-auth/me` answer; anything missing is not granted. */
export function remoteSessionGrants(device: unknown): { origin?: string; admin: boolean; local: boolean } {
  if (!isRecord(device)) return { admin: false, local: false };
  return {
    ...(typeof device.origin === 'string' ? { origin: device.origin } : {}),
    admin: device.admin === true,
    local: device.local === true,
  };
}

/** HS2-CMXKK2: the paired remotes' machine reads, through their private connections. */
const remoteMachines = createRemoteMachineBridge({
  discover: discoverRemoteProjects,
  connection: privateRemoteConnection,
  requireCurrent: requireCurrentRemoteBinding,
  request: remoteRequest,
});

/**
 * Which bridge `createDevApp` builds (HS2-EA1RJC). `true` is the Vite development bridge, which
 * also serves development diagnostics: the project API's bridge `Server-Timing` stages and
 * `x-hotsheet-trace-id`, and the latency log at `/__hotsheet/dev/latency`. `'local-host'` is the
 * local production host: every local-machine endpoint, without those diagnostics. `false` serves
 * no local-machine endpoint.
 */
export type BridgeMode = boolean | 'local-host';

export function createDevApp(
  dev: BridgeMode = true,
  reveal = revealCorruptTicket,
  chooseFolder: () => Promise<string | undefined> = () => chooseLocalFolder(),
  setupGit = prepareLocalGitTicketStore,
  connectRemote: (store: string, remote: string) => Promise<void> = connectStandaloneGitTicketStoreRemote,
  removeHs1: (project: string) => Promise<string[]> = removeImportedHs1Data,
  recover: (value: UnhealthyServerRecovery) => Promise<unknown> = recoverUnhealthyServer,
  listCheckouts: () => Promise<Checkout[]> = listServerCheckouts,
  jobs: MigrationJobApi = migrationJobApi,
  latencyLog: Pick<ReturnType<typeof createDevLatencyLog>, 'record' | 'recent' | 'file'> = createDevLatencyLog(),
  forwardChangePoll: (project: string, path: string, signal: AbortSignal, browser: Headers) => Promise<Response> = (
    project,
    path,
    signal,
    browser,
  ) =>
    proxyProjectRequest(
      project,
      path,
      new Request(new URL(path, 'http://bridge.invalid'), { headers: changePollSessionHeaders(browser) }),
      signal,
    ),
  openRemote: (root: string) => Promise<unknown> = openRegisteredProject,
  checkRemoteSession: (headers: Headers, signal?: AbortSignal) => Promise<Response> = (headers, signal) =>
    browserAuthRequest('/remote-auth/me', new Request('http://bridge.invalid/remote-auth/me', { headers, signal })),
  registeredProjects: {
    list: () => Promise<RegisteredProject[]>;
    remove: (id: string) => Promise<void>;
  } = { list: listRegisteredProjects, remove: removeRegisteredProject },
  machines: Pick<RemoteMachineBridge, 'proxy' | 'forget'> = remoteMachines,
): Hono {
  const local = dev !== false,
    diagnostics = dev === true;
  const app = new Hono();
  // HS2-Z5S49Z: under Playwright, an unmocked native chooser, reveal or open route is refused
  // instead of opening a real dialog on the developer's machine.
  app.use('/__hotsheet/*', async (context, next) => {
    const refusal = await nativeUiRefusalUnderTest(context.req.raw);
    if (refusal) return context.json({ error: refusal, code: NATIVE_UI_REFUSED_CODE }, 400);
    return next();
  });
  app.use('/__hotsheet/*', async (context, next) => {
    if (!remoteBrowserAuthRequired()) return next();
    const path = context.req.path;
    if (remoteSessionExemptPath(path)) return next();
    // HS2-85W6BE: trust comes from the session's grants, never from the hostname, peer address,
    // Host or forwarded headers. Tailscale Serve reaches this host through the same loopback
    // port the owner opens locally, so the request itself cannot tell the two apart.
    const route = remoteRouteKind(path);
    if (!context.req.header('cookie')) {
      if (route === 'host') return context.notFound();
      return context.json({ error: 'Remote session required.' }, 401);
    }
    // HS2-4B0KSD: an expired or revoked session keeps the server's code, and a host that does not
    // answer is a 503, so a page never mistakes a restarting host for a lost approval.
    let checked: Response;
    try {
      const request = context.req.raw;
      if (request.method === 'GET' && credentialAccessPath.test(path)) {
        if (request.signal.aborted) return context.json(HOST_UNAVAILABLE, 503);
        const signal = AbortSignal.any([request.signal, AbortSignal.timeout(CREDENTIAL_ACCESS_WAIT_MS + 1_000)]);
        credentialAccessSignals.set(request, signal);
        const canceled = new Promise<Response>((resolve) => {
          signal.addEventListener(
            'abort',
            () => {
              resolve(new Response(null, { status: 503 }));
            },
            { once: true },
          );
        });
        checked = await Promise.race([checkRemoteSession(request.headers, signal), canceled]);
        if (signal.aborted) return context.json(HOST_UNAVAILABLE, 503);
      } else {
        checked = await checkRemoteSession(request.headers);
      }
    } catch {
      if (route === 'host') return context.notFound();
      return context.json(HOST_UNAVAILABLE, 503);
    }
    if (!checked.ok) {
      if (route === 'host') return context.notFound();
      if (checked.status !== 401 && checked.status !== 403) return context.json(HOST_UNAVAILABLE, 503);
      return context.json(
        {
          error: 'Remote session required.',
          code: remoteSessionFailureCode(await checked.json().catch(() => undefined)),
        },
        401,
      );
    }
    const device = remoteSessionGrants(await checked.json().catch(() => undefined));
    if (device.local) verifiedLocalGrant.add(context.req.raw);
    // Device management needs the admin grant (HS2-DXM0YN); the server checks it again.
    if (route === 'management' && !device.admin) return context.json({ error: 'Administrator access required.' }, 403);
    // Host-only routes (folder chooser, open by path, setup) need the local grant.
    if (route === 'host' && !device.local) return context.notFound();
    if (context.req.method !== 'GET' && context.req.method !== 'HEAD') {
      // HS2-CD8YNK: compare with the origin the device paired from, as the server does. A
      // TLS-terminating proxy (Tailscale Serve) hands this host a plain-HTTP request, so the
      // request URL's origin is never the browser's https origin.
      const origin = context.req.header('origin');
      if (!origin || !device.origin || origin !== device.origin || !remoteCsrfCookie(context.req.raw.headers))
        return context.json({ error: 'Origin and CSRF token required.' }, 403);
    }
    return next();
  });
  app.get('/__hotsheet/remote-auth/mode', (context) => context.json({ required: remoteBrowserAuthRequired() }));
  // HS2-BMZV1D: the machine server's start phase for the launch screen, by genuine long polling with
  // a revision cursor. A browser bridge only; in remote mode it answers without the session check,
  // which would wait for the start itself (HS2-EVNG66).
  app.get('/__hotsheet/server-start', async (context) => {
    if (!local) return context.notFound();
    const query = parseServerStartQuery(context.req.query('after'), context.req.query('wait_ms'));
    if (typeof query === 'string') return context.json({ error: query }, 400);
    return context.json(await serverStartStatus.watch(query.after, query.waitMs, context.req.raw.signal));
  });
  app.all('/__hotsheet/remote-auth/*', async (context) => {
    const path = context.req.path.slice('/__hotsheet'.length);
    if (!forwardsRemoteAuthPath(path)) return context.notFound();
    // The device-list long poll carries its cursor in the query (HS2-DXM0YN).
    const search = new URL(context.req.url).search;
    const request = context.req.raw;
    try {
      return await browserAuthRequest(`${path}${search}`, request, path.startsWith('/remote-auth/owner'));
    } catch (error) {
      // The client has disconnected. Only its own cancellation ends this forward silently (HS2-VVEHJ7).
      if (request.signal.aborted && Object.is(error, request.signal.reason)) return context.body(null, 204);
      throw error;
    }
  });
  // The development latency monitor's durable log (HS2-ZGBQ5Q): the browser posts each slow
  // interaction/request once (event-driven, never polled); GET reads the recent reports back.
  app.post('/__hotsheet/dev/latency', async (context) => {
    if (!diagnostics) return context.notFound();
    try {
      return context.json({ accepted: await latencyLog.record(await context.req.json()) });
    } catch (error) {
      return context.json({ error: error instanceof Error ? error.message : 'Invalid latency report.' }, 400);
    }
  });
  app.get('/__hotsheet/dev/latency', (context) => {
    if (!diagnostics) return context.notFound();
    return context.json({ file: latencyLog.file, reports: latencyLog.recent() });
  });
  const conversationExports = createConversationExportBridge(chooseFolder);
  // The cross-device project picker (a non-loopback client can't browse the filesystem) lists the
  // checkouts the bootstrap server knows about. Unlike the local-filesystem endpoints this is NOT
  // dev-gated — it is exactly the endpoint a remote client needs (HS2-QMR41J, HS2-VFNCXG).
  app.get('/__hotsheet/checkouts', async (context) => {
    try {
      return context.json(await listCheckouts());
    } catch (error) {
      return context.json(
        { error: error instanceof Error ? error.message : 'Could not list the projects open on the Hot Sheet server.' },
        502,
      );
    }
  });
  // App Settings → Projects (HS2-R806FZ): every registered project, with missing folders kept, and
  // removal through the server's workflow. Host-only (local grant), like the other machine routes.
  app.get(REGISTERED_PROJECTS_PATH, async (context) => {
    try {
      return context.json(await registeredProjects.list());
    } catch (error) {
      return context.json(
        { error: error instanceof Error ? error.message : 'Could not list the projects registered on this computer.' },
        502,
      );
    }
  });
  app.delete(`${REGISTERED_PROJECTS_PATH}/:id`, async (context) => {
    try {
      await registeredProjects.remove(context.req.param('id'));
      return context.json({ removed: true });
    } catch (error) {
      return context.json({ error: error instanceof Error ? error.message : 'Could not remove the project.' }, 409);
    }
  });
  // Remote browsers open only checkouts the host already registered; the local route below can set up any
  // folder on this machine, so it stays off the remote allowlist (HS2-3HC9HT).
  app.post(REMOTE_PROJECT_OPEN_PATH, async (context) => {
    let root: unknown;
    try {
      root = (await context.req.json<{ root?: unknown }>()).root;
    } catch {
      return context.json({ error: 'Expected a JSON body with a project root.' }, 400);
    }
    if (typeof root !== 'string' || !root.trim()) return context.json({ error: 'Expected a project root.' }, 400);
    try {
      return context.json(await openRemote(root), 201);
    } catch (error) {
      if (error instanceof UnregisteredRemoteProjectError) return context.json({ error: error.message }, 403);
      return context.json({ error: error instanceof Error ? error.message : 'Could not open project.' }, 400);
    }
  });
  // A trusted desktop host owns the cross-server registry. In remote browser mode these are host
  // routes: the auth middleware above admits only a session with the local grant (the host owner's
  // own browser), and another device still sees only its one host's projects (HS2-HBM3JN).
  app.get('/__hotsheet/remotes', async (context) => {
    try {
      return context.json(await listRemoteServers());
    } catch {
      return context.json({ error: 'Could not read approved remote servers.' }, 503);
    }
  });
  app.get('/__hotsheet/remotes/selected-projects', async (context) => {
    try {
      return context.json(await selectedRemoteProjects());
    } catch {
      return context.json({ error: 'Could not read remembered remote projects.' }, 503);
    }
  });
  app.route(
    '/',
    desktopPairingBundleBridge(
      createPairingBundleImport({ pick: chooseLocalPairingBundle }),
      () => !remoteBrowserAuthRequired(),
      (id) => {
        closeRemoteServerSessions(id);
        machines.forget(id);
      },
    ),
  );
  app.post('/__hotsheet/remotes/pair', async (context) => {
    try {
      const { address, label, tls, reviewId } = await context.req.json<{
        address: string;
        label: string;
        tls?: { caFile?: string; certificateFile?: string; keyFile?: string };
        reviewId?: string;
      }>();
      return context.json(
        await beginRemotePairing(address, label, new URL(context.req.url).origin, tls, reviewId),
        201,
      );
    } catch (error) {
      return context.json({ error: error instanceof Error ? error.message : 'Could not start pairing.' }, 400);
    }
  });
  app.post('/__hotsheet/remotes/pair/:handle/redeem', async (context) => {
    try {
      const { discovery, revisedId } = await finishRemotePairing(context.req.param('handle'));
      if (revisedId) {
        closeRemoteServerSessions(revisedId);
        machines.forget(revisedId);
      }
      return context.json(discovery);
    } catch (error) {
      return context.json({ error: error instanceof Error ? error.message : 'Could not finish pairing.' }, 409);
    }
  });
  app.get('/__hotsheet/remotes/:id/checkouts', async (context) => {
    try {
      return context.json(await discoverRemoteProjects(context.req.param('id')));
    } catch {
      return context.json({ error: 'Could not reach or authenticate the approved remote server.' }, 503);
    }
  });
  // HS2-CMXKK2: a paired remote's machine reads (host health, live CPU, hosted capacity) for Systems
  // without an open project tab. Like a remote tab, this needs the local grant (route kind `host`);
  // the bridge allows only those three reads and keeps the session in this host.
  app.get('/__hotsheet/remotes/:id/machine/*', async (context) => {
    const id = context.req.param('id');
    const prefix = `/__hotsheet/remotes/${encodeURIComponent(id)}/machine`;
    const path = `${context.req.path.slice(prefix.length) || '/'}${new URL(context.req.url).search}`;
    return machines.proxy(id, context.req.method, path, context.req.raw.signal);
  });
  // HS2-4B0KSD: this machine's paired session on one remote server (lifetime, reminder day, or why it
  // stopped working) and a request that the remote host renew it in place. Both run the headless
  // `hotsheet-cli remote session|renew` workflow; the binding and its selected projects stay.
  app.get('/__hotsheet/remotes/:id/session', async (context) => {
    try {
      return context.json(await remotePeerSession(context.req.param('id')));
    } catch {
      return context.json({ error: 'Could not read this computer’s approval on the remote server.' }, 503);
    }
  });
  app.post('/__hotsheet/remotes/:id/renew', async (context) => {
    try {
      return context.json(await requestRemoteRenewal(context.req.param('id')));
    } catch {
      return context.json({ error: 'Could not ask the remote server to renew this computer’s approval.' }, 503);
    }
  });
  app.post('/__hotsheet/remotes/:id/projects/:checkout/open', async (context) => {
    try {
      const id = context.req.param('id');
      const checkout = context.req.param('checkout');
      const project = await openReviewedRemoteProject(id, checkout);
      await selectRemoteProject(id, checkout);
      return context.json(project, 201);
    } catch (error) {
      return context.json({ error: error instanceof Error ? error.message : 'Could not open remote project.' }, 409);
    }
  });
  app.get('/__hotsheet/remotes/:id/projects/:checkout/credential-access', async (context) => {
    if (!local || !mayUseRemoteProjects(context.req.raw)) return context.notFound();
    const query = parseCredentialAccessQuery(new URL(context.req.url).searchParams);
    if (!query) return context.json({ error: 'Invalid credential access cursor.' }, 400);
    let projectId: string;
    try {
      projectId = remoteProjectId(context.req.param('id'), context.req.param('checkout'));
    } catch {
      return context.json({ error: 'Invalid remote project.' }, 400);
    }
    const request = context.req.raw;
    try {
      return context.json(
        await watchStartupCredentialAccess(projectId, query, credentialAccessSignals.get(request) ?? request.signal),
      );
    } catch {
      return context.json(HOST_UNAVAILABLE, 503);
    }
  });
  app.delete('/__hotsheet/remotes/:id/projects/:checkout', async (context) => {
    try {
      return context.json(await unselectRemoteProject(context.req.param('id'), context.req.param('checkout')));
    } catch {
      return context.json({ error: 'Could not forget remote project.' }, 409);
    }
  });
  app.delete('/__hotsheet/remotes/:id', async (context) => {
    try {
      const revision = Number(context.req.query('revision'));
      if (!Number.isSafeInteger(revision) || revision <= 0) return context.json({ error: 'Revision required.' }, 400);
      const removed = await removeRemoteServer(context.req.param('id'), revision);
      closeRemoteServerSessions(removed.id);
      machines.forget(removed.id);
      return context.json(removed);
    } catch {
      return context.json({ error: 'Could not remove approved remote server.' }, 409);
    }
  });
  app.post('/__hotsheet/projects/open', async (context) => {
    if (!local) return context.notFound();
    try {
      const body = await context.req.json<{ root: string; ticketStore?: string }>();
      await refuseRepositoryProjectUnderTest(body.root);
      return context.json(await openLocalProject(body.root, body.ticketStore), 201);
    } catch (error) {
      return context.json(
        {
          error: error instanceof Error ? error.message : 'Could not open project.',
          recovery: unhealthyServerRecovery(error),
        },
        400,
      );
    }
  });
  app.post('/__hotsheet/server/recover-unhealthy', async (context) => {
    if (!local) return context.notFound();
    try {
      await recover(await context.req.json<UnhealthyServerRecovery>());
      return context.json({ recovered: true });
    } catch (error) {
      return context.json(
        { error: error instanceof Error ? error.message : 'Could not recover the unresponsive server.' },
        409,
      );
    }
  });
  app.post('/__hotsheet/folders/choose', async (context) => {
    if (!local) return context.notFound();
    try {
      return context.json({ path: await chooseFolder() });
    } catch (error) {
      return context.json(
        { error: error instanceof Error ? error.message : 'Could not open the folder chooser.' },
        400,
      );
    }
  });
  app.post('/__hotsheet/conversation-exports/destination', async (context) => {
    if (!local) return context.notFound();
    try {
      const body = await context.req.json<{ suggestedName: string }>();
      return context.json({ destination: await conversationExports.chooseDestination(body.suggestedName) });
    } catch (error) {
      return context.json(
        { error: error instanceof Error ? error.message : 'Could not choose a conversation export destination.' },
        400,
      );
    }
  });
  app.post('/__hotsheet/conversation-exports/write', async (context) => {
    if (!local) return context.notFound();
    try {
      return context.json(await conversationExports.write(await context.req.json<ConversationExportPayload>()), 201);
    } catch (error) {
      return context.json(
        { error: error instanceof Error ? error.message : 'Could not save the conversation export.' },
        400,
      );
    }
  });
  app.post('/__hotsheet/conversation-exports/open', async (context) => {
    if (!local) return context.notFound();
    try {
      return context.json({ conversation: await conversationExports.open() });
    } catch (error) {
      return context.json(
        { error: error instanceof Error ? error.message : 'Could not open the saved conversation.' },
        400,
      );
    }
  });
  app.post('/__hotsheet/projects/setup-git', async (context) => {
    if (!local) return context.notFound();
    try {
      const body = await context.req.json<{ root: string; location?: string; existingOnly?: boolean }>();
      if (body.existingOnly !== undefined && typeof body.existingOnly !== 'boolean')
        throw new Error('Invalid ticket repository setup mode.');
      await refuseRepositoryProjectUnderTest(body.root);
      const { ticketStore, existing } = await setupGit(body.root, body.location, body.existingOnly);
      return context.json(
        { ticketStore, connectionId: gitTicketStoreConnectionId(ticketStore), existing },
        existing ? 200 : 201,
      );
    } catch (error) {
      return context.json(
        { error: error instanceof Error ? error.message : 'Could not create the git ticket store.' },
        400,
      );
    }
  });
  app.post('/__hotsheet/projects/setup-git-remote', async (context) => {
    if (!local) return context.notFound();
    try {
      const body = await context.req.json<{ store: string; remote: string }>();
      await connectRemote(body.store, body.remote);
      return context.json({ connected: true });
    } catch (error) {
      return context.json({ error: error instanceof Error ? error.message : 'Could not connect the Git remote.' }, 400);
    }
  });
  app.post('/__hotsheet/projects/migration-jobs', async (context) => {
    if (!local) return context.notFound();
    try {
      const start = await context.req.json<MigrationStart>();
      await refuseRepositoryProjectUnderTest(isRecord(start) ? start.root : undefined);
      return context.json(await jobs.start(start), 202);
    } catch (error) {
      return context.json({ error: errorText(error) }, 409);
    }
  });
  const migrationStatus = async (context: Context, registeredOnly: boolean) => {
    if (!local) return context.notFound();
    try {
      const root = context.req.query('root'),
        rawAfter = context.req.query('after');
      if (!root || (rawAfter !== undefined && (!Number.isSafeInteger(Number(rawAfter)) || Number(rawAfter) < 0)))
        throw new Error('A project root and valid revision are required.');
      // HS2-9FWETT: a remote device may read status only for a checkout the host registered.
      if (registeredOnly && !(await listCheckouts()).some((checkout) => checkout.root === root))
        return context.json({ error: new UnregisteredRemoteProjectError().message }, 403);
      return context.json({
        job: await jobs.watch(root, rawAfter === undefined ? undefined : Number(rawAfter), context.req.raw.signal),
      });
    } catch (error) {
      return context.json({ error: errorText(error) }, 400);
    }
  };
  app.get('/__hotsheet/projects/migration-jobs', (context) => migrationStatus(context, false));
  app.get(REMOTE_MIGRATION_JOBS_PATH, (context) => migrationStatus(context, true));
  app.delete('/__hotsheet/projects/:project/hs1-data', async (context) => {
    if (!local) return context.notFound();
    try {
      return context.json({ removed: await removeHs1(context.req.param('project')) });
    } catch (error) {
      return context.json(
        { error: error instanceof Error ? error.message : 'Could not remove the old Hot Sheet 1 data.' },
        400,
      );
    }
  });
  // Every open project's change long-poll over one browser request (HS2-6W1NNF), so projects
  // whose WebSockets fail cannot fill the browser's per-origin HTTP/1.1 connection pool.
  app.post(CHANGE_MUX_PATH, async (context) => {
    if (!local) return context.notFound();
    let body: unknown;
    try {
      body = await context.req.json();
    } catch {
      return context.json({ error: 'Expected a JSON body.' }, 400);
    }
    const request = parseChangeMuxRequest(body);
    if (typeof request === 'string') return context.json({ error: request }, 400);
    const browser = context.req.raw.headers;
    const remoteAllowed = mayUseRemoteProjects(context.req.raw);
    const forward: ChangeMuxForward = (project, path, signal) =>
      !remoteAllowed && isRemoteProjectId(project)
        ? Promise.resolve(Response.json({ error: PROJECT_SESSION_LOST_MESSAGE }, { status: 404 }))
        : forwardChangePoll(project, path, signal, browser);
    return context.json(await multiplexChangePolls(request, forward, context.req.raw.signal));
  });
  app.all('/__hotsheet/project-api/:project/*', async (context) => {
    if (!local) return context.notFound();
    const prefix = `/__hotsheet/project-api/${encodeURIComponent(context.req.param('project'))}`;
    const path = context.req.path.slice(prefix.length) || '/';
    const forward = (mark?: (phase: 'dispatch' | 'headers') => void) =>
      proxyProjectRequest(
        context.req.param('project'),
        `${path}${new URL(context.req.url).search}`,
        context.req.raw,
        undefined,
        mark,
      );
    return diagnostics ? traceDevBridgeRequest(forward) : forward();
  });
  app.post('/__hotsheet/projects/:project/corrupt-tickets/reveal', async (context) => {
    if (!local) return context.notFound();
    try {
      const body = await context.req.json<{ path: string }>();
      await reveal(context.req.param('project'), body.path);
      return context.json({ revealed: true });
    } catch (error) {
      return context.json(
        { error: error instanceof Error ? error.message : 'Could not show the corrupt ticket file.' },
        400,
      );
    }
  });
  app.get('/ux-demo', (context) => {
    if (!local) return context.notFound();
    return context.html(`<!doctype html>
<html lang="en">
  <head>
    <meta charset="UTF-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1.0" />
    <meta name="robots" content="noindex,nofollow" />
    <title>Hot Sheet UX components</title>
  </head>
  <body>
    <div id="ux-demo" class="kui-app-root"></div>
    <script type="module" src="/src/ux-demo/main.tsx"></script>
  </body>
</html>`);
  });
  return app;
}

// This entry is loaded only by Vite's `serve` command (see vite.config.ts). It is
// deliberately absent from the production build graph.
// HS2-5NH6E4: the bridge reads pairing credentials through its machine server.
useRemoteRegistryServer(machineServerRequest);
export default createDevApp(true);
