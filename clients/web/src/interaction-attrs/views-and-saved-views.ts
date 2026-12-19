import { attr } from 'kerfjs';
import { action } from 'kerfjs/actions';

/**
 * `data-action` specs: ticket views and saved views.
 * Markup spreads `.attrs`; the delegated handlers in
 * `interactions/views-and-saved-views.ts` register `.selector`.
 */
export const VIEWS_AND_SAVED_VIEWS_ACTIONS = {
  selectView: action('select-view'),
  addView: action('add-view'),
  openSavedViewMenu: action('open-saved-view-menu'),
  editSavedView: action('edit-saved-view'),
  deleteSavedView: action('delete-saved-view'),
  saveSavedView: action('save-saved-view'),
  cancelSavedView: action('cancel-saved-view'),
  confirmDeleteSavedView: action('confirm-delete-saved-view'),
  cancelDeleteSavedView: action('cancel-delete-saved-view'),
  refreshProviderQueue: action('refresh-provider-queue'),
  /** HS2-CPBSG9: the Workers status strip's "N past" toggle. */
  togglePastWorkers: action('toggle-past-workers'),
  /** HS2-F27PB6: a worker card's location opens its scoped Git status dialog. */
  openWorkerGitStatus: action('open-worker-git-status'),
  refreshWorkerGitStatus: action('refresh-worker-git-status'),
  /** HS2-15VJSS: the Release Train block's Depart Now; the block's `data-train-source` names the pool. */
  departReleaseTrain: action('depart-release-train'),
} as const;

/**
 * Other delegated targets (components, named fields, flags) for
 * ticket views and saved views.
 * Markup spreads `.attrs` where it renders a literal; handlers use `.selector`.
 */
export const VIEWS_AND_SAVED_VIEWS_TARGETS = {
  ticketSelectionRoot: attr('data-ticket-selection-root', 'true'),
  providerQueueSource: attr('data-provider-queue-source', 'true'),
  savedViewNameField: attr('name', 'saved-view-name'),
  savedViewDialog: attr('data-dialog-component', 'saved-view-dialog'),
  savedViewDeleteDialog: attr('data-dialog-component', 'saved-view-delete-dialog'),
} as const;
