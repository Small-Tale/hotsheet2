import { attr } from 'kerfjs';
import { action } from 'kerfjs/actions';

/**
 * `data-action` specs: notifications, permission requests, and ticket links.
 * Markup spreads `.attrs`; the delegated handlers in
 * `interactions/notifications-and-links.ts` register `.selector`.
 */
export const NOTIFICATIONS_AND_LINKS_ACTIONS = {
  selectNotificationView: action('select-notification-view'),
  openClientNotification: action('open-client-notification'),
  acknowledgeClientNotification: action('acknowledge-client-notification'),
  ignorePermission: action('ignore-permission'),
  /** HS2-Y1MACR: put the permission popup's request aside into the Minimized control. */
  minimizePermission: action('minimize-permission'),
  /** HS2-Y1MACR: put the AI question popup aside into the Minimized control. */
  minimizeHaltedSession: action('minimize-halted-session'),
  cancelPermissionAutomation: action('cancel-permission-automation'),
  pauseNotifications: action('pause-notifications'),
  resumeNotifications: action('resume-notifications'),
  resolvePermission: action('resolve-permission'),
  cancelRememberedPermission: action('cancel-remembered-permission'),
  copyPermissionRuleAction: action('copy-permission-rule-action'),
  copySelectedPermissionRuleActions: action('copy-selected-permission-rule-actions'),
  revokePermissionRule: action('revoke-permission-rule'),
  changePermissionRuleDecision: action('change-permission-rule-decision'),
  changePermissionRuleScope: action('change-permission-rule-scope'),
  changeSelectedPermissionRuleScope: action('change-selected-permission-rule-scope'),
  openPermissionRules: action('open-permission-rules'),
  retryPermissionRules: action('retry-permission-rules'),
  openLegacyPermissionDiscard: action('open-legacy-permission-discard'),
  closeLegacyPermissionDiscard: action('close-legacy-permission-discard'),
  applyLegacyPermissionDiscard: action('apply-legacy-permission-discard'),
  loadMorePermissionRules: action('load-more-permission-rules'),
  filterPermissionRuleLifetime: action('filter-permission-rule-lifetime'),
  filterPermissionRuleDecision: action('filter-permission-rule-decision'),
  selectPermissionRuleRow: action('select-permission-rule-row'),
  togglePermissionRuleAction: action('toggle-permission-rule-action'),
  openPermissionRuleEditor: action('open-permission-rule-editor'),
  closePermissionRuleEditor: action('close-permission-rule-editor'),
  changePermissionRuleEditorKind: action('change-permission-rule-editor-kind'),
  savePermissionRuleEditor: action('save-permission-rule-editor'),
  clearPermissionRuleSelection: action('clear-permission-rule-selection'),
  editSelectedPermissionRules: action('edit-selected-permission-rules'),
  requestDeleteSelectedPermissionRules: action('request-delete-selected-permission-rules'),
  cancelDeleteSelectedPermissionRules: action('cancel-delete-selected-permission-rules'),
  confirmDeleteSelectedPermissionRules: action('confirm-delete-selected-permission-rules'),
  dismissAppError: action('dismiss-app-error'),
  openHaltedSession: action('open-halted-session'),
  /** HS2-NAR3Y0: continue a limit-halted session on the next available provider. */
  continueHaltedSession: action('continue-halted-session'),
  dismissHaltedSession: action('dismiss-halted-session'),
  /** Present a project's halted or questioning AI session again from its tab menu (HS2-QEWM8K) or phone Project Actions (HS2-7G57F8). */
  showWaitingSession: action('show-waiting-session'),
  /** HS2-6RXBS9: the app-level Choose/Start an AI Session prompt after a human note. */
  chooseFeedbackSession: action('choose-feedback-session'),
  startFeedbackSession: action('start-feedback-session'),
  dismissFeedbackDelivery: action('dismiss-feedback-delivery'),
  /** The inspector's advisory process-claim notice (HS2-K7CZR2). */
  advisoryClaim: action('advisory-claim'),
  advisoryRenew: action('advisory-renew'),
  advisoryRelease: action('advisory-release'),
  advisoryRefresh: action('advisory-refresh'),
  answerTerminalQuestion: action('answer-terminal-question'),
  returnTerminalQuestion: action('return-terminal-question'),
  toggleVerifiedColumn: action('toggle-verified-column'),
  toggleAutoGroupNewTickets: action('toggle-auto-group-new-tickets'),
  openLinkedTicket: action('open-linked-ticket'),
  selectTicketLinkMatch: action('select-ticket-link-match'),
  cancelTicketLinkChoice: action('cancel-ticket-link-choice'),
  // App Settings → Notifications (HS2-DPBJJA).
  saveNotificationOption: action('save-notification-option'),
  addNotificationChannel: action('add-notification-channel'),
  editNotificationChannel: action('edit-notification-channel'),
  chooseNotificationNotifier: action('choose-notification-notifier'),
  chooseNotificationChannelField: action('choose-notification-channel-field'),
  saveNotificationChannel: action('save-notification-channel'),
  closeNotificationChannel: action('close-notification-channel'),
  testNotificationChannel: action('test-notification-channel'),
  toggleNotificationChannel: action('toggle-notification-channel'),
  trustNotificationChannel: action('trust-notification-channel'),
  removeNotificationChannel: action('remove-notification-channel'),
  addNotificationRule: action('add-notification-rule'),
  editNotificationRule: action('edit-notification-rule'),
  saveNotificationRule: action('save-notification-rule'),
  closeNotificationRule: action('close-notification-rule'),
  removeNotificationRule: action('remove-notification-rule'),
  refreshNotificationDeliveries: action('refresh-notification-deliveries'),
  // App Settings → Devices (HS2-DXM0YN).
  openRemoteDeviceActions: action('open-remote-device-actions'),
  approveRemoteDevice: action('approve-remote-device'),
  rejectRemoteDevice: action('reject-remote-device'),
  setRemoteDeviceRole: action('set-remote-device-role'),
  toggleRemoteDeviceAdmin: action('toggle-remote-device-admin'),
  toggleRemoteDeviceHostAccess: action('toggle-remote-device-host-access'),
  revokeRemoteDevice: action('revoke-remote-device'),
  /** Renew a paired device's approval in place (HS2-4B0KSD). */
  renewRemoteDevice: action('renew-remote-device'),
  /** mTLS certificate rows (HS2-MSXYJN). */
  renewClientCertificate: action('renew-client-certificate'),
  /** HS2-6GZ1XX: hand an Export Needed renewal over once; since HS2-KQ8NEP it opens Download Renewal…,
   * which offers the pairing bundle or a `.p12`. */
  downloadClientCertificateRenewal: action('download-client-certificate-renewal'),
  /** HS2-KQ8NEP: the Download Renewal… dialog's format choice, download, close and passphrase copy. */
  chooseRenewalDownloadFormat: action('choose-renewal-download-format'),
  confirmRenewalDownload: action('confirm-renewal-download'),
  closeRenewalDownload: action('close-renewal-download'),
  copyRenewalPassphrase: action('copy-renewal-passphrase'),
  openDeviceEnrollment: action('open-device-enrollment'),
  submitDeviceEnrollment: action('submit-device-enrollment'),
  closeDeviceEnrollment: action('close-device-enrollment'),
  copyEnrollmentLink: action('copy-enrollment-link'),
  copyEnrollmentPassphrase: action('copy-enrollment-passphrase'),
  /** HS2-9RNVS5: this browser's own certificate banner and its Download Renewed Certificate… dialog. */
  requestDeviceCertificateRenewal: action('request-device-certificate-renewal'),
  openDeviceCertificateDownload: action('open-device-certificate-download'),
  confirmDeviceCertificateDownload: action('confirm-device-certificate-download'),
  closeDeviceCertificateDownload: action('close-device-certificate-download'),
  copyDeviceCertificatePassphrase: action('copy-device-certificate-passphrase'),
  setClientCertificateRole: action('set-client-certificate-role'),
  revokeClientCertificate: action('revoke-client-certificate'),
  renewHostCertificate: action('renew-host-certificate'),
  openRegisteredProjectActions: action('open-registered-project-actions'),
  removeRegisteredProject: action('remove-registered-project'),
} as const;

