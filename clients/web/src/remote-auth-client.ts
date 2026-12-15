import { isRecord, responseJson } from './json-value';

export interface BrowserPairing {
  id: string;
  server_id: string;
  challenge: string;
  expires_at: number;
}

/** Read the successful RemotePairing response before the browser offers to redeem it. */
export async function readBrowserPairing(response: Response): Promise<BrowserPairing | undefined> {
  const body = await responseJson(response);
  if (!isRecord(body)) return undefined;
  const { id, server_id, challenge, expires_at } = body;
  if (
    typeof id !== 'string' ||
    !id ||
    typeof server_id !== 'string' ||
    !server_id ||
    typeof challenge !== 'string' ||
    !challenge ||
    typeof expires_at !== 'number' ||
    !Number.isSafeInteger(expires_at)
  )
    return undefined;
  return { id, server_id, challenge, expires_at };
}
