import type { Signal } from 'kerfjs';

import { phaseEstimatePresentation } from '../active-ticket-work';
import type {
  Api,
  Capabilities,
  CodeReview,
  DuplicateBacklink,
  FullTicket,
  ProviderOutboxOperation,
  TicketRow as WireTicketRow,
} from '../api';
import type { AttachmentFilenameEditing } from '../attachment-filename-editing';
import { attachmentRoundNumbers } from '../attachment-grouping';
import {
  type AttachmentLabelConflict,
  attachmentLabelConflictFor,
  type AttachmentLabelEditing,
  attachmentLabelEditingDraft,
  attachmentLabelEditingKey,
  INSPECTOR_ATTACHMENT_LABEL_SCOPE,
} from '../attachment-label-editing';
import type { AttachmentReferenceContext } from '../attachment-references';
import type { LiveClaimNoticeProps } from '../components/active-claim';
import type { AdvisoryClaimNoticeProps } from '../components/advisory-claim-notice';
import type { JobsListProps } from '../components/jobs-list';
import { type MarkdownEditorMode, type MarkdownEditorSourceSizing } from '../components/markdown-editor';
import type { NotWorkingSurface } from '../components/not-working-surface';
import { type TicketStatus } from '../components/status-badge';
import type { TicketBlockersProps } from '../components/ticket-blockers';
import { type InspectorTab, type TicketInspectorProps } from '../components/ticket-inspector';
import { type TicketPriority } from '../components/ticket-row';
import type { FeedbackDeliveryNotice } from '../feedback-delivery-summary';
import { fullTicketFeedbackNeeded } from '../feedback-needed';
import { type NotWorkingTarget, type Project } from '../interactions/types';
import { type ProjectTicketSources } from '../new-ticket-source';
import { ticketUpNextDisabledReason } from '../ticket-bulk-operations';
import { type TicketFieldConflict } from '../ticket-field-reconciliation';
import { followUpLinkAvailability } from '../ticket-follow-up-link';
import type { TicketMilestoneFields } from '../ticket-milestone-fields';
import type { TicketNoteWindows } from '../ticket-note-window';
import { type TicketTitleEditSurface } from '../ticket-title-editing';
import type { TimelineUsageRow } from '../ticket-usage-timeline';
import type { StoredPendingAttachment } from '../workspace-session';

