import { cp } from 'node:fs/promises';

import { expect, it, vi } from 'vitest';
import Socket from 'ws';

import { realTicketServer } from '../tests/real-ticket-server';
import type { PollResponse } from './api';
import { execFileAsync } from './child-process';
import { type ProjectChangeResync, startProjectChangeStream } from './project-change-poll';
import { parsePollResponse } from './server-response-parsers';

it(
  'HS2-BMBWF9 refreshes the open client when a server restarts with an offline edit',
  { timeout: 60_000 },
  async () => {
    vi.stubEnv('HOTSHEET_AI_TOOL_PROBES', 'off');
    vi.stubEnv('HOTSHEET_NATIVE_SECRETS', 'deny');
    const servers: Awaited<ReturnType<typeof realTicketServer>>[] = [];
    let stop: (() => void) | undefined;
    const trace: Record<'startup' | 'firstEdit' | 'restart' | 'lastEdit', Record<string, unknown>[]> = {
      startup: [],
      firstEdit: [],
      restart: [],
      lastEdit: [],
    };
    let tracePhase: keyof typeof trace = 'startup';
    const epochs = new Map<string, number>();
    const record = (route: string, fields: () => Record<string, unknown>, phase: keyof typeof trace = tracePhase) => {
      if (trace[phase].length < 16) trace[phase].push({ route, ...fields() });
    };
    const pageEvidence = ({ cursor, epoch, events }: PollResponse) => {
      if (epoch !== undefined && !epochs.has(epoch)) epochs.set(epoch, epochs.size + 1);
      return {
        cursor,
        epoch: epoch === undefined ? null : epochs.get(epoch),
        events: events.slice(0, 8).map(({ kind, cursor }) => ({ kind, cursor })),
      };
    };
    const diagnostic = () => `Restart refresh trace (up to 16 observations per phase) ${JSON.stringify(trace)}`;
    try {
      const original = await realTicketServer({ features: 'defaults' });
      servers.push(original);
      const ticket = await original.request<{ id: string; slug: string }>('/tickets', 'POST', { title: 'Original' });
      const path = `/tickets/${ticket.slug}`;
      // Advance the first ring beyond the new server's startup events.
      for (const title of ['First edit', 'Second edit', 'Third edit', 'Fourth edit'])
        await original.request(path, 'PATCH', { title });

      let active = original;
      const polls: { server: string; since?: number; page: PollResponse }[] = [];
      const titles: string[] = [];
      // HS2-7S8NBS: separate ordinary invalidations may reread the same title.
      const titleTransitions = () => titles.filter((title, index) => index === 0 || title !== titles[index - 1]);
      const offlineReads = () => titles.filter((title) => title === 'Offline edit').length;
      const resyncs: ProjectChangeResync[] = [];
      let lastEditUpdate: Pick<PollResponse, 'cursor' | 'epoch'> | undefined;
      stop = startProjectChangeStream({
        client: {
          pollEvents: async (since, signal, timeoutMs) => {
            const { url, secret } = active;
            const poll = new URL('/ws/poll', url);
            if (timeoutMs !== undefined) poll.searchParams.set('timeout_ms', String(timeoutMs));
            if (since !== undefined) poll.searchParams.set('since', String(since));
            const response = await fetch(poll, { headers: { 'x-hotsheet-secret': secret }, signal });
            if (!response.ok) throw new Error(`Fixture poll failed with ${response.status}`);
            const page = parsePollResponse(await response.json());
            polls.push({ server: url, since, page });
            record('poll', () => ({ since, ...pageEvidence(page) }));
            return page;
          },
          changeWebSocketUrl: () => {
            const socket = new URL('/ws/sync', active.url);
            socket.protocol = 'ws:';
            socket.searchParams.set('secret', active.secret);
            return socket.toString();
          },
        },
        openWebSocket: (url) => {
          const socket = new Socket(url);
          socket.on('message', (data) => {
            record('socket', () => {
              const raw = Buffer.isBuffer(data) ? data.toString('utf8') : data;
              if (typeof raw !== 'string') return { kind: 'unparsed' };
              if (raw === 'overflow') return { kind: 'overflow' };
              try {
                const { kind, cursor } = JSON.parse(raw) as Pick<PollResponse['events'][number], 'kind' | 'cursor'>;
                return {
                  kind: typeof kind === 'string' ? kind : 'unknown',
                  cursor: Number.isSafeInteger(cursor) ? cursor : null,
                };
              } catch {
                return { kind: 'unparsed' };
              }
            });
          });
          return socket as unknown as WebSocket;
        },
        retryMs: 50,
        onEvents: async (page) => {
          record('delivered', () => pageEvidence(page));
          if (tracePhase === 'lastEdit') {
            const update = page.events.find((event) => event.kind === 'updated' && event.id === ticket.id);
            if (update) lastEditUpdate = { cursor: update.cursor ?? page.cursor, epoch: page.epoch };
          }
        },
        refresh: async () => {
          const phase = tracePhase;
          titles.push((await active.request<{ title: string }>(path)).title);
          record('refresh', () => ({ count: titles.length }), phase);
        },
        onResync: (reason, cursor) => {
          resyncs.push(reason);
          record('resync', () => ({ reason, cursor }));
        },
      });
      await vi.waitFor(
        () => {
          expect(polls).toHaveLength(2);
        },
        { timeout: 10_000 },
      );
      tracePhase = 'firstEdit';
      await original.request(path, 'PATCH', { title: 'Before shutdown' });
      await vi.waitFor(
        () => {
          expect(titleTransitions(), diagnostic()).toEqual(['Before shutdown']);
        },
        { timeout: 10_000 },
      );
      const before = await original.request<PollResponse>('/ws/poll?timeout_ms=0');

      // Start a fresh process over the same ticket files with a mutation made before startup.
      tracePhase = 'restart';
      const replacement = await realTicketServer({
        features: 'defaults',
        seed: async ({ cli, env, root, store }) => {
          await cp(original.store, store, { recursive: true });
          await execFileAsync(
            cli,
            ['--test-fixture-credentials', '-C', store, 'edit', ticket.slug, '--title', 'Offline edit'],
            {
              cwd: root,
              env,
            },
          );
        },
      });
      servers.push(replacement);
      expect(await replacement.request(path)).toMatchObject({ id: ticket.id, title: 'Offline edit' });
      const after = await replacement.request<PollResponse>(`/ws/poll?since=${before.cursor}&timeout_ms=0`);
      expect(after.cursor).toBeLessThan(before.cursor);
      expect(after.events).toEqual([]);
      expect(after.epoch).not.toBe(before.epoch);

      active = replacement;
      await original.stop();
      await vi.waitFor(
        () => {
          expect(titleTransitions(), diagnostic()).toEqual(['Before shutdown', 'Offline edit']);
          expect(offlineReads(), diagnostic()).toBe(1);
        },
        { timeout: 10_000 },
      );
      const firstReplay = polls.find((poll) => poll.server === replacement.url);
      expect(firstReplay).toMatchObject({ page: { epoch: after.epoch, events: [] } });
      // The old socket can still deliver shutdown events after the earlier snapshot.
      expect(firstReplay?.since).toBeGreaterThanOrEqual(before.cursor);
      expect(resyncs, diagnostic()).toEqual(['initial', 'overflow']);

      tracePhase = 'lastEdit';
      await replacement.request(path, 'PATCH', { title: 'Live edit after restart' });
      await vi.waitFor(
        () => {
          expect(titleTransitions(), diagnostic()).toEqual([
            'Before shutdown',
            'Offline edit',
            'Live edit after restart',
          ]);
          expect(offlineReads(), diagnostic()).toBe(1);
          expect(lastEditUpdate?.epoch, diagnostic()).toBe(after.epoch);
          expect(lastEditUpdate?.cursor ?? 0, diagnostic()).toBeGreaterThan(after.cursor);
        },
        {
          timeout: 10_000,
        },
      );
      expect(resyncs, diagnostic()).toEqual(['initial', 'overflow']);
    } finally {
      stop?.();
      try {
        await Promise.all(servers.map((server) => server.stop()));
      } finally {
        vi.unstubAllEnvs();
      }
    }
  },
);
