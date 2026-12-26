import { attr } from 'kerfjs';
import { action } from 'kerfjs/actions';

/**
 * `data-action` specs: commands, AI drive options, conversations, and command settings.
 * Markup spreads `.attrs`; the delegated handlers in
 * `interactions/commands-and-ai.ts` register `.selector`.
 */
export const COMMANDS_AND_AI_ACTIONS = {
  /** Project Settings › AI tools: a backup row's "…" Remove, and the header "+" and dialog (HS2-83KTJF, HS2-CKEHAW). */
  removeAiBackup: action('remove-ai-backup'),
  openAiBackupDialog: action('open-ai-backup-dialog'),
  addAiBackup: action('add-ai-backup'),
  closeAiBackupDialog: action('close-ai-backup-dialog'),
  toggleCommandGroup: action('toggle-command-group'),
  toggleCommandSection: action('toggle-command-section'),
  /** The project sidebar Live section's compact/detail switch (HS2-F788GW). */
  /** The Live section context menu's Clear CI Status for a run shown as unknown (HS2-7PSBHQ). */
  clearLiveCi: action('clear-live-ci'),
  /** A compact Live CI chip whose run has a page: open it in the browser (HS2-P46CQ5). */
  toggleDrive: action('toggle-drive'),
  toggleDriveOptions: action('toggle-drive-options'),
  selectDriveDefault: action('select-drive-default'),
  selectDriveTool: action('select-drive-tool'),
  selectDriveModel: action('select-drive-model'),
  openDriveManualModel: action('open-drive-manual-model'),
  selectDriveEffort: action('select-drive-effort'),
  openConversation: action('open-conversation'),
  saveConversation: action('save-conversation'),
  pickConversationMessage: action('pick-conversation-message'),
  copyConversationSelection: action('copy-conversation-selection'),
  downloadConversationSelection: action('download-conversation-selection'),
  clearConversationSelection: action('clear-conversation-selection'),
  toggleConversationActivity: action('toggle-conversation-activity'),
  submitConversationExport: action('submit-conversation-export'),
  sendConversationTurn: action('send-conversation-turn'),
  stopConversation: action('stop-conversation'),
  selectConversationProvider: action('select-conversation-provider'),
  /** HS2-NAR3Y0: continue a chat whose provider is at its limit on the next available one. */
  continueConversationElsewhere: action('continue-conversation-elsewhere'),
  selectConversationModel: action('select-conversation-model'),
  selectConversationEffort: action('select-conversation-effort'),
  selectConversationPermissionMode: action('select-conversation-permission-mode'),
  openConversationManualModel: action('open-conversation-manual-model'),
  rateAiContent: action('rate-ai-content'),
  submitAiFeedback: action('submit-ai-feedback'),
  cancelAiFeedback: action('cancel-ai-feedback'),
  runCommand: action('run-command'),
  dismissCommandDialog: action('dismiss-command-dialog'),
  confirmStopCommand: action('confirm-stop-command'),
  editCommandSetting: action('edit-command-setting'),
  addCommandSetting: action('add-command-setting'),
  closeCommandEditor: action('close-command-editor'),
  deleteCommandSetting: action('delete-command-setting'),
  addCommandGroup: action('add-command-group'),
  /** Settings → Commands: retry the project's failed first command settings read (HS2-BZKTDC). */
  retryCommandSettingsLoad: action('retry-command-settings-load'),
  deleteCommandGroup: action('delete-command-group'),
  selectCommandIcon: action('select-command-icon'),
  selectCommandColor: action('select-command-color'),
  selectCommandAiDefault: action('select-command-ai-default'),
  selectCommandAiTool: action('select-command-ai-tool'),
  selectCommandAiModel: action('select-command-ai-model'),
  selectCommandAiEffort: action('select-command-ai-effort'),
  openCommandManualModel: action('open-command-manual-model'),
  openCommandSchedule: action('open-command-schedule'),
  /** The Edit Command dialog's "Show in sidebar while scheduled" switch (HS2-MA31ZN). */
  toggleCommandShowWhenScheduled: action('toggle-command-show-when-scheduled'),
  saveCommandSchedule: action('save-command-schedule'),
  cancelCommandSchedule: action('cancel-command-schedule'),
  deleteCommandSchedule: action('delete-command-schedule'),
  toggleCommandSchedule: action('toggle-command-schedule'),
  toggleLoadingActivity: action('toggle-loading-activity'),
  chooseTheme: action('choose-theme'),
  toggleGlobalShellHistory: action('toggle-global-shell-history'),
  registerGuidanceSource: action('register-guidance-source'),
  checkGuidanceUpdates: action('check-guidance-updates'),
  openGuidanceUpdates: action('open-guidance-updates'),
  openGuidanceRecommendations: action('open-guidance-recommendations'),
  recheckGuidanceRecommendations: action('recheck-guidance-recommendations'),
  acceptGuidanceRecommendation: action('accept-guidance-recommendation'),
  dismissGuidanceRecommendation: action('dismiss-guidance-recommendation'),
  openGuidanceInterview: action('open-guidance-interview'),
  copyGuidanceInterview: action('copy-guidance-interview'),
  submitGuidanceInterview: action('submit-guidance-interview'),
  reviewGuidanceSource: action('review-guidance-source'),
  addGuidanceBatchRow: action('add-guidance-batch-row'),
  removeGuidanceBatchRow: action('remove-guidance-batch-row'),
  reviewGuidanceBatch: action('review-guidance-batch'),
  registerGuidanceBatch: action('register-guidance-batch'),
  refreshReviewedGuidance: action('refresh-reviewed-guidance'),
  toggleGuidanceRule: action('toggle-guidance-rule'),
  toggleGuidanceSection: action('toggle-guidance-section'),
  cacheGuidanceRuleVersion: action('cache-guidance-rule-version'),
  previewGuidanceRule: action('preview-guidance-rule'),
  toggleGuidanceSkill: action('toggle-guidance-skill'),
  applyGuidance: action('apply-guidance'),
  saveTerminalLimits: action('save-terminal-limits'),
  saveTrashSettings: action('save-trash-settings'),
  revertTrashSettings: action('revert-trash-settings'),
  applyLeavingTrashSettings: action('apply-leaving-trash-settings'),
  setViewMode: action('set-view-mode'),
  selectSettingsCategory: action('select-settings-category'),
  saveDevelopmentStrategy: action('save-development-strategy'),
  /** Open and cancel the custom development strategy dialog (HS2-XKRY3K); its Save uses saveDevelopmentStrategy. */
  openDevelopmentCustom: action('open-development-custom'),
  cancelDevelopmentCustom: action('cancel-development-custom'),
  /** Project Settings › Development workflow › Integration policy rows and Allow dialog (HS2-NJZ495). */
  allowIntegrationMode: action('allow-integration-mode'),
  makeIntegrationDefault: action('make-integration-default'),
  withdrawIntegrationMode: action('withdraw-integration-mode'),
  cancelIntegrationAllow: action('cancel-integration-allow'),
  saveIntegrationAllow: action('save-integration-allow'),
  editShortcut: action('edit-shortcut'),
  cancelShortcutCapture: action('cancel-shortcut-capture'),
  resetShortcut: action('reset-shortcut'),
  resetAllShortcuts: action('reset-all-shortcuts'),
  cancelManualModel: action('cancel-manual-model'),
  submitManualModel: action('submit-manual-model'),
  openProviderDialog: action('open-provider-dialog'),
  editProviderConnection: action('edit-provider-connection'),
  removeProjectSource: action('remove-project-source'),
  useGithubAccount: action('use-github-account'),
  useProviderAccount: action('use-provider-account'),
  signOutAccount: action('sign-out-account'),
  requestUnusedAccountSourceRemoval: action('request-unused-account-source-removal'),
  cancelUnusedAccountSourceRemoval: action('cancel-unused-account-source-removal'),
  removeUnusedAccountSource: action('remove-unused-account-source'),
  requestProviderRemoval: action('request-provider-removal'),
  cancelProviderRemoval: action('cancel-provider-removal'),
  confirmProviderRemoval: action('confirm-provider-removal'),
  toggleProviderDisabled: action('toggle-provider-disabled'),
  refreshGithubRepositories: action('refresh-github-repositories'),
  chooseGithubEnterprise: action('choose-github-enterprise'),
  chooseGithubDotcom: action('choose-github-dotcom'),
  copyGithubCode: action('copy-github-code'),
  reopenGithubSignIn: action('reopen-github-sign-in'),
  selectProviderKind: action('select-provider-kind'),
  backProviderKind: action('back-provider-kind'),
  startGithubSignIn: action('start-github-sign-in'),
  cancelGithubSignIn: action('cancel-github-sign-in'),
  submitProviderSetup: action('submit-provider-setup'),
  saveProviderConnection: action('save-provider-connection'),
} as const;

