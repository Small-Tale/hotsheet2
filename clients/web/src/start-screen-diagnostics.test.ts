import type { Page, Request } from '@playwright/test';
import { expect, test } from 'vitest';

import { bootDiagnostics, watchBootNetworkChanges } from '../tests/start-screen';

function request(path: string, responseEnd: number, status?: number, failure?: string, startTime?: number): Request {
  return {
    url: () => `http://fixture.invalid/${path}`,
    method: () => 'GET',
    timing: () => ({ responseEnd, startTime }),
    existingResponse: () => (status === undefined ? null : { status: () => status }),
    failure: () => (failure === undefined ? null : { errorText: failure }),
  } as Request;
}

test('HS2-EGMEC6 reports unfinished boot transfers after response headers arrive', async () => {
  const page = {
    evaluate: async () => undefined,
    pageErrors: async () => [],
    consoleMessages: async () => [],
    requests: async () => [
      request('awaiting-headers.js', -1),
      request('stalled-body.js', -1, 200),
      request('redirect.js', 20, 302),
      request('loaded.js', 0, 200),
      request('failed.js', -1, undefined, 'net::ERR_ABORTED'),
      request('missing.js', 30, 404),
    ],
  } as unknown as Page;

  const diagnostics = await bootDiagnostics(page);
  expect(diagnostics).toContain(
    '- unfinished requests: 2 of the last 6\n  - GET /awaiting-headers.js\n  - GET /stalled-body.js\n- failed requests: 1',
  );
  expect(diagnostics).toContain('  - GET /failed.js: net::ERR_ABORTED\n- error responses: 1\n  - GET /missing.js: 404');
});

function consoleMessage(type: string, text: string, url = '') {
  return { type: () => type, text: () => text, location: () => ({ url, lineNumber: 0, columnNumber: 0 }) };
}

test('HS2-V01C3H records request start lower bounds and diagnostic observation for native network aborts', async () => {
  const start = Date.parse('2020-01-01T10:18:37.732Z');
  const page = {
    evaluate: async () => undefined,
    pageErrors: async () => [],
    consoleMessages: async () => [],
    requests: async () => [
      request('later.js', -1, undefined, 'net::ERR_NETWORK_CHANGED', start + 1100),
      request('earlier.js', -1, undefined, 'net::ERR_NETWORK_CHANGED', start),
      request('other.js', -1, undefined, 'net::ERR_ABORTED', start - 1000),
      request('unknown.js', -1, undefined, 'net::ERR_NETWORK_CHANGED'),
    ],
  } as unknown as Page;
  const diagnostics = await bootDiagnostics(page);
  expect(diagnostics).toContain(
    'HS2-V01C3H network timing: 3 tracked abort(s); earliest request start UTC 2020-01-01T10:18:37.732Z; diagnostic observed UTC',
  );
});

test('HS2-V01C3H observes the first console or request failure receipt before boot diagnostics and resets on main navigation', async () => {
  const handlers = new Map<string, (event: unknown) => void>();
  const frame = {};
  const page = {
    on: (event: string, handler: (event: unknown) => void) => handlers.set(event, handler),
    mainFrame: () => frame,
    evaluate: async () => undefined,
    pageErrors: async () => [],
    consoleMessages: async () => [],
    requests: async () => [],
  } as unknown as Page;
  watchBootNetworkChanges(page);
  handlers.get('console')!(consoleMessage('error', 'net::ERR_NETWORK_CHANGED'));
  handlers.get('requestfailed')!(request('fixture.js', -1, undefined, 'net::ERR_NETWORK_CHANGED'));
  const observed = await bootDiagnostics(page);
  expect(observed).toMatch(
    /HS2-V01C3H first browser network-change receipt UTC [0-9T:.-]+Z; source console; console 1, requestfailed 1/,
  );
  handlers.get('framenavigated')!(frame);
  expect(await bootDiagnostics(page)).not.toContain('first browser network-change receipt');
  handlers.get('requestfailed')!(request('next.js', -1, undefined, 'net::ERR_NETWORK_CHANGED'));
  expect(await bootDiagnostics(page)).toContain('source requestfailed; console 0, requestfailed 1');
});

