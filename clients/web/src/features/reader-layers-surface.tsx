import type { NavStackView } from '@kerfjs/ui/nav-stack';
import type { Signal } from 'kerfjs';

import { phaseEstimatePresentation } from '../active-ticket-work';
import type { Capabilities, CodeReview, FullTicket, TicketRow as WireTicketRow } from '../api';
import type { AttachmentFilenameEditing } from '../attachment-filename-editing';
import {
  type AttachmentLabelConflict,
  attachmentLabelConflictFor,
  type AttachmentLabelEditing,
  attachmentLabelEditingDraft,
  attachmentLabelEditingKey,
} from '../attachment-label-editing';
import type { AttachmentReferenceContext } from '../attachment-references';
import type { LiveClaimNoticeProps } from '../components/active-claim';
import type { AdvisoryClaimNoticeProps } from '../components/advisory-claim-notice';
import type { AttachmentContextMenuSurface } from '../components/attachment-context-menu-surface';
import type { ChangeEvidenceSurface } from '../components/change-evidence-surface';
import type { JobsListProps } from '../components/jobs-list';
import { type MarkdownEditorMode, type MarkdownEditorSourceSizing } from '../components/markdown-editor';
import type { NoteCardProps } from '../components/note-card';
import type { ReaderLayerSurfaceProps } from '../components/reader-layer-surface';
import { ReaderLayerSurface } from '../components/reader-layer-surface';
import type { ReaderLayersSurface } from '../components/reader-overlay-surfaces';
import { type TicketStatus } from '../components/status-badge';
import type { TicketBlockerDialogState } from '../components/ticket-blocker-dialog';
import type { TicketBlockersProps } from '../components/ticket-blockers';
import type { TicketFollowUpLinkDialogState } from '../components/ticket-follow-up-link-dialog';
import { type InspectorTab } from '../components/ticket-inspector';
import { TicketReaderLoading } from '../components/ticket-reader-loading';
import { ticketReaderNavigationView } from '../components/ticket-reader-view';
import { type TicketPriority } from '../components/ticket-row';
import type { FeedbackDeliveryNotice } from '../feedback-delivery-summary';
import { fullTicketFeedbackNeeded } from '../feedback-needed';
import { type InlineFeedbackReply } from '../feedback-replies';
import type { FeedbackResponseDrafts } from '../feedback-response-drafts';
import { type GallerySource, type Project } from '../interactions/types';
import { phoneReaderViewKey } from '../phone-navigation';
import { ticketUpNextDisabledReason } from '../ticket-bulk-operations';
import { type TicketFieldConflict } from '../ticket-field-reconciliation';
import type { FollowUpLinkAvailability } from '../ticket-follow-up-link';
import type { TicketMilestoneFields } from '../ticket-milestone-fields';
import type { TicketNoteWindows } from '../ticket-note-window';
import type { PendingTicketReader } from '../ticket-reader-pending';
import { linkedReaderCanUpdate, type TicketReaderFrame } from '../ticket-reader-stack';
import { type TicketTitleEditSurface } from '../ticket-title-editing';
import type { TimelineUsageRow } from '../ticket-usage-timeline';
import type { createInspectorSurface, InspectorSurfaceDependencies } from './inspector-surface';

