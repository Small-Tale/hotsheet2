import { attr } from 'kerfjs';
import { action } from 'kerfjs/actions';

/**
 * `data-action` specs: terminal tiles, the terminal drawer, visibility groups, and project close.
 * Markup spreads `.attrs`; the delegated handlers in
 * `interactions/terminals.ts` register `.selector`.
 */
export const TERMINALS_ACTIONS = {
  exitTerminalFocusMode: action('exit-terminal-focus-mode'),
  zoomTerminalGrid: action('zoom-terminal-grid'),
  toggleTerminalGridFullscreen: action('toggle-terminal-grid-fullscreen'),
  previewTerminal: action('preview-terminal'),
  openTerminalContextMenu: action('open-terminal-context-menu'),
  dismissMagnifiedTerminal: action('dismiss-magnified-terminal'),
  closeMagnifiedTerminal: action('close-magnified-terminal'),
  toggleTerminalModifier: action('toggle-terminal-modifier'),
  toggleTerminalFunctionRow: action('toggle-terminal-function-row'),
  sendTerminalKey: action('send-terminal-key'),
  copyTerminalText: action('copy-terminal-text'),
  copyTerminalSelection: action('copy-terminal-selection'),
  pasteTerminalText: action('paste-terminal-text'),
  prepareTerminalText: action('prepare-terminal-text'),
  discardTerminalBulkInput: action('discard-terminal-bulk-input'),
  saveTerminalBulkInput: action('save-terminal-bulk-input'),
  sendTerminalBulkInput: action('send-terminal-bulk-input'),
  clearTerminal: action('clear-terminal'),
  /** The drawer's terminal search match count, which steps to the next match (HS2-M5QPED). */
  nextTerminalSearchMatch: action('next-terminal-search-match'),
  /** The phone search bar's Previous Match (HS2-7HPXCY). */
  previousTerminalSearchMatch: action('previous-terminal-search-match'),
  /** Phone Search (rail and full-screen controls): the full-screen terminal with its search bar (HS2-7HPXCY). */
  openTerminalFocusSearch: action('open-terminal-focus-search'),
  confirmTerminalCopy: action('confirm-terminal-copy'),
  closeTerminalCopy: action('close-terminal-copy'),
  submitTerminalPaste: action('submit-terminal-paste'),
  cancelTerminalPaste: action('cancel-terminal-paste'),
  cycleMobileTerminalColumns: action('cycle-mobile-terminal-columns'),
  hideDashboardTerminal: action('hide-dashboard-terminal'),
  clearTerminalHalt: action('clear-terminal-halt'),
  /** HS2-H3S7YQ: a tile menu's Receive / Stop Receiving Feedback Notifications. */
  setFeedbackPrimary: action('set-feedback-primary'),
  openTerminalVisibility: action('open-terminal-visibility'),
  selectTerminalVisibilityTab: action('select-terminal-visibility-tab'),
  addTerminalVisibilityGroup: action('add-terminal-visibility-group'),
  renameTerminalVisibilityGroup: action('rename-terminal-visibility-group'),
  removeTerminalVisibilityGroup: action('remove-terminal-visibility-group'),
  submitTerminalVisibilityName: action('submit-terminal-visibility-name'),
  cancelTerminalVisibilityName: action('cancel-terminal-visibility-name'),
  toggleTerminalVisibility: action('toggle-terminal-visibility'),
  toggleTerminalVisibilityType: action('toggle-terminal-visibility-type'),
  toggleTerminalVisibilityProject: action('toggle-terminal-visibility-project'),
  toggleTerminalVisibilityShowMinimized: action('toggle-terminal-visibility-show-minimized'),
  openTerminalProject: action('open-terminal-project'),
  openGridAiChat: action('open-grid-ai-chat'),
  toggleTerminalDrawer: action('toggle-terminal-drawer'),
  toggleTerminalDrawerMaximize: action('toggle-terminal-drawer-maximize'),
  selectDrawerItem: action('select-drawer-item'),
  retryFailedDrawerTab: action('retry-failed-drawer-tab'),
  closeFailedDrawerTab: action('close-failed-drawer-tab'),
  createTerminalDrawerItem: action('create-terminal-drawer-item'),
  openSavedConversation: action('open-saved-conversation'),
  createProjectTerminal: action('create-project-terminal'),
  closeProjectTab: action('close-project-tab'),
  minimizeProjectTab: action('minimize-project-tab'),
  restoreMinimizedProject: action('restore-minimized-project'),
  /** Project Settings' Close Project… runs the tab close flow for the selected project (HS2-C7GMQN). */
  closeProjectFromSettings: action('close-project-from-settings'),
  selectProjectCloseResource: action('select-project-close-resource'),
  cancelProjectClose: action('cancel-project-close'),
  confirmCloseProject: action('confirm-close-project'),
  closeAllProjectResources: action('close-all-project-resources'),
  closeTerminalTab: action('close-terminal-tab'),
  closeAiChatTab: action('close-ai-chat-tab'),
  renameTerminalForm: action('rename-terminal-form'),
  cancelTerminalRename: action('cancel-terminal-rename'),
  resetTerminalRename: action('reset-terminal-rename'),
} as const;

/**
 * Other delegated targets (components, named fields, flags) for
 * terminal tiles, the terminal drawer, visibility groups, and project close.
 * Markup spreads `.attrs` where it renders a literal; handlers use `.selector`.
 */
export const TERMINALS_TARGETS = {
  terminalTile: attr('data-component', 'terminal-tile'),
  terminalKeyBar: attr('data-component', 'terminal-key-bar'),
  terminalCopyDialog: attr('data-dialog-component', 'terminal-copy-dialog'),
  terminalPasteDialog: attr('data-dialog-component', 'terminal-paste-dialog'),
  terminalBulkInputDialog: attr('data-dialog-component', 'terminal-bulk-input-dialog'),
  terminalBulkInputField: attr('name', 'terminal-bulk-input'),
  terminalEditMenu: attr('data-context-menu', 'terminal-edit'),
  terminalViewport: attr('data-component', 'terminal-viewport'),
  /** The drawer's terminal search editor (HS2-TWZSZF). */
  terminalSearchEditor: attr('data-search-field-editor', 'terminal-search'),
  terminalVisibilityGroupField: attr('name', 'terminal-visibility-group'),
  workspaceChatTile: attr('data-component', 'workspace-chat-tile'),
  projectCloseDialog: attr('data-dialog-component', 'project-close-dialog'),
} as const;