/** Live application bindings createInspectorSurface reads (HS2-K0VC2C). */
export interface InspectorSurfaceDependencies {
  ago: (value?: string) => string;
  api: () => Api;
  attachmentContext: (ticket: FullTicket, current?: Project) => AttachmentReferenceContext | undefined;
  attachmentLabelEditing: Signal<AttachmentLabelEditing | undefined>;
  /** An unmergeable batch label recovery copy waiting for the user's choice (HS2-9DQXGY). */
  attachmentLabelConflict?: Signal<AttachmentLabelConflict | undefined>;
  attachmentFilenameEditing?: Signal<AttachmentFilenameEditing | undefined>;
  attachmentMessage: Signal<string>;
  attachmentsEditableFor: (connectionId: string) => boolean;
  /** The selected ticket's Blocked By section (HS2-CHH28E). */
  blockers: () => TicketBlockersProps | undefined;
  blockedReasonDraft: Signal<string>;
  blockedReasonEditing: Signal<boolean>;
  canAddNotes: () => boolean;
  canDeleteNotes: () => boolean;
  canEditAttachments: () => boolean;
  /** The selected ticket's provider can delete attachments (`attachment_delete`, HS2-51ADSG). */
  canRemoveAttachments: () => boolean;
  canEditNotes: () => boolean;
  canEditStartedPhaseSelected: () => boolean;
  canUpdateSelected: () => boolean;
  canUseAttachments: () => boolean;
  capabilitiesFor: (connectionId: string) => Capabilities | undefined;
  codeReview: Signal<CodeReview | undefined>;
  codeReviewLoading: Signal<boolean>;
  codeReviewMessage: Signal<string>;
  composingNote: Signal<boolean>;
  defaultProviders: Signal<Record<string, ProjectTicketSources | undefined>>;
  detailsDraft: Signal<string>;
  detailsMode: Signal<MarkdownEditorMode>;
  detailsSourceSizing?: () => MarkdownEditorSourceSizing;
  duplicateBacklinkState: Signal<{ key: string; backlinks: DuplicateBacklink[]; inaccessibleProjects: string[] }>;
  duplicateTargetFor: (
    ticket: FullTicket,
  ) => { id: string; projectName: string; slug: string; title: string } | undefined;
  editingNoteId: Signal<string | undefined>;
  expandedCodeReviewCommits: Signal<string[]>;
  fieldConflict: Signal<TicketFieldConflict | undefined>;
  fieldConflictResolution: Signal<string>;
  /** The workspace reader's choice selections, shared with the sidebar's feedback notes (HS2-08EAH1). */
  feedbackChoiceSelections?: Signal<Record<string, string[]>>;
  inspectorTab: Signal<InspectorTab>;
  milestoneFields?: (
    projectId: string,
    ticket: FullTicket,
    editable: boolean,
    capabilities?: Capabilities,
  ) => TicketMilestoneFields;
  liveClaimNotice: (ticket: WireTicketRow) => LiveClaimNoticeProps | undefined;
  ticketJobs?: (projectId: string, ticket: WireTicketRow) => JobsListProps | undefined;
  advisoryClaimNotice: (ticket: WireTicketRow) => AdvisoryClaimNoticeProps | undefined;
  /** HS2-XG3RP6: where the ticket's last delivered note went, for the inspector notice. */
  noteDeliveryNotice?: (ticket: WireTicketRow) => FeedbackDeliveryNotice | undefined;
  newNoteDraft: Signal<string>;
  noteDraft: Signal<string>;
  noteWindows?: TicketNoteWindows;
  notes: (ticket: FullTicket) => {
    readonly id: string;
    readonly kind: 'regular' | 'activity' | 'feedback_needed' | 'feedback_draft' | 'status';
    readonly feedbackPrompt: boolean;
    readonly author: string;
    readonly time: string;
    readonly body: string;
    readonly aiAuthored: boolean;
    readonly humanEdited: boolean | undefined;
    readonly aiTool: string | undefined;
    readonly confidence: number | undefined;
    readonly feedbackFor: string | undefined;
    readonly ratingMetadata:
      { target: string; rating: 'helpful' | 'not_helpful' | null; explanation?: string } | undefined;
  }[];
  priority: (value?: string) => TicketPriority;
  project: () => Project | undefined;
  pendingOperationsFor: (ticket: Pick<WireTicketRow, 'connection_id' | 'native_id'>) => ProviderOutboxOperation[];
  readerOpen: Signal<boolean>;
  selectedTicket: Signal<FullTicket | null>;
  status: (value?: string) => TicketStatus;
  tagSuggestions: () => string[];
  timeline: (ticket: FullTicket) => {
    time: string;
    timestamp: string;
    id: string;
    title: string;
    subtitle?: string;
    durationToNext?: string;
    emphasized?: boolean;
  }[];
  timelineUsage: (ticket: FullTicket) => readonly TimelineUsageRow[];
  titleDraft: Signal<string>;
  titleEditingSurface: Signal<TicketTitleEditSurface | undefined>;
}

/**
 * Projects the selected ticket's inspector props, the not-working dialog props, and ticket
 * attachment items. Extracted from the application runtime without behavior changes (HS2-K0VC2C).
 */
