import { afterEach, describe, expect, it, vi } from 'vitest';

import { CHANGE_STREAM_HEARTBEAT_IDLE_MS, CHANGE_STREAM_HEARTBEAT_TYPE } from './change-stream-protocol';
import { createChangeStreamSharedHub } from './change-stream-shared-hub';
import { CHANGE_STREAM_WORKER_PROTOCOL } from './change-stream-worker-protocol';
import type { ProjectChangeTransportOptions } from './project-change-poll';
import { defined } from './test-defined';

class FakePort extends EventTarget {
  readonly sent: unknown[] = [];
  closed = false;
  postMessage(message: unknown): void {
    this.sent.push(message);
  }
  start(): void {}
  close(): void {
    this.closed = true;
  }
  incoming(message: unknown): void {
    this.dispatchEvent(new MessageEvent('message', { data: message }));
  }
}

class FakeSocket extends EventTarget {
  readyState = 0;
  readonly sent: string[] = [];
  send(message: string): void {
    this.sent.push(message);
  }
  open(): void {
    this.readyState = 1;
    this.dispatchEvent(new Event('open'));
  }
  message(message: unknown): void {
    this.dispatchEvent(new MessageEvent('message', { data: JSON.stringify(message) }));
  }
  close(): void {
    this.readyState = 3;
    this.dispatchEvent(new Event('close'));
  }
}

afterEach(() => vi.unstubAllGlobals());

