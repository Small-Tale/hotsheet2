import { action } from 'kerfjs/actions';

/**
 * `data-action` specs for the settings scope chip (HS2-8D5S9E): move a setting to another scope from
 * its menu, or Reset it so a wider scope or the built-in default applies. Markup spreads `.attrs`;
 * `components/setting-scope-control-interactions.ts` registers `.selector`.
 */
export const SETTINGS_SCOPE_ACTIONS = {
  moveSettingScope: action('move-setting-scope'),
  resetSettingScope: action('reset-setting-scope'),
} as const;