test('HS2-R6WQ64 names each failed resource load and classifies a host network change', async () => {
  const page = {
    evaluate: async () => undefined,
    pageErrors: async () => [],
    consoleMessages: async () => [
      consoleMessage(
        'error',
        'Failed to load resource: net::ERR_NETWORK_CHANGED',
        'http://fixture.invalid/src/main.tsx',
      ),
      consoleMessage(
        'error',
        'Failed to load resource: net::ERR_NETWORK_CHANGED',
        'http://fixture.invalid/src/app.ts?v=1',
      ),
      consoleMessage('warning', 'Unrelated warning', 'http://fixture.invalid/src/other.ts'),
      consoleMessage('log', 'Ignored log'),
    ],
    requests: async () => [],
  } as unknown as Page;

  const diagnostics = await bootDiagnostics(page);
  expect(diagnostics).toContain(
    [
      '- console errors and warnings: 3',
      '  - error: Failed to load resource: net::ERR_NETWORK_CHANGED @ /src/main.tsx',
      '  - error: Failed to load resource: net::ERR_NETWORK_CHANGED @ /src/app.ts?v=1',
      '  - warning: Unrelated warning',
      '- host network change: 2 load(s) aborted with net::ERR_NETWORK_CHANGED (a host interface or address changed during boot)',
    ].join('\n'),
  );
});

test('HS2-R6WQ64 omits the network change line when no load was aborted by one', async () => {
  const page = {
    evaluate: async () => undefined,
    pageErrors: async () => [],
    consoleMessages: async () => [consoleMessage('error', 'Failed to load resource: net::ERR_ABORTED', 'not a url')],
    requests: async () => [],
  } as unknown as Page;

  const diagnostics = await bootDiagnostics(page);
  expect(diagnostics).toContain('  - error: Failed to load resource: net::ERR_ABORTED @ not a url');
  expect(diagnostics).not.toContain('host network change');
});

test('HS2-BHXWGP adds the host TCP table only to a Windows boot that ran out of sockets', async () => {
  const starved = {
    evaluate: async () => undefined,
    pageErrors: async () => [],
    consoleMessages: async () => [consoleMessage('error', 'Failed to load resource: net::ERR_NO_BUFFER_SPACE')],
    requests: async () => [request('dep.js', -1, undefined, 'net::ERR_NO_BUFFER_SPACE')],
  } as unknown as Page;
  let reads = 0;
  const tcp = async () => {
    reads += 1;
    return ['- HS2-BHXWGP host TCP connections: 3 (TIME_WAIT 3)'];
  };
  expect(await bootDiagnostics(starved, { platform: 'win32', tcp })).toMatch(
    /- error responses: 0\n- HS2-BHXWGP host TCP connections: 3 \(TIME_WAIT 3\)$/u,
  );
  expect(reads).toBe(1);
  expect(await bootDiagnostics(starved, { platform: 'darwin', tcp })).not.toContain('HS2-BHXWGP');
  const aborted = {
    ...starved,
    consoleMessages: async () => [],
    requests: async () => [request('dep.js', -1, undefined, 'net::ERR_ABORTED')],
  } as unknown as Page;
  expect(await bootDiagnostics(aborted, { platform: 'win32', tcp })).not.toContain('HS2-BHXWGP');
  // A failed request alone, without its console line, is enough.
  const failedOnly = { ...starved, consoleMessages: async () => [] } as unknown as Page;
  expect(await bootDiagnostics(failedOnly, { platform: 'win32', tcp })).toContain('HS2-BHXWGP host TCP');
  expect(reads).toBe(2);
});
