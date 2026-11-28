/** Local desktop bridge routes are available only to the loopback application origin. */
export function desktopOriginRejection(request: Request): 'loopback' | 'origin' | undefined {
  const url = new URL(request.url);
  if (!['127.0.0.1', 'localhost', '[::1]'].includes(url.hostname)) return 'loopback';
  const origin = request.headers.get('origin');
  if ((origin && origin !== url.origin) || request.headers.get('sec-fetch-site') === 'cross-site') return 'origin';
  return undefined;
}

export function hasJsonContentType(request: Request): boolean {
  return request.headers.get('content-type')?.split(';', 1)[0]?.trim().toLowerCase() === 'application/json';
}
