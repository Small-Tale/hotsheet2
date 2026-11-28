import { randomUUID } from 'node:crypto';
import { createReadStream } from 'node:fs';
import { stat } from 'node:fs/promises';

import { isRecord } from '../json-value';
import { listRemoteServers, normalizeRemoteAddress, registerRemoteCredentials, type RemoteServerView } from './host';

const BUNDLE_FORMAT = 'hotsheet-pairing-bundle/v1';
// The same byte limit as the CLI's credential reader.
const MAX_BUNDLE_BYTES = 400 * 1024;
const CHOICE_LIFETIME_MS = 10 * 60 * 1_000;
const MAX_CHOICES = 8;

async function readBundle(path: string): Promise<unknown> {
  try {
    const info = await stat(path);
    if (!info.isFile() || info.size > MAX_BUNDLE_BYTES) throw new Error();
    const chunks: Buffer[] = [];
    for await (const chunk of createReadStream(path, { start: 0, end: MAX_BUNDLE_BYTES })) chunks.push(chunk as Buffer);
    const bytes = Buffer.concat(chunks);
    if (bytes.length > MAX_BUNDLE_BYTES) throw new Error();
    return JSON.parse(bytes.toString('utf8')) as unknown;
  } catch {
    throw new Error('Could not read the pairing bundle. Choose a Hot Sheet pairing bundle file.');
  }
}

interface PendingBundle {
  readonly serverId: string;
  readonly input: object;
  readonly expiresAt: number;
  readonly review?: RemoteServerView;
  connecting: boolean;
}

/** HS2-P8N4H0: a selected bundle stays on the host. The form gets only public metadata. */
export function createPairingBundleImport({
  pick,
  register = registerRemoteCredentials,
  list = listRemoteServers,
}: {
  pick: () => Promise<string | undefined>;
  register?: typeof registerRemoteCredentials;
  list?: typeof listRemoteServers;
}) {
  const pending = new Map<string, PendingBundle>();

  async function choose(reviewId?: string) {
    const review = reviewId ? (await list()).find((item) => item.id === reviewId && !item.revoked) : undefined;
    if (reviewId && !review) throw new Error('The server binding is no longer approved.');
    const path = await pick().catch(() => {
      throw new Error('Could not open the pairing bundle chooser.');
    });
    if (!path) return null;
    const input = await readBundle(path);
    if (
      !isRecord(input) ||
      input.format !== BUNDLE_FORMAT ||
      typeof input.server_id !== 'string' ||
      !/^[0-7][0-9A-HJKMNP-TV-Z]{25}$/.test(input.server_id) ||
      typeof input.device !== 'string' ||
      !isRecord(input.credentials) ||
      (input.origin !== undefined && input.origin !== null && typeof input.origin !== 'string')
    )
      throw new Error('Choose a Hot Sheet pairing bundle in the supported format.');
    const origin = typeof input.origin === 'string' ? normalizeRemoteAddress(input.origin) : undefined;
    const serverId = input.server_id;
    if (review && review.identity.server_id !== serverId)
      throw new Error('The pairing bundle names a different server.');
    const now = Date.now();
    for (const [handle, bundle] of pending) {
      if (bundle.expiresAt <= now) pending.delete(handle);
    }
    if (pending.size >= MAX_CHOICES) {
      const oldest = pending.keys().next().value;
      if (oldest !== undefined) pending.delete(oldest);
    }
    const handle = randomUUID();
    pending.set(handle, { serverId, input, expiresAt: now + CHOICE_LIFETIME_MS, review, connecting: false });
    return { handle, origin, serverId };
  }

  async function connect(handle: string, address: string, label: string) {
    const bundle = pending.get(handle);
    if (!bundle || bundle.expiresAt <= Date.now()) {
      pending.delete(handle);
      throw new Error('The pairing bundle selection expired. Choose the file again.');
    }
    if (bundle.connecting) throw new Error('This pairing bundle is already connecting.');
    bundle.connecting = true;
    try {
      const origin = normalizeRemoteAddress(address);
      const discovery = await register(origin, label, bundle.serverId, bundle.input, bundle.review);
      pending.delete(handle);
      return { discovery, revisedId: bundle.review?.id };
    } finally {
      bundle.connecting = false;
    }
  }

  return { choose, connect };
}
