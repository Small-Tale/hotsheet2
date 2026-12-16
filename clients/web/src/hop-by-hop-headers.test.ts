import { describe, expect, it } from 'vitest';

import { dropHopByHopHeaders } from './hop-by-hop-headers';

describe('HS2-GJMDQN hop-by-hop request headers', () => {
  it('drops connection-scoped headers and any the Connection header names, keeping end-to-end ones', () => {
    const headers = dropHopByHopHeaders(
      new Headers({
        connection: 'keep-alive, X-Proxy-Hint',
        'keep-alive': 'timeout=5',
        'transfer-encoding': 'chunked',
        te: 'trailers',
        trailer: 'x-checksum',
        upgrade: 'h2c',
        'proxy-connection': 'keep-alive',
        'content-length': '12',
        'x-proxy-hint': 'drop',
        cookie: 'hs2_remote_session=synthetic',
        origin: 'https://host.example.invalid',
        'x-hotsheet-csrf': 'synthetic',
        'content-type': 'application/json',
      }),
    );
    expect([...headers.keys()].sort()).toEqual(['content-type', 'cookie', 'origin', 'x-hotsheet-csrf']);
  });

  it('leaves a request without hop-by-hop headers unchanged', () => {
    expect([...dropHopByHopHeaders(new Headers({ accept: 'application/json' })).entries()]).toEqual([
      ['accept', 'application/json'],
    ]);
  });
});
