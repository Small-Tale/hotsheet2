import { describe, expect, it } from 'vitest';

import { CHANGE_STREAM_HEARTBEAT_IDLE_MS, CHANGE_STREAM_HEARTBEAT_TYPE } from './change-stream-protocol';
import { createChangeStreamSharedHub } from './change-stream-shared-hub';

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

// The hub's channel relay is covered with two ports on one mux socket in realtime-channel-relay.test.ts.
describe('SharedWorker change-stream port hub', () => {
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

  it('ignores a legacy change-stream command now that the hub only relays channel sockets (HS2-AD0BXV)', () => {
    const hub = createChangeStreamSharedHub({ now: () => 0 });
    const port = new FakePort();
    hub.connect(port);
    port.incoming({ type: 'open', project: 'p1', protocol: 1 });
    expect(port.sent).toEqual([]);
    expect(hub.portCount()).toBe(1);
  });
});
