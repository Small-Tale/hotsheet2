import { mkdir, writeFile } from 'node:fs/promises';
import { dirname, join, resolve } from 'node:path';

import { expect, type Page, type Request, test } from '@playwright/test';
import WebSocket from 'ws';

import { HOST_CPU_TOPIC } from '../src/host-channel-feed';
import { isRecord, stringArray, tryParseJson } from '../src/json-value';
import { projectScopedServerPath } from '../src/project-bridge';
import { SYSTEMS_CAPACITY_TOPIC } from '../src/realtime-protocol';
import { hostHealthFixture, LONG_PROCESS_NAME } from '../src/ux-demo/host-health-fixtures';
import {
  assertPhoneInspectorRoundTrips,
  expectPhoneLayoutSettled,
  phoneBack,
  phoneStack,
  phoneTopView,
} from './phone-stack';
import { setLeftRail } from './project-sidebar-layout';
import { openUpstreamSocket, proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

/**
 * HS2-DR0ZSQ: the Systems screen in the shipped app against a real server. One real server plays this
 * computer (a local project tab) and a paired remote (a remote tab restored from the desktop's remote
 * list, its checkout-scoped paths rewritten to the native checkout as the bridge does). HS2-CMXKK2: a
 * second paired remote has no open tab and is read through the bridge's machine path (the same server,
 * with the capacity checkout supplied as the bridge does); a third answers the machine path with the
 * bridge's 503, as an unreachable remote does. Every reading is a push or a long poll; leaving the
 * screen stops them. Synthetic names and ids only.
 */
type Server = Awaited<ReturnType<typeof realTicketServer>>;
const BINDING = '01ARZ3NDEKTSV4RRFFQ69G5FAV';
const TABLESS = '01ARZ3NDEKTSV4RRFFQ69G5FB0';
const UNREACHABLE = '01ARZ3NDEKTSV4RRFFQ69G5FB1';

/** Follow the project bridge's path mapping and forward CPU frames from the real isolated server. */
async function proxyHostChannel(page: Page, apiPath: string, server: Server, capacityCheckout?: string) {
  const followers = new Set<WebSocket>();
  const capacityFollowers = new Set<WebSocket>();
  let cpuFollows = 0;
  let cpuFrames = 0;
  let capacityFrames = 0;
  const target = new URL('/rt/host/ws', server.url);
  target.protocol = 'ws:';
  target.searchParams.set('secret', server.secret);
  if (capacityCheckout) target.searchParams.set('checkout', capacityCheckout);
  await page.routeWebSocket(
    (url) => url.pathname === `${apiPath}/rt/host/ws`,
    (socket) => {
      const peer = openUpstreamSocket(socket, target);
      if (!peer) return;
      socket.onMessage((message) => {
        const request = tryParseJson(message.toString());
        if (isRecord(request) && stringArray(request.topics).includes(HOST_CPU_TOPIC)) {
          if (request.type === 'hello' || request.type === 'subscribe') {
            if (!followers.has(peer)) cpuFollows++;
            followers.add(peer);
          } else if (request.type === 'unsubscribe') {
            followers.delete(peer);
          }
        }
        if (isRecord(request) && stringArray(request.topics).includes(SYSTEMS_CAPACITY_TOPIC)) {
          if (request.type === 'hello' || request.type === 'subscribe') capacityFollowers.add(peer);
          else if (request.type === 'unsubscribe') capacityFollowers.delete(peer);
        }
        if (peer.readyState === WebSocket.OPEN) peer.send(message);
        else if (peer.readyState === WebSocket.CONNECTING) {
          peer.once('open', () => {
            peer.send(message);
          });
        }
      });
      peer.on('message', (message, isBinary) => {
        if (peer.readyState !== WebSocket.OPEN || isBinary || !Buffer.isBuffer(message)) return;
        const text = message.toString('utf8');
        const frame = tryParseJson(text);
        if (isRecord(frame) && frame.type === 'latest') {
          if (frame.topic === HOST_CPU_TOPIC) cpuFrames++;
          if (frame.topic === SYSTEMS_CAPACITY_TOPIC && isRecord(frame.data) && frame.data.state === 'ready')
            capacityFrames++;
        }
        socket.send(text);
      });
      peer.on('close', () => {
        followers.delete(peer);
        capacityFollowers.delete(peer);
      });
    },
  );
  return {
    followers: () => followers.size,
    cpuFollows: () => cpuFollows,
    cpuFrames: () => cpuFrames,
    capacityFollowers: () => capacityFollowers.size,
    capacityFrames: () => capacityFrames,
  };
}

async function openMachines(page: Page, server: Server, localCapacityTopic = false) {
  const localId = server.checkoutId;
  const apiPath = `/__hotsheet/project-api/${localId}`;
  const remoteId = `remote:${BINDING}:${server.checkoutId}`;
  const remotePath = `/__hotsheet/project-api/${encodeURIComponent(remoteId)}`;
  // Each tab's tickets channel is piped to the real server, scoped to the checkout as the bridge does,
  // so the stream lifecycle (docs/40 §40.18) settles without the legacy stream. A closed mock socket
  // opens before it closes, so the channel fell back to its long poll only by chance, and a tab's
  // first resync, with its host health read, could come seconds late (HS2-XJ0KD6). Each host channel
  // below stays the spec's own proxy.
  await page.routeWebSocket(/.*/u, (route) => {
    void route.close();
  });
  await routeProjectChangeSocket(page, server, localId);
  await routeProjectChangeSocket(page, server, encodeURIComponent(remoteId));
  const localCpu = await proxyHostChannel(page, apiPath, server, localCapacityTopic ? localId : undefined);
  const remoteCpu = await proxyHostChannel(page, remotePath, server);
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/u, (route) =>
    route.fulfill({
      status: 201,
      json: { id: localId, root: server.root, name: 'Launch', stores: [server.store], apiPath },
    }),
  );
  await page.route(/\/__hotsheet\/remotes(?:\/.*)?$/u, (route) => {
    const path = new URL(route.request().url()).pathname.replace('/__hotsheet/remotes', '');
    const remote = (id: string, origin: string) => ({
      id,
      label: `Pairing ${id.slice(-4)}`,
      origin,
      identity: { server_id: `server-${id.slice(-4)}`, ca_fingerprint: null },
      revision: 1,
      revoked: false,
      last_failure: null,
      stale: false,
      last_confirmed_checkouts: [{ id: server.checkoutId, name: 'API' }],
    });
    if (path === '')
      return route.fulfill({
        json: [
          remote(BINDING, 'https://build.example.test:7400'),
          remote(TABLESS, 'https://travel.example.test'),
          remote(UNREACHABLE, 'https://lab.example.test'),
        ],
      });
    if (path === '/selected-projects')
      return route.fulfill({ json: [{ binding_id: BINDING, checkout_id: server.checkoutId }] });
    if (path === `/${BINDING}/projects/${server.checkoutId}/open`)
      return route.fulfill({
        json: {
          id: remoteId,
          root: remoteId,
          name: 'Build Host · API',
          remoteHost: 'Build Host',
          stores: [],
          apiPath: remotePath,
        },
      });
    if (path.endsWith('/session')) return route.fulfill({ json: { binding_id: path.split('/')[1] } });
    // HS2-CMXKK2: the machine path of a remote without a tab. The bridge reads capacity through a
    // checkout it found by discovery, so the fixture names the server's own.
    if (path.startsWith(`/${UNREACHABLE}/machine/`))
      return route.fulfill({ status: 503, json: { error: 'Remote server is unavailable or its approval changed.' } });
    if (path.startsWith(`/${TABLESS}/machine/`)) {
      const incoming = new URL(route.request().url());
      const machinePath = path
        .slice(`/${TABLESS}/machine`.length)
        .replace('/checkouts/machine/target-capacity', `/checkouts/${server.checkoutId}/target-capacity`);
      return proxyFetch(route, {
        url: `${server.url}${machinePath}${incoming.search}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      }).then(
        (response) => route.fulfill({ response }),
        () => route.abort().catch(() => undefined),
      );
    }
    return route.fulfill({ status: 404, json: { error: 'Not in this fixture.' } });
  });
  for (const [prefix, encoded] of [
    [apiPath, undefined],
    [remotePath, encodeURIComponent(remoteId)],
  ] as const)
    await page.route(`**${prefix}/**`, async (route) => {
      const incoming = new URL(route.request().url());
      let path = incoming.pathname.slice(prefix.length);
      if (encoded) path = path.replace(`/checkouts/${encoded}`, `/checkouts/${server.checkoutId}`);
      try {
        const response = await proxyFetch(route, {
          // A channel poll is scoped to the checkout as the project bridge sends it (HS2-SEZK6F).
          url: `${server.url}${path.startsWith('/rt/') ? projectScopedServerPath(server.checkoutId, `${path}${incoming.search}`) : `${path}${incoming.search}`}`,
          headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
          timeout: 60_000,
        });
        if (encoded && path.endsWith('/target-capacity') && response.ok()) {
          await route.fulfill({ response, json: remoteReportsSignIn(await response.json()) });
          return;
        }
        await route.fulfill({ response });
      } catch {
        await route.abort().catch(() => undefined);
      }
    });
  await page.addInitScript((root) => {
    localStorage.setItem('hotsheet.open-projects', JSON.stringify([root]));
  }, server.root);
  return { apiPath, remotePath, remoteId, localCpu, remoteCpu };
}

/**
 * HS2-S1FEYY: the fixture host runs with AI tool probes off, so it reports no sign-in state. The
 * remote plays a host that does: Claude signed in, Codex signed out, OpenCode not installed.
 */
function remoteReportsSignIn(snapshot: Record<string, unknown>) {
  const capabilities = (snapshot.capabilities ?? { os: 'linux', arch: 'x86_64' }) as Record<string, unknown>;
  return {
    ...snapshot,
    tools: [
      { tool: 'claude', installed: true, configured: true },
      { tool: 'codex', installed: true, configured: true },
      { tool: 'opencode', installed: false, configured: true },
    ],
    capabilities: {
      ...capabilities,
      ai_tools: [
        { tool: 'claude', version: '2.1.0', signed_in: true },
        { tool: 'codex', version: '0.40.0', signed_in: false },
      ],
    },
  };
}

/** Every Systems read the page makes, by kind and tab or machine path. */
function recordReads(page: Page, paths: { apiPath: string; remotePath: string }) {
  const reads: {
    kind: 'capacity' | 'cpu' | 'tools' | 'admission' | 'health';
    machine: 'local' | 'remote' | 'tabless' | 'unreachable';
    after: string | null;
    /** HS2-P2TCQS: the sign-in re-check a capacity read asks for. */
    recheck: string | null;
  }[] = [];
  page.on('request', (request: Request) => {
    const url = new URL(request.url());
    const machine = url.pathname.startsWith(paths.remotePath)
      ? 'remote'
      : url.pathname.startsWith(paths.apiPath)
        ? 'local'
        : url.pathname.startsWith(`/__hotsheet/remotes/${TABLESS}/machine/`)
          ? 'tabless'
          : url.pathname.startsWith(`/__hotsheet/remotes/${UNREACHABLE}/machine/`)
            ? 'unreachable'
            : undefined;
    if (!machine) return;
    const kind = url.pathname.endsWith('/target-capacity')
      ? 'capacity'
      : url.pathname.endsWith('/host-health')
        ? 'health'
        : url.pathname.endsWith('/host-health/cpu')
          ? 'cpu'
          : url.pathname.endsWith('/orchestration/tool-capacity')
            ? 'tools'
            : url.pathname.endsWith('/admission')
              ? 'admission'
              : undefined;
    if (kind)
      reads.push({
        kind,
        machine,
        after: url.searchParams.get('after'),
        recheck: url.searchParams.get('sign_in_recheck'),
      });
  });
  return reads;
}

const machineRow = (page: Page, id: string) =>
  page.locator(`[data-component="systems-sidebar"] [data-machine-id="${id}"]`);

test('HS2-5K3XFW visible Systems uses explicit checkout capacity and preserves compatible fallback', async ({
  page,
}, testInfo) => {
  const server = await realTicketServer({
    env: { HOTSHEET_HOST_HEALTH_SAMPLER: 'on', HOTSHEET_TEST_ROOMY_CAPACITY: '1' },
  });
  try {
    await ownerLimits(server.home, { max_sessions: 3 });
    const paths = await openMachines(page, server, true);
    // Keep unrelated host names, process names and disk paths out of these capacity captures.
    await page.route(
      (url) => url.pathname === `${paths.apiPath}/host-health`,
      (route) => route.fulfill({ json: hostHealthFixture() }),
    );
    const reads = recordReads(page, paths);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await expect(page.locator('[data-tab-kind="project"][data-location="remote"]')).toHaveCount(1);
    expect(paths.localCpu.capacityFollowers()).toBe(0);
    expect(reads.filter((event) => event.kind === 'capacity')).toEqual([]);
    const dashboard = page.locator('[aria-label="Global Dashboards"]').first();
    await dashboard.getByRole('button', { name: 'Systems' }).click();
    const view = page.locator('[data-component="systems-view"]');
    await expect(view).toHaveAttribute('data-machine-id', 'local');
    await expect.poll(paths.localCpu.capacityFollowers).toBe(1);
    await expect.poll(paths.localCpu.capacityFrames).toBeGreaterThan(0);
    const capabilities = view.locator('[data-systems-section="Capabilities"]');
    await expect(capabilities).toContainText('Memory');
    const limit = page
      .locator('[data-component="systems-inspector"]')
      .locator('[data-systems-limit="Sessions per Machine"]');
    await expect(limit).toContainText('3');
    // The opening HTTP reply cannot supply this later change. It must arrive as a scoped latest value.
    const firstFrames = paths.localCpu.capacityFrames();
    await ownerLimits(server.home, { max_sessions: 8 });
    await expect(limit).toContainText('8');
    expect(paths.localCpu.capacityFrames()).toBeGreaterThan(firstFrames);

    await expect
      .poll(() =>
        ['remote', 'tabless'].every((machine) =>
          reads.some((read) => read.kind === 'capacity' && read.machine === machine && read.after !== null),
        ),
      )
      .toBe(true);
    const localReads = () => reads.filter((event) => event.kind === 'capacity' && event.machine === 'local');
    expect(localReads()).toEqual([{ kind: 'capacity', machine: 'local', after: null, recheck: 'now' }]);

    for (const [label, width, height] of [
      ['wide', 1440, 900],
      ['medium', 1024, 900],
      ['phone', 390, 844],
      ['wide-return', 1440, 900],
    ] as const) {
      await page.setViewportSize({ width, height });
      await expect(view).toBeVisible();
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
      await capabilities.scrollIntoViewIfNeeded();
      await waitForSettledMotion(page);
      await page.screenshot({ path: testInfo.outputPath(`systems-capacity-${label}.png`) });
    }
    await page.setViewportSize({ width: 390, height: 844 });
    await page.emulateMedia({ colorScheme: 'dark' });
    await capabilities.scrollIntoViewIfNeeded();
    await waitForSettledMotion(page);
    await page.screenshot({ path: testInfo.outputPath('systems-capacity-phone-dark.png') });
    await page.setViewportSize({ width: 1440, height: 900 });

    await page.evaluate(() => {
      Object.defineProperty(document, 'visibilityState', { value: 'hidden', configurable: true });
      document.dispatchEvent(new Event('visibilitychange'));
    });
    await expect.poll(paths.localCpu.capacityFollowers).toBe(0);
    expect(localReads()).toHaveLength(1);
    const delivered = paths.localCpu.capacityFrames();
    await page.evaluate(() => {
      Object.defineProperty(document, 'visibilityState', { value: 'visible', configurable: true });
      document.dispatchEvent(new Event('visibilitychange'));
    });
    await expect.poll(paths.localCpu.capacityFollowers).toBe(1);
    await expect.poll(paths.localCpu.capacityFrames).toBeGreaterThan(delivered);
    expect(localReads()).toHaveLength(2);
    expect(localReads().every((read) => read.after === null && read.recheck === 'now')).toBe(true);
    await page.locator('[data-tab-kind="project"][data-location="local"]').first().click();
    await expect(view).toHaveCount(0);
    await expect.poll(paths.localCpu.capacityFollowers).toBe(0);
    expect(localReads()).toHaveLength(2);
  } finally {
    await server.stop(page);
  }
});

async function capture(page: Page, name: string) {
  await waitForSettledMotion(page);
  await page.screenshot({ path: `target/visual-captures/hs2-dr0zsq-${name}.png` });
}

test('HS2-DR0ZSQ Systems shows this computer and each paired remote with live readings', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer({ env: { HOTSHEET_HOST_HEALTH_SAMPLER: 'on' } });
  try {
    const paths = await openMachines(page, server);
    const reads = recordReads(page, paths);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await expect(page.locator('[data-tab-kind="project"][data-location="remote"]')).toHaveCount(1, {
      timeout: 30_000,
    });
    // Nothing reads machine capacity before Systems shows.
    expect(reads.filter((read) => read.kind === 'capacity')).toEqual([]);

    // The strip's Systems button sits after Workspace Grid and before Cross-Project Stats.
    const dashboards = page.locator('[aria-label="Global Dashboards"]').first();
    const modes = await dashboards
      .locator('[data-shell-mode]')
      .evaluateAll((buttons) => buttons.map((button) => button.getAttribute('data-shell-mode')));
    expect(modes.indexOf('systems')).toBe(modes.indexOf('terminals') + 1);
    const systems = dashboards.getByRole('button', { name: 'Systems' });
    const openingSystems = reads.length;
    await systems.click();
    await expect(systems).toHaveAttribute('aria-pressed', 'true');

    // Left rail: this computer, the connected remote, the remote without an open tab (HS2-CMXKK2,
    // read through its binding), and one whose machine path does not answer.
    await expect(page.locator('[data-component="systems-sidebar"] [data-machine-id]')).toHaveCount(4);
    await expect(machineRow(page, 'local')).toHaveAttribute('aria-current', 'page');
    await expect(machineRow(page, `remote:${BINDING}`)).toContainText('Build Host');
    await expect(machineRow(page, `remote:${TABLESS}`)).toContainText(/Paired Remote · \d+ AI sessions?/u, {
      timeout: 30_000,
    });
    await expect(machineRow(page, `remote:${TABLESS}`)).not.toContainText('Not connected');
    await expect(machineRow(page, `remote:${UNREACHABLE}`)).toContainText('Not reachable', { timeout: 30_000 });
    await expect(machineRow(page, `remote:${UNREACHABLE}`)).toContainText('Offline');
    // Workspace: this computer's cards, then what it is, once its capacity stream answers.
    const view = page.locator('[data-component="systems-view"]');
    await expect(view).toHaveAttribute('data-machine-id', 'local');
    await expect(view.locator('[data-host-context]')).toContainText('This Computer', { timeout: 30_000 });
    await expect(view.locator('[data-card="cpu"]')).toBeVisible();
    await expect(view.locator('[data-systems-section="Capabilities"]')).toContainText('Memory', { timeout: 30_000 });
    await expect(machineRow(page, 'local')).toContainText(/This Computer · \d+ AI sessions?/u);
    // Right rail: the machine and its AI sessions.
    await expect(page.locator('[data-component="systems-inspector"]')).toContainText('AI Sessions Here');
    await expect(page.getByText('No AI session is running here.')).toBeVisible();

    // The capacity stream replays its cursor: each later read waits on the version it saw.
    await expect
      .poll(() => reads.some((read) => read.kind === 'capacity' && read.machine === 'local' && read.after !== null), {
        timeout: 30_000,
      })
      .toBe(true);
    await expect.poll(paths.localCpu.followers).toBe(1);
    await expect.poll(paths.localCpu.cpuFrames).toBeGreaterThan(0);
    expect(paths.remoteCpu.followers()).toBe(0);
    await capture(page, 'local-1440');

    // The remote reads through its own tab's path, with its own live CPU feed.
    await machineRow(page, `remote:${BINDING}`).click();
    await expect(view).toHaveAttribute('data-machine-id', `remote:${BINDING}`);
    await expect(view.locator('[data-host-context]')).toContainText('Paired Remote', { timeout: 30_000 });
    await expect(view.locator('[data-systems-section="Capabilities"]')).toContainText('Memory', { timeout: 30_000 });
    await expect(page.locator('[data-component="systems-inspector"]')).toHaveAttribute(
      'data-machine-id',
      `remote:${BINDING}`,
    );
    // HS2-S1FEYY: each AI tool's sign-in state as the remote reports it, never an account.
    const tool = (name: string) => view.locator(`[data-systems-ai-tool="${name}"]`);
    await expect(tool('claude')).toHaveAttribute('data-signed-in', 'true');
    await expect(tool('claude')).toContainText('Signed In');
    await expect(tool('codex')).toHaveAttribute('data-signed-in', 'false');
    await expect(tool('codex')).toContainText('Signed Out');
    await expect(tool('codex')).toContainText('not signed in');
    await expect(tool('opencode')).toHaveAttribute('data-installed', 'false');
    await expect(tool('opencode')).toContainText('Not Installed');
    await expect.poll(paths.localCpu.followers).toBe(0);
    await expect.poll(paths.remoteCpu.followers).toBe(1);
    await expect.poll(paths.remoteCpu.cpuFrames).toBeGreaterThan(0);
    await expect
      .poll(() => reads.some((read) => read.kind === 'capacity' && read.machine === 'remote' && read.after !== null), {
        timeout: 30_000,
      })
      .toBe(true);

    // HS2-CMXKK2: a remote without an open tab shows its live readings through its binding: its cards,
    // what it is, its sessions, and its own live CPU feed and capacity long poll with version replay.
    await machineRow(page, `remote:${TABLESS}`).click();
    await expect(view).toHaveAttribute('data-machine-id', `remote:${TABLESS}`);
    await expect(view.locator('[data-host-context]')).toContainText('Paired Remote', { timeout: 30_000 });
    await expect(view.locator('[data-systems-section="Capabilities"]')).toContainText('Memory', { timeout: 30_000 });
    await expect(page.locator('[data-component="systems-inspector"]')).toContainText('No AI session is running here.');
    await expect.poll(paths.remoteCpu.followers).toBe(0);
    expect(paths.localCpu.followers()).toBe(0);
    await expect
      .poll(() => reads.some((read) => read.kind === 'cpu' && read.machine === 'tabless'), { timeout: 30_000 })
      .toBe(true);
    await expect
      .poll(() => reads.some((read) => read.kind === 'capacity' && read.machine === 'tabless' && read.after !== null), {
        timeout: 30_000,
      })
      .toBe(true);
    expect(reads.some((read) => read.kind === 'health' && read.machine === 'tabless')).toBe(true);
    // A remote whose machine path does not answer says so, and why.
    await machineRow(page, `remote:${UNREACHABLE}`).click();
    await expect(view).toContainText('lab.example.test Is Not Reachable');
    await expect(view).toContainText('Remote server is unavailable or its approval changed.');
    await expect(page.locator('[data-component="systems-inspector"]')).toContainText(
      'Sessions show while the machine is connected.',
    );
    // Back to this computer, then away: the Project sidebar takes its own CPU interest.
    await machineRow(page, 'local').click();
    await expect(view).toHaveAttribute('data-machine-id', 'local');
    await expect.poll(paths.localCpu.followers).toBe(1);
    expect(
      reads
        .slice(openingSystems)
        .filter((read) => read.kind === 'cpu' && (read.machine === 'local' || read.machine === 'remote')),
    ).toEqual([]);
    await page.locator('[data-tab-kind="project"][data-location="local"]').first().click();
    await expect(view).toHaveCount(0);
    // Closing the new owner exposes any CPU subscription that Systems left behind.
    await setLeftRail(page, false);
    await expect.poll(paths.localCpu.followers).toBe(0);
    const settled = reads.length;
    // Observe that Systems starts no further machine reads after its view closes.
    await page.waitForTimeout(3_000);
    expect(reads.slice(settled).filter((read) => read.kind !== 'tools')).toEqual([]);
  } finally {
    await server.stop(page);
  }
});

/**
 * HS2-5H8R0N: this machine's own admission file (synthetic limits), as `orchestration admission set`
 * writes it, in the fixture server's isolated home.
 */
async function ownerLimits(home: string, admission: Record<string, number>) {
  await writeFile(resolve(home, 'orchestration-admission.json'), JSON.stringify({ schema_version: 1, admission }));
}

test('HS2-5H8R0N Systems shows admission for each project placed here and this machine’s placement limits, live', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    // The local project orchestrates one project, Widgets, placed on this computer.
    const base = `/checkouts/${server.checkoutId}/orchestration`;
    await server.request(`${base}/project-type`, 'PUT', { project_type: 'orchestration', actor: { role: 'human' } });
    const widgetsRoot = join(dirname(server.root), 'widgets');
    await mkdir(widgetsRoot, { recursive: true });
    const widgets = await server.request<{ id: string }>('/checkouts', 'POST', {
      root: widgetsRoot,
      stores: [server.store],
    });
    await server.request(`${base}/projects`, 'POST', {
      destination: { kind: 'local', checkout_id: widgets.id },
      label: 'Widgets',
      actor: { role: 'human' },
    });
    // HS2-3VGYFG: a policy tool no machine has, so admission is asked on every host. Without one the
    // asked tools are the host's installed ones, and a CI runner with none asks nothing.
    const stored = await server.request<{ revision: string | null }>(`${base}/policy`);
    await server.request(`${base}/policy`, 'PUT', {
      expected_revision: stored.revision,
      policy: { tools: [{ tool: 'synthetic-tool', max_sessions: 2 }] },
      actor: { role: 'human' },
    });
    await ownerLimits(server.home, { max_sessions: 3, min_free_ram_mb: 1024 });
    const paths = await openMachines(page, server);
    const reads = recordReads(page, paths);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await expect(page.locator('[data-tab-kind="project"][data-location="remote"]')).toHaveCount(1, {
      timeout: 30_000,
    });
    await page.locator('[aria-label="Global Dashboards"]').first().getByRole('button', { name: 'Systems' }).click();
    const inspector = page.locator('[data-component="systems-inspector"]');
    await expect(inspector).toHaveAttribute('data-machine-id', 'local');
    // Admission by Project: Widgets with the real admission answer. The synthetic tool is refused as not
    // installed on every host; a tool this host happens to have may answer either way.
    const admission = inspector.getByRole('region', { name: 'Admission by Project' });
    await expect(admission.locator('[data-systems-admission]')).toHaveCount(1, { timeout: 30_000 });
    await expect(admission).toContainText('Widgets');
    await expect(admission).toContainText('Refused · not installed there', { timeout: 30_000 });
    // Placement Limits: the owner's two limits, the rest left to each project.
    const limits = inspector.getByRole('region', { name: 'Placement Limits' });
    const limit = (label: string) => limits.locator(`[data-systems-limit="${label}"]`);
    await expect(limit('Sessions per Machine')).toContainText('3', { timeout: 30_000 });
    await expect(limit('Free Memory Floor')).toContainText('1.0 GB');
    await expect(limit('CPU Ceiling')).toContainText('Set by each project');
    await expect(limit('Free Disk Floor')).toContainText('Set by each project');
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [width, height] of [
        [1440, 900],
        [1100, 800],
        [1440, 900],
      ] as const) {
        await page.setViewportSize({ width, height });
        await expect(admission).toBeInViewport();
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
        await capture(page, `hs2-5h8r0n-rail-${String(width)}-${scheme}`);
      }
    }
    await page.emulateMedia({ colorScheme: 'light' });
    // The owner changes the limits: the capacity long poll answers with a new version, the rail
    // follows without a reload, and admission is asked again for the changed room.
    const asked = reads.filter((read) => read.kind === 'admission').length;
    await ownerLimits(server.home, { max_sessions: 0, max_cpu_percent: 80 });
    await expect(limit('Sessions per Machine')).toContainText('0', { timeout: 30_000 });
    await expect(limit('CPU Ceiling')).toContainText('80%');
    await expect(limit('Free Memory Floor')).toContainText('Set by each project');
    await expect
      .poll(() => reads.filter((read) => read.kind === 'admission').length, { timeout: 30_000 })
      .toBeGreaterThan(asked);
    // The paired remote (the same fixture server, reached through its tab) runs no Widgets site.
    await machineRow(page, `remote:${BINDING}`).click();
    await expect(inspector).toHaveAttribute('data-machine-id', `remote:${BINDING}`);
    await expect(admission).toContainText('No orchestrated project runs on this machine.');
    await expect(limit('Sessions per Machine')).toContainText('0', { timeout: 30_000 });
  } finally {
    await server.stop(page);
  }
});

test('HS2-DR0ZSQ HS2-A6AYZ7 idle Systems keeps one CPU subscription and bounded capacity reads', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const paths = await openMachines(page, server);
    const reads = recordReads(page, paths);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await expect(page.locator('[data-tab-kind="project"][data-location="remote"]')).toHaveCount(1, {
      timeout: 30_000,
    });
    await page.locator('[aria-label="Global Dashboards"]').first().getByRole('button', { name: 'Systems' }).click();
    await expect(page.locator('[data-component="systems-view"] [data-systems-section="Capabilities"]')).toContainText(
      'Memory',
      { timeout: 30_000 },
    );
    await expect.poll(paths.localCpu.followers).toBe(1);
    const cpuFollows = paths.localCpu.cpuFollows();
    // Settle: both capacity streams are holding a versioned read.
    await expect
      .poll(
        () =>
          ['local', 'remote', 'tabless'].every((machine) =>
            reads.some((read) => read.kind === 'capacity' && read.machine === machine && read.after !== null),
          ),
        { timeout: 30_000 },
      )
      .toBe(true);
    // HS2-P2TCQS: opening Systems asks each machine to re-check AI tool sign-in once, with the first
    // read of its stream; the long polls that follow never ask.
    for (const machine of ['local', 'remote', 'tabless']) {
      const capacity = reads.filter((read) => read.kind === 'capacity' && read.machine === machine);
      expect(capacity[0]).toMatchObject({ after: null, recheck: 'now' });
      expect(capacity.filter((read) => read.after !== null && read.recheck !== null)).toEqual([]);
    }
    const start = reads.length;
    const windowMs = 16_000;
    // An idle window: nothing on the page changes, only the streams run.
    await page.waitForTimeout(windowMs);
    const idle = reads.slice(start);
    const count = (kind: string, machine: string) =>
      idle.filter((read) => read.kind === kind && read.machine === machine).length;
    // The capacity long poll holds up to eight seconds unless the machine's room changes; allow for
    // a change or two of a busy test machine, never a request per second.
    for (const machine of ['local', 'remote', 'tabless']) expect(count('capacity', machine)).toBeLessThanOrEqual(6);
    // HS2-CMXKK2: the tabless remote's host health is read only when its capacity version changes, and
    // an unreachable remote's stream backs off (1 s doubling to 30 s) rather than retrying each second.
    expect(count('health', 'tabless')).toBeLessThanOrEqual(count('capacity', 'tabless'));
    expect(count('capacity', 'unreachable')).toBeLessThanOrEqual(5);
    // HS2-P2TCQS: no re-check asked while idle (an unreachable remote's backed-off retries are first
    // reads again; the machine debounces them).
    expect(idle.filter((read) => read.recheck !== null && read.machine !== 'unreachable')).toEqual([]);
    // Every capacity read in the window waits on the version it saw.
    // (An unreachable remote never had a version: its retries back off instead.)
    expect(
      idle.filter((read) => read.kind === 'capacity' && read.after === null && read.machine !== 'unreachable'),
    ).toEqual([]);
    // Only the selected machine follows CPU, without starting any more subscriptions or legacy requests.
    expect(paths.localCpu.followers()).toBe(1);
    expect(paths.localCpu.cpuFollows()).toBe(cpuFollows);
    expect(paths.remoteCpu.cpuFollows()).toBe(0);
    expect(idle.filter((read) => read.kind === 'cpu')).toEqual([]);
    // AI Tool Capacity is read when the screen opens, never again while it stays open.
    expect(idle.filter((read) => read.kind === 'tools')).toEqual([]);
    // HS2-5H8R0N: with no orchestration project open, nothing asks admission.
    expect(idle.filter((read) => read.kind === 'admission')).toEqual([]);
  } finally {
    await server.stop(page);
  }
});

