import { describe, expect, it, vi } from 'vitest';

import { wireRemoteChangeSettings } from './remote-change-settings-interactions';

describe('wireRemoteChangeSettings (HS2-9DHKTF)', () => {
  it('routes each control to its binding with the row’s connection or binding key', () => {
    document.body.innerHTML = `
      <button data-action="add-remote-change-connection"></button>
      <button data-action="bind-remote-change-source"></button>
      <button data-action="test-remote-change-connection" data-remote-change-connection="hints"></button>
      <button data-action="store-remote-change-credential" data-remote-change-connection="hints"></button>
      <button data-action="remove-remote-change-connection" data-remote-change-connection="old"></button>
      <button data-action="unbind-remote-change-source" data-remote-change-source="store:abc"
        data-remote-change-connection="hints" data-remote-change-channel="tickets"></button>
      <button data-action="unbind-remote-change-source" data-remote-change-source="store:abc"></button>
      <button data-action="test-remote-change-connection"></button>
      <button data-action="cancel-remote-change-dialog"></button>
      <button data-action="retry-remote-change"></button>
      <form data-action="submit-remote-change-dialog">
        <select name="remote-change-plugin"><option value="ably" selected></option></select>
        <select name="remote-change-source"><option value="store:abc" selected></option></select>
        <input name="remote-change-channel" value="tickets">
      </form>`;
    const bindings = {
      open: vi.fn(),
      test: vi.fn(),
      remove: vi.fn(),
      unbind: vi.fn(),
      changeDraft: vi.fn(),
      submit: vi.fn(),
      cancel: vi.fn(),
      retry: vi.fn(),
    };
    const dispose = wireRemoteChangeSettings(document.body, bindings);
    for (const button of document.querySelectorAll('button')) button.click();
    expect(bindings.open.mock.calls).toEqual([['add'], ['bind'], ['credential', 'hints']]);
    // A control without its row's data does nothing.
    expect(bindings.test.mock.calls).toEqual([['hints']]);
    expect(bindings.remove.mock.calls).toEqual([['old']]);
    expect(bindings.unbind.mock.calls).toEqual([[{ source: 'store:abc', connection: 'hints', channel: 'tickets' }]]);
    expect(bindings.cancel).toHaveBeenCalledTimes(1);
    expect(bindings.retry).toHaveBeenCalledTimes(1);
    const formElement = document.querySelector('form')!;
    for (const select of formElement.querySelectorAll('select'))
      select.dispatchEvent(new Event('change', { bubbles: true }));
    expect(bindings.changeDraft).toHaveBeenCalledTimes(2);
    // Typing in another field is never a draft change (HS2-RE1PS6).
    formElement.querySelector('input')!.dispatchEvent(new Event('change', { bubbles: true }));
    expect(bindings.changeDraft).toHaveBeenCalledTimes(2);
    const submitted = new Event('submit', { bubbles: true, cancelable: true });
    formElement.dispatchEvent(submitted);
    expect(submitted.defaultPrevented).toBe(true);
    expect(bindings.submit).toHaveBeenCalledTimes(1);
    expect((bindings.submit.mock.calls[0]?.[0] as FormData).get('remote-change-channel')).toBe('tickets');
    dispose();
    (document.querySelector('[data-action="add-remote-change-connection"]') as HTMLButtonElement).click();
    expect(bindings.open).toHaveBeenCalledTimes(3);
  });
});