/** Live application bindings createReaderLayersSurface reads (HS2-K0VC2C). */
export interface ReaderLayersSurfaceDependencies {
  ago: (value?: string) => string;
  attachmentContext: (ticket: FullTicket, current?: Project) => AttachmentReferenceContext | undefined;
  attachmentItems: ReturnType<typeof createInspectorSurface>['attachmentItems'];
  attachmentLabelEditing: Signal<AttachmentLabelEditing | undefined>;
  /** An unmergeable batch label recovery copy waiting for the user's choice (HS2-9DQXGY). */
  attachmentLabelConflict?: Signal<AttachmentLabelConflict | undefined>;
  attachmentFilenameEditing?: Signal<AttachmentFilenameEditing | undefined>;
  attachmentMenuSurfaceProps: ({
    insideGallery,
    readerScope,
  }?: {
    insideGallery?: boolean;
    readerScope?: string;
  }) => Parameters<typeof AttachmentContextMenuSurface>[0]['menu'];
  attachmentMessage: Signal<string>;
  canAddNotes: () => boolean;
  canDeleteNotes: () => boolean;
  /** Whether a ticket of `connectionId` in project `projectId` records git started phases (HS2-ANRXAE). */
  canEditStartedPhaseFor: (projectId: string, connectionId: string) => boolean;
  canEditStartedPhaseSelected: () => boolean;
  canEditAttachments: () => boolean;
  /** The selected ticket's provider can delete attachments (`attachment_delete`, HS2-51ADSG). */
  canRemoveAttachments: () => boolean;
  canEditNotes: () => boolean;
  canUpdateSelected: () => boolean;
  canUseAttachments: () => boolean;
  /** Why the workspace ticket's provider cannot change Up Next, or undefined (HS2-Y32T8A). */
  upNextDisabledReasonFor: (ticket: Pick<WireTicketRow, 'connection_id'>) => string | undefined;
  changeEvidenceSurfaceProps: (readerScope?: string) => Parameters<typeof ChangeEvidenceSurface>[0]['evidence'];
  codeReview: Signal<CodeReview | undefined>;
  codeReviewLoading: Signal<boolean>;
  codeReviewMessage: Signal<string>;
  composingNote: Signal<boolean>;
  duplicateTargetFor: (
    ticket: FullTicket,
    sourceProjectId: string,
  ) => { id: string; projectName: string; slug: string; title: string } | undefined;
  expandedCodeReviewCommits: Signal<string[]>;
  /** Code Review's Link Existing Ticket as Follow-Up action for a frame's own source (HS2-NXSMC7). */
  followUpLinkFor: (projectId: string, connectionId: string) => FollowUpLinkAvailability;
  /** The follow-up link dialog a reader frame owns, which renders inside that reader (HS2-NXSMC7). */
  followUpLinkDialogFor: (readerScope: string) => TicketFollowUpLinkDialogState | undefined;
  /** A reader frame's Blocked By section, edited against that frame's own ticket (HS2-15PE59). */
  blockersFor: (readerScope: string) => TicketBlockersProps | undefined;
  /** The Add Blocker dialog a reader frame owns, which renders inside that reader (HS2-15PE59). */
  blockerDialogFor: (readerScope: string) => TicketBlockerDialogState | undefined;
  fieldConflict: Signal<TicketFieldConflict | undefined>;
  fieldConflictResolution: Signal<string>;
  linkedReaderStack: Signal<TicketReaderFrame[]>;
  /** A reader whose ticket is still loading, shown above the open readers (HS2-5P2WK0). */
  pendingTicketReader?: Signal<PendingTicketReader | undefined>;
  liveClaimNotice: (ticket: WireTicketRow) => LiveClaimNoticeProps | undefined;
  ticketJobs?: (projectId: string, ticket: WireTicketRow) => JobsListProps | undefined;
  advisoryClaimNotice: (ticket: WireTicketRow) => AdvisoryClaimNoticeProps | undefined;
  /** HS2-XG3RP6: where the ticket's last delivered note went, for the inspector notice. */
  noteDeliveryNotice?: (ticket: WireTicketRow) => FeedbackDeliveryNotice | undefined;
  newNoteDraft: Signal<string>;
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
  pendingOperationsFor: InspectorSurfaceDependencies['pendingOperationsFor'];
  priority: (value?: string) => TicketPriority;
  project: () => Project | undefined;
  projects: Signal<Project[]>;
  readerBlockedReasonDraft: Signal<string>;
  readerBlockedReasonEditing: Signal<boolean>;
  readerDetailsDraft: Signal<string>;
  readerDetailsMode: Signal<MarkdownEditorMode>;
  detailsSourceSizing?: () => MarkdownEditorSourceSizing;
  readerEditingNoteId: Signal<string | undefined>;
  readerFeedbackChoiceSelections: Signal<Record<string, string[]>>;
  readerInlineFeedbackReplies: Signal<Record<string, InlineFeedbackReply[]>>;
  readerLargeText: Signal<boolean>;
  readerNoteDraft: Signal<string>;
  feedbackResponseDrafts: FeedbackResponseDrafts;
  readerOpen: Signal<boolean>;
  /** A phone pushes the readers onto its navigation stack instead of opening the modal (HS2-AZTESX). */
  phone?: () => boolean;
  readerTab: Signal<InspectorTab>;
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
  milestoneFields?: (
    projectId: string,
    ticket: FullTicket,
    editable: boolean,
    capabilities?: Capabilities,
  ) => TicketMilestoneFields;
  timelineUsage: (ticket: FullTicket) => readonly TimelineUsageRow[];
  titleDraft: Signal<string>;
  titleEditingSurface: Signal<TicketTitleEditSurface | undefined>;
}

