import { EventEmitter, once } from 'node:events';
import { createServer, type IncomingMessage, type ServerResponse } from 'node:http';

import type { Page } from '@playwright/test';

import { CHANGE_MUX_PATH, multiplexChangePolls, parseChangeMuxRequest } from '../src/change-mux-bridge';

type ProfileChange = { cursor: number; [key: string]: unknown };

/** Serve the opt-in profiler's change feeds to the real worker over loopback. */
export async function startWorkerProfileChanges(page: Page, activeProject: string) {
  const updates = new EventEmitter();
  const changes: ProfileChange[] = [];
  const liveProjects = new Set<string>();
  const handle = async (request: IncomingMessage, response: ServerResponse) => {
    if (request.url !== CHANGE_MUX_PATH) return response.writeHead(404).end();
    response.setHeader('Access-Control-Allow-Origin', '*');
    response.setHeader('Access-Control-Allow-Methods', 'OPTIONS, POST');
    response.setHeader('Access-Control-Allow-Headers', 'Content-Type');
    if (request.method === 'OPTIONS') return response.writeHead(204).end();
    if (request.method !== 'POST') return response.writeHead(405).end();

    let body = '';
    for await (const chunk of request) body += String(chunk);
    const parsed = parseChangeMuxRequest(JSON.parse(body));
    if (typeof parsed === 'string') return response.writeHead(400).end();
    const controller = new AbortController();
    response.once('close', () => {
      controller.abort();
    });
    const result = await multiplexChangePolls(
      parsed,
      async (project, path, signal) => {
        const params = new URLSearchParams(path.split('?')[1]);
        const since = params.get('since');
        const timeout = Math.min(Number(params.get('timeout_ms')), 2_000);
        const log = project === activeProject ? changes : [];
        const pending = () => (since === null ? [] : log.filter((change) => change.cursor > Number(since)));
        if (since !== null && timeout > 0) {
          liveProjects.add(project);
          if (!pending().length)
            await once(updates, 'change', { signal: AbortSignal.any([signal, AbortSignal.timeout(timeout)]) }).catch(
              () => undefined,
            );
        }
        return Response.json({ cursor: log.at(-1)?.cursor ?? 0, events: pending(), overflow: false });
      },
      controller.signal,
    );
    if (!controller.signal.aborted)
      response.writeHead(200, { 'Content-Type': 'application/json' }).end(JSON.stringify(result));
  };
  const server = createServer((request, response) => {
    void handle(request, response).catch(() => response.writeHead(400).end());
  });
  page.once('close', () => {
    server.close();
    server.closeAllConnections();
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const address = server.address();
  if (!address || typeof address === 'string') throw new Error('Missing worker profile endpoint');
  const url = `http://127.0.0.1:${address.port}${CHANGE_MUX_PATH}`;
  // The page can never satisfy the worker's transport checks even if the application falls back.
  await page.route(url, (route) => route.abort());
  return {
    url,
    hasLivePoll: (project: string) => liveProjects.has(project),
    publish(change: ProfileChange) {
      changes.push(change);
      updates.emit('change');
    },
  };
}
