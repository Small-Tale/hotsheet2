import { attr } from 'kerfjs';
import { action } from 'kerfjs/actions';

/**
 * Project Settings › Claim backends (HS2-VXGJTD): the heading's Add Backend…, the bindings' Bind
 * Namespace… and Bind Source…, each row's "…" menu, and the dialog. Menu items carry
 * `data-claim-scope` and `data-claim-backend`, `data-claim-namespace` or `data-claim-source`.
 */
export const CLAIM_BACKEND_ACTIONS = {
  addClaimBackend: action('add-claim-backend'),
  bindClaimNamespace: action('bind-claim-namespace'),
  bindClaimSource: action('bind-claim-source'),
  testClaimBackend: action('test-claim-backend'),
  generateClaimBackendKey: action('generate-claim-backend-key'),
  importClaimBackendKey: action('import-claim-backend-key'),
  removeClaimBackend: action('remove-claim-backend'),
  unbindClaimNamespace: action('unbind-claim-namespace'),
  unbindClaimSource: action('unbind-claim-source'),
  submitClaimBackendDialog: action('submit-claim-backend-dialog'),
  cancelClaimBackendDialog: action('cancel-claim-backend-dialog'),
  retryClaimBackends: action('retry-claim-backends'),
} as const;

export const CLAIM_BACKEND_TARGETS = {
  dialog: attr('data-dialog-component', 'claim-backend-dialog'),
  /** The Kind and Scope selects, whose choice swaps the dialog's fields. */
  kind: attr('name', 'claim-backend-kind'),
  scope: attr('name', 'claim-backend-scope'),
  /**
   * HS2-5787EC: every dialog field whose change the draft keeps, so a re-render (for example across
   * the phone breakpoint) never reverts a choice. The imported key is read once on submit and is
   * never kept, so it is left out.
   */
  draftField: {
    selector: '[name^="claim-backend-"]:not([name="claim-backend-key-value"])',
  },
} as const;
