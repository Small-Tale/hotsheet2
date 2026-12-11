import type { Page, Request } from '@playwright/test';
import { expect, test } from 'vitest';

import { bootDiagnostics } from '../tests/start-screen';

function request(path: string, responseEnd: number, status?: number, failure?: string): Request {
  return {
    url: () => `http://fixture.invalid/${path}`,
    method: () => 'GET',
    timing: () => ({ responseEnd }),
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
