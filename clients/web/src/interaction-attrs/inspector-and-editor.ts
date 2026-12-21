import { attr } from 'kerfjs';
import { action } from 'kerfjs/actions';

/**
 * `data-action` specs: the ticket inspector, reader, notes, and inline editors.
 * Markup spreads `.attrs`; the delegated handlers in
 * `interactions/inspector-and-editor.ts` register `.selector`.
 */
export const INSPECTOR_AND_EDITOR_ACTIONS = {
  toggleInspectorUpNext: action('toggle-inspector-up-next'),
  copyTicketSlug: action('copy-ticket-slug'),
  acceptRemoteTicketField: action('accept-remote-ticket-field'),
  applyTicketFieldMerge: action('apply-ticket-field-merge'),
  editTicketTitle: action('edit-ticket-title'),
  toggleTicketTitle: action('toggle-ticket-title'),
  editMarkdown: action('edit-markdown'),
  addTicketNote: action('add-ticket-note'),
  showEarlierTicketNotes: action('show-earlier-ticket-notes'),
  cancelNewNote: action('cancel-new-note'),
  createNoteForm: action('create-note-form'),
  addInlineFeedbackReply: action('add-inline-feedback-reply'),
  removeInlineFeedbackReply: action('remove-inline-feedback-reply'),
  toggleFeedbackChoice: action('toggle-feedback-choice'),
  saveNoteEdit: action('save-note-edit'),
  dismissFeedback: action('dismiss-feedback'),
  deleteNote: action('delete-note'),
  repairNote: action('repair-note'),
  cancelNoteRepairProblem: action('cancel-note-repair-problem'),
  continueNoteRepairProblem: action('continue-note-repair-problem'),
  editNoteMetadata: action('edit-note-metadata'),
  saveNoteMetadata: action('save-note-metadata'),
  cancelNoteMetadata: action('cancel-note-metadata'),
  applyNoteRepair: action('apply-note-repair'),
  dismissNoteRepair: action('dismiss-note-repair'),
  discussNoteRepair: action('discuss-note-repair'),
  editFeedbackPrompt: action('edit-feedback-prompt'),
  loadNextTicketPage: action('load-next-ticket-page'),
  editBlockedReason: action('edit-blocked-reason'),
  openTicketReader: action('open-ticket-reader'),
  respondToFeedback: action('respond-to-feedback'),
  toggleReaderTextSize: action('toggle-reader-text-size'),
  /** Minimized ticket readers (HS2-Q8WF64): the reader's Minimize control and the floating control's commands. */
  minimizeTicketReader: action('minimize-ticket-reader'),
  restoreMinimizedTicket: action('restore-minimized-ticket'),
  restoreAllMinimizedTickets: action('restore-all-minimized-tickets'),
  closeAllMinimizedTickets: action('close-all-minimized-tickets'),
  setInspectorTab: action('set-inspector-tab'),
  openInspectorStatusMenu: action('open-inspector-status-menu'),
  setInspectorStatus: action('set-inspector-status'),
  setInspectorStartedPhase: action('set-inspector-started-phase'),
  openCodeReview: action('open-code-review'),
  retryProviderOutbox: action('retry-provider-outbox'),
  discardProviderOutbox: action('discard-provider-outbox'),
  openTicketTagPopover: action('open-ticket-tag-popover'),
  /** The Info tab's Blocked By section and its Add Blocker dialog (HS2-CHH28E). */
  openBlockerDialog: action('open-blocker-dialog'),
  removeBlocker: action('remove-blocker'),
  selectBlocker: action('select-blocker'),
  clearBlocker: action('clear-blocker'),
  submitBlocker: action('submit-blocker'),
  cancelBlocker: action('cancel-blocker'),
} as const;

/**
 * Other delegated targets (components, named fields, flags) for
 * the ticket inspector, reader, notes, and inline editors.
 * Markup spreads `.attrs` where it renders a literal; handlers use `.selector`.
 */
export const INSPECTOR_AND_EDITOR_TARGETS = {
  inspectorCategoryField: attr('name', 'inspector-category'),
  inspectorPriorityField: attr('name', 'inspector-priority'),
  ticketConflictResolutionField: attr('name', 'ticket-conflict-resolution'),
  ticketTitleField: attr('name', 'ticket-title'),
  ticketTagInputField: attr('name', 'ticket-tag-input'),
  markdownSourceField: attr('name', 'markdown-source'),
  newNoteBodyField: attr('name', 'new-note-body'),
  noteResponseLinkField: attr('name', 'note-metadata-response'),
  noteKindField: attr('name', 'note-metadata-kind'),
  noteMetadataSummaryField: attr('name', 'note-metadata-summary'),
  noteMetadataConfidenceField: attr('name', 'note-metadata-confidence'),
  editOnClick: attr('data-edit-on-click', 'true'),
  feedbackPromptBody: attr('data-feedback-prompt-body', 'true'),
  noteBodyField: attr('name', 'note-body'),
  inlineFeedbackResponseField: attr('name', 'inline-feedback-response'),
  editBlockedReason: attr('data-edit-blocked-reason', 'true'),
  blockedReasonField: attr('name', 'blocked-reason'),
  ticketReader: attr('data-component', 'ticket-reader'),
  ticketReaderDialog: attr('data-reader-dialog', ''),
  // The reader while its ticket loads (HS2-5P2WK0); not a reader frame, so reader-dialog wiring skips it.
  ticketReaderLoadingDialog: attr('data-reader-loading', ''),
  ticketInspectorHeader: attr('data-component', 'ticket-inspector-header'),
  ticketInspectorBody: attr('data-component', 'ticket-inspector-body'),
  noteMetadataDialog: attr('data-dialog-component', 'note-metadata-dialog'),
  noteRepairProblemDialog: attr('data-dialog-component', 'note-repair-problem-dialog'),
  noteRepairProblemField: attr('name', 'note-repair-problem'),
  noteRepairDetailsField: attr('name', 'note-repair-details'),
  /** The Add Blocker dialog's search field and root (HS2-CHH28E). */
  blockerSearchField: attr('name', 'blocker-target-search'),
  blockerDialog: attr('data-dialog-component', 'ticket-blocker-dialog'),
} as const;
