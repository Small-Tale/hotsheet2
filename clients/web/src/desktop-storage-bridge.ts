import { mkdir, readdir, readFile, rename, rm, writeFile } from 'node:fs/promises';
import { join } from 'node:path';

import { Hono } from 'hono';
import { bodyLimit } from 'hono/body-limit';
import { HTTPException } from 'hono/http-exception';

import {
  createDesktopDraftOwnership,
  DESKTOP_DRAFT_FILES_DIRECTORY,
  DESKTOP_DRAFT_LEGACY_FILES_DIRECTORY,
  type DesktopDraftOwnership,
  desktopRecordName,
  desktopTemporaryName,
  DraftOwnershipUnusable,
} from './desktop-draft-ownership';
import { desktopOriginRejection, hasJsonContentType } from './desktop-request-guard';
import {
  DESKTOP_DRAFT_COLLECT_PATH,
  DESKTOP_DRAFT_FILE_HEADERS,
  DESKTOP_DRAFT_FILE_LIMIT,
  DESKTOP_DRAFT_FILES_PATH,
  DESKTOP_STORAGE_BODY_LIMIT,
  DESKTOP_STORAGE_PATH,
  desktopDraftFileKey,
  parseDesktopDraftFileMetadata,
  parseDesktopStorageEntry,
  parseDesktopStorageMutation,
} from './desktop-storage-contract';
import { parseJson } from './json-value';

export { DESKTOP_DRAFT_FILES_DIRECTORY, DESKTOP_DRAFT_LEGACY_FILES_DIRECTORY } from './desktop-draft-ownership';

/** Per-key atomic records avoid losing unrelated writes from another desktop bridge. */
export function desktopStorageBridge(
  directory: string,
  ownership: DesktopDraftOwnership = createDesktopDraftOwnership(directory),
): Hono {
  const app = new Hono(),
    writes = new Map<string, Promise<void>>(),
    revisions = new Map<string, number>();
  // A JSON parse error can include a slice of the stored value; never log its exception.
  app.onError((error, context) =>
    error instanceof HTTPException
      ? context.json({ error: 'Desktop preference request rejected.' }, error.status)
      : context.json({ error: 'Could not access desktop preferences.' }, 500),
  );
  app.use(DESKTOP_STORAGE_PATH, bodyLimit({ maxSize: DESKTOP_STORAGE_BODY_LIMIT }));
  // A draft save must declare its length so the limit never buffers it before it joins the key's
  // queue; browsers always send a File body's Content-Length (HS2-791W19).
  app.use(DESKTOP_DRAFT_FILES_PATH, async (context, next) => {
    if (
      context.req.method === 'PUT' &&
      (!/^\d+$/.test(context.req.header('content-length') ?? '') || context.req.header('transfer-encoding'))
    )
      return context.json({ error: 'Desktop draft files require a declared length.' }, 411);
    await next();
  });
  app.use(DESKTOP_DRAFT_FILES_PATH, bodyLimit({ maxSize: DESKTOP_DRAFT_FILE_LIMIT }));
  for (const path of [DESKTOP_STORAGE_PATH, DESKTOP_DRAFT_FILES_PATH, DESKTOP_DRAFT_COLLECT_PATH])
    app.use(path, async (context, next) => {
      const rejection = desktopOriginRejection(context.req.raw);
      if (rejection === 'loopback') return context.json({ error: 'Desktop storage requires a loopback host.' }, 403);
      if (rejection === 'origin')
        return context.json({ error: 'Desktop storage requires the local application origin.' }, 403);
      context.header('Cache-Control', 'no-store');
      await next();
    });
  app.get(DESKTOP_STORAGE_PATH, async (context) => {
    await mkdir(directory, { recursive: true, mode: 0o700 });
    const names = (await readdir(directory)).filter((name) => /^[a-f0-9]{64}\.json$/.test(name));
    const entries = await Promise.all(
      names.map(async (name) => parseDesktopStorageEntry(parseJson(await readFile(join(directory, name), 'utf8')))),
    );
    return context.json(entries);
  });
  app.put(DESKTOP_STORAGE_PATH, async (context) => {
    if (!hasJsonContentType(context.req.raw)) return context.json({ error: 'Desktop storage requires JSON.' }, 415);
    let entry;
    try {
      entry = parseDesktopStorageMutation(await context.req.json<unknown>());
    } catch {
      return context.json({ error: 'Invalid desktop storage entry.' }, 400);
    }
    const mutation = entry,
      revisionKey = `${mutation.clientId}:${mutation.key}`,
      previous = writes.get(mutation.key) ?? Promise.resolve(),
      write = previous
        .catch(() => undefined)
        .then(async () => {
          if ((revisions.get(revisionKey) ?? 0) >= mutation.revision) return;
          const name = desktopRecordName(mutation.key),
            destination = join(directory, `${name}.json`),
            temporary = join(directory, desktopTemporaryName(name));
          const commit = async () => {
            await mkdir(directory, { recursive: true, mode: 0o700 });
            try {
              await writeFile(temporary, JSON.stringify({ key: mutation.key, value: mutation.value }), {
                mode: 0o600,
                flag: 'wx',
              });
              await rename(temporary, destination);
              revisions.set(revisionKey, mutation.revision);
            } finally {
              await rm(temporary, { force: true });
            }
          };
          // A session save commits inside the draft ownership transaction so a collection's census
          // never interleaves with it (HS2-K17CD0). An unusable index blocks every collection, so
          // preferences then still save without it.
          await ownership.exclusive(commit).catch(async (error: unknown) => {
            if (!(error instanceof DraftOwnershipUnusable)) throw error;
            await commit();
          });
        });
    writes.set(mutation.key, write);
    try {
      await write;
    } finally {
      if (writes.get(mutation.key) === write) writes.delete(mutation.key);
    }
    // Null is a tombstone: an old webview origin must never import a deleted setting again.
    return context.body(null, 204);
  });
  draftFileRoutes(
    app,
    join(directory, DESKTOP_DRAFT_FILES_DIRECTORY),
    join(directory, DESKTOP_DRAFT_LEGACY_FILES_DIRECTORY),
    ownership,
  );
  return app;
}