test('HS2-DR0ZSQ Systems keeps both rails and its layout from wide to phone and back, light and dark', async ({
  page,
}) => {
  test.setTimeout(180_000);
  // The real host sampler, so the cards show this machine's readings rather than "Unavailable".
  const server = await realTicketServer({ env: { HOTSHEET_HOST_HEALTH_SAMPLER: 'on' } });
  try {
    await openMachines(page, server);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await expect(page.locator('[data-tab-kind="project"][data-location="remote"]')).toHaveCount(1, {
      timeout: 30_000,
    });
    await page.locator('[aria-label="Global Dashboards"]').first().getByRole('button', { name: 'Systems' }).click();
    const view = page.locator('[data-component="systems-view"]');
    await expect(view.locator('[data-card="disk"]')).not.toHaveAttribute('data-status', 'unavailable', {
      timeout: 30_000,
    });
    await expect(view.locator('[data-systems-section="Capabilities"]')).toContainText('Memory', { timeout: 30_000 });
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [width, height] of [
        [1440, 900],
        [1100, 800],
        [390, 844],
        [1440, 900],
      ] as const) {
        await page.setViewportSize({ width, height });
        await expect(view).toBeVisible();
        // A phone hides both rails (overlays there, opened from the toolbar); wider layouts restore them.
        const rails = page.locator('[data-component="systems-sidebar"], [data-component="systems-inspector"]');
        if (width < 600) for (const rail of await rails.all()) await expect(rail).not.toBeInViewport();
        else for (const rail of await rails.all()) await expect(rail).toBeInViewport();
        // Nothing scrolls the page sideways at any width.
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
        await capture(page, `local-${String(width)}-${scheme}`);
      }
    }
    await page.emulateMedia({ colorScheme: 'light' });
    await page.setViewportSize({ width: 1440, height: 900 });
    await machineRow(page, `remote:${BINDING}`).click();
    await expect(view.locator('[data-host-context]')).toContainText('Paired Remote', { timeout: 30_000 });
    await expect(view.locator('[data-systems-section="Capabilities"]')).toContainText('Memory', { timeout: 30_000 });
    await capture(page, 'remote-1440-light');
    await page.emulateMedia({ colorScheme: 'dark' });
    await capture(page, 'remote-1440-dark');
    // HS2-S1FEYY, HS2-CMXKK2: the remote without a tab, read through its binding, and the unreachable one.
    await machineRow(page, `remote:${TABLESS}`).click();
    await expect(view.locator('[data-systems-section="Capabilities"]')).toContainText('Memory', { timeout: 30_000 });
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await capture(page, `hs2-cmxkk2-tabless-1440-${scheme}`);
    }
    await machineRow(page, `remote:${UNREACHABLE}`).click();
    await expect(view).toContainText('Is Not Reachable');
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await capture(page, `hs2-cmxkk2-unreachable-1440-${scheme}`);
    }
  } finally {
    await server.stop(page);
  }
});

