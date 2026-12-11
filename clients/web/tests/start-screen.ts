import { expect, type Page, type Request } from '@playwright/test';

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
  try {
    await expect(startScreenOpenProject(page)).toBeVisible({ timeout });
  } catch (error) {
    throw new Error(
      `The start screen's Open Project button did not appear within ${timeout} ms (HS2-C10P75).\n${await bootDiagnostics(page)}`,
      { cause: error },
    );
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

/** What the page's boot did: its launch state, page errors, console errors and unfinished requests. */
export async function bootDiagnostics(page: Page): Promise<string> {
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
  for (const message of tail(console)) lines.push(`  - ${message.type()}: ${message.text().slice(0, 300)}`);

  const requests = await bounded(page.requests(), []);
  const pending = requests.filter((request) => !request.failure() && request.timing().responseEnd === -1);
  const failed = requests.filter((request) => request.failure());
  const errored = requests.filter((request) => (request.existingResponse()?.status() ?? 0) >= 400);
  lines.push(`- unfinished requests: ${pending.length} of the last ${requests.length}`);
  for (const request of tail(pending)) lines.push(`  - ${requestLine(request)}`);
  lines.push(`- failed requests: ${failed.length}`);
  for (const request of tail(failed)) lines.push(`  - ${requestLine(request)}: ${request.failure()?.errorText}`);
  lines.push(`- error responses: ${errored.length}`);
  for (const request of tail(errored))
    lines.push(`  - ${requestLine(request)}: ${request.existingResponse()?.status()}`);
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