/**
 * Projects the ticket reader stack: each reader layer's props, the gallery source lookup, and the
 * reader-layers surface. Extracted from the application runtime without behavior changes
 * (HS2-K0VC2C).
 */
export function createReaderLayersSurface(dependencies: ReaderLayersSurfaceDependencies) {
  const {
    ago,
    attachmentContext,
    attachmentItems,
    attachmentLabelEditing,
    attachmentLabelConflict,
    attachmentFilenameEditing,
    attachmentMenuSurfaceProps,
    attachmentMessage,
    canAddNotes,
    canDeleteNotes,
    canEditStartedPhaseFor,
    canEditStartedPhaseSelected,
    canEditAttachments,
    canRemoveAttachments,
    canEditNotes,
    canUpdateSelected,
    canUseAttachments,
    upNextDisabledReasonFor,
    changeEvidenceSurfaceProps,
    codeReview,
    codeReviewLoading,
    codeReviewMessage,
    composingNote,
    duplicateTargetFor,
    expandedCodeReviewCommits,
    followUpLinkFor,
    followUpLinkDialogFor,
    blockersFor,
    blockerDialogFor,
    fieldConflict,
    fieldConflictResolution,
    linkedReaderStack,
    liveClaimNotice,
    ticketJobs,
    advisoryClaimNotice,
    noteDeliveryNotice,
    newNoteDraft,
    noteWindows,
    notes,
    pendingOperationsFor,
    priority,
    project,
    projects,
    readerBlockedReasonDraft,
    readerBlockedReasonEditing,
    readerDetailsDraft,
    readerDetailsMode,
    detailsSourceSizing,
    readerEditingNoteId,
    readerFeedbackChoiceSelections,
    readerInlineFeedbackReplies,
    readerLargeText,
    readerNoteDraft,
    feedbackResponseDrafts,
    readerOpen,
    phone,
    readerTab,
    selectedTicket,
    status,
    tagSuggestions,
    timeline,
    timelineUsage,
    milestoneFields,
    titleDraft,
    titleEditingSurface,
  } = dependencies;
  function readerLayerProps({
    ticket,
    current,
    active,
    open,
    editable,
    frame,
    activeTab,
    stackPosition,
    stackSize,
  }: {
    ticket: FullTicket;
    current: Project;
    active: boolean;
    open: boolean;
    editable: boolean;
    frame?: TicketReaderFrame;
    activeTab: InspectorTab;
    stackPosition: number;
    stackSize: number;
  }) {
    const linked = frame?.edit,
      capabilities = frame?.capabilities,
      // The top linked reader edits its ticket's fields exactly like the workspace reader, gated only by
      // its own provider's update capability (HS2-KRVWKF). It adds and deletes notes and records started
      // phases through the same frame-owned routing (HS2-ANRXAE).
      linkedWritable = frame ? linkedReaderCanUpdate(frame, active) : false,
      canUpdate = frame ? linkedWritable : editable && canUpdateSelected(),
      titleOwner = editable || linkedWritable;
    // Keep the existing coalesced publication reactive even while local purpose owns the draft (HS2-VBFSZJ).
    const publishedNoteDraft = linked?.noteDraft ?? (editable ? readerNoteDraft.value : '');
    const readerScope = frame?.id ?? 'workspace-reader';
    const responseOwner = feedbackResponseDrafts.get({
      projectId: frame?.projectId ?? current.id,
      qualifiedId: ticket.qualified_id,
      surface: readerScope,
    });
    const renderedNotes: NoteCardProps[] = notes(ticket).map((note) => ({
      ...note,
      responseDraft: note.id === responseOwner?.request.id,
    }));
    if (responseOwner && !ticket.notes.some((note) => note.id === responseOwner.request.id)) {
      const [local] = notes({ ...ticket, notes: [responseOwner.request] });
      if (local)
        renderedNotes.push({
          ...local,
          kind: 'regular',
          title: 'Unsent response to removed request',
          responseDraft: true,
          responseRemoved: true,
        });
    }
    return {
      slug: ticket.slug,
      ticketKey: ticket.qualified_id,
      noteWindows,
      title: ticket.title,
      titleEditing: titleOwner && titleEditingSurface.value === 'reader',
      titleDraft: titleOwner ? titleDraft.value : ticket.title,
      canUpdate: canUpdate,
      canEditText: frame ? capabilities!.update : canUpdate,
      canAddNotes: frame ? active && capabilities!.notes : editable && canAddNotes(),
      canEditNotes: frame ? capabilities!.note_edit : editable && canEditNotes(),
      canDeleteNotes: frame ? active && capabilities!.note_delete : editable && canDeleteNotes(),
      canEditStartedPhase: frame
        ? linkedWritable && canEditStartedPhaseFor(frame.projectId, ticket.connection_id)
        : editable && canEditStartedPhaseSelected(),
      composingNote: linked ? linked.composingNote : editable && composingNote.value,
      composerDraft: linked ? linked.newNoteDraft : editable ? newNoteDraft.value : '',
      status: status(ticket.status),
      startedPhase: ticket.started_phase,
      phaseEstimate: phaseEstimatePresentation(ticket),
      priority: priority(ticket.priority),
      category: ticket.category ?? 'issue',
      tags: ticket.tags,
      tagSuggestions: canUpdate ? tagSuggestions() : undefined,
      details:
        linked?.detailsMode === 'write'
          ? linked.detailsDraft
          : editable && readerDetailsMode.value === 'write'
            ? readerDetailsDraft.value
            : ticket.details,
      liveClaim: liveClaimNotice(ticket),
      jobs: ticketJobs?.(frame?.projectId ?? current.id, ticket),
      advisoryClaim: editable ? advisoryClaimNotice(ticket) : undefined,
      noteDelivery: editable ? noteDeliveryNotice?.(ticket) : undefined,
      // Retry and Discard refresh the selected workspace ticket (HS2-BYAVFD).
      pendingOperations: editable ? pendingOperationsFor(ticket) : undefined,
      detailsMode: linked?.detailsMode ?? (editable ? readerDetailsMode.value : 'preview'),
      detailsSourceSizing: detailsSourceSizing?.(),
      detailsDirty:
        Boolean(linked && linked.detailsDraft !== ticket.details) ||
        (editable && readerDetailsDraft.value !== ticket.details),
      notes: renderedNotes,
      editingNoteId:
        responseOwner?.request.id ?? linked?.editingNoteId ?? (editable ? readerEditingNoteId.value : undefined),
      noteDraft: responseOwner ? (responseOwner.draft ?? '') : publishedNoteDraft,
      inlineFeedbackReplies: linked ? linked.inlineFeedbackReplies : editable ? readerInlineFeedbackReplies.value : {},
      feedbackChoiceSelections: linked
        ? linked.feedbackChoiceSelections
        : editable
          ? readerFeedbackChoiceSelections.value
          : {},
      blockedReason: ticket.blocked_reason,
      blockedReasonEditing: linked?.blockedReasonEditing ?? (editable && readerBlockedReasonEditing.value),
      blockedReasonDraft:
        linked?.blockedReasonDraft ?? (editable ? readerBlockedReasonDraft.value : (ticket.blocked_reason ?? '')),
      providerName: 'Hot Sheet Git',
      updatedLabel: `Updated ${ago(ticket.updated_at)}`,
      activeTab: activeTab,
      upNext: ticket.up_next,
      upNextEligible: canUpdate && (ticket.status === 'not_started' || ticket.status === 'started'),
      upNextDisabledReason: frame
        ? ticketUpNextDisabledReason([ticket], () => capabilities)
        : upNextDisabledReasonFor(ticket),
      feedbackNeeded: ticket.needs_review || fullTicketFeedbackNeeded(ticket),
      closeReason: ticket.close_reason,
      latestConfidence: ticket.latest_confidence,
      duplicateTarget: duplicateTargetFor(ticket, frame?.projectId ?? current.id),
      timelineEntries: timeline(ticket),
      milestoneFields:
        activeTab === 'timeline' ? milestoneFields?.(current.id, ticket, canUpdate, capabilities) : undefined,
      timelineUsage: timelineUsage(ticket),
      attachments: attachmentItems(ticket, current),
      attachmentContext: attachmentContext(ticket, current),
      codeReview: frame ? frame.codeReview?.review : editable ? codeReview.value : undefined,
      codeReviewLoading: frame ? Boolean(frame.codeReview?.loading) : editable && codeReviewLoading.value,
      codeReviewMessage: frame ? (frame.codeReview?.message ?? '') : editable ? codeReviewMessage.value : '',
      expandedCodeReviewCommits: frame || editable ? expandedCodeReviewCommits.value : [],
      followUpLink: followUpLinkFor(current.id, ticket.connection_id),
      attachmentsEnabled: frame ? active && capabilities!.attachments : editable && canUseAttachments(),
      attachmentsEditable: frame
        ? active && (capabilities!.attachment_edit ?? capabilities!.attachments)
        : editable && canEditAttachments(),
      attachmentsRemovable: frame
        ? active && (capabilities!.attachment_delete ?? capabilities!.attachment_edit ?? capabilities!.attachments)
        : editable && canRemoveAttachments(),
      attachmentMessage: editable || (frame && active) ? attachmentMessage.value : '',
      attachmentFilenameEdit:
        attachmentFilenameEditing?.value?.scope === readerScope &&
        attachmentFilenameEditing.value.ticketKey === ticket.qualified_id
          ? attachmentFilenameEditing.value
          : undefined,
      attachmentLabelEditing: attachmentLabelEditingKey(attachmentLabelEditing.value, readerScope),
      attachmentLabelDraft: attachmentLabelEditingDraft(attachmentLabelEditing.value, readerScope),
      attachmentLabelConflict: attachmentLabelConflictFor(
        attachmentLabelConflict?.value,
        readerScope,
        ticket.qualified_id,
      ),
      largeText: readerLargeText.value,
      // A linked reader shows its own frame's conflict card, beneath the field it resolves (HS2-JT2AFG).
      fieldConflict: frame ? frame.fieldConflict?.conflict : editable ? fieldConflict.value : undefined,
      fieldConflictResolution: frame
        ? (frame.fieldConflict?.resolution ?? '')
        : editable
          ? fieldConflictResolution.value
          : '',
      active: active,
      frameId: readerScope,
      open: open,
      projectName: current.name,
      stackPosition: stackPosition,
      stackSize: stackSize,
      attachmentMenu: attachmentMenuSurfaceProps({ readerScope }),
      evidence: changeEvidenceSurfaceProps(readerScope),
      followUpLinkDialog: followUpLinkDialogFor(readerScope),
      blockers: blockersFor(readerScope),
      blockerDialog: blockerDialogFor(readerScope),
      readOnly: frame ? !capabilities!.update && !capabilities!.note_edit && !capabilities!.notes : !editable,
    } satisfies ReaderLayerSurfaceProps;
  }
  function readerLayerSurface(layer: Parameters<typeof readerLayerProps>[0]) {
    return <ReaderLayerSurface {...readerLayerProps(layer)} />;
  }
  // Media opened from a stacked (linked) reader belongs to that reader's ticket and project (HS2-97E0QR).
  function gallerySourceFor(target: Element): GallerySource | undefined {
    const frameId = target.closest<HTMLElement>('[data-component="ticket-reader"], [data-reader-part="header"]')
        ?.dataset.readerFrameId,
      frame = frameId ? linkedReaderStack.value.find((item) => item.id === frameId) : undefined,
      owner = frame ? projects.value.find((item) => item.id === frame.projectId) : undefined;
    if (!frame || !owner) return undefined;
    return {
      ticket: frame.ticket,
      project: owner,
      frameId: frame.id,
      // A linked reader's media is editable exactly when its own provider edits attachments (HS2-W8VEMP).
      readOnly: !(frame.capabilities.attachment_edit ?? frame.capabilities.attachments),
      update: (ticket) => {
        linkedReaderStack.value = linkedReaderStack.value.map((item) =>
          item.id === frame.id ? { ...item, ticket } : item,
        );
      },
    };
  }
  function openReaderLayers() {
    const current = project(),
      base =
        selectedTicket.value && current
          ? {
              id: 'workspace-reader',
              open: readerOpen.value,
              project: current,
              ticket: selectedTicket.value,
              activeTab: readerTab.value,
              frame: undefined,
            }
          : undefined,
      linked = linkedReaderStack.value.flatMap((frame) => {
        const project = projects.value.find((item) => item.id === frame.projectId);
        return project
          ? [{ id: frame.id, open: frame.open, project, ticket: frame.ticket, activeTab: frame.activeTab, frame }]
          : [];
      }),
      openLayers = [...(base?.open ? [base] : []), ...linked.filter((layer) => layer.open)];
    return { layers: [...(base ? [base] : []), ...linked], openLayers };
  }
  type ReaderLayer = ReturnType<typeof openReaderLayers>['layers'][number];
  function layerProps(layer: ReaderLayer, openLayers: readonly ReaderLayer[]) {
    const top = openLayers.at(-1)?.id,
      stackPosition = openLayers.findIndex((item) => item.id === layer.id) + 1 || 1,
      active = layer.id === top;
    return readerLayerProps({
      ticket: layer.ticket,
      current: layer.project,
      active,
      open: layer.open,
      editable: active && layer.id === 'workspace-reader',
      frame: layer.frame,
      activeTab: layer.activeTab,
      stackPosition,
      stackSize: Math.max(1, openLayers.length),
    });
  }
  function readerLayersSurfaceProps(): Parameters<typeof ReaderLayersSurface>[0] & { activeReaderId?: string } {
    if (phone?.()) return { layers: [] };
    const { layers, openLayers } = openReaderLayers(),
      pending = dependencies.pendingTicketReader?.value,
      // The loading reader is the frontmost layer, so the readers beneath it count it in their stack.
      stacked = pending ? openLayers.length + 1 : openLayers.length;
    return {
      layers: [
        ...layers.map((layer) => (
          <ReaderLayerSurface
            {...layerProps(layer, openLayers)}
            {...(pending && layer.open ? { active: false, stackSize: stacked } : {})}
          />
        )),
        ...(pending
          ? [
              <TicketReaderLoading
                slug={pending.slug}
                projectName={pending.projectName}
                stackPosition={stacked}
                stackSize={stacked}
              />,
            ]
          : []),
      ],
      activeReaderId: pending ? 'ticket-reader-loading' : openLayers.at(-1)?.id,
    };
  }
  /**
   * The open reader layers as pushed views of the phone navigation stack (HS2-AZTESX), keyed by frame
   * id: the same props the modal reader renders, so drafts, routing, and capabilities are unchanged.
   */
  function phoneReaderViews(): Map<string, NavStackView> {
    const { openLayers } = openReaderLayers(),
      selectedProjectId = project()?.id;
    return new Map(
      openLayers.map((layer) => [
        layer.id,
        ticketReaderNavigationView({
          ...layerProps(layer, openLayers),
          viewKey: phoneReaderViewKey(layer.id),
          otherProjectName: layer.project.id === selectedProjectId ? undefined : layer.project.name,
        }),
      ]),
    );
  }
  return { readerLayerSurface, gallerySourceFor, readerLayersSurfaceProps, phoneReaderViews };
}
