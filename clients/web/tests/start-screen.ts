import { expect, type Locator, type Page, type Request } from '@playwright/test';

import { SOCKET_RESOURCE_ERRORS, windowsTcpDiagnostics } from './tcp-port-diagnostics';

/**
 * HS2-C10P75: a fresh page that never reaches the start screen. macOS Platforms runs left pages on the
 * static launch screen (the entry never ran) or with an empty `#app`, and the failed attempt recorded
 * only the page snapshot. Shared open helpers wait for the start screen here instead: past this bound
 * (a fresh boot takes well under a second) the wait fails with what the boot did, so the attempt's
 * `error-context.md`, which Platforms and the WebKit job keep (HS2-975G1J, HS2-FPRQFQ), names the
 * exception or the stalled module request.
 */
export const START_SCREEN_WAIT_MS = 30_000;

/** How long each diagnostic read may take; a page whose main thread is stuck answers none of them. */
const READ_MS = 2_000;
const MAX_LINES = 15;

/** The start screen's Open Project button, as the shared open helpers click it. */
export const startScreenOpenProject = (page: Page) => page.getByRole('button', { name: 'Open Project' });

/** Wait for the start screen; on timeout, fail with the boot's diagnostics. */
export async function waitForStartScreen(page: Page, timeout = START_SCREEN_WAIT_MS): Promise<void> {
  await waitForBoot(page, startScreenOpenProject(page), "The start screen's Open Project button", timeout);
}

/**
 * Wait for the project shell of a page that opens straight into remembered projects; on timeout, fail
 * with the boot's diagnostics. HS2-TV2DBE: a windows-arm64 attempt that waited here bare showed only
 * "Could not load /src/main.tsx", without the failed module or its socket error (HS2-BHXWGP).
 */
export async function waitForAppShell(page: Page, timeout = START_SCREEN_WAIT_MS): Promise<void> {
  await waitForBoot(page, page.locator('[data-component="app-shell"]'), 'The app shell', timeout);
}

/**
 * Wait for a `/ux-demo` component; on timeout, fail with the boot's diagnostics. The development
 * demo document has no launch screen, so a failed module in its entry graph leaves a blank page
 * whose snapshot names nothing (HS2-6SYPB7, the HS2-BHXWGP class). The bound stays the default
 * expect timeout these waits used before.
 */
export async function waitForUxDemoComponent(
  page: Page,
  component: Locator,
  name: string,
  timeout = 60_000,
): Promise<void> {
  await waitForBoot(page, component, name, timeout);
}

async function waitForBoot(page: Page, booted: Locator, name: string, timeout: number): Promise<void> {
  try {
    await expect(booted).toBeVisible({ timeout });
  } catch (error) {
    throw new Error(`${name} did not appear within ${timeout} ms (HS2-C10P75).\n${await bootDiagnostics(page)}`, {
      cause: error,
    });
  }
}

async function bounded<T>(read: Promise<T>, fallback: T): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<T>((resolve) => {
    timer = setTimeout(() => {
      resolve(fallback);
    }, READ_MS);
  });
  try {
    return await Promise.race([read.catch(() => fallback), late]);
  } finally {
    clearTimeout(timer);
  }
}

const tail = <T>(items: readonly T[]) => items.slice(-MAX_LINES);

function requestLine(request: Request): string {
  const url = new URL(request.url());
  return `${request.method()} ${url.origin === 'null' ? request.url() : `${url.pathname}${url.search}`}`;
}

/** A console location's resource as its path, or the raw value when it is not a URL. */
function resourcePath(url: string | undefined): string | undefined {
  if (!url) return undefined;
  try {
    const parsed = new URL(url);
    return parsed.origin === 'null' ? url : `${parsed.pathname}${parsed.search}`;
  } catch {
    return url;
  }
}

// HS2-V01C3H: record only UTC receipt time and separate event counts before navigation begins.
// Tests install this on their isolated page, never on the user's browser or at import time.
type NetworkBootWitness = {
  firstObservedUtc?: string;
  firstSource?: 'console' | 'requestfailed';
  console: number;
  requestfailed: number;
};
const networkWitnesses = new WeakMap<Page, NetworkBootWitness>();

