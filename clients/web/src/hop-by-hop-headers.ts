/**
 * Hop-by-hop request headers describe one connection, not the request (RFC 9110 §7.6.1), so a
 * forwarding bridge must not repeat them upstream. Node's server reports them, and undici's `fetch`
 * refuses `transfer-encoding`, `connection`, `keep-alive` and `upgrade` outright. A chunked request
 * through a proxy such as Tailscale Serve then failed with a 500 (HS2-GJMDQN, found by HS2-WSGZZY). The body is always
 * re-sent whole, so its length is recomputed too.
 */
const HOP_BY_HOP = [
  'connection',
  'keep-alive',
  'proxy-connection',
  'transfer-encoding',
  'te',
  'trailer',
  'upgrade',
  'content-length',
];

/** Remove hop-by-hop headers, including any the `Connection` header names, in place. */
export function dropHopByHopHeaders(headers: Headers): Headers {
  const named = (headers.get('connection') ?? '')
    .split(',')
    .map((name) => name.trim().toLowerCase())
    .filter((name) => name.length > 0);
  for (const name of [...HOP_BY_HOP, ...named]) headers.delete(name);
  return headers;
}
