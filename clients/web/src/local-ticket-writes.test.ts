import { describe, expect, it } from 'vitest';

import { LocalTicketWrites } from './local-ticket-writes';

describe('LocalTicketWrites (HS2-DX9X13)', () => {
  it('a read with no write around it did not overlap', () => {
    const writes = new LocalTicketWrites();
    const mark = writes.mark('a');
    expect(writes.overlapped('a', mark)).toBe(false);
  });

  it('a write that began after the mark overlapped, even once it settled', () => {
    const writes = new LocalTicketWrites();
    const mark = writes.mark('a');
    writes.begin(['a'])();
    expect(writes.overlapped('a', mark)).toBe(true);
    expect(writes.overlapped('a', writes.mark('a'))).toBe(false);
  });

  it('a write in flight when the read was sent overlapped, even if it settled before the answer', () => {
    const writes = new LocalTicketWrites();
    const release = writes.begin(['a']);
    const mark = writes.mark('a');
    release();
    expect(writes.overlapped('a', mark)).toBe(true);
  });

  it('writes to other tickets never overlap', () => {
    const writes = new LocalTicketWrites();
    const mark = writes.mark('a');
    const release = writes.begin(['b', 'c']);
    expect(writes.overlapped('a', mark)).toBe(false);
    release();
  });

  it('settles only when every write to the ticket settled, and releases once', async () => {
    const writes = new LocalTicketWrites();
    const first = writes.begin(['a', 'b']),
      second = writes.begin(['a']);
    let settled = false;
    const done = writes.settled('a').then(() => {
      settled = true;
    });
    first();
    first();
    await Promise.resolve();
    expect(settled).toBe(false);
    expect(writes.mark('a').busy).toBe(true);
    await writes.settled('b');
    second();
    await done;
    expect(settled).toBe(true);
    expect(writes.mark('a').busy).toBe(false);
    await writes.settled('a');
  });

  it('counts a ticket named twice in one write once', () => {
    const writes = new LocalTicketWrites();
    const release = writes.begin(['a', 'a']);
    release();
    expect(writes.mark('a')).toEqual({ epoch: 1, busy: false });
  });
});