export function watchBootNetworkChanges(page: Page): void {
  if (networkWitnesses.has(page)) return;
  const reset = () => {
    networkWitnesses.set(page, { console: 0, requestfailed: 0 });
  };
  reset();
  const observe = (source: 'console' | 'requestfailed', text: string) => {
    if (!text.includes('ERR_NETWORK_CHANGED')) return;
    const witness = networkWitnesses.get(page)!;
    witness[source]++;
    if (!witness.firstObservedUtc) {
      witness.firstObservedUtc = new Date().toISOString();
      witness.firstSource = source;
    }
  };
  page.on('framenavigated', (frame) => {
    if (frame === page.mainFrame()) reset();
  });
  page.on('console', (message) => {
    observe('console', message.text());
  });
  page.on('requestfailed', (request) => {
    observe('requestfailed', request.failure()?.errorText ?? '');
  });
}

/**
 * What the page's boot did: its launch state, page errors, console errors and unfinished requests.
 * A Windows boot that failed for want of a socket adds the host's TCP table (HS2-BHXWGP).
 */
export async function bootDiagnostics(
  page: Page,
  {
    platform = process.platform,
    tcp = windowsTcpDiagnostics,
  }: { platform?: string; tcp?: () => Promise<string[]> } = {},
): Promise<string> {
  const lines: string[] = ['Boot diagnostics (HS2-C10P75):'];
  const state = await bounded(
    page.evaluate(() => {
      const app = document.querySelector('#app');
      const launch = document.querySelector<HTMLElement>('[data-launch-screen]');
      return {
        readyState: document.readyState,
        launchPhase: launch?.dataset.launchPhase ?? null,
        launchDetail: document.querySelector('[data-launch-detail]')?.textContent ?? null,
        bootFailure: document.querySelector('[data-boot-failure-details]')?.textContent.trim() ?? null,
        appChildren: app ? [...app.children].map((child) => child.tagName.toLowerCase()).join(', ') : null,
        appText: app?.textContent.replace(/\s+/g, ' ').trim().slice(0, 200) ?? null,
      };
    }),
    undefined,
  );
  if (state) {
    lines.push(
      `- document: ${state.readyState}; launch phase: ${state.launchPhase ?? 'none (replaced)'}`,
      `- #app children: ${state.appChildren === null ? 'no #app' : state.appChildren || 'none'}; text: ${JSON.stringify(state.appText)}`,
    );
    if (state.launchDetail) lines.push(`- launch failure: ${state.launchDetail}`);
    if (state.bootFailure) lines.push(`- boot failure screen: ${state.bootFailure}`);
  } else lines.push('- page did not answer within 2 s (main thread blocked or page closed)');

  const errors = await bounded(page.pageErrors(), []);
  lines.push(`- page errors: ${errors.length}`);
  for (const error of tail(errors))
    lines.push(
      `  - ${error.name}: ${error.message}${error.stack ? ` @ ${error.stack.split('\n')[1]?.trim() ?? ''}` : ''}`,
    );

  const console = (await bounded(page.consoleMessages(), [])).filter((message) =>
    ['error', 'warning'].includes(message.type()),
  );
  lines.push(`- console errors and warnings: ${console.length}`);
  // HS2-R6WQ64: a "Failed to load resource" error names its resource only in its location, and
  // `page.requests()` does not mark those loads failed, so print the resource path.
  for (const message of tail(console)) {
    const text = message.text();
    const resource = /^Failed to load resource/u.test(text) ? resourcePath(message.location().url) : undefined;
    lines.push(`  - ${message.type()}: ${text.slice(0, 300)}${resource ? ` @ ${resource}` : ''}`);
  }
  // HS2-R6WQ64, HS2-3VMMAD: Chromium aborts every in-flight load with this code when the host's network
  // interfaces or addresses change. The boot then fails before the app runs; neither Vite nor the app
  // caused it.
  const networkChanged = console.filter((message) => message.text().includes('net::ERR_NETWORK_CHANGED')).length;
  if (networkChanged > 0)
    lines.push(
      `- host network change: ${networkChanged} load(s) aborted with net::ERR_NETWORK_CHANGED (a host interface or address changed during boot)`,
    );

  const witness = networkWitnesses.get(page);
  if (witness?.firstObservedUtc)
    lines.push(
      `- HS2-V01C3H first browser network-change receipt UTC ${witness.firstObservedUtc}; source ${witness.firstSource}; console ${witness.console}, requestfailed ${witness.requestfailed}`,
    );
  const requests = await bounded(page.requests(), []);
  const pending = requests.filter((request) => !request.failure() && request.timing().responseEnd === -1);
  const failed = requests.filter((request) => request.failure());
  // HS2-V01C3H: correlate the tracked requests with the native runner's sanitized UTC witness.
  // A request start is a lower bound for its abort, not the time of the network notification.
  const networkFailures = failed.filter((request) => request.failure()?.errorText.includes('ERR_NETWORK_CHANGED'));
  if (networkChanged > 0 || networkFailures.length > 0) {
    const observedAt = Date.now();
    const starts = networkFailures
      .map((request) => request.timing().startTime)
      .filter((time) => Number.isFinite(time) && time > 0 && time <= observedAt);
    const earliest = starts.length ? new Date(Math.min(...starts)).toISOString() : 'unavailable';
    lines.push(
      `- HS2-V01C3H network timing: ${networkFailures.length} tracked abort(s); earliest request start UTC ${earliest}; diagnostic observed UTC ${new Date(observedAt).toISOString()}`,
    );
  }
  const errored = requests.filter((request) => (request.existingResponse()?.status() ?? 0) >= 400);
  lines.push(`- unfinished requests: ${pending.length} of the last ${requests.length}`);
  for (const request of tail(pending)) lines.push(`  - ${requestLine(request)}`);
  lines.push(`- failed requests: ${failed.length}`);
  for (const request of tail(failed)) lines.push(`  - ${requestLine(request)}: ${request.failure()?.errorText}`);
  lines.push(`- error responses: ${errored.length}`);
  for (const request of tail(errored))
    lines.push(`  - ${requestLine(request)}: ${request.existingResponse()?.status()}`);
  const socketStarved = [
    ...console.map((message) => message.text()),
    ...failed.map((request) => request.failure()?.errorText ?? ''),
  ].some((text) => SOCKET_RESOURCE_ERRORS.some((code) => text.includes(code)));
  if (socketStarved && platform === 'win32') lines.push(...(await tcp()));
  return lines.join('\n');
}

