import { delegate, delegateCapture, type Signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import { ANNOTATION_INTENT_ORDER, annotationDefaultIntent } from '../annotation-intents';
import {
  type AnnotationArrowHead,
  Api,
  type AttachmentMetadata,
  type FullTicket,
  type MediaAnnotation,
  type TicketRow,
} from '../api';
import { type AttachmentFilenameEditing, createAttachmentFilenameEditor } from '../attachment-filename-editing';
import { wireAttachmentFilenameEditor } from '../attachment-filename-interactions';
import {
  type AttachmentLabelConflict,
  type AttachmentLabelEditing,
  createAttachmentLabelEditor,
} from '../attachment-label-editing';
import { attachmentOwnerTarget } from '../attachment-owner';
import { namesAttachmentTicket, resolveAttachmentTicket } from '../attachment-references';
import { browserRandomId } from '../browser-id';
import {
  type AttachmentContextMenuRequest,
  wireAttachmentContextMenuOpeners,
} from '../components/attachment-context-menu-interactions';
import {
  attachmentGalleryAnnotationVisible,
  attachmentGalleryDefaultRange,
  type AttachmentGalleryGeometry,
  type AttachmentGalleryImage,
  attachmentGalleryImageIndex,
  attachmentGallerySelectionUrl,
  attachmentGallerySwipeDirection,
  type AttachmentGallerySwipeGesture,
  attachmentGallerySwipeGesture,
  attachmentGalleryZoomModel,
} from '../components/attachment-gallery';
import {
  type AttachmentGalleryControlBindings,
  wireAttachmentGalleryControls,
  wireGalleryVolumeSurface,
} from '../components/attachment-gallery-interactions';
import { GalleryVolumePanel } from '../components/gallery-volume-panel';
import { attachmentBatchPurpose } from '../components/ticket-attachments';
import { wireTicketAttachmentActions } from '../components/ticket-attachments-interactions';
import { copyText } from '../copy-text';
import { AUTOSAVE_DELAY_MS } from '../debounced-autosave';
import { listenForDesktopRecovery } from '../desktop-recovery-flush';
import { flushDraftInputs } from '../draft-input-coalescing';
import { featureOn } from '../feature-areas';
import {
  clampAnnotationCoordinate,
  drawGalleryAnnotation,
  type GalleryAnnotationTool,
  galleryGestureLargeEnough,
  pickGalleryAnnotation,
  translateGalleryAnnotation,
} from '../gallery-annotation-editor';
import { galleryGestureAnnotation } from '../gallery-annotation-gesture';
import { galleryCropFromDrag } from '../gallery-crop';
import { galleryDragModifiers } from '../gallery-drag-modifiers';
import {
  ATTACHMENTS_AND_GALLERY_ACTIONS,
  ATTACHMENTS_AND_GALLERY_TARGETS,
} from '../interaction-attrs/attachments-and-gallery';
import { INPUT_DIALOG_TARGETS } from '../interaction-attrs/input-dialogs';
import { ticketDraftKey } from '../ticket-draft-store';
import { reconcileTicketReaderFrame, type TicketReaderFrame } from '../ticket-reader-stack';
import { data } from './dom';
import { applyGalleryToolShortcut, toggleGalleryMarkupSession } from './gallery-shortcut-entry';
import { type AttachmentMenu, type GallerySource, type Project } from './types';

/**
 * The shell's right rail while its panel shows the ticket inspector (not the terminal rail's list).
 * Workbench panel content and the Pane header have no public hook yet (KF-MWMMTW, allowlisted by HS2-HJNN9T).
 */
export const INSPECTOR_RAIL_DROP_TARGET =
  '#app-right-rail:has(> .kui-workbench__panel-content > .kui-pane > .kui-pane__header [data-component="ticket-inspector-header"])';

/** Live application bindings used by this handler group. */
export interface AttachmentAndGalleryInteractionsDependencies {
  readonly selectedTicket: Signal<FullTicket | null>;
  /**
   * Whether the selected ticket's provider can act on existing attachments (`attachment_edit`).
   * The attachment menu's open/reveal/rename/remove actions are store operations, so an
   * append-only provider keeps the browser's own context menu instead (HS2-HSA64D).
   */
  readonly canEditAttachments?: () => boolean;
  /**
   * Whether the selected ticket's provider can delete existing attachments (`attachment_delete`).
   * A delete-only provider (Jira) opens the reduced row menu: Download, Copy reference, Remove
   * (HS2-51ADSG). Defaults to `canEditAttachments`.
   */
  readonly canRemoveAttachments?: () => boolean;
  readonly tickets: Signal<TicketRow[]>;
  /** Adds files to the selected ticket named by its source-qualified id, or to a linked reader frame (HS2-RCPSV6). */
  readonly addAttachments: (key: string, files: FileList | File[], frameId?: string) => Promise<void>;
  /** Stacked reader frames; a frame's attachment actions target its own ticket and project (HS2-W8VEMP). */
  readonly linkedReaderStack: Signal<TicketReaderFrame[]>;
  readonly replaceLinkedReaderFrame: (id: string, update: (frame: TicketReaderFrame) => TicketReaderFrame) => void;
  readonly project: () => Project | undefined;
  readonly api: () => Api;
  readonly attachmentMessage: Signal<string>;
  /** The open batch label editor, owned by application state (HS2-SG0AZY). */
  readonly attachmentLabelEditing: Signal<AttachmentLabelEditing | undefined>;
  /** An unmergeable batch label recovery copy waiting for the user's choice (HS2-9DQXGY). */
  readonly attachmentLabelConflict?: Signal<AttachmentLabelConflict | undefined>;
  readonly attachmentFilenameEditing: Signal<AttachmentFilenameEditing | undefined>;
  readonly showToast: (message: string) => void;
  readonly refreshProject: ({ showLoading }?: { showLoading?: boolean }) => Promise<void>;
  readonly galleryImages: (ticket?: FullTicket | null, project?: Project) => AttachmentGalleryImage[];
  readonly resetAttachmentGallery: (url?: string, source?: GallerySource) => void;
  /** The stacked reader's ticket and project owning a gallery opener, if it is not the workspace reader (HS2-97E0QR). */
  readonly gallerySourceFor: (target: Element) => GallerySource | undefined;
  /** The source the open gallery shows, so its menu acts on that ticket (HS2-W8VEMP). */
  readonly activeGallerySource?: () => GallerySource | undefined;
  readonly shiftGallery: (delta: number) => void;
  readonly attachmentGalleryGeometry: Signal<AttachmentGalleryGeometry>;
  readonly attachmentGalleryScale: Signal<number | undefined>;
  readonly attachmentGalleryUrl: Signal<string | undefined>;
  readonly attachmentMenu: Signal<AttachmentMenu | undefined>;
  readonly syncAttachmentGalleryMeasurement: () => void;
  readonly activeAttachmentGalleryVideo: (target?: EventTarget | null) => HTMLVideoElement | undefined;
  readonly attachmentGalleryDuration: Signal<number>;
  readonly error: Signal<string>;
  readonly attachmentGalleryMarkup: Signal<boolean>;
  readonly attachmentGallerySaveState?: Signal<'idle' | 'saving' | 'failed'>;
  readonly attachmentGalleryCropMode: Signal<boolean>;
  readonly attachmentGalleryCrop: Signal<FullTicket['attachments'][number]['crop']>;
  readonly attachmentGalleryOriginalSize: Signal<{ width: number; height: number }>;
  readonly beginGalleryCrop: () => Promise<void>;
  readonly restoreGalleryCrop: () => Promise<void>;
  readonly finishGalleryCrop: () => Promise<void>;
  readonly finishGalleryAnnotationSession: () => void;
  readonly discardGalleryAnnotationSession?: () => void;
  readonly beginGalleryAnnotationSession: () => void;
  readonly attachmentGalleryDrawMode: Signal<boolean>;
  readonly attachmentGalleryTool: Signal<GalleryAnnotationTool>;
  readonly attachmentGallerySelectedAnnotation: Signal<string | undefined>;
  readonly attachmentGalleryAnnotations: Signal<MediaAnnotation[]>;
  readonly updateGalleryPlaybackPresentation: (milliseconds: number) => void;
  readonly attachmentGalleryPlayhead: Signal<number>;
  attachmentRangeGesture: { annotationId: string; endpoint: 'start' | 'end'; before: MediaAnnotation[] } | undefined;
  attachmentAnnotationGesture:
    | {
        kind: 'draw' | 'move' | 'resize';
        pointerId: number;
        startX: number;
        startY: number;
        surface: DOMRect;
        annotation: MediaAnnotation;
        handle?: string;
        tool: GalleryAnnotationTool;
        samples: { x: number; y: number }[];
        startPoint: { x: number; y: number };
        before: MediaAnnotation[];
        /** The last pointer position, so a modifier key change can redo it (HS2-58BJ0P). */
        lastX?: number;
        lastY?: number;
      }
    | undefined;
  attachmentGalleryLivePlayhead: number;
  readonly attachmentGalleryPlaying: Signal<boolean>;
  attachmentGallerySvgPreviousFrame: number | undefined;
  attachmentGallerySvgFrame: number | undefined;
  readonly gallerySvgClock: (timestamp: number) => void;
  readonly stopGallerySvgClock: () => void;
  readonly attachmentGalleryVolumeOpen: Signal<boolean>;
  attachmentGalleryLiveVolume: number;
  readonly attachmentGalleryMuted: Signal<boolean>;
  readonly attachmentGalleryVolume: Signal<number>;
  attachmentSwipeGesture: AttachmentGallerySwipeGesture | undefined;
  readonly canUseAttachments: () => boolean;
}

/** Register this group only when the application wiring owner invokes it. */
export function wireAttachmentAndGalleryInteractions(dependencies: AttachmentAndGalleryInteractionsDependencies) {
  const lifetime = createScope();
  const {
    selectedTicket,
    tickets,
    addAttachments,
    project,
    api,
    attachmentMessage,
    attachmentLabelEditing,
    attachmentLabelConflict,
    attachmentFilenameEditing,
    showToast,
    refreshProject,
    galleryImages,
    resetAttachmentGallery,
    gallerySourceFor,
    shiftGallery,
    attachmentGalleryGeometry,
    attachmentGalleryScale,
    attachmentGalleryUrl,
    attachmentMenu,
    syncAttachmentGalleryMeasurement,
    activeAttachmentGalleryVideo,
    attachmentGalleryDuration,
    error,
    attachmentGalleryMarkup,
    attachmentGallerySaveState,
    attachmentGalleryCropMode,
    attachmentGalleryCrop,
    attachmentGalleryOriginalSize,
    beginGalleryCrop,
    restoreGalleryCrop,
    finishGalleryCrop,
    finishGalleryAnnotationSession,
    discardGalleryAnnotationSession,
    beginGalleryAnnotationSession,
    attachmentGalleryDrawMode,
    attachmentGalleryTool,
    attachmentGallerySelectedAnnotation,
    attachmentGalleryAnnotations,
    updateGalleryPlaybackPresentation,
    attachmentGalleryPlayhead,
    attachmentGalleryPlaying,
    gallerySvgClock,
    stopGallerySvgClock,
    attachmentGalleryVolumeOpen,
    attachmentGalleryMuted,
    attachmentGalleryVolume,
    canUseAttachments,
    linkedReaderStack,
    replaceLinkedReaderFrame,
  } = dependencies;
  /**
   * The ticket an attachment action belongs to: a linked reader frame's own ticket, reached through
   * its owning project and provider capabilities, or the workspace selection (HS2-W8VEMP).
   */
  interface AttachmentOwner {
    readonly projectId: string;
    readonly ticket: FullTicket;
    readonly client: Api;
    readonly canUse: boolean;
    readonly canEdit: boolean;
    readonly canRemove: boolean;
    readonly frameId?: string;
    readonly setTicket: (ticket: FullTicket) => void;
    readonly refresh: () => Promise<void>;
  }
  const galleryFrameId = (target: Element) =>
    target.closest('[data-component="attachment-gallery"]') ? dependencies.activeGallerySource?.()?.frameId : undefined;
  const frameIdOf = (target: Element | null | undefined) => {
    const id = target?.closest<HTMLElement>('[data-reader-frame-id]')?.dataset.readerFrameId;
    return id && id !== 'workspace-reader' ? id : undefined;
  };
  function attachmentOwner(frameId?: string): AttachmentOwner | undefined {
    const target = attachmentOwnerTarget(frameId, linkedReaderStack.value, {
      projectId: project()?.id,
      ticket: selectedTicket.value,
    });
    if (!target) return undefined;
    if (target.kind === 'frame') {
      const { frame } = target;
      return {
        projectId: frame.projectId,
        ticket: frame.ticket,
        client: new Api(frame.apiPath),
        canUse: target.canUse,
        canEdit: target.canEdit,
        canRemove: target.canRemove,
        frameId: frame.id,
        setTicket: (ticket) => {
          flushDraftInputs();
          replaceLinkedReaderFrame(frame.id, (current) => reconcileTicketReaderFrame(current, ticket));
        },
        refresh: () => Promise.resolve(),
      };
    }
    return {
      projectId: target.projectId,
      ticket: target.ticket,
      client: api(),
      canUse: canUseAttachments(),
      canEdit: dependencies.canEditAttachments?.() ?? true,
      canRemove: dependencies.canRemoveAttachments?.() ?? dependencies.canEditAttachments?.() ?? true,
      setTicket: (updated) => {
        selectedTicket.value = updated;
      },
      refresh: () => refreshProject(),
    };
  }
  /**
   * The qualified id an attachment reference (a qualified id, or a slug two sources may share) routes
   * to: the owning ticket, then its own source's row, then the first listed one (HS2-RCPSV6).
   */
  const routedTicketId = (reference: string, owner: FullTicket | null | undefined = selectedTicket.value) =>
    resolveAttachmentTicket(reference, owner ?? undefined, tickets.value)?.qualified_id ?? reference;
  async function openSelectedAttachment(id: string, frameId?: string) {
    const owner = attachmentOwner(frameId);
    if (!owner) return;
    await owner.client.checkoutAttachmentAction(owner.projectId, owner.ticket.qualified_id, id, 'open');
  }
  function metadataForBatch(
    batch: HTMLElement,
    batch_id = batch.dataset.attachmentBatch || browserRandomId(),
  ): AttachmentMetadata {
    const role = batch.dataset.attachmentActorRole as 'human' | 'ai' | 'system' | 'unknown' | undefined;
    return {
      batch_id,
      batch_label: batch.querySelector<HTMLInputElement>('[name="attachment-batch-label"]')?.value.trim() || undefined,
      purpose: attachmentBatchPurpose(batch),
      actor: role
        ? {
            role,
            identity: batch.dataset.attachmentActorIdentity || undefined,
            display_name: batch.dataset.attachmentActorName || undefined,
          }
        : undefined,
    };
  }
  async function persistAttachmentMetadata(
    ids: readonly string[],
    metadata: AttachmentMetadata,
    frameId?: string,
  ): Promise<boolean> {
    const owner = attachmentOwner(frameId);
    if (!owner || !owner.canEdit || !ids.length) return false;
    // No inline progress line: the global server-busy indicator covers the request (HS2-GHA1D3).
    attachmentMessage.value = '';
    try {
      const result = await owner.client.updateCheckoutAttachmentMetadata(
        owner.projectId,
        owner.ticket.qualified_id,
        [...ids],
        metadata,
      );
      owner.setTicket(result.ticket);
      attachmentMessage.value = '';
      showToast('Attachment group updated.');
      await owner.refresh();
      return true;
    } catch (reason) {
      // HS2-M4P3QM: the refusal is announced; the tab keeps its line.
      const message = reason instanceof Error ? reason.message : String(reason);
      attachmentMessage.value = `Update failed: ${message}`;
      showToast(`Could not update the attachment group. ${message}`);
      return false;
    }
  }
  // The batch label is ticket text (HS2-0QQHSZ): a controlled draft with a local recovery copy keyed by
  // project, ticket, and batch, written once when focus leaves the editor or the page hides.
  // The label editor's scope is its reader frame id (or the inspector), so a linked frame's label
  // edit drafts, merges, and saves against that frame's own ticket (HS2-W8VEMP).
  const scopeFrame = (scope?: string) =>
    scope && linkedReaderStack.value.some((item) => item.id === scope) ? scope : undefined;
  const filenameEditor = createAttachmentFilenameEditor(attachmentFilenameEditing);
  lifetime.add(wireAttachmentFilenameEditor(document.body, filenameEditor));
  const labelEditor = createAttachmentLabelEditor({
    editing: attachmentLabelEditing,
    draftKey: (batchKey) => {
      const owner = attachmentOwner(scopeFrame(attachmentLabelEditing.value?.scope));
      return owner
        ? ticketDraftKey(owner.projectId, owner.ticket.qualified_id, 'attachment_label', batchKey)
        : undefined;
    },
    currentLabel: (edit) =>
      attachmentOwner(scopeFrame(edit.scope))?.ticket.attachments.find((item) => edit.ids?.includes(item.id))
        ?.batch_label ?? '',
    describe: (batch) => metadataForBatch(batch),
    save: (edit, label) =>
      persistAttachmentMetadata(
        edit.ids ?? [],
        { ...edit.metadata, batch_label: label || undefined },
        scopeFrame(edit.scope),
      ),
    notify: showToast,
    conflict: attachmentLabelConflict,
    ticketKey: (scope) => attachmentOwner(scopeFrame(scope))?.ticket.qualified_id,
  });
  const flushLabelOnHide = () => {
    void labelEditor.flush();
    void filenameEditor.finish();
  };
  document.defaultView?.addEventListener('pagehide', flushLabelOnHide, { signal: lifetime.signal });
  if (document.defaultView)
    listenForDesktopRecovery(
      document.defaultView,
      () => {
        labelEditor.captureRecovery();
        filenameEditor.captureRecovery();
      },
      { signal: lifetime.signal },
    );
  document.addEventListener(
    'visibilitychange',
    () => {
      if (document.visibilityState === 'hidden') flushLabelOnHide();
    },
    { signal: lifetime.signal },
  );
  // The shell's right rail is a Workbench panel whose toolbar and padding Kerf owns (HS2-QQW6CT), so a
  // drop anywhere on the rail while it shows a ticket inspector attaches to that ticket; the app-owned
  // header and body wrappers carry the highlight.
  lifetime.add(
    wireTicketAttachmentActions(document.body, {
      addFiles: (files, origin) => {
        const frameId = frameIdOf(origin),
          owner = attachmentOwner(frameId)?.ticket,
          row = frameId ? null : origin.closest<HTMLElement>('[data-ticket-key], [data-ticket-slug]'),
          // A row attaches only to its own ticket, never a sibling source's same-slug one (HS2-0SB96H):
          // the drop names the ticket by its qualified id (HS2-RCPSV6).
          key = row
            ? (row.dataset.ticketKey ??
              (owner && row.dataset.ticketSlug === owner.slug ? owner.qualified_id : undefined))
            : owner?.qualified_id;
        if (key) void addAttachments(key, files, frameId);
      },
      extraDropTargets: INSPECTOR_RAIL_DROP_TARGET,
      labelEditor,
      changePurpose: (batch, ids) => {
        void persistAttachmentMetadata(ids, metadataForBatch(batch), frameIdOf(batch));
      },
      regroup: (id, source, destination) => {
        if (!source) return;
        const frameId = frameIdOf(source);
        if (!destination) {
          const role = source.dataset.attachmentActorRole as 'human' | 'ai' | 'system' | 'unknown' | undefined;
          void persistAttachmentMetadata(
            [id],
            {
              batch_id: browserRandomId(),
              batch_label: 'New group',
              actor: role
                ? {
                    role,
                    identity: source.dataset.attachmentActorIdentity || undefined,
                    display_name: source.dataset.attachmentActorName || undefined,
                  }
                : undefined,
            },
            frameId,
          );
          return;
        }
        if (destination !== source) void persistAttachmentMetadata([id], metadataForBatch(destination), frameId);
      },
    }),
  );
  lifetime.add(
    delegate(document.body, 'dblclick', ATTACHMENTS_AND_GALLERY_ACTIONS.openAttachmentRow.selector, (event, target) => {
      if ((event.target as Element).closest('button, input, a, wa-button')) return;
      openSelectedAttachment(data(target).attachmentActionId!, frameIdOf(target)).catch((reason: unknown) => {
        error.value = reason instanceof Error ? reason.message : String(reason);
      });
    }),
  );
  lifetime.add(
    delegate(
      document.body,
      'click',
      ATTACHMENTS_AND_GALLERY_ACTIONS.openAttachmentGallery.selector,
      (_event, target) => {
        // Media in a stacked reader belongs to that reader's ticket, not the workspace selection.
        const source = gallerySourceFor(target),
          selection = data(target),
          url = attachmentGallerySelectionUrl(galleryImages(source?.ticket, source?.project), {
            url: selection.attachmentUrl,
            ticket: selection.attachmentTicket,
            name: selection.attachmentName,
            attachmentId: selection.galleryAttachmentId,
          });
        if (url) resetAttachmentGallery(url, source);
      },
    ),
  );
  // Row, gallery, and reference menus open and position through the wiring the UX demo shares (HS2-1RQA1E).
  lifetime.add(
    wireAttachmentContextMenuOpeners(document.body, {
      canOpenFromPointer: (target) => {
        const owner = attachmentOwner(frameIdOf(target) ?? galleryFrameId(target));
        // A delete-only provider's row opens its reduced menu; its media keeps the browser menu.
        if (owner && !owner.canEdit) return owner.canRemove && target.dataset.attachmentMenuKind === 'remote';
        return owner?.canEdit ?? dependencies.canEditAttachments?.() ?? true;
      },
      open: openAttachmentContextMenu,
    }),
  );
  lifetime.add(
    delegateCapture(document.body, 'load', ATTACHMENTS_AND_GALLERY_TARGETS.galleryImage.selector, () => {
      syncAttachmentGalleryMeasurement();
    }),
  );
  lifetime.add(
    delegateCapture(
      document.body,
      'loadedmetadata',
      ATTACHMENTS_AND_GALLERY_TARGETS.galleryMedia.selector,
      (event, target) => {
        syncAttachmentGalleryMeasurement();
        if (target instanceof HTMLVideoElement && activeAttachmentGalleryVideo(event.target))
          attachmentGalleryDuration.value = Math.round(target.duration * 1000);
      },
    ),
  );
  lifetime.add(
    delegate(
      document.body,
      'click',
      ATTACHMENTS_AND_GALLERY_ACTIONS.openReferencedAttachment.selector,
      (event, target) => {
        event.preventDefault();
        const current = project(),
          ticket = data(target).attachmentTicket,
          name = data(target).attachmentName,
          // A reference inside a linked reader resolves against that reader's project (HS2-W8VEMP).
          frameOwner = attachmentOwner(frameIdOf(target));
        if (frameOwner?.frameId && ticket && name) {
          void frameOwner.client
            .checkoutAttachmentByNameAction(
              frameOwner.projectId,
              namesAttachmentTicket(ticket, frameOwner.ticket) ? frameOwner.ticket.qualified_id : ticket,
              name,
              'open',
            )
            .catch((reason: unknown) => {
              error.value = reason instanceof Error ? reason.message : String(reason);
            });
          return;
        }
        if (current && ticket && name)
          void api()
            .checkoutAttachmentByNameAction(current.id, routedTicketId(ticket), name, 'open')
            .catch((reason: unknown) => {
              error.value = reason instanceof Error ? reason.message : String(reason);
            });
      },
    ),
  );
  function openAttachmentContextMenu({ x, y, trigger, kind, origin, target }: AttachmentContextMenuRequest) {
    const reader = target.closest<HTMLElement>('[data-component="ticket-reader"], [data-reader-part="header"]')?.dataset
      .readerFrameId;
    if (origin === 'gallery' && target.matches(ATTACHMENTS_AND_GALLERY_ACTIONS.openGalleryAttachmentMenu.selector)) {
      const active = attachmentGalleryUrl.value,
        images = galleryImages(),
        index = active ? attachmentGalleryImageIndex(images, active) : -1,
        image = index >= 0 ? images[index] : undefined;
      if (image?.ticket)
        attachmentMenu.value = {
          x,
          y,
          trigger,
          ticket: image.ticket,
          name: image.name,
          url: image.url,
          id: image.attachmentId,
          kind,
          // The gallery's menu acts on the ticket the gallery shows, which may be a linked frame's.
          owner: galleryFrameId(target),
        };
      return;
    }
    if (target.matches(ATTACHMENTS_AND_GALLERY_ACTIONS.openAttachmentMenu.selector)) {
      const item = target.closest<HTMLElement>('[data-component="ticket-attachment-item"]'),
        ticket = attachmentOwner(frameIdOf(target))?.ticket,
        name = item?.dataset.attachmentName,
        url = item?.dataset.attachmentUrl,
        id = item?.dataset.attachmentActionId;
      if (ticket && name && url && id)
        attachmentMenu.value = { x, y, trigger, ticket: ticket.qualified_id, name, url, id, kind, reader };
      return;
    }
    const ticket = data(target).attachmentTicket ?? attachmentOwner(frameIdOf(target))?.ticket.qualified_id,
      name = data(target).attachmentName,
      url = data(target).attachmentUrl,
      id = data(target).attachmentActionId ?? data(target).galleryAttachmentId;
    if (ticket && name && url) attachmentMenu.value = { x, y, trigger, ticket, name, url, id, kind, reader };
  }
  /** The frame owning a menu: the gallery's source frame, else the reader the menu opened in. */
  const menuFrameId = (menu: AttachmentMenu) => menu.owner ?? (menu.reader && scopeFrame(menu.reader));
  async function attachmentMenuHostAction(menu: AttachmentMenu, action: 'open' | 'reveal' | 'path') {
    const owner = attachmentOwner(menuFrameId(menu) || undefined);
    if (!owner) return undefined;
    return menu.id && namesAttachmentTicket(menu.ticket, owner.ticket)
      ? owner.client.checkoutAttachmentAction(owner.projectId, owner.ticket.qualified_id, menu.id, action)
      : owner.frameId
        ? owner.client.checkoutAttachmentByNameAction(owner.projectId, owner.ticket.qualified_id, menu.name, action)
        : owner.client.checkoutAttachmentByNameAction(
            owner.projectId,
            routedTicketId(menu.ticket, owner.ticket),
            menu.name,
            action,
          );
  }
  lifetime.add(
    delegate(
      document.body,
      'click',
      ATTACHMENTS_AND_GALLERY_ACTIONS.attachmentMenuAction.selector,
      (_event, target) => {
        const menu = attachmentMenu.value,
          action = data(target).itemId;
        if (!menu) return;
        attachmentMenu.value = undefined;
        if (action === 'download') {
          const link = document.createElement('a');
          link.href = menu.url;
          link.download = menu.name;
          link.click();
          return;
        }
        if (action === 'copy-reference') {
          const owner = attachmentOwner(menuFrameId(menu) || undefined),
            local = owner ? namesAttachmentTicket(menu.ticket, owner.ticket) : false;
          void copyText(`attachment:${local ? '' : `[${menu.ticket}]`}${menu.name}`)
            .then(() => {
              showToast('Attachment reference copied to clipboard.');
            })
            .catch((reason: unknown) => {
              error.value = `Copy failed: ${reason instanceof Error ? reason.message : String(reason)}`;
            });
          return;
        }
        if (action === 'copy-path') {
          void attachmentMenuHostAction(menu, 'path')
            .then(
              (result) =>
                result &&
                copyText(result.path).then(() => {
                  showToast('Attachment path copied to clipboard.');
                }),
            )
            .catch((reason: unknown) => {
              error.value = reason instanceof Error ? reason.message : String(reason);
            });
          return;
        }
        if (action === 'rename') {
          const owner = attachmentOwner(menuFrameId(menu) || undefined);
          if (!owner?.canEdit || !menu.id) return;
          const id = menu.id;
          filenameEditor.begin(
            { scope: menu.reader ?? 'inspector', ticketKey: owner.ticket.qualified_id, id, original: menu.name },
            ticketDraftKey(owner.projectId, owner.ticket.qualified_id, 'attachment_filename', id),
            async (filename) => {
              const result = await owner.client.renameCheckoutAttachment(
                owner.projectId,
                owner.ticket.qualified_id,
                id,
                filename,
              );
              // A completed request must not replace a newly selected ticket.
              if (
                owner.frameId ||
                (project()?.id === owner.projectId && selectedTicket.value?.qualified_id === owner.ticket.qualified_id)
              )
                owner.setTicket(result.ticket);
              showToast('Attachment renamed.');
              await owner.refresh();
            },
          );
          requestAnimationFrame(() => {
            const field = Array.from(
              document.querySelectorAll<HTMLInputElement>(INPUT_DIALOG_TARGETS.filename.selector),
            ).find(
              (input) =>
                input.closest<HTMLElement>('[data-attachment-id]')?.dataset.attachmentId === id &&
                !input.closest('[hidden]'),
            );
            field?.focus();
            field?.select();
          });
          return;
        }
        if (action === 'remove') {
          if (menu.kind === 'host') resetAttachmentGallery();
          void removeSelectedAttachment(menu.id, menuFrameId(menu) || undefined);
          return;
        }
        if (action === 'open' || action === 'reveal')
          void attachmentMenuHostAction(menu, action)
            .then(() => {
              showToast(action === 'open' ? 'Opened attachment.' : 'Opened attachment location.');
            })
            .catch((reason: unknown) => {
              error.value = reason instanceof Error ? reason.message : String(reason);
            });
      },
    ),
  );
  const snapshotAnnotations = () => structuredClone(attachmentGalleryAnnotations.value),
    snapshotMarkup = () => ({
      annotations: snapshotAnnotations(),
      crop: attachmentGalleryCrop.value,
      cropMode: attachmentGalleryCropMode.value,
    }),
    undoAnnotations: ReturnType<typeof snapshotMarkup>[] = [],
    redoAnnotations: ReturnType<typeof snapshotMarkup>[] = [];
  let editGroup: string | undefined;
  function recordAnnotationChange(before: MediaAnnotation[], group?: string) {
    if (JSON.stringify(before) === JSON.stringify(attachmentGalleryAnnotations.value)) return;
    if (!group || editGroup !== group) undoAnnotations.push({ ...snapshotMarkup(), annotations: before });
    redoAnnotations.length = 0;
    editGroup = group;
  }
  /** Coalesces annotation-note keystrokes into one model update per typing pause or on blur. */
  let pendingNote: { id: string; text: string } | undefined,
    pendingNoteTimer: ReturnType<typeof setTimeout> | undefined;
  function flushGalleryNote() {
    if (pendingNoteTimer) clearTimeout(pendingNoteTimer);
    pendingNoteTimer = undefined;
    const note = pendingNote;
    pendingNote = undefined;
    if (!note) return;
    const before = snapshotAnnotations();
    attachmentGalleryAnnotations.value = attachmentGalleryAnnotations.value.map((item) =>
      item.id === note.id ? { ...item, text: note.text } : item,
    );
    recordAnnotationChange(before, `note:${note.id}`);
  }
  function scheduleGalleryNote(id: string, text: string) {
    if (pendingNote && pendingNote.id !== id) flushGalleryNote();
    pendingNote = { id, text };
    if (pendingNoteTimer) clearTimeout(pendingNoteTimer);
    pendingNoteTimer = setTimeout(flushGalleryNote, AUTOSAVE_DELAY_MS);
  }
  function recordCropChange(before: FullTicket['attachments'][number]['crop']) {
    if (JSON.stringify(before) === JSON.stringify(attachmentGalleryCrop.value)) return;
    undoAnnotations.push({ ...snapshotMarkup(), crop: before, cropMode: true });
    redoAnnotations.length = 0;
    editGroup = undefined;
  }
  function setGalleryTool(tool: GalleryAnnotationTool) {
    attachmentGalleryTool.value = tool;
    attachmentGalleryDrawMode.value = tool !== 'select';
    editGroup = undefined;
  }
  function annotationPoint(event: PointerEvent, surface: DOMRect) {
    return {
      x: clampAnnotationCoordinate(((event.clientX - surface.left) * 10_000) / surface.width),
      y: clampAnnotationCoordinate(((event.clientY - surface.top) * 10_000) / surface.height),
    };
  }
  lifetime.add(
    delegate(document.body, 'click', ATTACHMENTS_AND_GALLERY_ACTIONS.retryGallerySave.selector, () => {
      finishGalleryAnnotationSession();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', ATTACHMENTS_AND_GALLERY_ACTIONS.discardGallerySave.selector, () => {
      discardGalleryAnnotationSession?.();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', ATTACHMENTS_AND_GALLERY_ACTIONS.toggleGalleryCrop.selector, () => {
      if (attachmentGalleryCropMode.value) void finishGalleryCrop();
      else void beginGalleryCrop();
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', ATTACHMENTS_AND_GALLERY_ACTIONS.restoreGalleryCrop.selector, () => {
      const before = attachmentGalleryCrop.value;
      void restoreGalleryCrop().then(() => {
        recordCropChange(before);
      });
    }),
  );
  let cropGesture:
    | {
        pointerId: number;
        start: { x: number; y: number };
        before: FullTicket['attachments'][number]['crop'];
        surface: DOMRect;
      }
    | undefined;
  lifetime.add(
    delegateCapture(
      document.body,
      'pointerdown',
      ATTACHMENTS_AND_GALLERY_TARGETS.galleryCropSurface.selector,
      (event, target) => {
        if (!attachmentGalleryMarkup.value || !attachmentGalleryCropMode.value) return;
        const pointer = event as PointerEvent,
          surface = target.getBoundingClientRect();
        if (!surface.width || !surface.height) return;
        event.preventDefault();
        event.stopPropagation();
        event.stopImmediatePropagation();
        const start = annotationPoint(pointer, surface);
        cropGesture = { pointerId: pointer.pointerId, start, before: attachmentGalleryCrop.value, surface };
      },
    ),
  );
  document.addEventListener(
    'pointermove',
    (event) => {
      if (!cropGesture || event.pointerId !== cropGesture.pointerId) return;
      event.preventDefault();
      const { width, height } = attachmentGalleryOriginalSize.value;
      attachmentGalleryCrop.value = galleryCropFromDrag(
        cropGesture.start,
        annotationPoint(event, cropGesture.surface),
        width,
        height,
      );
    },
    { signal: lifetime.signal },
  );
  document.addEventListener(
    'pointerup',
    (event) => {
      if (!cropGesture || event.pointerId !== cropGesture.pointerId) return;
      event.preventDefault();
      const { width, height } = attachmentGalleryOriginalSize.value;
      attachmentGalleryCrop.value =
        galleryCropFromDrag(cropGesture.start, annotationPoint(event, cropGesture.surface), width, height) ??
        cropGesture.before;
      recordCropChange(cropGesture.before);
      cropGesture = undefined;
    },
    { signal: lifetime.signal },
  );
  document.addEventListener(
    'pointercancel',
    (event) => {
      if (!cropGesture || event.pointerId !== cropGesture.pointerId) return;
      attachmentGalleryCrop.value = cropGesture.before;
      cropGesture = undefined;
    },
    { signal: lifetime.signal },
  );
  lifetime.add(
    delegate(document.body, 'click', ATTACHMENTS_AND_GALLERY_ACTIONS.selectGalleryTool.selector, (_event, target) => {
      const tool = data(target).tool;
      if (tool === 'select' || tool === 'freehand' || tool === 'arrow' || tool === 'insertion' || tool === 'strike') {
        setGalleryTool(tool);
        attachmentGallerySelectedAnnotation.value = undefined;
      }
    }),
  );
  lifetime.add(
    delegate(
      document.body,
      'click',
      ATTACHMENTS_AND_GALLERY_ACTIONS.selectGalleryAnnotation.selector,
      (event, target) => {
        event.stopPropagation();
        attachmentGallerySelectedAnnotation.value = data(target).annotationId;
      },
    ),
  );
  lifetime.add(
    delegate(
      document.body,
      'dblclick',
      ATTACHMENTS_AND_GALLERY_ACTIONS.editGalleryAnnotation.selector,
      (event, target) => {
        event.stopPropagation();
        const id = data(target).annotationId;
        attachmentGallerySelectedAnnotation.value = id;
        requestAnimationFrame(() =>
          document.querySelector<HTMLTextAreaElement>('.attachment-gallery__editor textarea')?.focus(),
        );
      },
    ),
  );
  lifetime.add(
    delegate(document.body, 'input', ATTACHMENTS_AND_GALLERY_ACTIONS.editGalleryNote.selector, (event) => {
      const id = attachmentGallerySelectedAnnotation.value,
        field = event.target as HTMLTextAreaElement;
      if (!id) return;
      // The textarea keeps the live draft; the annotation model (canvas label, notes list, overlay
      // preview, undo history) catches up once typing pauses rather than on every keystroke (HS2-WNMFCY).
      scheduleGalleryNote(id, field.value);
    }),
  );
  lifetime.add(
    delegate(document.body, 'focusout', ATTACHMENTS_AND_GALLERY_ACTIONS.editGalleryNote.selector, () => {
      flushGalleryNote();
    }),
  );
  lifetime.add(() => {
    if (pendingNoteTimer) clearTimeout(pendingNoteTimer);
    pendingNote = undefined;
  });
  lifetime.add(
    // Kerf multi-select ChoiceChips: each intent is a native checkbox whose change toggles it (HS2-HTRFDS).
    delegate(
      document.body,
      'change',
      ATTACHMENTS_AND_GALLERY_ACTIONS.toggleGalleryIntent.selector,
      (_event, target) => {
        const id = attachmentGallerySelectedAnnotation.value,
          intent = (target as HTMLInputElement).value,
          order: readonly string[] = ANNOTATION_INTENT_ORDER;
        if (!id || !intent || !order.includes(intent)) return;
        const before = snapshotAnnotations();
        attachmentGalleryAnnotations.value = attachmentGalleryAnnotations.value.map((item) => {
          if (item.id !== id) return item;
          const fallback = annotationDefaultIntent(item),
            selected = new Set(item.intents?.length ? item.intents : [fallback]);
          if (selected.has(intent)) selected.delete(intent);
          else selected.add(intent);
          const intents = order.filter((candidate) => selected.has(candidate));
          return {
            ...item,
            intents: intents.length === 0 || (intents.length === 1 && intents[0] === fallback) ? [] : intents,
          };
        });
        recordAnnotationChange(before);
      },
    ),
  );
  lifetime.add(
    delegate(document.body, 'change', ATTACHMENTS_AND_GALLERY_ACTIONS.toggleGalleryClosed.selector, (event) => {
      const id = attachmentGallerySelectedAnnotation.value,
        checked = (event.target as HTMLInputElement).checked;
      if (!id) return;
      const before = snapshotAnnotations();
      attachmentGalleryAnnotations.value = attachmentGalleryAnnotations.value.map((item) =>
        item.id === id && item.shape?.type === 'freehand'
          ? { ...item, shape: { ...item.shape, closed: checked } }
          : item,
      );
      recordAnnotationChange(before);
    }),
  );
  lifetime.add(
    delegate(document.body, 'change', ATTACHMENTS_AND_GALLERY_ACTIONS.changeGalleryArrowHead.selector, (event) => {
      const id = attachmentGallerySelectedAnnotation.value,
        target = event.target as HTMLSelectElement,
        end = target.dataset.arrowEnd,
        head = target.value as AnnotationArrowHead;
      if (
        !id ||
        (end !== 'start' && end !== 'end') ||
        !['none', 'open', 'closed', 'flat', 'openCircle', 'closedCircle'].includes(head)
      )
        return;
      const before = snapshotAnnotations();
      attachmentGalleryAnnotations.value = attachmentGalleryAnnotations.value.map((item) => {
        if (item.id !== id || item.shape?.type !== 'arrow') return item;
        const shape = {
          ...item.shape,
          ...(end === 'start' ? { startHead: head } : { endHead: head }),
        };
        return { ...item, shape };
      });
      recordAnnotationChange(before);
    }),
  );
  lifetime.add(
    delegate(document.body, 'click', ATTACHMENTS_AND_GALLERY_ACTIONS.deleteGalleryAnnotation.selector, () => {
      const id = attachmentGallerySelectedAnnotation.value;
      // Erasing asks nothing: the markup undo stack records it (Cmd/Ctrl+Z) and nothing is written
      // until markup finishes or the gallery closes, so undo covers it (HS2-6S1346).
      if (!id) return;
      const before = snapshotAnnotations();
      attachmentGalleryAnnotations.value = attachmentGalleryAnnotations.value.filter((item) => item.id !== id);
      attachmentGallerySelectedAnnotation.value = undefined;
      recordAnnotationChange(before);
    }),
  );
  function setGalleryPlayhead(milliseconds: number, commit = true) {
    const next = Math.max(0, Math.min(attachmentGalleryDuration.value, Math.round(milliseconds))),
      video = activeAttachmentGalleryVideo();
    updateGalleryPlaybackPresentation(next);
    if (commit) attachmentGalleryPlayhead.value = next;
    if (video) video.currentTime = next / 1000;
  }
  function setGalleryAnnotationEndpoint(annotationId: string, endpoint: 'start' | 'end', milliseconds: number) {
    attachmentGalleryAnnotations.value = attachmentGalleryAnnotations.value.map((item) => {
      if (item.id !== annotationId) return item;
      const next = Math.max(0, Math.min(attachmentGalleryDuration.value, Math.round(milliseconds))),
        start = item.start_ms ?? next,
        end = item.end_ms ?? start;
      return endpoint === 'start'
        ? { ...item, start_ms: Math.min(next, end) }
        : { ...item, end_ms: Math.max(start, next) };
    });
  }
  function applyAnnotationGesture(
    gesture: NonNullable<AttachmentAndGalleryInteractionsDependencies['attachmentAnnotationGesture']>,
    clientX: number,
    clientY: number,
    modifiers: ReturnType<typeof galleryDragModifiers>,
  ) {
    const next = galleryGestureAnnotation(gesture, clientX, clientY, modifiers);
    if (!next) return;
    attachmentGalleryAnnotations.value = attachmentGalleryAnnotations.value.map((item) =>
      item.id === gesture.annotation.id ? next : item,
    );
  }
  lifetime.add(
    delegateCapture(
      document.body,
      'pointerdown',
      ATTACHMENTS_AND_GALLERY_TARGETS.galleryAnnotationSurface.selector,
      (event, target) => {
        if (!attachmentGalleryMarkup.value) return;
        const pointer = event as PointerEvent,
          surface = target.getBoundingClientRect(),
          point = annotationPoint(pointer, surface),
          handleElement = (pointer.target as Element).closest<HTMLElement>('[data-annotation-handle]'),
          handle = handleElement?.dataset.annotationHandle,
          annotation = handle
            ? attachmentGalleryAnnotations.value.find((item) => item.id === attachmentGallerySelectedAnnotation.value)
            : pickGalleryAnnotation(
                attachmentGalleryAnnotations.value.filter((item) =>
                  attachmentGalleryAnnotationVisible(
                    item,
                    dependencies.attachmentGalleryLivePlayhead,
                    attachmentGalleryDuration.value,
                  ),
                ),
                point,
                (7 * 10_000) / surface.width,
                (7 * 10_000) / surface.height,
              );
        if (annotation && attachmentGalleryTool.value === 'select') {
          event.preventDefault();
          event.stopPropagation();
          attachmentGallerySelectedAnnotation.value = annotation.id;
          dependencies.attachmentAnnotationGesture = {
            kind: handle ? 'resize' : 'move',
            pointerId: pointer.pointerId,
            startX: pointer.clientX,
            startY: pointer.clientY,
            surface,
            annotation: { ...annotation },
            handle,
            tool: 'select',
            samples: [],
            startPoint: point,
            before: snapshotAnnotations(),
          };
          return;
        }
        attachmentGallerySelectedAnnotation.value = undefined;
        const tool = attachmentGalleryTool.value;
        if (tool === 'select') return;
        event.preventDefault();
        event.stopPropagation();
        const timed = attachmentGalleryDuration.value > 0,
          base: MediaAnnotation = {
            id: browserRandomId(),
            x: point.x,
            y: point.y,
            width: 1,
            height: 1,
            text: '',
            ...(timed
              ? attachmentGalleryDefaultRange(
                  dependencies.attachmentGalleryLivePlayhead,
                  attachmentGalleryDuration.value,
                )
              : {}),
          },
          created = drawGalleryAnnotation(base, tool, point, point);
        const before = snapshotAnnotations();
        attachmentGalleryAnnotations.value = [...attachmentGalleryAnnotations.value, created];
        attachmentGallerySelectedAnnotation.value = created.id;
        dependencies.attachmentAnnotationGesture = {
          kind: 'draw',
          pointerId: pointer.pointerId,
          startX: pointer.clientX,
          startY: pointer.clientY,
          surface,
          annotation: created,
          tool,
          samples: [],
          startPoint: point,
          before,
        };
      },
    ),
  );
  document.addEventListener(
    'pointermove',
    (event) => {
      const gesture = dependencies.attachmentAnnotationGesture;
      if (!gesture || event.pointerId !== gesture.pointerId) return;
      event.preventDefault();
      gesture.lastX = event.clientX;
      gesture.lastY = event.clientY;
      applyAnnotationGesture(gesture, event.clientX, event.clientY, galleryDragModifiers(event));
      if (gesture.kind === 'draw' && gesture.tool === 'freehand')
        gesture.samples.push(annotationPoint(event, gesture.surface));
    },
    { signal: lifetime.signal },
  );
  // Shift (constrain) and Option/Alt (from center) reshape a drag in progress at once when pressed or
  // released, as in the ux-review editor (HS2-58BJ0P).
  const reshapeAnnotationGesture = (event: KeyboardEvent) => {
    const gesture = dependencies.attachmentAnnotationGesture;
    if (!gesture || gesture.lastX === undefined || gesture.lastY === undefined) return;
    if (event.key !== 'Shift' && event.key !== 'Alt') return;
    applyAnnotationGesture(gesture, gesture.lastX, gesture.lastY, galleryDragModifiers(event));
  };
  document.addEventListener('keydown', reshapeAnnotationGesture, { signal: lifetime.signal });
  document.addEventListener('keyup', reshapeAnnotationGesture, { signal: lifetime.signal });
  document.addEventListener(
    'pointerup',
    (event) => {
      const gesture = dependencies.attachmentAnnotationGesture;
      if (!gesture || event.pointerId !== gesture.pointerId) return;
      dependencies.attachmentAnnotationGesture = undefined;
      event.preventDefault();
      const annotation = attachmentGalleryAnnotations.value.find((item) => item.id === gesture.annotation.id);
      if (!annotation) return;
      if (gesture.kind === 'draw') {
        const points =
          annotation.shape?.type === 'freehand' || annotation.shape?.type === 'arrow'
            ? annotation.shape.points
            : [
                { x: annotation.x, y: annotation.y },
                { x: annotation.x + annotation.width, y: annotation.y + annotation.height },
              ];
        if (
          gesture.tool === 'select' ||
          !galleryGestureLargeEnough(
            gesture.tool,
            points,
            gesture.surface.width / 10_000,
            gesture.surface.height / 10_000,
          )
        ) {
          attachmentGalleryAnnotations.value = gesture.before;
          attachmentGallerySelectedAnnotation.value = undefined;
          return;
        }
        setGalleryTool('select');
        requestAnimationFrame(() =>
          document.querySelector<HTMLTextAreaElement>('.attachment-gallery__editor textarea')?.focus(),
        );
      }
      recordAnnotationChange(gesture.before);
    },
    { signal: lifetime.signal },
  );
  document.addEventListener(
    'pointercancel',
    (event) => {
      const gesture = dependencies.attachmentAnnotationGesture;
      if (!gesture || event.pointerId !== gesture.pointerId) return;
      attachmentGalleryAnnotations.value = gesture.before;
      dependencies.attachmentAnnotationGesture = undefined;
      attachmentGallerySelectedAnnotation.value = undefined;
    },
    { signal: lifetime.signal },
  );
  function insertDefaultGalleryAnnotation(tool: Exclude<GalleryAnnotationTool, 'select'>) {
    const surface = document.querySelector<HTMLElement>('[data-gallery-annotation-surface="true"]');
    if (!surface) return;
    const rect = surface.getBoundingClientRect(),
      stage = surface.closest<HTMLElement>('[data-gallery-zoom-stage="true"]')?.getBoundingClientRect(),
      centerX = stage
        ? Math.max(
            rect.left,
            Math.min(rect.right, (Math.max(rect.left, stage.left) + Math.min(rect.right, stage.right)) / 2),
          )
        : rect.left + rect.width / 2,
      centerY = stage
        ? Math.max(
            rect.top,
            Math.min(rect.bottom, (Math.max(rect.top, stage.top) + Math.min(rect.bottom, stage.bottom)) / 2),
          )
        : rect.top + rect.height / 2,
      center = {
        x: clampAnnotationCoordinate(((centerX - rect.left) * 10_000) / rect.width),
        y: clampAnnotationCoordinate(((centerY - rect.top) * 10_000) / rect.height),
      },
      size = Math.min(rect.width, rect.height) / 5,
      radiusX = (size * 5_000) / rect.width,
      radiusY = (size * 5_000) / rect.height,
      start = { x: clampAnnotationCoordinate(center.x - radiusX), y: clampAnnotationCoordinate(center.y - radiusY) },
      end = { x: clampAnnotationCoordinate(center.x + radiusX), y: clampAnnotationCoordinate(center.y + radiusY) },
      base: MediaAnnotation = {
        id: browserRandomId(),
        x: center.x,
        y: center.y,
        width: 1,
        height: 1,
        text: '',
        ...(attachmentGalleryDuration.value > 0
          ? attachmentGalleryDefaultRange(dependencies.attachmentGalleryLivePlayhead, attachmentGalleryDuration.value)
          : {}),
      },
      samples =
        tool === 'freehand'
          ? Array.from({ length: 10 }, (_, index) => ({
              x: clampAnnotationCoordinate(center.x + radiusX * Math.cos(((index + 1) * Math.PI * 2) / 12)),
              y: clampAnnotationCoordinate(center.y + radiusY * Math.sin(((index + 1) * Math.PI * 2) / 12)),
            }))
          : [],
      before = snapshotAnnotations(),
      created =
        tool === 'insertion'
          ? drawGalleryAnnotation(base, tool, center, center)
          : tool === 'arrow'
            ? drawGalleryAnnotation(base, tool, { x: start.x, y: end.y }, { x: end.x, y: start.y })
            : tool === 'freehand'
              ? drawGalleryAnnotation(
                  base,
                  tool,
                  { x: center.x + radiusX, y: center.y },
                  { x: center.x + radiusX, y: center.y },
                  samples,
                )
              : drawGalleryAnnotation(base, tool, start, end);
    attachmentGalleryAnnotations.value = [...attachmentGalleryAnnotations.value, created];
    attachmentGallerySelectedAnnotation.value = created.id;
    recordAnnotationChange(before);
    setGalleryTool('select');
  }
  document.addEventListener(
    'keydown',
    (event) => {
      if (!attachmentGalleryUrl.value || event.defaultPrevented) return;
      const target = event.target as HTMLElement;
      const toolHandled = applyGalleryToolShortcut(
        event,
        target,
        () => attachmentGalleryMarkup.value,
        () => {
          const toggle = document.querySelector<HTMLButtonElement>(
            ATTACHMENTS_AND_GALLERY_ACTIONS.toggleGalleryMarkup.selector,
          );
          return Boolean(toggle && !toggle.disabled);
        },
        () => {
          galleryControls.toggleMarkup();
        },
        setGalleryTool,
      );
      if (toolHandled) {
        event.preventDefault();
        event.stopImmediatePropagation();
        return;
      }
      if (!attachmentGalleryMarkup.value) return;
      if (target.closest('input, textarea, [contenteditable="true"], [data-gallery-range-handle]')) return;
      const key = event.key.toLowerCase();
      const selectedId = attachmentGallerySelectedAnnotation.value,
        selected = attachmentGalleryAnnotations.value.find((item) => item.id === selectedId),
        meta = event.metaKey || event.ctrlKey;
      let handled = true;
      if (meta && key === 'z') {
        const source = event.shiftKey ? redoAnnotations : undoAnnotations,
          destination = event.shiftKey ? undoAnnotations : redoAnnotations,
          previous = source.pop();
        if (previous) {
          const previewFromCrop = attachmentGalleryCropMode.value && !previous.cropMode;
          destination.push(snapshotMarkup());
          attachmentGalleryCrop.value = previous.crop;
          if (previewFromCrop)
            void finishGalleryCrop().then(() => {
              if (!attachmentGalleryCropMode.value) attachmentGalleryAnnotations.value = previous.annotations;
            });
          else {
            attachmentGalleryAnnotations.value = previous.annotations;
            attachmentGalleryCropMode.value = previous.cropMode;
          }
          if (selectedId && !previous.annotations.some((item) => item.id === selectedId))
            attachmentGallerySelectedAnnotation.value = undefined;
          editGroup = undefined;
        }
      } else if (meta && key === 'd' && selected) {
        const before = snapshotAnnotations(),
          duplicate = translateGalleryAnnotation({ ...selected, id: browserRandomId() }, 200, 200);
        attachmentGalleryAnnotations.value = [...attachmentGalleryAnnotations.value, duplicate];
        attachmentGallerySelectedAnnotation.value = duplicate.id;
        recordAnnotationChange(before);
      } else if (key === 'escape') {
        const gesture = dependencies.attachmentAnnotationGesture;
        if (gesture) {
          attachmentGalleryAnnotations.value = gesture.before;
          dependencies.attachmentAnnotationGesture = undefined;
        } else if (attachmentGalleryTool.value !== 'select') setGalleryTool('select');
        else if (selectedId) attachmentGallerySelectedAnnotation.value = undefined;
        else handled = false;
      } else if (key === 'tab') {
        const visible = attachmentGalleryAnnotations.value.filter((item) =>
          attachmentGalleryAnnotationVisible(
            item,
            dependencies.attachmentGalleryLivePlayhead,
            attachmentGalleryDuration.value,
          ),
        );
        const inCanvas = Boolean(target.closest('[data-gallery-zoom-stage="true"]')),
          focusedAnnotation = Boolean(target.closest('.attachment-gallery__annotation'));
        if (visible.length && inCanvas && (selectedId || !focusedAnnotation)) {
          const index = visible.findIndex((item) => item.id === selectedId),
            next = (index + (event.shiftKey ? -1 : 1) + visible.length) % visible.length;
          attachmentGallerySelectedAnnotation.value = visible[next].id;
          document
            .querySelector<HTMLElement>(
              `[data-action="select-gallery-annotation"][data-annotation-id="${visible[next].id}"]`,
            )
            ?.focus();
        } else handled = false;
      } else if (key === 'enter') {
        if (attachmentGalleryTool.value !== 'select') insertDefaultGalleryAnnotation(attachmentGalleryTool.value);
        else if (selected) document.querySelector<HTMLTextAreaElement>('.attachment-gallery__editor textarea')?.focus();
        else handled = false;
      } else if ((key === 'delete' || key === 'backspace') && selected) {
        const before = snapshotAnnotations();
        attachmentGalleryAnnotations.value = attachmentGalleryAnnotations.value.filter(
          (item) => item.id !== selected.id,
        );
        attachmentGallerySelectedAnnotation.value = undefined;
        recordAnnotationChange(before);
      } else if (key.startsWith('arrow') && selected) {
        const distance = event.shiftKey ? 10 : 1,
          surface = document
            .querySelector<HTMLElement>('[data-gallery-annotation-surface="true"]')
            ?.getBoundingClientRect();
        if (surface) {
          const dx =
              key === 'arrowleft'
                ? (-distance * 10_000) / surface.width
                : key === 'arrowright'
                  ? (distance * 10_000) / surface.width
                  : 0,
            dy =
              key === 'arrowup'
                ? (-distance * 10_000) / surface.height
                : key === 'arrowdown'
                  ? (distance * 10_000) / surface.height
                  : 0,
            before = snapshotAnnotations();
          attachmentGalleryAnnotations.value = attachmentGalleryAnnotations.value.map((item) =>
            item.id === selected.id ? translateGalleryAnnotation(item, dx, dy) : item,
          );
          recordAnnotationChange(before, `nudge:${selected.id}`);
        }
      } else handled = false;
      if (handled) {
        event.preventDefault();
        event.stopImmediatePropagation();
      }
    },
    { capture: true, signal: lifetime.signal },
  );
  function toggleGalleryPlayback() {
    const video = document.querySelector<HTMLVideoElement>('.attachment-gallery video');
    if (video) {
      if (video.paused) void video.play();
      else video.pause();
      return;
    }
    attachmentGalleryPlaying.value = !attachmentGalleryPlaying.value;
    if (attachmentGalleryPlaying.value) {
      dependencies.attachmentGallerySvgPreviousFrame = undefined;
      dependencies.attachmentGallerySvgFrame = requestAnimationFrame(gallerySvgClock);
    } else {
      attachmentGalleryPlayhead.value = dependencies.attachmentGalleryLivePlayhead;
      stopGallerySvgClock();
    }
  }
  const galleryControls: AttachmentGalleryControlBindings = {
    close: () => {
      resetAttachmentGallery();
    },
    shift: shiftGallery,
    zoom: (direction) => {
      const model = attachmentGalleryZoomModel(attachmentGalleryGeometry.value, attachmentGalleryScale.value),
        next = model.stops[model.index + (direction === 'out' ? -1 : 1)];
      // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- Defensive runtime boundary intentionally exceeds its total static type. (HS2-W3RDCB)
      if (next !== undefined) attachmentGalleryScale.value = next;
    },
    beginPinch: () => {
      dependencies.attachmentSwipeGesture = undefined;
    },
    toggleMarkup: () => {
      // Starting markup belongs to the Attachment annotations feature area (HS2-3GJZGG).
      if (!attachmentGalleryMarkup.value && !featureOn('annotations')) return;
      toggleGalleryMarkupSession({
        saving: attachmentGallerySaveState?.value === 'saving',
        markup: attachmentGalleryMarkup,
        begin: beginGalleryAnnotationSession,
        finish: finishGalleryAnnotationSession,
        clearHistory: () => {
          undoAnnotations.length = 0;
          redoAnnotations.length = 0;
        },
        setTool: setGalleryTool,
        clearSelection: () => {
          attachmentGallerySelectedAnnotation.value = undefined;
        },
      });
    },
    toggleDraw: () => {
      setGalleryTool(attachmentGalleryTool.value === 'rect' ? 'select' : 'rect');
      attachmentGallerySelectedAnnotation.value = undefined;
    },
    togglePlayback: toggleGalleryPlayback,
    playback: () => ({
      playheadMs: dependencies.attachmentGalleryLivePlayhead,
      durationMs: attachmentGalleryDuration.value,
    }),
    seek: (milliseconds, source) => {
      if (source === 'keyboard') document.querySelector<HTMLVideoElement>('.attachment-gallery video')?.pause();
      setGalleryPlayhead(milliseconds, source !== 'scrub');
    },
    seekAnnotation: (annotationId, milliseconds) => {
      if (!annotationId || !Number.isFinite(milliseconds)) return;
      setGalleryPlayhead(milliseconds);
      if (attachmentGalleryMarkup.value) attachmentGallerySelectedAnnotation.value = annotationId;
    },
    setVolume: (volume, commit) => {
      if (commit) {
        attachmentGalleryVolume.value = volume;
        return;
      }
      const video = document.querySelector<HTMLVideoElement>('.attachment-gallery video');
      dependencies.attachmentGalleryLiveVolume = volume;
      if (attachmentGalleryMuted.value) attachmentGalleryMuted.value = false;
      if (video) {
        video.volume = volume;
        video.muted = false;
      }
    },
    toggleVolume: () => {
      attachmentGalleryVolumeOpen.value = !attachmentGalleryVolumeOpen.value;
    },
    toggleMuted: () => {
      const video = document.querySelector<HTMLVideoElement>('.attachment-gallery video'),
        unmute = attachmentGalleryMuted.value || dependencies.attachmentGalleryLiveVolume === 0;
      if (unmute && dependencies.attachmentGalleryLiveVolume === 0) {
        dependencies.attachmentGalleryLiveVolume = 0.5;
        attachmentGalleryVolume.value = 0.5;
        if (video) video.volume = 0.5;
      }
      attachmentGalleryMuted.value = !unmute;
      if (video) video.muted = !unmute;
    },
    beginRange: (annotationId, endpoint) => {
      if (!annotationId || annotationId !== attachmentGallerySelectedAnnotation.value) return false;
      dependencies.attachmentRangeGesture = { annotationId, endpoint, before: snapshotAnnotations() };
      return true;
    },
    dragRange: (_annotationId, _endpoint, fraction) => {
      const gesture = dependencies.attachmentRangeGesture;
      if (gesture)
        setGalleryAnnotationEndpoint(
          gesture.annotationId,
          gesture.endpoint,
          fraction * attachmentGalleryDuration.value,
        );
    },
    finishRange: (cancelled) => {
      const gesture = dependencies.attachmentRangeGesture;
      dependencies.attachmentRangeGesture = undefined;
      if (!gesture) return;
      if (cancelled) attachmentGalleryAnnotations.value = gesture.before;
      else recordAnnotationChange(gesture.before);
    },
    nudgeRange: (annotationId, endpoint, deltaMs) => {
      const annotation = attachmentGalleryAnnotations.value.find((item) => item.id === annotationId);
      if (!annotation || annotation.id !== attachmentGallerySelectedAnnotation.value) return;
      const current = endpoint === 'start' ? annotation.start_ms : annotation.end_ms;
      const before = snapshotAnnotations();
      setGalleryAnnotationEndpoint(annotation.id, endpoint, (current ?? 0) + deltaMs);
      recordAnnotationChange(before, `range:${annotation.id}:${endpoint}`);
    },
  };
  lifetime.add(wireAttachmentGalleryControls(document.body, galleryControls));
  lifetime.add(
    delegateCapture(document.body, 'timeupdate', '.attachment-gallery video', (event) => {
      const video = activeAttachmentGalleryVideo(event.target),
        slider = document.querySelector<HTMLInputElement>('.attachment-gallery input[name="gallery-playhead"]');
      if (video && (!video.paused || document.activeElement !== slider))
        updateGalleryPlaybackPresentation(Math.round(video.currentTime * 1000));
    }),
  );
  lifetime.add(
    delegateCapture(document.body, 'play', '.attachment-gallery video', (event) => {
      if (activeAttachmentGalleryVideo(event.target)) attachmentGalleryPlaying.value = true;
    }),
  );
  lifetime.add(
    delegateCapture(document.body, 'pause', '.attachment-gallery video', (event) => {
      if (activeAttachmentGalleryVideo(event.target)) {
        attachmentGalleryPlayhead.value = dependencies.attachmentGalleryLivePlayhead;
        attachmentGalleryPlaying.value = false;
      }
    }),
  );
  lifetime.add(
    wireGalleryVolumeSurface(
      document,
      attachmentGalleryVolumeOpen,
      () => GalleryVolumePanel({ volume: attachmentGalleryVolume.value, muted: attachmentGalleryMuted.value }),
      galleryControls,
    ),
  );
  lifetime.add(
    delegateCapture(
      document.body,
      'pointerdown',
      ATTACHMENTS_AND_GALLERY_TARGETS.attachmentGallery.selector,
      (event) => {
        const pointer = event as PointerEvent,
          origin = event.target instanceof Element ? event.target : undefined,
          stage = origin?.closest<HTMLElement>('[data-gallery-zoom-stage="true"]');
        dependencies.attachmentSwipeGesture = attachmentGallerySwipeGesture({
          pointerId: pointer.pointerId,
          clientX: pointer.clientX,
          clientY: pointer.clientY,
          button: pointer.button,
          markup: attachmentGalleryMarkup.value,
          stage: Boolean(stage),
          interactive: Boolean(origin?.closest('button,input,textarea,select,a,[contenteditable="true"]')),
          horizontallyScrollable: Boolean(stage && stage.scrollWidth > stage.clientWidth + 1),
        });
      },
    ),
  );
  lifetime.add(
    delegateCapture(document.body, 'pointerup', ATTACHMENTS_AND_GALLERY_TARGETS.attachmentGallery.selector, (event) => {
      const pointer = event as PointerEvent,
        direction = attachmentGallerySwipeDirection(
          dependencies.attachmentSwipeGesture,
          pointer.pointerId,
          pointer.clientX,
          pointer.clientY,
        );
      dependencies.attachmentSwipeGesture = undefined;
      if (direction) shiftGallery(direction);
    }),
  );
  document.addEventListener(
    'pointercancel',
    (event) => {
      if (event.pointerId === dependencies.attachmentSwipeGesture?.pointerId)
        dependencies.attachmentSwipeGesture = undefined;
    },
    { signal: lifetime.signal },
  );
  async function removeSelectedAttachment(id?: string, frameId?: string) {
    const owner = attachmentOwner(frameId);
    if (!owner || !id || !owner.canUse || !owner.canRemove) return;
    attachmentMessage.value = '';
    try {
      const result = await owner.client.deleteCheckoutAttachment(owner.projectId, owner.ticket.qualified_id, id);
      owner.setTicket(result.ticket);
      attachmentMessage.value = '';
      showToast('Attachment removed.');
      await owner.refresh();
    } catch (reason) {
      const message = reason instanceof Error ? reason.message : String(reason);
      attachmentMessage.value = `Remove failed: ${message}`;
      showToast(`Could not remove the attachment. ${message}`);
    }
  }
  return () => {
    lifetime.dispose();
  };
}
