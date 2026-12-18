import { expect, it, vi } from 'vitest';

import { createBrowserToastClearance, TOAST_CLEARANCE_PROPERTY } from './toast-clearance';

it('tracks a conflict that opens under a pending compact reader toast (HS2-TDXW0B)', async () => {
  const fixture = document.createElement('div');
  fixture.innerHTML = `
    <div id="app-compact-navigation"><div data-nav-active="true"><div data-reader-part="content"
      data-reader-active="true"></div></div></div>
    <div id="test-toast-stack"><div>1 attachment added.</div></div>`;
  document.body.append(fixture);
  const reader = fixture.querySelector<HTMLElement>('[data-reader-part="content"]')!;
  const stack = fixture.querySelector<HTMLElement>('#test-toast-stack')!;
  const item = stack.firstElementChild!;
  const adjustment = () => stack.style.getPropertyValue(TOAST_CLEARANCE_PROPERTY);
  const viewport = window.innerHeight;
  vi.spyOn(item, 'getBoundingClientRect').mockImplementation(
    () => new DOMRect(12, viewport - 68 - (parseInt(adjustment(), 10) || 0), 360, 56),
  );
  let pendingFrame: FrameRequestCallback | undefined;
  const request = vi.spyOn(window, 'requestAnimationFrame').mockImplementation((callback) => {
    pendingFrame = callback;
    return 1;
  });
  const cancel = vi.spyOn(window, 'cancelAnimationFrame').mockImplementation(() => {});
  const layout = () => {
    const callback = pendingFrame;
    pendingFrame = undefined;
    callback?.(0);
  };

  const clearance = createBrowserToastClearance(
    stack,
    () => null,
    () => item as HTMLElement,
  );
  try {
    clearance.track();
    expect(adjustment()).toBe('');

    const card = document.createElement('section');
    card.dataset.component = 'ticket-field-conflict';
    const choice = document.createElement('button');
    choice.dataset.action = 'accept-remote-ticket-field';
    card.append(choice);
    let top = -20;
    vi.spyOn(card, 'getClientRects').mockReturnValue({ length: 1 } as DOMRectList);
    vi.spyOn(card, 'getBoundingClientRect').mockImplementation(
      () => new DOMRect(16, top, 358, Math.max(30, viewport - 20 - top)),
    );
    vi.spyOn(choice, 'getBoundingClientRect').mockReturnValue(new DOMRect(28, viewport - 52, 105, 36));
    reader.append(card);
    await Promise.resolve();
    layout();
    expect(adjustment()).toBe('52px');

    top = viewport + 10;
    reader.dispatchEvent(new Event('scroll'));
    layout();
    expect(adjustment()).toBe('');

    reader.dispatchEvent(new Event('scroll'));
    clearance.stop();
    expect(cancel).toHaveBeenCalledWith(1);
    request.mockClear();
    reader.dispatchEvent(new Event('scroll'));
    card.remove();
    await Promise.resolve();
    expect(request).not.toHaveBeenCalled();
  } finally {
    clearance.stop();
    fixture.remove();
    vi.restoreAllMocks();
  }
});
