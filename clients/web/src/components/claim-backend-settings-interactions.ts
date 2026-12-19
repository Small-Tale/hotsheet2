import { delegate } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { ClaimBackendDialogKind } from '../claim-backends-model';
import type { ClaimBackendScopeName } from '../claim-backends-response-schema';
import { CLAIM_BACKEND_ACTIONS, CLAIM_BACKEND_TARGETS } from '../interaction-attrs/claim-backends';

/** What Project Settings › Claim backends does for each action (HS2-VXGJTD). */
export interface ClaimBackendSettingsBindings {
  open(kind: ClaimBackendDialogKind, configuration?: string): void;
  test(id: string): void;
  generateKey(id: string): void;
  remove(scope: ClaimBackendScopeName, id: string): void;
  unbindNamespace(scope: ClaimBackendScopeName, namespace: string): void;
  unbindSource(scope: ClaimBackendScopeName, source: string): void;
  /** A dialog field changed: keep the draft current so a re-render never reverts it (HS2-5787EC). */
  changeDraft(form: FormData): void;
  submit(form: FormData): void;
  cancel(): void;
  retry(): void;
}

/** The scope and name a menu item carries. */
function rowOf(target: Element, name: 'claimBackend' | 'claimNamespace' | 'claimSource') {
  const item = target.closest<HTMLElement>('[data-claim-scope]');
  const value = item?.dataset[name];
  const scope: ClaimBackendScopeName = item?.dataset.claimScope === 'machine' ? 'machine' : 'project';
  return value ? { scope, value } : undefined;
}

/**
 * Wire Project Settings › Claim backends (HS2-VXGJTD): Add Backend…, Bind Namespace…, Bind Source…,
 * each row's "…" menu, and the dialog. Shared by the app and its UX demo; returns a disposer.
 */
export function wireClaimBackendSettings(root: HTMLElement, bindings: ClaimBackendSettingsBindings): () => void {
  const lifetime = createScope();
  const click = (selector: string, run: (target: Element) => void) => {
    lifetime.add(
      delegate(root, 'click', selector, (_event, target) => {
        run(target);
      }),
    );
  };
  const row = (
    selector: string,
    name: 'claimBackend' | 'claimNamespace' | 'claimSource',
    run: (scope: ClaimBackendScopeName, value: string) => void,
  ) => {
    click(selector, (target) => {
      const found = rowOf(target, name);
      if (found) run(found.scope, found.value);
    });
  };
  click(CLAIM_BACKEND_ACTIONS.addClaimBackend.selector, () => {
    bindings.open('add');
  });
  click(CLAIM_BACKEND_ACTIONS.bindClaimNamespace.selector, () => {
    bindings.open('bind-namespace');
  });
  click(CLAIM_BACKEND_ACTIONS.bindClaimSource.selector, () => {
    bindings.open('bind-source');
  });
  row(CLAIM_BACKEND_ACTIONS.testClaimBackend.selector, 'claimBackend', (_scope, id) => {
    bindings.test(id);
  });
  row(CLAIM_BACKEND_ACTIONS.generateClaimBackendKey.selector, 'claimBackend', (_scope, id) => {
    bindings.generateKey(id);
  });
  row(CLAIM_BACKEND_ACTIONS.importClaimBackendKey.selector, 'claimBackend', (_scope, id) => {
    bindings.open('import-key', id);
  });
  row(CLAIM_BACKEND_ACTIONS.removeClaimBackend.selector, 'claimBackend', (scope, id) => {
    bindings.remove(scope, id);
  });
  row(CLAIM_BACKEND_ACTIONS.unbindClaimNamespace.selector, 'claimNamespace', (scope, namespace) => {
    bindings.unbindNamespace(scope, namespace);
  });
  row(CLAIM_BACKEND_ACTIONS.unbindClaimSource.selector, 'claimSource', (scope, source) => {
    bindings.unbindSource(scope, source);
  });
  click(CLAIM_BACKEND_ACTIONS.cancelClaimBackendDialog.selector, () => {
    bindings.cancel();
  });
  click(CLAIM_BACKEND_ACTIONS.retryClaimBackends.selector, () => {
    bindings.retry();
  });
  // HS2-5787EC: every field, not only Kind and Scope, so a re-render projects the person's choices.
  lifetime.add(
    delegate(root, 'change', CLAIM_BACKEND_TARGETS.draftField.selector, (_event, target) => {
      const form = target.closest('form');
      if (form) bindings.changeDraft(new FormData(form));
    }),
  );
  lifetime.add(
    delegate(root, 'submit', CLAIM_BACKEND_ACTIONS.submitClaimBackendDialog.selector, (event, target) => {
      event.preventDefault();
      bindings.submit(new FormData(target as HTMLFormElement));
    }),
  );
  lifetime.add(
    delegate(root, 'kui-request-close', CLAIM_BACKEND_TARGETS.dialog.selector, (event, target) => {
      if (event.target !== target) return;
      bindings.cancel();
    }),
  );
  return () => {
    lifetime.dispose();
  };
}