/**
 * Other delegated targets (components, named fields, flags) for
 * commands, AI drive options, conversations, and command settings.
 * Markup spreads `.attrs` where it renders a literal; handlers use `.selector`.
 */
export const COMMANDS_AND_AI_TARGETS = {
  aiConversation: attr('data-component', 'ai-conversation'),
  /** The dialog presentation's root, a Kerf DialogSurface whose own `data-component` is protected. */
  aiConversationDialog: attr('data-dialog-component', 'ai-conversation'),
  conversationExportDialog: attr('data-dialog-component', 'conversation-export-dialog'),
  conversationDraftField: attr('name', 'conversation-draft'),
  commandIconSearchField: attr('name', 'command-icon-search'),
  manualModelDialog: attr('data-dialog-component', 'manual-model-dialog'),
  aiFeedbackDialog: attr('data-dialog-component', 'ai-feedback-dialog'),
  guidanceRecommendationsDialog: attr('data-dialog-component', 'guidance-recommendations-dialog'),
  guidanceUpdatesDialog: attr('data-dialog-component', 'guidance-updates-dialog'),
  trashRetentionDaysField: attr('name', 'trash-cleanup-days'),
  trashRetentionLeaveDialog: attr('data-dialog-component', 'trash-retention-leave-dialog'),
  /** A Project Settings › Ticket sources row, which a double-click opens in its editor (HS2-PWVG2Q). */
  ticketSourceRow: attr('data-settings-page', 'sources'),
} as const;

/**
 * The edit-command fields whose `input` events autosave: Kerf TextField roots mark their native
 * inputs with `data-command-field`, the Kerf Type Select is addressed by its name (HS2-WNXRG3), and the Kerf
 * ChoiceChips color radios by their action (HS2-EBY4E3).
 */
export const COMMAND_FIELD_SELECTOR =
  '[data-command-field] input, [data-command-field] textarea, [data-command-editor-dialog] kui-select[name="kind"], [data-command-editor-dialog] kui-select[name="action"], [data-command-editor-dialog] kui-select[name="cleanup"], [data-action="select-command-color"]';

/** The custom development strategy dialog (HS2-XKRY3K): Escape and its close button cancel. */
export const DEVELOPMENT_CUSTOM_DIALOG = attr('data-dialog-component', 'development-custom-strategy');

/** The Allow integration mode dialog (HS2-NJZ495): Escape and its close button cancel. */
export const INTEGRATION_ALLOW_DIALOG = attr('data-dialog-component', 'integration-allow');