/** Capture demo timeouts before Playwright tears down the page (HS2-Z5HJCP). */
export async function demoNavigationDiagnostics(page: Page, baseURL: string | undefined): Promise<string> {
  const origin = baseURL ? new URL(baseURL).origin : undefined;
  const [state, requests] = await Promise.all([
    bounded(
      page.evaluate((fixtureOrigin) => {
        const navigation = performance.getEntriesByType('navigation')[0] as PerformanceNavigationTiming | undefined;
        return {
          path: location.origin === fixtureOrigin ? location.pathname : null,
          readyState: document.readyState,
          demoChildren: document.querySelector('#ux-demo')?.childElementCount,
          responseStart: navigation?.responseStart,
          domContentLoaded: navigation?.domContentLoadedEventEnd,
          load: navigation?.loadEventEnd,
        };
      }, origin),
      undefined,
    ),
    bounded(page.requests(), undefined),
  ]);
  const lines = ['UX demo navigation diagnostics (HS2-Z5HJCP):'];
  if (state) {
    const time = (value: number | undefined) => (value ? `${value.toFixed(1)} ms` : 'not recorded');
    lines.push(
      `- fixture document: ${state.path ?? 'not committed'}; state: ${state.readyState}; #ux-demo children: ${state.demoChildren ?? 'no #ux-demo'}`,
      `- navigation: response start ${time(state.responseStart)}, DOMContentLoaded ${time(state.domContentLoaded)}, load ${time(state.load)}`,
    );
  } else lines.push('- page did not answer within 2 s');
  if (requests) {
    const unfinished = requests.flatMap((request) => {
      const url = new URL(request.url());
      if (url.origin !== origin || request.failure() || request.timing().responseEnd !== -1) return [];
      const path = url.pathname.startsWith('/@fs/') ? '/@fs/[local path]' : url.pathname;
      return [`${request.method()} ${path}`];
    });
    lines.push(`- unfinished fixture requests: ${unfinished.length}`);
    for (const request of tail(unfinished)) lines.push(`  - ${request}`);
  } else lines.push('- requests did not answer within 2 s');
  return lines.join('\n');
}
