import { afterEach, expect, it, vi } from 'vitest';

import { resetBrowserSessionGrants } from './client-origin';
import { ensureRemoteBrowserSession } from './remote-browser-session';

const requestAccess = () => document.querySelector<HTMLButtonElement>('[data-remote-action="request"]');
const continueAfterApproval = () => document.querySelector<HTMLButtonElement>('[data-remote-action="continue"]');
const alertText = () => document.querySelector('[role="alert"]')?.textContent.trim();
const waitForIdle = () =>
  vi.waitFor(
    () => {
      expect(document.querySelector('[data-remote-action]:disabled')).toBeNull();
    },
    { timeout: 1_000 },
  );

afterEach(() => {
  resetBrowserSessionGrants();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  document.head.querySelector('meta[name="hotsheet-browser-auth"]')?.remove();
  document.body.replaceChildren();
});

it('HS2-Y38B9H keeps Request Access usable after malformed pairing success and preserves the approved flow', async () => {
  const mode = document.createElement('meta');
  mode.name = 'hotsheet-browser-auth';
  mode.content = 'remote';
  document.head.append(mode);
  const root = document.createElement('main');
  root.id = 'app';
  document.body.append(root);
  const listen = vi.spyOn(window, 'addEventListener');
  const fetcher = vi
    .fn<typeof fetch>()
    .mockResolvedValueOnce(Response.json({}, { status: 401 }))
    .mockResolvedValueOnce(Response.json({ id: 'synthetic-incomplete' }, { status: 201 }))
    .mockResolvedValueOnce(Response.json({}, { status: 429 }))
    .mockResolvedValueOnce(
      Response.json(
        {
          id: 'synthetic-request',
          server_id: 'synthetic-host',
          challenge: 'synthetic-challenge',
          expires_at: 1_800_000_000,
          future_field: true,
        },
        { status: 201 },
      ),
    )
    .mockResolvedValueOnce(Response.json({ local: false, admin: false }));
  vi.stubGlobal('fetch', fetcher);

  const session = ensureRemoteBrowserSession();
  try {
    await vi.waitFor(
      () => {
        expect(requestAccess()).toBeInstanceOf(HTMLButtonElement);
      },
      { timeout: 1_000 },
    );
    const label = root.querySelector<HTMLInputElement>('input[name="device-label"]');
    if (!label) throw new Error('The device name input did not mount.');
    label.value = '  Synthetic browser  ';
    label.dispatchEvent(new Event('input', { bubbles: true }));

    requestAccess()?.click();
    await waitForIdle();
    expect(alertText()).toBe('Could not request access.');
    expect(requestAccess()?.disabled).toBe(false);
    expect(continueAfterApproval()).toBeNull();

    requestAccess()?.click();
    await waitForIdle();
    expect(alertText()).toBe('Too many requests. Wait a minute and try again.');
    expect(requestAccess()?.disabled).toBe(false);

    requestAccess()?.click();
    await waitForIdle();
    expect(alertText()).toBeUndefined();
    expect([...root.querySelectorAll('[role="status"] code')].map((node) => node.textContent)).toEqual([
      'synthetic-request',
      'synthetic-host',
      'hotsheet-cli remote sessions status',
    ]);
    expect(continueAfterApproval()?.disabled).toBe(false);
    continueAfterApproval()?.click();
    await expect(session).resolves.toBe(true);

    const pair = {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ label: 'Synthetic browser' }),
      // HS2-D2J7X7: the screen's requests abort when it finishes.
      signal: expect.any(AbortSignal) as AbortSignal,
    };
    expect(fetcher.mock.calls).toEqual([
      ['/__hotsheet/remote-auth/me', { credentials: 'same-origin' }],
      ['/__hotsheet/remote-auth/pair', pair],
      ['/__hotsheet/remote-auth/pair', pair],
      ['/__hotsheet/remote-auth/pair', pair],
      [
        '/__hotsheet/remote-auth/redeem',
        { ...pair, body: JSON.stringify({ id: 'synthetic-request', challenge: 'synthetic-challenge' }) },
      ],
    ]);
  } finally {
    for (const [type, listener] of listen.mock.calls)
      if (type === 'focus' || type === 'online') window.removeEventListener(type, listener);
  }
}, 6_000);