test('HS2-R3J2E7 a phone machine row opens and pops its Systems details', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const { apiPath } = await openMachines(page, server);
    // Test a long display name while keeping host names and disk paths synthetic in the captures.
    const health = hostHealthFixture();
    const localName = 'Synthetic development machine for compact navigation and very long display names';
    await page.route(
      (url) => url.pathname === `${apiPath}/host-health`,
      (route) => route.fulfill({ json: { ...health, host: { ...health.host, name: localName } } }),
    );
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await expect(page.locator('[data-tab-kind="project"][data-location="remote"]')).toHaveCount(1);
    const dashboards = page.locator('[aria-label="Global Dashboards"]').first();
    await dashboards.getByRole('button', { name: 'Systems', exact: true }).click();
    const view = page.locator('[data-component="systems-view"]');
    const rail = page.locator('#app-right-rail');
    const wideInspector = rail.locator('[data-component="systems-inspector"]');
    const wideTitle = rail.locator('[data-toolbar-text-title]');
    const paired = `remote:${BINDING}`;
    await expect(wideInspector).toHaveAttribute('data-machine-id', 'local');
    await machineRow(page, paired).click();
    await expect(wideInspector).toHaveAttribute('data-machine-id', paired);
    await expect(wideTitle).toHaveText('Build Host');
    await machineRow(page, 'local').click();
    await expect(wideInspector).toHaveAttribute('data-machine-id', 'local');
    await expect(wideTitle).toHaveText(localName);
    await capture(page, 'hs2-r3j2e7-wide-before');

    const showSidebar = page.getByRole('button', { name: 'Show Systems Sidebar', exact: true });
    const top = phoneTopView(page);
    const toolbar = phoneStack(page).locator('[data-nav-stack-chrome]:not([data-nav-chrome-copy])');
    const back = phoneBack(page);
    for (const [width, machine, name, kind] of [
      [768, paired, 'Build Host', 'Paired Remote'],
      [390, 'local', localName, 'This Computer'],
    ] as const) {
      await page.setViewportSize({ width, height: 844 });
      await expectPhoneLayoutSettled(page);
      const title = toolbar.locator('[data-toolbar-text-title]').and(toolbar.getByText(name, { exact: true }));
      await assertPhoneInspectorRoundTrips(page, {
        open: async () => {
          await showSidebar.click();
          await machineRow(page, machine).click();
          await expect(view).toHaveAttribute('data-machine-id', machine);
          await expect(top).toHaveAttribute('data-nav-key', 'inspector', { timeout: 8_000 });
          await expect(page.locator('#app-left-rail')).toHaveAttribute('data-collapsed', 'true');
          await expect(page.locator('.app-shell__scrim')).toHaveCount(0);
          await expect(title).toHaveText(name);
          await expect(toolbar.getByText(kind, { exact: true })).toBeVisible();
          await expect(back).toHaveAccessibleName('Back to Systems');
          await expect
            .poll(
              async () => {
                const [backBounds, titleBounds] = await Promise.all([back.boundingBox(), title.boundingBox()]);
                if (!backBounds || !titleBounds) return Infinity;
                return Math.max(
                  backBounds.x + backBounds.width - titleBounds.x,
                  titleBounds.x + titleBounds.width - width,
                );
              },
              { timeout: 8_000 },
            )
            .toBeLessThanOrEqual(1);
        },
        content: top
          .locator(`[data-component="systems-inspector"][data-machine-id="${machine}"]`)
          .getByRole('region', { name: 'Admission by Project' }),
        parent: showSidebar,
        capture: `systems-machine-${width}`,
      });
      await expect(view).toHaveAttribute('data-machine-id', machine);
    }

    await page.setViewportSize({ width: 1440, height: 900 });
    await expect(wideInspector).toHaveAttribute('data-machine-id', 'local');
    await expect(machineRow(page, 'local')).toHaveAttribute('aria-current', 'page');
    await expect(page.locator('#app-left-rail')).toHaveAttribute('data-collapsed', 'false');
    await expect(wideTitle).toHaveText(localName);
    await capture(page, 'hs2-r3j2e7-wide-return');
  } finally {
    await server.stop(page);
  }
});

