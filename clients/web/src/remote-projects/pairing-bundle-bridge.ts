import { Hono } from 'hono';
import { bodyLimit } from 'hono/body-limit';

import { desktopOriginRejection, hasJsonContentType } from '../desktop-request-guard';
import { isRecord } from '../json-value';
import type { createPairingBundleImport } from './pairing-bundle';

/** Host-only routes, mounted after the browser's verified local grant and write checks. */
export function desktopPairingBundleBridge(
  bundles: ReturnType<typeof createPairingBundleImport>,
  desktopMode: () => boolean,
  reviewed: (id: string) => void,
): Hono {
  const app = new Hono();
  const prefix = '/__hotsheet/remotes/bundle';
  app.use(`${prefix}/*`, async (context, next) => {
    const request = context.req.raw;
    if (desktopMode() && desktopOriginRejection(request))
      return context.json({ error: 'Pairing bundles require the local application origin.' }, 403);
    if (!hasJsonContentType(request)) return context.json({ error: 'Pairing bundle requests require JSON.' }, 415);
    context.header('Cache-Control', 'no-store');
    await next();
  });
  // The browser sends form metadata only. The host reads bundle bytes from its native chooser.
  app.use(`${prefix}/*`, bodyLimit({ maxSize: 8 * 1024 }));
  app.post(`${prefix}/choose`, async (context) => {
    const input = await context.req.json<unknown>().catch(() => undefined);
    if (!isRecord(input) || (input.reviewId !== undefined && typeof input.reviewId !== 'string'))
      return context.json({ error: 'Invalid pairing bundle selection request.' }, 400);
    try {
      return context.json(await bundles.choose(input.reviewId));
    } catch (error) {
      return context.json(
        { error: error instanceof Error ? error.message : 'Could not choose the pairing bundle.' },
        400,
      );
    }
  });
  app.post(`${prefix}/:handle/register`, async (context) => {
    const input = await context.req.json<unknown>().catch(() => undefined);
    if (!isRecord(input) || typeof input.address !== 'string' || typeof input.label !== 'string')
      return context.json({ error: 'Enter a server address and device name.' }, 400);
    try {
      const { discovery, revisedId } = await bundles.connect(context.req.param('handle'), input.address, input.label);
      if (revisedId) reviewed(revisedId);
      return context.json(discovery);
    } catch (error) {
      return context.json(
        { error: error instanceof Error ? error.message : 'Could not register the pairing bundle.' },
        409,
      );
    }
  });
  return app;
}
