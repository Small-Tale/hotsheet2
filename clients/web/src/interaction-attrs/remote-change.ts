import { attr } from 'kerfjs';
import { action } from 'kerfjs/actions';

/**
 * Project Settings › Remote changes (HS2-9DHKTF): the heading's Add Connection…, Bind Source…, each
 * row's "…" menu, and the dialog. Menu items carry `data-remote-change-connection`, or a binding's
 * `data-remote-change-source`, `data-remote-change-connection` and `data-remote-change-channel`.
 */
export const REMOTE_CHANGE_ACTIONS = {
  addRemoteChangeConnection: action('add-remote-change-connection'),
  bindRemoteChangeSource: action('bind-remote-change-source'),
  testRemoteChangeConnection: action('test-remote-change-connection'),
  storeRemoteChangeCredential: action('store-remote-change-credential'),
  removeRemoteChangeConnection: action('remove-remote-change-connection'),
  unbindRemoteChangeSource: action('unbind-remote-change-source'),
  submitRemoteChangeDialog: action('submit-remote-change-dialog'),
  cancelRemoteChangeDialog: action('cancel-remote-change-dialog'),
  retryRemoteChange: action('retry-remote-change'),
} as const;

export const REMOTE_CHANGE_TARGETS = {
  dialog: attr('data-dialog-component', 'remote-change-dialog'),
  /** The Service and Source selects, whose choice swaps or prefills the dialog's fields. */
  plugin: attr('name', 'remote-change-plugin'),
  source: attr('name', 'remote-change-source'),
} as const;
