import './remote-auth-screen.css';

import type { BrowserPairing, RemoteAuthMode } from '../remote-auth-client';

const COPY: Record<RemoteAuthMode, { title: string; detail: string }> = {
  pair: {
    title: 'Pair this browser with Hot Sheet',
    detail: 'The owner approves this browser on the host Mac. Approval gives this browser a revocable session.',
  },
  expired: {
    title: 'This browser’s approval expired',
    detail:
      'An approval lasts 90 days, or 30 days without use. Renew asks the host to approve this browser again; it keeps its name, access and settings.',
  },
  'renewal-requested': {
    title: 'Renewal requested',
    detail:
      'Approve it on the host in Settings → Devices, or on the host Mac run hotsheet-cli remote sessions renew with this device’s id, then choose Check Again.',
  },
  revoked: {
    title: 'This browser’s access was revoked',
    detail: 'The host removed this browser’s approval. Request access to pair it again.',
  },
  unreachable: {
    title: 'Hot Sheet is not answering',
    detail:
      'The host did not answer. It may be restarting. This browser’s approval is unchanged; Hot Sheet checks again when you return to this page, or choose Try Again.',
  },
};

export function RemoteAuthScreen({
  label,
  pairing,
  message,
  busy,
  mode = 'pair',
}: {
  label: string;
  pairing: BrowserPairing | undefined;
  message: string;
  busy: boolean;
  mode?: RemoteAuthMode;
}) {
  const pairs = mode === 'pair' || mode === 'revoked',
    copy = pairing ? COPY.pair : COPY[mode];
  return (
    <main class="remote-auth-screen" data-component="remote-auth-screen" data-remote-auth-mode={mode}>
      <section class="remote-auth-screen__card" aria-labelledby="remote-auth-title">
        <p class="remote-auth-screen__eyebrow">Remote access</p>
        <h1 id="remote-auth-title">{copy.title}</h1>
        <p>{copy.detail}</p>
        {!pairs && !pairing ? null : !pairing ? (
          <label class="remote-auth-screen__field">
            Device name
            <input name="device-label" autocomplete="off" maxLength={80} value={label} />
          </label>
        ) : (
          <div class="remote-auth-screen__request" role="status">
            <p>
              <strong>Request ID</strong> <code>{pairing.id}</code>
            </p>
            <p>
              <strong>Server ID</strong> <code>{pairing.server_id}</code>
            </p>
            <p>
              Approve the request from Settings → Devices on the host or on an administrator device, or on the host Mac
              run <code>hotsheet-cli remote sessions status</code>, verify both IDs and the device name, then approve
              it. This request expires in 15 minutes.
            </p>
          </div>
        )}
        {message && (
          <p class="remote-auth-screen__message" role="alert">
            {message}
          </p>
        )}
        <div class="remote-auth-screen__actions">
          {mode === 'expired' && !pairing ? (
            <>
              <button type="button" data-remote-action="renew" disabled={busy}>
                Renew
              </button>
              <button type="button" data-remote-action="pair-new" disabled={busy}>
                Pair as a New Device
              </button>
            </>
          ) : mode === 'renewal-requested' && !pairing ? (
            <button type="button" data-remote-action="check" disabled={busy}>
              Check Again
            </button>
          ) : mode === 'unreachable' && !pairing ? (
            <button type="button" data-remote-action="check" disabled={busy}>
              Try Again
            </button>
          ) : !pairing ? (
            <button type="button" data-remote-action="request" disabled={busy}>
              Request Access
            </button>
          ) : (
            <>
              <button type="button" data-remote-action="continue" disabled={busy}>
                Continue After Approval
              </button>
              <button type="button" data-remote-action="restart" disabled={busy}>
                Start Again
              </button>
            </>
          )}
        </div>
      </section>
    </main>
  );
}