test('HS2-2TEAFA a long top process name ellipsizes inside the CPU card at every width, light and dark', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const { apiPath } = await openMachines(page, server);
    // This computer reports a long, unbroken synthetic process name as its top CPU user.
    await page.route(
      (url) => url.pathname === `${apiPath}/host-health`,
      (route) => route.fulfill({ json: hostHealthFixture('long-process') }),
    );
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await page.locator('[aria-label="Global Dashboards"]').first().getByRole('button', { name: 'Systems' }).click();
    const view = page.locator('[data-component="systems-view"]');
    const card = view.locator('[data-card="cpu"]');
    const line = card.locator('[data-process-line]');
    const full = `top: ${LONG_PROCESS_NAME} (97%)`;
    await expect(line).toHaveAttribute('title', full, { timeout: 30_000 });
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [width, height] of [
        [1440, 900],
        [1100, 800],
        [390, 844],
        [1440, 900],
      ] as const) {
        await page.setViewportSize({ width, height });
        await line.scrollIntoViewIfNeeded();
        await expect(line).toBeVisible();
        // The line stays on one row inside its card, the name ellipsized and the CPU share kept.
        const geometry = await line.evaluate((element) => {
          const own = element.getBoundingClientRect();
          const box = element.closest('[data-card]')?.getBoundingClientRect();
          return {
            right: own.right,
            cardRight: box?.right ?? 0,
            height: own.height,
            lineHeight: Number.parseFloat(getComputedStyle(element).lineHeight) || own.height,
          };
        });
        expect(geometry.right).toBeLessThanOrEqual(geometry.cardRight + 0.5);
        expect(geometry.height).toBeLessThan(geometry.lineHeight * 1.5);
        await expect(line).toContainText('(97%)');
        // Some part of the line is cut: the name, never the CPU share.
        expect(
          await line.evaluate((element) =>
            [element, ...element.querySelectorAll('*')].some((part) => part.scrollWidth > part.clientWidth + 1),
          ),
        ).toBe(true);
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
        await capture(page, `hs2-2teafa-${String(width)}-${scheme}`);
        await card.screenshot({ path: `target/visual-captures/hs2-2teafa-cpu-${String(width)}-${scheme}.png` });
      }
    }
  } finally {
    await server.stop(page);
  }
});
