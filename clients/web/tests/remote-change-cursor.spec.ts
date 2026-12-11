import { expect, test } from '@playwright/test';

import { proxyFetch, realTicketServer } from './real-ticket-server';

test('a paired reader stays on one socket across hidden events and ticket changes (HS2-SY7XST)', async ({
  page,
  baseURL,
}) => {
  const server = await realTicketServer({ features: 'defaults' });
  const origin = server.url;
  try {
    const pair = async (label: string) => {
      const response = await page.request.post(`${server.url}/remote-auth/pair`, {
        headers: { origin },
        data: { label },
      });
      expect(response.status()).toBe(201);
      return (await response.json()) as { id: string; challenge: string };
    };
    const proof = await pair('Synthetic reader');
    const approval = await page.request.post(`${server.url}/remote-auth/owner/approve`, {
      headers: { origin, 'x-hotsheet-secret': server.secret },
      data: { id: proof.id, role: 'read_only' },
    });
    expect(approval.status()).toBe(204);
    const session = await page.request.post(`${server.url}/remote-auth/redeem`, {
      headers: { origin },
      data: proof,
    });
    expect(session.status()).toBe(200);

    // Serve the production client modules under the isolated server's origin. Both replay and
    // WebSocket requests reach the real server directly with the browser's pairing cookies.
    await page.route(`${origin}/**`, async (route) => {
      const { pathname, search } = new URL(route.request().url());
      if (pathname === '/health' || pathname === '/ws/poll') return route.continue();
      const response = await proxyFetch(route, {
        url: new URL(`${pathname}${search}`, baseURL).href,
        headers: { cookie: '' },
      });
      await route.fulfill({ response });
    });
    await page.goto(`${origin}/health`);
    const stream = await page.evaluateHandle(
      async ({ apiPath, transportPath }) => {
        const { Api }: typeof import('../src/api') = await import(apiPath);
        const { runProjectChangeTransport }: typeof import('../src/project-change-poll') = await import(transportPath);
        const api = new Api();
        const controller = new AbortController();
        const state = {
          sockets: 0,
          polls: 0,
          pages: 0,
          errors: [] as string[],
          ticketIds: [] as string[],
          hiddenDeliveries: [] as string[],
        };
        runProjectChangeTransport(
          {
            client: {
              changeWebSocketUrl: api.changeWebSocketUrl,
              pollEvents: (...args) => {
                state.polls += 1;
                return api.pollEvents(...args);
              },
            },
            openWebSocket: (url) => {
              state.sockets += 1;
              return new WebSocket(url);
            },
            onError: (reason) => state.errors.push(String(reason)),
            sink: {
              resync: async () => undefined,
              deliver: async ({ events }) => {
                state.pages += 1;
                for (const { id, kind } of events) {
                  if (kind === 'created') state.ticketIds.push(id);
                  if (kind === 'pairing_requests' || kind === 'withheld') state.hiddenDeliveries.push(kind);
                }
              },
            },
          },
          controller.signal,
        );
        return { controller, state };
      },
      { apiPath: '/src/api.ts', transportPath: '/src/project-change-poll.ts' },
    );
    try {
      const snapshot = () => stream.evaluate(({ state }) => state);
      await expect.poll(snapshot).toMatchObject({ sockets: 1, polls: 2, pages: 1, errors: [] });

      const ticketIds: string[] = [];
      for (const label of ['First synthetic visitor', 'Second synthetic visitor']) {
        await pair(label);
        const ticket = await server.request<{ id: string }>('/tickets', 'POST', { title: label });
        ticketIds.push(ticket.id);
        await expect
          .poll(snapshot)
          .toMatchObject({ sockets: 1, polls: 2, errors: [], ticketIds, hiddenDeliveries: [] });
      }
    } finally {
      await stream.evaluate(({ controller }) => {
        controller.abort();
      });
      await stream.dispose();
    }
  } finally {
    await server.stop(page);
  }
});
