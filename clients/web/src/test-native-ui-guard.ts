import { nonBlank } from './machine-home';

/**
 * HS2-Z5S49Z: some bridge routes open native UI on the machine running Vite: a folder or file
 * chooser, a file manager reveal, a default-application open or a configured diff tool. A Playwright
 * spec that left one of them unmocked would open a real dialog on the developer's machine, or hang
 * on CI waiting for one.
 *
 * While Vite serves a Playwright run (`HOTSHEET_WEB_TEST_SERVER_ID`, set only by
 * `playwright.config.ts`), the bridge refuses these routes and names the route to mock. A spec that
 * mocks the route with `page.route` is unaffected: its request never reaches the bridge.
 *
 * Every bridge route is classified in `test-native-ui-guard.test.ts`, and every server handler that
 * launches a host program (the HS2-S8R3PD launcher inventory) must appear in
 * {@link NATIVE_UI_SERVER_ROUTES}, so a new native route cannot ship unguarded.
 */
export interface NativeUiRoute {
  /** The route as written where it is registered. */
  readonly route: string;
  /** What it opens on the host. */
  readonly opens: string;
  /** JSON body `action` values that open nothing, so they stay allowed. */
  readonly allowedActions?: readonly string[];
}

/** Bridge routes the dev bridge itself serves by opening native UI. All are POST. */
export const NATIVE_UI_BRIDGE_ROUTES: readonly NativeUiRoute[] = [
  { route: '/__hotsheet/folders/choose', opens: 'the native folder chooser' },
  { route: '/__hotsheet/remotes/bundle/choose', opens: 'the native pairing bundle file chooser' },
  { route: '/__hotsheet/conversation-exports/destination', opens: 'the native folder chooser' },
  { route: '/__hotsheet/conversation-exports/open', opens: 'the native folder chooser' },
  { route: '/__hotsheet/projects/:project/corrupt-tickets/reveal', opens: 'the file manager' },
];

/** Server routes, reached through `/__hotsheet/project-api/:project`, whose handler launches a host
 * program. All are POST. Paths use the server's own route syntax from `hotsheet-server/src/lib.rs`. */
export const NATIVE_UI_SERVER_ROUTES: readonly NativeUiRoute[] = [
  {
    route: '/checkouts/{reference}/tickets/{id}/attachments/{attachment_id}/action',
    opens: 'the default application or the file manager',
    // `path` only reports the attachment's host path.
    allowedActions: ['path'],
  },
  {
    route: '/checkouts/{reference}/tickets/{id}/attachments/by-name/{filename}/action',
    opens: 'the default application or the file manager',
    allowedActions: ['path'],
  },
  { route: '/checkouts/{reference}/repository/files/action', opens: 'the default application or the file manager' },
  { route: '/checkouts/{reference}/repository/review', opens: 'the configured diff tool' },
  { route: '/checkouts/{reference}/tickets/{id}/code-review', opens: 'the configured diff tool' },
];

const PROJECT_API_PREFIX = '/__hotsheet/project-api/[^/]+';

function routePattern(route: string, prefix = ''): RegExp {
  const source = route
    .split('/')
    .map((segment) => (/^(:\w+|\{\w+\})$/.test(segment) ? '[^/]+' : segment.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')))
    .join('/');
  return new RegExp(`^${prefix}${source}/?$`);
}

const matchers = [
  ...NATIVE_UI_BRIDGE_ROUTES.map((entry) => ({ entry, pattern: routePattern(entry.route) })),
  ...NATIVE_UI_SERVER_ROUTES.map((entry) => ({ entry, pattern: routePattern(entry.route, PROJECT_API_PREFIX) })),
];

/** The native-UI route `path` targets, if any. */
export function nativeUiRouteFor(method: string, path: string): NativeUiRoute | undefined {
  if (method.toUpperCase() !== 'POST') return undefined;
  return matchers.find(({ pattern }) => pattern.test(path))?.entry;
}

export const NATIVE_UI_REFUSED_CODE = 'native_ui_refused_under_test';

export function nativeUiRefusalMessage(path: string, entry: NativeUiRoute): string {
  return (
    `Playwright tests may not open native UI through the dev bridge (HS2-Z5S49Z): POST ${path} opens ${entry.opens}. ` +
    `Mock it with page.route('**${entry.route.replace(/(:\w+|\{\w+\})/g, '*')}', ...).`
  );
}

/** Read a JSON body's `action` without consuming the request the route or proxy reads next. */
async function requestedAction(request: Request): Promise<unknown> {
  const body: unknown = await request
    .clone()
    .json()
    .catch(() => undefined);
  return typeof body === 'object' && body !== null ? (body as { action?: unknown }).action : undefined;
}

/** The refusal message for `request` while a Playwright run serves this bridge, or undefined when
 * the request may proceed. */
export async function nativeUiRefusalUnderTest(
  request: Request,
  environment: Readonly<Record<string, string | undefined>> = process.env,
): Promise<string | undefined> {
  if (nonBlank(environment.HOTSHEET_WEB_TEST_SERVER_ID) === undefined) return undefined;
  const path = new URL(request.url).pathname;
  const entry = nativeUiRouteFor(request.method, path);
  if (!entry) return undefined;
  if (entry.allowedActions) {
    const action = await requestedAction(request);
    if (typeof action === 'string' && entry.allowedActions.includes(action)) return undefined;
  }
  return nativeUiRefusalMessage(path, entry);
}
