import { mkdir, mkdtemp, readdir, readFile, rm, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { getRequestListener } from '@hono/node-server';
import { type BrowserContext, expect, type Page } from '@playwright/test';
import { Hono } from 'hono';

import type { FullTicket } from '../src/api';
import {
  createDesktopDraftOwnership,
  type DesktopDraftOwnership,
  desktopRecordName,
} from '../src/desktop-draft-ownership';
import { DESKTOP_DRAFT_FILES_DIRECTORY, desktopStorageBridge } from '../src/desktop-storage-bridge';
import { projectScopedServerPath } from '../src/project-bridge';
import { defined } from '../src/test-defined';
import { projectTab } from './open-mocked-project';
import { expectProjectSidebarLayout } from './project-sidebar-layout';
import { realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';
import { startScreenOpenProject, waitForStartScreen } from './start-screen';

// HS2-791W19: the packaged desktop app serves each launch from a new ephemeral loopback origin.
// Staged composer attachments must come back from the desktop bridge's native app-data records,
// not from origin-scoped IndexedDB, survive a failed save or read without being dropped, and leave
// nothing behind once removed or submitted. Synthetic file contents only; no customer content.

type Fault = (request: { method: string; key: string }) => boolean | 404;

export async function findFile(directory: string, name: string): Promise<string | undefined> {
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) {
      const found = await findFile(path, name);
      if (found) return found;
    } else if (entry.name === name) return path;
  }
  return undefined;
}

/** Every project of the one real server shares its terminal control (HS2-3Z0TNH). */
const TERMINAL_CONTROL = 'desktop-terminal-control';