export function createInspectorSurface(dependencies: InspectorSurfaceDependencies) {
  const {
    ago,
    api,
    attachmentContext,
    attachmentLabelEditing,
    attachmentLabelConflict,
    attachmentFilenameEditing,
    attachmentMessage,
    attachmentsEditableFor,
    blockers,
    blockedReasonDraft,
    blockedReasonEditing,
    canAddNotes,
    canDeleteNotes,
    canEditAttachments,
    canRemoveAttachments,
    canEditNotes,
    canEditStartedPhaseSelected,
    canUpdateSelected,
    canUseAttachments,
    capabilitiesFor,
    codeReview,
    codeReviewLoading,
    codeReviewMessage,
    composingNote,
    defaultProviders,
    detailsDraft,
    detailsMode,
    detailsSourceSizing,
    duplicateBacklinkState,
    duplicateTargetFor,
    editingNoteId,
    expandedCodeReviewCommits,
    fieldConflict,
    fieldConflictResolution,
    feedbackChoiceSelections,
    inspectorTab,
    milestoneFields,
    liveClaimNotice,
    ticketJobs,
    advisoryClaimNotice,
    noteDeliveryNotice,
    newNoteDraft,
    noteDraft,
    noteWindows,
    notes,
    priority,
    project,
    pendingOperationsFor,
    readerOpen,
    selectedTicket,
    status,
    tagSuggestions,
    timeline,
    timelineUsage,
    titleDraft,
    titleEditingSurface,
  } = dependencies;
  function notWorkingSurfaceProps(
    target: NotWorkingTarget,
    note: string,
    files: StoredPendingAttachment[],
    submitting: boolean,
    submissionError: string,
    recoveryBlocked = false,
  ): Parameters<typeof NotWorkingSurface>[0] {
    const capabilities = target.slug ? capabilitiesFor(target.connectionId) : undefined;
    return {
      slug: target.slug || 'ticket',
      mode: target.mode,
      open: Boolean(target.slug) && !submitting,
      note,
      attachments: files,
      notesEnabled: capabilities?.notes ?? true,
      attachmentsEnabled: capabilities?.attachments ?? true,
      submitting,
      error: submissionError,
      recoveryBlocked,
    };
  }
  function attachmentItems(ticket: FullTicket, current: Project) {
    const rounds = attachmentRoundNumbers(ticket.attachments, ticket.notes),
      // Generated video posters are stored beside git attachments; a provider that cannot
      // edit attachments has no poster to fetch or upload (HS2-HSA64D).
      posters = attachmentsEditableFor(ticket.connection_id);
    return ticket.attachments.map((item) => ({
      id: item.id,
      name: item.filename,
      url: api().checkoutAttachmentUrl(current.id, ticket.qualified_id, item.id),
      thumbnailUrl: posters
        ? api().checkoutAttachmentThumbnailUrl(current.id, ticket.qualified_id, item.id)
        : undefined,
      manageVideoPoster: posters,
      annotationCount: item.annotations?.length ?? 0,
      round: rounds.get(item.id),
      batch_id: item.batch_id,
      batch_label: item.batch_label,
      actor: item.actor,
      purpose: item.purpose,
    }));
  }
  function selectedInspectorProps(): TicketInspectorProps | undefined {
    const ticket = selectedTicket.value,
      current = project();
    if (!ticket || !current) return;
    const backlinks =
        duplicateBacklinkState.value.key === `${current.id}:${ticket.qualified_id}`
          ? duplicateBacklinkState.value
          : undefined,
      source = defaultProviders.value[current.id]?.sources.find(
        (candidate) => candidate.connectionId === ticket.connection_id,
      );
    return {
      slug: ticket.slug,
      ticketKey: ticket.qualified_id,
      source,
      title: ticket.title,
      liveClaim: liveClaimNotice(ticket),
      jobs: ticketJobs?.(current.id, ticket),
      advisoryClaim: advisoryClaimNotice(ticket),
      noteDelivery: noteDeliveryNotice?.(ticket),
      pendingOperations: pendingOperationsFor(ticket),
      titleEditing: titleEditingSurface.value === 'inspector',
      titleDraft: titleDraft.value,
      canUpdate: canUpdateSelected(),
      canEditStartedPhase: canEditStartedPhaseSelected(),
      canAddNotes: canAddNotes(),
      canEditNotes: canEditNotes(),
      canDeleteNotes: canDeleteNotes(),
      composingNote: composingNote.value,
      composerDraft: newNoteDraft.value,
      status: status(ticket.status),
      startedPhase: ticket.started_phase,
      phaseEstimate: phaseEstimatePresentation(ticket),
      priority: priority(ticket.priority),
      category: ticket.category ?? 'issue',
      tags: ticket.tags,
      tagSuggestions: tagSuggestions(),
      details: detailsMode.value === 'write' ? detailsDraft.value : ticket.details,
      detailsMode: detailsMode.value,
      detailsSourceSizing: detailsSourceSizing?.(),
      detailsDirty: detailsDraft.value !== ticket.details,
      notes: notes(ticket),
      noteWindows,
      editingNoteId: editingNoteId.value,
      noteDraft: noteDraft.value,
      feedbackChoiceSelections: feedbackChoiceSelections?.value,
      blockedReason: ticket.blocked_reason,
      blockedReasonEditing: blockedReasonEditing.value,
      blockedReasonDraft: blockedReasonDraft.value,
      blockers: blockers(),
      providerName: 'Hot Sheet Git',
      updatedLabel: `Updated ${ago(ticket.updated_at)}`,
      activeTab: inspectorTab.value,
      upNext: ticket.up_next,
      upNextEligible: ticket.status === 'not_started' || ticket.status === 'started',
      upNextDisabledReason: ticketUpNextDisabledReason([ticket], capabilitiesFor, () => source?.name),
      feedbackNeeded: ticket.needs_review || fullTicketFeedbackNeeded(ticket),
      closeReason: ticket.close_reason,
      latestConfidence: ticket.latest_confidence,
      duplicateTarget: duplicateTargetFor(ticket),
      duplicateBacklinks: backlinks?.backlinks,
      duplicateBacklinkInaccessibleProjects: backlinks?.inaccessibleProjects,
      timelineEntries: timeline(ticket),
      milestoneFields:
        inspectorTab.value === 'timeline' ? milestoneFields?.(current.id, ticket, canUpdateSelected()) : undefined,
      timelineUsage: timelineUsage(ticket),
      attachments: attachmentItems(ticket, current),
      attachmentContext: attachmentContext(ticket),
      codeReview: codeReview.value,
      codeReviewLoading: codeReviewLoading.value,
      codeReviewMessage: codeReviewMessage.value,
      expandedCodeReviewCommits: expandedCodeReviewCommits.value,
      followUpLink: followUpLinkAvailability(source),
      attachmentsEnabled: canUseAttachments(),
      attachmentsEditable: canEditAttachments(),
      attachmentsRemovable: canRemoveAttachments(),
      attachmentMessage: attachmentMessage.value,
      attachmentFilenameEdit:
        attachmentFilenameEditing?.value?.scope === INSPECTOR_ATTACHMENT_LABEL_SCOPE &&
        attachmentFilenameEditing.value.ticketKey === ticket.qualified_id
          ? attachmentFilenameEditing.value
          : undefined,
      attachmentLabelEditing: attachmentLabelEditingKey(attachmentLabelEditing.value, INSPECTOR_ATTACHMENT_LABEL_SCOPE),
      attachmentLabelDraft: attachmentLabelEditingDraft(attachmentLabelEditing.value, INSPECTOR_ATTACHMENT_LABEL_SCOPE),
      attachmentLabelConflict: attachmentLabelConflictFor(
        attachmentLabelConflict?.value,
        INSPECTOR_ATTACHMENT_LABEL_SCOPE,
        ticket.qualified_id,
      ),
      fieldConflict: readerOpen.value ? undefined : fieldConflict.value,
      fieldConflictResolution: fieldConflictResolution.value,
    };
  }
  /**
   * The partial-detail inspector for a selected ticket whose full detail is not loaded yet (HS2-15833W):
   * the list row's summary renders at once, and details, notes, the timeline, and attachments stay
   * placeholders until the detail read presents the full ticket.
   */
  function previewInspectorProps(row: WireTicketRow): TicketInspectorProps | undefined {
    const current = project();
    if (!current) return;
    const capabilities = capabilitiesFor(row.connection_id),
      canUpdate = capabilities?.update ?? true;
    return {
      slug: row.slug,
      ticketKey: row.qualified_id,
      source: defaultProviders.value[current.id]?.sources.find((source) => source.connectionId === row.connection_id),
      title: row.title,
      liveClaim: liveClaimNotice(row),
      jobs: ticketJobs?.(current.id, row),
      canUpdate,
      canAddNotes: capabilities?.notes ?? true,
      status: status(row.status),
      startedPhase: row.started_phase,
      phaseEstimate: phaseEstimatePresentation(row),
      priority: priority(row.priority),
      category: row.category ?? 'issue',
      tags: row.tags,
      details: '',
      blockedReason: row.blocked_reason,
      updatedLabel: `Updated ${ago(row.updated_at)}`,
      activeTab: inspectorTab.value,
      upNext: row.up_next,
      upNextEligible: row.status === 'not_started' || row.status === 'started',
      upNextDisabledReason: ticketUpNextDisabledReason(
        [row],
        () => capabilities,
        () =>
          defaultProviders.value[current.id]?.sources.find((source) => source.connectionId === row.connection_id)?.name,
      ),
      feedbackNeeded: row.needs_review ?? row.feedback_needed,
      closeReason: row.close_reason,
      latestConfidence: row.latest_confidence,
      contentLoading: true,
    };
  }
  return { notWorkingSurfaceProps, attachmentItems, selectedInspectorProps, previewInspectorProps };
}