/**
 * Staged attachment bytes survive a new ephemeral bridge origin (HS2-791W19). Each draft file is
 * one private `<sha256(key)>.draft` record: a 4-byte big-endian metadata length, the metadata
 * JSON (which names its key), then the raw bytes. A save writes a temporary and renames it over
 * the record, so a reader sees the whole old record or the whole new one, never a mix. Content is
 * never logged. Every route owns or disowns its key through `ownership` (HS2-K17CD0) before
 * any bytes are written or read, so a collection in any bridge process never removes them.
 *
 * Saves write `draft-files-v2`, the only directory a collection sweeps. A record an older,
 * pre-ownership build wrote to `legacy` is still restored and removed here but never collected,
 * because that build may hold it without registering (HS2-ZK9RAG).
 */
function draftFileRoutes(app: Hono, directory: string, legacy: string, ownership: DesktopDraftOwnership) {
  const writes = new Map<string, Promise<unknown>>();
  const keyOf = (url: string) => {
    const key = new URL(url).searchParams.get('key') ?? '';
    return desktopDraftFileKey(key) ? key : undefined;
  };
  const recordOf = (key: string) => {
    const name = desktopRecordName(key);
    return { path: join(directory, `${name}.draft`), legacy: join(legacy, `${name}.draft`), name };
  };
  const notFound = (error: unknown) => error instanceof Error && 'code' in error && error.code === 'ENOENT';
  // One queue per key: a removal issued after a save must not be overtaken by it.
  const serialized = (key: string, work: () => Promise<void>) => {
    const write = (writes.get(key) ?? Promise.resolve()).catch(() => undefined).then(work);
    writes.set(key, write);
    return write.finally(() => {
      if (writes.get(key) === write) writes.delete(key);
    });
  };
  app.get(DESKTOP_DRAFT_FILES_PATH, async (context) => {
    const key = keyOf(context.req.url);
    if (!key) return context.json({ error: 'Invalid desktop draft file.' }, 400);
    await writes.get(key)?.catch(() => undefined);
    // Own the key before reading it. An unusable index blocks every collection, so reading
    // existing bytes without it is safe and keeps a restored draft readable.
    await ownership.hold([key]).catch((error: unknown) => {
      if (!(error instanceof DraftOwnershipUnusable)) throw error;
    });
    // A newer build's record wins; an older build's record is still restored (HS2-ZK9RAG).
    let record;
    for (const path of [recordOf(key).path, recordOf(key).legacy]) {
      try {
        record = await readFile(path);
        break;
      } catch (error) {
        if (!notFound(error)) throw error;
      }
    }
    if (!record) return context.json({ error: 'Desktop draft file not found.' }, 404);
    const { metadata, bytes } = parseDraftRecord(record);
    if (metadata.key !== key) return context.json({ error: 'Desktop draft file not found.' }, 404);
    return context.body(new Uint8Array(bytes), 200, {
      'Content-Type': 'application/octet-stream',
      [DESKTOP_DRAFT_FILE_HEADERS.name]: encodeURIComponent(metadata.name),
      [DESKTOP_DRAFT_FILE_HEADERS.type]: encodeURIComponent(metadata.type),
      [DESKTOP_DRAFT_FILE_HEADERS.lastModified]: String(metadata.lastModified),
    });
  });
  app.put(DESKTOP_DRAFT_FILES_PATH, async (context) => {
    const key = keyOf(context.req.url);
    let metadata;
    try {
      metadata = parseDesktopDraftFileMetadata({
        key,
        name: decodeURIComponent(context.req.header(DESKTOP_DRAFT_FILE_HEADERS.name) ?? ''),
        type: decodeURIComponent(context.req.header(DESKTOP_DRAFT_FILE_HEADERS.type) ?? ''),
        lastModified: Number(context.req.header(DESKTOP_DRAFT_FILE_HEADERS.lastModified)),
      });
    } catch {
      return context.json({ error: 'Invalid desktop draft file.' }, 400);
    }
    // Join the key's queue on arrival, before the body finishes uploading, so a removal sent
    // after this save cannot overtake it.
    const body = context.req.arrayBuffer(),
      record = recordOf(metadata.key);
    // Own the key on arrival too, so the in-flight upload is durably owned while it streams.
    const arrival = ownership.hold([metadata.key]);
    // An aborted upload can reject while an earlier write still holds the queue; the queued
    // work awaits it and reports the failure, so it must not count as unhandled meanwhile.
    body.catch(() => undefined);
    arrival.catch(() => undefined);
    await serialized(metadata.key, async () => {
      // A save never creates bytes nobody owns: an unusable index fails it (HS2-K17CD0).
      await arrival;
      const header = Buffer.from(JSON.stringify(metadata)),
        length = Buffer.alloc(4);
      length.writeUInt32BE(header.length);
      const contents = Buffer.concat([length, header, new Uint8Array(await body)]);
      // The whole body is here; only the commit holds the cross-process transaction.
      await ownership.publish(metadata.key, async () => {
        await mkdir(directory, { recursive: true, mode: 0o700 });
        const temporary = join(directory, desktopTemporaryName(record.name));
        try {
          await writeFile(temporary, contents, { mode: 0o600, flag: 'wx' });
          await rename(temporary, record.path);
        } finally {
          await rm(temporary, { force: true });
        }
      });
    });
    return context.body(null, 204);
  });
  app.delete(DESKTOP_DRAFT_FILES_PATH, async (context) => {
    const key = keyOf(context.req.url);
    if (!key) return context.json({ error: 'Invalid desktop draft file.' }, 400);
    const { path, legacy: older } = recordOf(key),
      remove = async () => {
        await rm(path, { force: true });
        await rm(older, { force: true });
      };
    await serialized(key, () =>
      ownership.discard(key, remove).catch(async (error: unknown) => {
        // Removing bytes never endangers a draft; it still happens without a usable index.
        if (!(error instanceof DraftOwnershipUnusable)) throw error;
        await remove();
      }),
    );
    return context.body(null, 204);
  });
  // HS2-RR4PMF: the page asks; the bridge decides everything from its own app data. Any doubt,
  // including an unusable index or a failed read, reports an aborted run and deletes nothing.
  app.post(DESKTOP_DRAFT_COLLECT_PATH, async (context) => {
    try {
      return context.json(await ownership.collect());
    } catch (error) {
      return context.json({
        status: 'aborted',
        reason: error instanceof DraftOwnershipUnusable ? error.message : 'Draft collection failed.',
      });
    }
  });
}

/** Split a committed record; a truncated or malformed one is refused, never partially served. */
function parseDraftRecord(record: Buffer) {
  if (record.length < 4) throw new Error('Corrupt desktop draft file.');
  const length = record.readUInt32BE(0);
  if (length > record.length - 4) throw new Error('Corrupt desktop draft file.');
  return {
    metadata: parseDesktopDraftFileMetadata(parseJson(record.subarray(4, 4 + length).toString('utf8'))),
    bytes: record.subarray(4 + length),
  };
}