/** A real ticket server, real bridge handlers per launch, and one shared native app-data directory. */
export async function desktopApp(
  context: BrowserContext,
  baseURL: string,
  serverOptions: Parameters<typeof realTicketServer>[0] = {},
  /** HS2-RR4PMF: a shorter wait between collection proofs, so a later launch can sweep. */
  bridgeOptions: { sweepDelayMs?: number } = {},
) {
  const server = await realTicketServer(serverOptions),
    appData = await mkdtemp(join(tmpdir(), 'hs2-desktop-drafts-e2e-')),
    preferences = join(appData, 'browser-preferences-v1'),
    drafts = join(preferences, DESKTOP_DRAFT_FILES_DIRECTORY),
    apiPath = `/__hotsheet/project-api/${server.checkoutId}`;
  const openedProjects = [
    {
      id: server.checkoutId,
      root: server.root,
      name: 'drafts',
      stores: [server.store],
      apiPath,
      // HS2-SEZK6F: the bridge names the server's terminal control, whose channel carries terminal changes.
      terminalControlServerId: TERMINAL_CONTROL,
    },
  ];
  // HS2-ZHRHKR: every launch's ownership index connection, closed before the app data is removed.
  // Windows refuses to unlink the SQLite file while a connection holds it open (EBUSY).
  const ownerships: DesktopDraftOwnership[] = [];
  const launchBridge = () => {
    const ownership = createDesktopDraftOwnership(preferences, bridgeOptions);
    ownerships.push(ownership);
    return desktopStorageBridge(preferences, ownership);
  };
  let bridge = launchBridge(),
    fault: Fault = () => false,
    bridgeGate: (method: string, key: string) => Promise<void> = () => Promise.resolve(),
    apiGate: (method: string, path: string) => Promise<void> = () => Promise.resolve(),
    apiFault: (method: string, path: string) => boolean = () => false,
    // HS2-E8RK5S: a preference write held before the bridge applies it (the body is the request's JSON).
    storageWriteGate: (body: string) => Promise<void> = () => Promise.resolve(),
    stopping = false;
  function pause(
    set: (gate: (method: string, key: string) => Promise<void>) => void,
    matches: (method: string, key: string) => boolean,
  ) {
    let start!: () => void, release!: () => void;
    const started = new Promise<void>((resolve) => {
        start = resolve;
      }),
      resumed = new Promise<void>((resolve) => {
        release = resolve;
      });
    set(async (method, key) => {
      if (matches(method, key)) {
        start();
        await resumed;
      }
    });
    return {
      started,
      release: () => {
        set(() => Promise.resolve());
        release();
      },
    };
  }
  await context.addInitScript(() => {
    (window as unknown as Record<string, unknown>).__HOTSHEET_DESKTOP_STORAGE__ = true;
  });
  await context.routeWebSocket(/.*/, (route) => {
    void route.close();
  });
  // A real HTTP bridge is essential for pagehide: Playwright route callbacks can be torn
  // down before an unloading document's keepalive is delivered (HS2-791W19).
  const host = new Hono();
  host.all('*', async (context) => {
    const request = context.req.raw,
      url = new URL(request.url);
    if (/^\/__hotsheet\/desktop-(storage|draft-files(\/collect)?)$/u.test(url.pathname)) {
      const key = url.searchParams.get('key') ?? '',
        failure = key ? fault({ method: request.method, key }) : false;
      if (failure) {
        await bridgeGate(request.method, key);
        return new Response(JSON.stringify({ error: 'Could not access desktop preferences.' }), {
          status: failure === 404 ? 404 : 500,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (request.method === 'PUT' && url.pathname === '/__hotsheet/desktop-storage')
        await storageWriteGate(await request.clone().text());
      const response = await bridge.fetch(request);
      await bridgeGate(request.method, key);
      return response;
    }
    // HS2-ZMVQR4: WebKit's routed request omits File post data, so route.fetch would
    // manufacture an empty upload. Keep the browser-to-server body on real HTTP, just
    // like the recovery bridge, while retaining this fixture's owned faults and gates.
    if (url.pathname.startsWith('/__hotsheet/project-api/')) {
      const path = url.pathname.replace(/^\/__hotsheet\/project-api\/[^/]+/u, ''),
        projectId = defined(url.pathname.split('/')[3]),
        // The bridge scopes permission automation and each channel's long poll to the project's
        // checkout; the page's sockets stay closed, so its channels poll (HS2-SEZK6F).
        serverPath =
          path.startsWith('/permission-automation') || path.startsWith('/rt/')
            ? projectScopedServerPath(projectId, `${path}${url.search}`)
            : `${path}${url.search}`;
      if (apiFault(request.method, path)) {
        await apiGate(request.method, path);
        return context.json({ error: 'Synthetic operation rejected.' }, 500);
      }
      // HS2-T9TGKQ: these storage/attachment fixtures have no installed AI tools. Discovering
      // the developer's real tools can hold all six browser connections across A→B→A and
      // postpone the real ticket/session refresh. Keep fault injection and held responses
      // available, and use the server's actual empty-inventory response contracts.
      if (request.method === 'GET' && (path === '/ai-tools' || path === '/ai-settings')) {
        await apiGate(request.method, path);
        return path === '/ai-tools'
          ? context.json([])
          : context.json({ error: 'no drivable AI tools are installed' }, 404);
      }
      try {
        const headers = new Headers(request.headers);
        headers.set('X-Hotsheet-Secret', server.secret);
        headers.delete('host');
        headers.delete('content-length');
        const response = await fetch(`${server.url}${serverPath}`, {
          method: request.method,
          headers,
          ...(request.method === 'GET' || request.method === 'HEAD' ? {} : { body: await request.arrayBuffer() }),
        });
        await apiGate(request.method, path);
        const responseHeaders = new Headers(response.headers);
        responseHeaders.delete('content-encoding');
        responseHeaders.delete('content-length');
        const body = await response.arrayBuffer();
        return new Response(request.method === 'HEAD' || [204, 205, 304].includes(response.status) ? null : body, {
          status: response.status,
          headers: responseHeaders,
        });
      } catch (error) {
        // Only owned teardown may abandon an upstream request. Keep genuine proxy failures visible.
        if (!stopping) throw error;
        return context.body(null, 503);
      }
    }
    const upstream = await fetch(new URL(url.pathname + url.search, baseURL), {
      method: request.method,
      ...(request.method === 'GET' || request.method === 'HEAD' ? {} : { body: await request.arrayBuffer() }),
    });
    const headers = new Headers(upstream.headers);
    // fetch decoded the upstream response; the proxy returns those decoded bytes.
    headers.delete('content-encoding');
    headers.delete('content-length');
    return new Response(await upstream.arrayBuffer(), { status: upstream.status, headers });
  });
  const handle = getRequestListener(host.fetch);
  // HS2-J0Q11X: each launch needs a fresh browser origin. Two IPv4 listeners give two origins by port.
  // A `localhost` origin resolved to ::1 first, where another process's dual-stack listener on the
  // same port number could take the connection (ERR_CONNECTION_RESET under full-suite load).
  const listeners = [0, 1].map(() =>
    createServer((request, response) => {
      void handle(request, response);
    }),
  );
  const origins = await Promise.all(
    listeners.map(async (listener) => {
      await new Promise<void>((resolve, reject) => {
        listener.once('error', reject);
        listener.listen(0, '127.0.0.1', resolve);
      });
      const address = listener.address();
      if (!address || typeof address === 'string') throw new Error('Synthetic bridge did not bind a TCP port.');
      return `http://127.0.0.1:${String(address.port)}`;
    }),
  );
  const appOrigin = origins[0];
  await context.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) => {
    const root = route.request().postDataJSON().root as string;
    return route.fulfill({
      status: 201,
      json: openedProjects.find((project) => project.root === root) ?? openedProjects[0],
    });
  });
  let launches = 0;
  /** What the native app-data bridge holds now. A relaunch restores only this; a reload's snapshot overrides the page's copy. */
  async function storedPreference(matches: (key: string) => boolean) {
    const entries = (await (await bridge.request(new URL('/__hotsheet/desktop-storage', baseURL).href)).json()) as {
      key: string;
      value: string | null;
    }[];
    return entries.find((entry) => matches(entry.key));
  }
  const rememberedProjects = async () =>
    JSON.parse((await storedPreference((key) => key === 'hotsheet.open-projects'))?.value ?? '[]') as string[];
  return {
    origin: appOrigin,
    server,
    failApiWhen(matches: (method: string, path: string) => boolean) {
      apiFault = matches;
    },
    async completedTicket(title = 'Synthetic completed ticket') {
      const ticket = await server.request<FullTicket>(`/checkouts/${server.checkoutId}/tickets`, 'POST', {
        title,
        category: 'task',
      });
      await server.request(
        `/checkouts/${server.checkoutId}/tickets/${encodeURIComponent(ticket.connection_id + ':' + ticket.id)}`,
        'PATCH',
        { status: 'completed', expected_token: ticket.concurrency_token },
      );
      return ticket;
    },
    pauseBridge: (matches: (method: string, key: string) => boolean) =>
      pause((gate) => {
        bridgeGate = gate;
      }, matches),
    /** HS2-E8RK5S: hold matching preference writes before the bridge applies them, until released. */
    holdStorageWrites(matches: (body: string) => boolean) {
      let release!: () => void;
      const released = new Promise<void>((resolve) => {
          release = resolve;
        }),
        held: string[] = [];
      storageWriteGate = async (body) => {
        if (!matches(body)) return;
        held.push(body);
        await released;
      };
      return {
        held,
        release: () => {
          storageWriteGate = () => Promise.resolve();
          release();
        },
      };
    },
    pauseApi: (matches: (method: string, path: string) => boolean) =>
      pause((gate) => {
        apiGate = gate;
      }, matches),
    async addProject(page: Page) {
      const root = join(appData, 'other-project');
      await mkdir(root, { recursive: true });
      const checkout = await server.request<{ id: string }>('/checkouts', 'POST', { root, stores: [server.store] });
      openedProjects.push({
        id: checkout.id,
        root,
        name: 'other-project',
        stores: [server.store],
        apiPath: `/__hotsheet/project-api/${checkout.id}`,
        terminalControlServerId: TERMINAL_CONTROL,
      });
      await page.route('**/__hotsheet/folders/choose', (route) => route.fulfill({ json: { path: root } }));
      await page.getByRole('button', { name: 'Add Project', exact: true }).dispatchEvent('click');
      await page.getByRole('button', { name: 'Local Project' }).click();
      // Opening a project is a chain of bridge and API reads; two gates sharing the machine took it
      // past the default 10 s expect window (HS2-F277XB). The bound only stops an open that never ends.
      // HS2-F277XB: a project tab's name carries its work counts ("other-project 1 Up Next ticket"),
      // and the tab is not selected until the open finishes. This store is shared with the first
      // project, so a ticket a test returned to Up Next names the counts before the open ends and an
      // exact-name match never sees the tab selected. Match the project name (HS2-YGSYJT).
      await expect(projectTab(page, 'other-project')).toHaveAttribute('aria-selected', 'true', {
        timeout: 30_000,
      });
      return checkout.id;
    },
    /** Write a framed record no bridge owns, as an app that quit before its session save leaves. */
    async plantRecord(key: string, name: string, bytes: number[]) {
      const header = Buffer.from(JSON.stringify({ key, name, type: 'application/octet-stream', lastModified: 0 })),
        length = Buffer.alloc(4);
      length.writeUInt32BE(header.length);
      await mkdir(drafts, { recursive: true, mode: 0o700 });
      await writeFile(
        join(drafts, `${desktopRecordName(key)}.draft`),
        Buffer.concat([length, header, Buffer.from(bytes)]),
      );
    },
    records: async () => (await readdir(drafts).catch(() => [])).filter((name) => name.endsWith('.draft')),
    failWhen(next: Fault) {
      fault = next;
    },
    /** Quit and relaunch: a new loopback origin (fresh localStorage and IndexedDB) and a new bridge. */
    async launch(page?: Page) {
      await page?.close();
      bridge = launchBridge();
      // Alternate listener ports so every launch is a different browser origin.
      const origin = origins[launches++ % 2];
      const next = await context.newPage();
      await next.setViewportSize({ width: 1280, height: 900 });
      await next.goto(`${origin}/`);
      return next;
    },
    storedSession: async (projectId = server.checkoutId) =>
      (
        await storedPreference(
          (key) => key.startsWith('hotsheet.workspace.project-session.v1.') && key.includes(projectId),
        )
      )?.value ?? '',
    /**
     * HS2-ED4A0G: a reload restores only the projects whose open finished and was remembered. Clicking
     * Open Project returns before the open does, and a slow runner (macOS CI) reloaded first, so the
     * reloaded app showed the welcome page instead of the project. Wait for the remembered root.
     */
    async projectRemembered(root = server.root) {
      await expect.poll(async () => (await rememberedProjects()).includes(root)).toBe(true);
    },
    rememberedProjects,
    async stop() {
      stopping = true;
      await Promise.all(
        listeners.map(async (listener) => {
          listener.closeAllConnections();
          await new Promise<void>((resolve, reject) => {
            listener.close((reason) => {
              if (reason) reject(reason);
              else resolve();
            });
          });
        }),
      );
      await server.stop();
      await Promise.all(ownerships.splice(0).map((ownership) => ownership.close()));
      await rm(appData, { recursive: true, force: true });
    },
  };
}

export const dialog = (page: Page) => page.getByRole('dialog', { name: 'Create ticket' });
export const responded = (page: Page, method: string, count = 1) => {
  let seen = 0;
  return page.waitForResponse(
    (response) =>
      response.url().includes('/__hotsheet/desktop-draft-files') &&
      response.request().method() === method &&
      ++seen === count,
  );
};
export const sessionSaved = (page: Page, text: string) =>
  page.waitForResponse(
    (response) =>
      response.url().endsWith('/__hotsheet/desktop-storage') &&
      response.request().method() === 'PUT' &&
      response.status() === 204 &&
      (response.request().postData() ?? '').includes(text),
  );
export async function openNewTicket(page: Page, first = false) {
  if (first) {
    // A start screen that never appears fails with the boot's diagnostics (HS2-C10P75).
    await waitForStartScreen(page);
    await startScreenOpenProject(page).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();
  }
  await page.getByRole('button', { name: 'New ticket…' }).click();
  await expect(dialog(page)).toBeVisible();
}
export const stage = (page: Page, files: { name: string; bytes: number[] }[]) =>
  dialog(page)
    .getByLabel('Browse attachments for new ticket', { exact: true })
    .setInputFiles(
      files.map((file) => ({ name: file.name, mimeType: 'application/octet-stream', buffer: Buffer.from(file.bytes) })),
    );
export async function createAndExpectStored(
  page: Page,
  app: Awaited<ReturnType<typeof desktopApp>>,
  files: Record<string, number[]>,
) {
  await dialog(page).getByRole('button', { name: 'Create ticket', exact: true }).click();
  await expect(dialog(page)).toBeHidden();
  for (const [name, bytes] of Object.entries(files)) {
    await expect.poll(() => findFile(app.server.store, name), { timeout: 20_000 }).toBeDefined();
    expect([...(await readFile((await findFile(app.server.store, name))!))]).toEqual(bytes);
  }
  await expect.poll(() => app.records()).toEqual([]);
}
/** Real-app review of a restored draft at wide, medium, and narrow widths, then back to wide. */
export async function captureWidths(page: Page, state: string, surface = dialog(page)) {
  for (const [label, width] of [
    ['wide', 1280],
    ['medium', 900],
    ['narrow', 390],
    ['wide-again', 1280],
  ] as const) {
    await page.setViewportSize({ width, height: 900 });
    await expectProjectSidebarLayout(page, width >= 1024);
    // Review the settled layout, not a rail still sliding after the resize nor a dialog panel still
    // fading in from its shadow root, which let the inspector paint through it (HS2-D7QM9D).
    await waitForSettledMotion(page);
    const box = await surface.boundingBox();
    expect(box?.width).toBeGreaterThan(0);
    expect((box?.x ?? -1) + (box?.width ?? 0)).toBeLessThanOrEqual(width + 1);
    await page.screenshot({ path: `target/visual-captures/hs2-791w19-${state}-${label}-${String(width)}.png` });
    const native = surface.locator('dialog');
    // A native dialog supplied directly (Not working) is already the component bounds.
    await ((await native.count()) ? native : surface).screenshot({
      path: `target/visual-captures/hs2-791w19-${state}-${label}-${String(width)}-component.png`,
    });
  }
}

export async function openNotWorking(page: Page, ticket: FullTicket) {
  await page.locator(`[data-ticket-slug="${ticket.slug}"]`).first().click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Not Working…', exact: true }).click();
  const surface = page.getByRole('dialog', { name: `Not Working — ${ticket.slug}` });
  await expect(surface.getByRole('textbox')).toBeVisible();
  return surface;
}