/**
 * Other delegated targets (components, named fields, flags) for
 * notifications, permission requests, and ticket links.
 * Markup spreads `.attrs` where it renders a literal; handlers use `.selector`.
 */
export const NOTIFICATIONS_AND_LINKS_TARGETS = {
  ticketLinkChoiceDialog: attr('data-dialog-component', 'ticket-link-choice-dialog'),
  permissionRulesDialog: attr('data-dialog-component', 'permission-rules-dialog'),
  legacyPermissionDialog: attr('data-dialog-component', 'legacy-permission-dialog'),
  permissionRuleEditor: attr('data-dialog-component', 'permission-rule-editor'),
  permissionRuleEditorPattern: attr('name', 'permission-rule-editor-pattern'),
  permissionRulesSearch: attr('name', 'permission-rule-search'),
  notificationChannelDialog: attr('data-dialog-component', 'notification-channel-dialog'),
  notificationRuleDialog: attr('data-dialog-component', 'notification-rule-dialog'),
  /** HS2-KQ8NEP: App Settings → Devices → Download Renewal…. */
  renewalDownloadDialog: attr('data-dialog-component', 'renewal-download-dialog'),
  deviceEnrollmentDialog: attr('data-dialog-component', 'device-enrollment-dialog'),
  /** HS2-9RNVS5: a browser's Download Renewed Certificate…. */
  deviceCertificateDialog: attr('data-dialog-component', 'device-certificate-dialog'),
} as const;