describe('SharedWorker change-stream port hub', () => {
  it('shares a bounded direct-poll pool across tabs without a mux path', async () => {
    // This test covers the shared hub's four-slot pool. The no-Web-Locks leased
    // path is covered separately in change-poll-slot-leases.test.ts (HS2-QS2P6B).
    vi.stubGlobal('navigator', {
      locks: { request: (_name: string, _options: unknown, callback: () => Promise<unknown>) => callback() },
    });
    const calls: Array<{ resolve(response: Response): void }> = [];
    const runs: ProjectChangeTransportOptions[] = [];
    const hub = createChangeStreamSharedHub({
      fetch: () => new Promise<Response>((resolve) => calls.push({ resolve })),
      runTransport: (options) => {
        runs.push(options);
      },
    });
    const a = new FakePort(),
      b = new FakePort();
    hub.connect(a);
    hub.connect(b);
    for (const [port, client] of [
      [a, 'tab-a'],
      [b, 'tab-b'],
    ] as const)
      for (let index = 0; index < 3; index += 1)
        port.incoming({
          type: 'open',
          project: `${client}-${index}`,
          generation: 1,
          apiUrl: `http://host/__hotsheet/project-api/${client}-${index}`,
          clientId: client,
        });
    const polls = runs.map((run) => run.client.pollEvents(1));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(calls).toHaveLength(4);
    for (const call of calls.slice(0, 4)) call.resolve(Response.json({ cursor: 2, events: [], overflow: false }));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(calls).toHaveLength(6);
    for (const call of calls.slice(4)) call.resolve(Response.json({ cursor: 2, events: [], overflow: false }));
    await Promise.all(polls);
    a.incoming({ type: 'dispose' });
    b.incoming({ type: 'dispose' });
  });

  it('shares one bridge socket while same-project tabs retain separate presence and disposal', () => {
    let now = 0;
    const sockets: FakeSocket[] = [];
    const runs: Array<{ options: ProjectChangeTransportOptions; signal: AbortSignal }> = [];
    const hub = createChangeStreamSharedHub({
      now: () => now,
      idleMs: 60,
      openWebSocket: () => {
        const socket = new FakeSocket();
        sockets.push(socket);
        return socket as unknown as WebSocket;
      },
      runTransport: (options, signal) => {
        runs.push({ options, signal });
      },
    });
    const a = new FakePort(),
      b = new FakePort();
    hub.connect(a);
    hub.connect(b);
    a.incoming({ type: 'hello', protocol: CHANGE_STREAM_WORKER_PROTOCOL });
    b.incoming({ type: 'hello', protocol: CHANGE_STREAM_WORKER_PROTOCOL });
    const open = (clientId: string) => ({
      type: 'open',
      project: 'same',
      generation: 1,
      apiUrl: 'http://host/__hotsheet/project-api/same',
      webSocketUrl: `ws://host/__hotsheet/project-api/same/ws/sync?client=${clientId}`,
      changeMuxUrl: 'http://host/__hotsheet/change-mux/poll',
      clientId,
    });
    a.incoming(open('tab-a'));
    b.incoming(open('tab-b'));
    expect(runs).toHaveLength(2);
    const first = defined(runs[0]).options.openWebSocket!('ws://host/a');
    const second = defined(runs[1]).options.openWebSocket!('ws://host/b');
    expect(sockets).toHaveLength(1);
    const seen: string[] = [];
    first.addEventListener('message', () => seen.push('a'));
    second.addEventListener('message', () => seen.push('b'));
    defined(sockets[0]).open();
    const commands = defined(sockets[0]).sent.map((raw) => JSON.parse(raw) as { client: string; subscription: number });
    expect(commands.map((command) => command.client)).toEqual(['tab-a', 'tab-b']);
    for (const command of commands)
      defined(sockets[0]).message({
        version: 2,
        type: 'subscribed',
        client: command.client,
        project: 'same',
        subscription: command.subscription,
      });
    defined(sockets[0]).message({
      version: 2,
      type: 'event',
      client: 'tab-b',
      project: 'same',
      subscription: defined(commands[1]).subscription,
      data: '{}',
    });
    expect(seen).toEqual(['b']);
    a.incoming({ type: 'dispose' });
    expect(runs[0]?.signal.aborted).toBe(true);
    expect(runs[1]?.signal.aborted).toBe(false);
    expect(b.closed).toBe(false);
    expect(sockets[0]?.readyState).toBe(1);
    now = 61;
    hub.sweep();
    expect(runs[1]?.signal.aborted).toBe(true);
    expect(b.closed).toBe(true);
    expect(hub.portCount()).toBe(0);
  });

  it('echoes heartbeats and sweeps a port only once it is silent past the shared default window (HS2-0WJ4W6)', () => {
    let now = 0;
    const hub = createChangeStreamSharedHub({ now: () => now });
    const port = new FakePort();
    hub.connect(port);
    now = 50_000;
    port.incoming({ type: CHANGE_STREAM_HEARTBEAT_TYPE });
    expect(port.sent).toEqual([{ type: CHANGE_STREAM_HEARTBEAT_TYPE }]);
    // The heartbeat refreshed liveness: exactly the window later the port stays.
    now = 50_000 + CHANGE_STREAM_HEARTBEAT_IDLE_MS;
    hub.sweep();
    expect(port.closed).toBe(false);
    expect(hub.portCount()).toBe(1);
    now += 1;
    hub.sweep();
    expect(port.closed).toBe(true);
    expect(hub.portCount()).toBe(0);
    // A sweep after disposal does nothing more, and a fresh connection is tracked again.
    hub.sweep();
    const next = new FakePort();
    hub.connect(next);
    expect(hub.portCount()).toBe(1);
    next.incoming({ type: 'dispose' });
    expect(hub.portCount()).toBe(0);
  });

  it('relays the shared bridge socket client build to every port, including later ones (HS2-WHW3M1)', () => {
    const sockets: FakeSocket[] = [];
    const runs: Array<{ options: ProjectChangeTransportOptions }> = [];
    const hub = createChangeStreamSharedHub({
      openWebSocket: () => {
        const socket = new FakeSocket();
        sockets.push(socket);
        return socket as unknown as WebSocket;
      },
      runTransport: (options) => {
        runs.push({ options });
      },
    });
    const relays = (port: FakePort) =>
      port.sent.filter((message) => (message as { type?: string }).type === 'client-build');
    const a = new FakePort(),
      b = new FakePort();
    hub.connect(a);
    a.incoming({ type: 'hello', protocol: CHANGE_STREAM_WORKER_PROTOCOL });
    a.incoming({
      type: 'open',
      project: 'one',
      generation: 1,
      apiUrl: 'http://host/__hotsheet/project-api/one',
      webSocketUrl: 'ws://host/__hotsheet/project-api/one/ws/sync?client=tab-a',
      changeMuxUrl: 'http://host/__hotsheet/change-mux/poll',
      clientId: 'tab-a',
    });
    defined(runs[0]).options.openWebSocket!('ws://host/one');
    defined(sockets[0]).open();
    const [command] = defined(sockets[0]).sent.map((raw) => JSON.parse(raw) as { subscription: number });
    defined(sockets[0]).message({
      version: 2,
      type: 'subscribed',
      client: 'tab-a',
      project: 'one',
      subscription: defined(command).subscription,
      client_build: 'bundle-aaaa',
    });
    expect(relays(a)).toEqual([{ type: 'client-build', version: 1, build: 'bundle-aaaa' }]);
    // A tab that connects later hears the build already announced, right after its ready.
    hub.connect(b);
    expect(relays(b)).toEqual([]);
    b.incoming({ type: 'hello', protocol: CHANGE_STREAM_WORKER_PROTOCOL });
    expect(b.sent).toEqual([
      { type: 'ready', protocol: CHANGE_STREAM_WORKER_PROTOCOL },
      { type: 'client-build', version: 1, build: 'bundle-aaaa' },
    ]);
    // A newer announcement on the shared socket reaches both ports once.
    defined(sockets[0]).message({
      version: 2,
      type: 'closed',
      client: 'tab-a',
      project: 'one',
      subscription: defined(command).subscription,
      client_build: 'bundle-bbbb',
    });
    expect(relays(a).map((message) => (message as { build: string }).build)).toEqual(['bundle-aaaa', 'bundle-bbbb']);
    expect(relays(b).map((message) => (message as { build: string }).build)).toEqual(['bundle-aaaa', 'bundle-bbbb']);
    // A disposed port hears nothing more.
    a.incoming({ type: 'dispose' });
    defined(sockets[0]).message({
      version: 2,
      type: 'closed',
      client: 'tab-a',
      project: 'one',
      subscription: 99,
      client_build: 'bundle-cccc',
    });
    expect(relays(a)).toHaveLength(2);
    expect(relays(b)).toHaveLength(3);
  });
});
