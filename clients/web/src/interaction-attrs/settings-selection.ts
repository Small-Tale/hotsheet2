import { attr } from 'kerfjs';
import { action } from 'kerfjs/actions';

/**
 * Selectable settings collections (HS2-BR75V8, HS2-D66S3D): a row's selection click, and the workspace
 * toolbar's "…" when it acts on the current settings page's selection. Rows carry their page as
 * `data-settings-page` and their id as `data-settings-item-id`;
 * `components/settings-selection-interactions.ts` registers the selectors.
 */
export const SETTINGS_SELECTION_ACTIONS = {
  selectSettingsItem: action('select-settings-item'),
  openSettingsSelectionActions: action('open-settings-selection-actions'),
} as const;

/** Other delegated targets of selectable settings collections. */
export const SETTINGS_SELECTION_TARGETS = {
  /** One selectable row; right-click and the keyboard menu key open the page's selection menu on it. */
  item: attr('data-settings-selectable', 'true'),
} as const;
