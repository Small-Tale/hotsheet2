import { describe, expect, it, vi } from 'vitest';

import { wireClaimBackendSettings } from './claim-backend-settings-interactions';

describe('wireClaimBackendSettings (HS2-VXGJTD)', () => {
  it('routes each control to its binding with the row’s scope and name', () => {
    document.body.innerHTML = `
      <button data-action="add-claim-backend"></button>
      <button data-action="bind-claim-namespace"></button>
      <button data-action="bind-claim-source"></button>
      <button data-action="test-claim-backend" data-claim-scope="machine" data-claim-backend="box"></button>
      <button data-action="generate-claim-backend-key" data-claim-scope="project" data-claim-backend="team"></button>
      <button data-action="import-claim-backend-key" data-claim-scope="project" data-claim-backend="team"></button>
      <button data-action="remove-claim-backend" data-claim-scope="machine" data-claim-backend="box"></button>
      <button data-action="unbind-claim-namespace" data-claim-scope="machine" data-claim-namespace="shared"></button>
      <button data-action="unbind-claim-source" data-claim-scope="project" data-claim-source="store:abc"></button>
      <button data-action="cancel-claim-backend-dialog"></button>
      <button data-action="retry-claim-backends"></button>
      <form data-action="submit-claim-backend-dialog"><select name="claim-backend-kind"><option value="local" selected></option></select><select name="claim-backend-offline"><option value="provisional" selected></option></select><input name="claim-backend-key-value"></form>`;
    const bindings = {
      open: vi.fn(),
      test: vi.fn(),
      generateKey: vi.fn(),
      remove: vi.fn(),
      unbindNamespace: vi.fn(),
      unbindSource: vi.fn(),
      changeDraft: vi.fn(),
      submit: vi.fn(),
      cancel: vi.fn(),
      retry: vi.fn(),
    };
    const dispose = wireClaimBackendSettings(document.body, bindings);
    for (const button of document.querySelectorAll('button')) button.click();
    expect(bindings.open.mock.calls).toEqual([['add'], ['bind-namespace'], ['bind-source'], ['import-key', 'team']]);
    expect(bindings.test).toHaveBeenCalledWith('box');
    expect(bindings.generateKey).toHaveBeenCalledWith('team');
    expect(bindings.remove).toHaveBeenCalledWith('machine', 'box');
    expect(bindings.unbindNamespace).toHaveBeenCalledWith('machine', 'shared');
    expect(bindings.unbindSource).toHaveBeenCalledWith('project', 'store:abc');
    expect(bindings.cancel).toHaveBeenCalledTimes(1);
    expect(bindings.retry).toHaveBeenCalledTimes(1);
    const formElement = document.querySelector('form')!;
    formElement.querySelector('select')!.dispatchEvent(new Event('change', { bubbles: true }));
    expect(bindings.changeDraft).toHaveBeenCalledTimes(1);
    // HS2-5787EC: When Unreachable updates the draft too; the imported key never does.
    formElement.querySelector('[name="claim-backend-offline"]')!.dispatchEvent(new Event('change', { bubbles: true }));
    expect(bindings.changeDraft).toHaveBeenCalledTimes(2);
    expect((bindings.changeDraft.mock.calls[1]![0] as FormData).get('claim-backend-offline')).toBe('provisional');
    formElement
      .querySelector('[name="claim-backend-key-value"]')!
      .dispatchEvent(new Event('change', { bubbles: true }));
    expect(bindings.changeDraft).toHaveBeenCalledTimes(2);
    formElement.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
    expect(bindings.submit).toHaveBeenCalledTimes(1);
    dispose();
    (document.querySelector('[data-action="add-claim-backend"]') as HTMLButtonElement).click();
    expect(bindings.open).toHaveBeenCalledTimes(4);
  });
});
