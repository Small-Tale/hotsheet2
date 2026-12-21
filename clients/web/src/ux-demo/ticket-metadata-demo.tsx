import { CatalogExample } from '@kerfjs/ui/catalog';
import { delegate, delegateCapture, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { MediaAnnotation, StartedPhase } from '../api';
import {
  type AttachmentLabelConflict,
  attachmentLabelConflictFor,
  type AttachmentLabelEditing,
  attachmentLabelEditingDraft,
  attachmentLabelEditingKey,
  createAttachmentLabelEditor,
  INSPECTOR_ATTACHMENT_LABEL_SCOPE,
} from '../attachment-label-editing';
import { browserRandomId } from '../browser-id';
import { AttachmentContextMenu, type AttachmentContextMenuKind } from '../components/attachment-context-menu';
import {
  type AttachmentContextMenuOrigin,
  wireAttachmentContextMenuOpeners,
} from '../components/attachment-context-menu-interactions';
import { attachmentGalleryZoomModel } from '../components/attachment-gallery';
import {
  type AttachmentGalleryControlBindings,
  wireAttachmentGalleryControls,
  wireGalleryVolumeSurface,
} from '../components/attachment-gallery-interactions';
import { wireContextMenuDismissal } from '../components/context-menu-dismissal';
import { GalleryVolumePanel } from '../components/gallery-volume-panel';
import { type TicketAttachmentItem, TicketAttachments } from '../components/ticket-attachments';
import { wireTicketAttachmentActions } from '../components/ticket-attachments-interactions';
import type { MenuTrigger, TriggeredMenuState } from '../context-menu-position';
import type { GalleryFailureKind, GallerySaveState } from '../gallery-annotation-workflow';
import { ATTACHMENTS_AND_GALLERY_ACTIONS } from '../interaction-attrs/attachments-and-gallery';
import { ticketDraftKey } from '../ticket-draft-store';
import { selectedId } from './components/demo-state';
import { readerAttachments } from './content-components-demo';
import { DEMO_ACTIONS, DEMO_MARKERS } from './demo-actions';
import type { DemoModule } from './demo-module';
import { listen } from './demo-module';
import { recordCollectionEvent } from './ticket-collections-demo';

export const statusMenuDemoStatus = signal<
  'not_started' | 'started' | 'completed' | 'verified' | 'backlog' | 'archive'
>('started');
export const statusMenuDemoStartedPhase = signal<StartedPhase | ''>('planning');
export const wideDemoImage = {
    id: 'wide',
    name: 'wide-layout.svg',
    url: '/ux-gallery-preview.svg',
    annotationCount: 2,
    round: 1,
    batch_id: 'problem',
    actor: { display_name: 'Brian', role: 'human' as const },
    purpose: 'problem_evidence' as const,
  },
  narrowDemoImage = {
    id: 'narrow',
    name: 'narrow-layout.svg',
    url: '/ux-gallery-preview.svg?variant=narrow',
    round: 1,
    batch_id: 'problem',
    actor: { display_name: 'Brian', role: 'human' as const },
    purpose: 'problem_evidence' as const,
  },
  videoDemoImage = {
    id: 'video',
    name: 'walkthrough.mp4',
    url: '/ux-gallery-video.mp4',
    thumbnailUrl: '/ux-gallery-preview.svg?variant=video',
    annotationCount: 1,
    batch_id: 'fix',
    batch_label: 'Corrected implementation',
    actor: { identity: 'codex', role: 'ai' as const },
    purpose: 'correctness_evidence' as const,
  };
export const demoImages = [wideDemoImage, narrowDemoImage, videoDemoImage];
export const galleryDemoUrl = signal<string | undefined>(wideDemoImage.url);
export const galleryDemoScale = signal<number | undefined>(undefined);
export const galleryDemoSaveState = signal<GallerySaveState>('idle'),
  galleryDemoFailureKind = signal<GalleryFailureKind | undefined>(undefined);
export const galleryDemoMarkup = signal(false),
  galleryDemoDrawMode = signal(false),
  galleryDemoSelectedAnnotation = signal<string | undefined>('demo-annotation'),
  galleryDemoPlayhead = signal(1500),
  galleryDemoPlaying = signal(false),
  galleryDemoVolume = signal(1),
  galleryDemoMuted = signal(false),
  galleryDemoVolumeOpen = signal(false);
export const imageAnnotations = [
  { id: 'demo-annotation', x: 900, y: 1100, width: 3000, height: 2400, text: 'Review this alignment' },
];
export const shapeShowcaseAnnotations: MediaAnnotation[] = [
  { id: 'comment', x: 900, y: 1000, width: 1800, height: 1700, text: 'General **comment**' },
  { id: 'bug', x: 3300, y: 1000, width: 1800, height: 1700, text: 'Broken', intents: ['comment', 'bug'] },
  {
    id: 'change',
    x: 5700,
    y: 1000,
    width: 2200,
    height: 1700,
    text: 'Change this',
    shape: {
      type: 'freehand',
      points: [
        { x: 5700, y: 1000 },
        { x: 7900, y: 1200 },
        { x: 7300, y: 2700 },
      ],
    },
    intents: ['comment', 'change'],
  },
  {
    id: 'insert',
    x: 1900,
    y: 5000,
    width: 1,
    height: 1,
    text: 'Add **detail**',
    shape: { type: 'insertion', point: { x: 1900, y: 5000 } },
  },
  { id: 'remove', x: 3300, y: 4600, width: 1800, height: 1700, text: 'Remove this', shape: { type: 'strike' } },
  {
    id: 'move',
    x: 5800,
    y: 4600,
    width: 2500,
    height: 1700,
    text: 'Move here',
    shape: {
      type: 'arrow',
      points: [
        { x: 5800, y: 6300 },
        { x: 8300, y: 4600 },
      ],
    },
  },
  { id: 'question', x: 900, y: 7600, width: 1800, height: 1500, text: 'Why?', intents: ['comment', 'question'] },
];
export const galleryDemoVideoAnnotations = signal([
  {
    id: 'demo-annotation',
    x: 1200,
    y: 1800,
    width: 2800,
    height: 2600,
    start_ms: 1000,
    end_ms: 3000,
    text: 'Transition is abrupt',
  },
]);
export function galleryDemoGeometry() {
  const width = typeof window === 'undefined' ? 1140 : window.innerWidth,
    height = typeof window === 'undefined' ? 820 : window.innerHeight;
  return {
    naturalWidth: 1600,
    naturalHeight: 1000,
    availableWidth: Math.max(320, width - 40),
    availableHeight: Math.max(240, height - 220),
  };
}
export function setGalleryDemo(open: boolean, saveState: GallerySaveState = 'idle', failureKind?: GalleryFailureKind) {
  galleryDemoUrl.value = open ? wideDemoImage.url : undefined;
  galleryDemoScale.value = undefined;
  galleryDemoMarkup.value = saveState === 'failed';
  galleryDemoSaveState.value = saveState;
  galleryDemoFailureKind.value = failureKind;
  galleryDemoDrawMode.value = false;
  galleryDemoSelectedAnnotation.value = 'demo-annotation';
  galleryDemoPlayhead.value = 1500;
  galleryDemoPlaying.value = false;
  galleryDemoVolume.value = 1;
  galleryDemoMuted.value = false;
  galleryDemoVolumeOpen.value = false;
}
/** The open gallery's decoded demo clip, when the active attachment is the video (HS2-DRDH36). */
function galleryDemoVideo(): HTMLVideoElement | null {
  return typeof document === 'undefined' ? null : document.querySelector('.attachment-gallery video');
}
function seekGalleryDemoVideo(milliseconds: number) {
  const video = galleryDemoVideo();
  if (video && video.readyState >= HTMLMediaElement.HAVE_METADATA) video.currentTime = milliseconds / 1000;
}
export function shiftGalleryDemo(delta: number) {
  const index = demoImages.findIndex((image) => image.url === galleryDemoUrl.value);
  galleryDemoUrl.value = demoImages[(Math.max(0, index) + delta + demoImages.length) % demoImages.length]?.url;
  galleryDemoScale.value = undefined;
  galleryDemoPlayhead.value = 1500;
  // Leaving the clip removes its element, which stops playback without a pause event here.
  galleryDemoPlaying.value = false;
}
export function zoomGalleryDemo(direction: 'in' | 'out') {
  const model = attachmentGalleryZoomModel(galleryDemoGeometry(), galleryDemoScale.value);
  galleryDemoScale.value = model.stops[model.index + (direction === 'in' ? 1 : -1)];
}
export function setGalleryDemoAnnotationEndpoint(endpoint: 'start' | 'end', milliseconds: number) {
  galleryDemoVideoAnnotations.value = galleryDemoVideoAnnotations.value.map((annotation) => {
    const next = Math.max(0, Math.min(6000, Math.round(milliseconds)));
    return endpoint === 'start'
      ? { ...annotation, start_ms: Math.min(next, annotation.end_ms) }
      : { ...annotation, end_ms: Math.max(annotation.start_ms, next) };
  });
}
export const attachmentDemoMenu = signal<
  | (TriggeredMenuState & { remote?: boolean; kind?: AttachmentContextMenuKind; origin?: AttachmentContextMenuOrigin })
  | undefined
>(undefined);
/** The demo's open batch label editor, owned by state like production's (HS2-SG0AZY). */
export const attachmentDemoLabelEditing = signal<AttachmentLabelEditing | undefined>(undefined);
const attachmentDemoItems = signal<TicketAttachmentItem[]>([
  ...demoImages,
  {
    id: 'diagnostics',
    name: 'hotsheet-ui-diagnostics.json',
    batch_id: 'automatic-diagnostics',
    actor: { identity: 'ui-stability-diagnostics', role: 'system' as const },
    purpose: 'problem_evidence' as const,
  },
  {
    id: 'demo-video',
    name: 'choppy.mov',
    url: '/ux-gallery-video.mov',
    thumbnailUrl: '/ux-gallery-preview.svg?variant=video',
  },
]);
export function showAttachmentDemoMenu(
  x: number,
  y: number,
  remote = false,
  kind: AttachmentContextMenuKind = 'item',
  origin: AttachmentContextMenuOrigin = 'row',
  trigger?: MenuTrigger,
) {
  attachmentDemoMenu.value = { x, y, trigger, remote, kind, origin };
}
export function closeAttachmentDemoMenu() {
  attachmentDemoMenu.value = undefined;
}
export function regroupAttachmentDemo(id: string, destinationBatch?: string) {
  const destination = destinationBatch
    ? attachmentDemoItems.value.find((item) => item.batch_id === destinationBatch)
    : undefined;
  attachmentDemoItems.value = attachmentDemoItems.value.map((item) =>
    item.id === id
      ? {
          ...item,
          batch_id: destinationBatch ?? browserRandomId(),
          batch_label: destination ? destination.batch_label : 'New group',
          actor: destination?.actor ?? item.actor,
          purpose: destination?.purpose,
        }
      : item,
  );
}
/** A batch whose unsaved label overlaps a newer label, shown with the shared conflict card (HS2-9DQXGY). */
const attachmentConflictDemoItems = signal<TicketAttachmentItem[]>([
  { id: 'conflict-log', name: 'safari-console.log', batch_id: 'conflict', batch_label: 'Repro on WebKit' },
]);
/** The seeded conflict: the recovery copy and the newer label both rewrote the same words. */
export const attachmentDemoLabelConflict = signal<AttachmentLabelConflict | undefined>({
  scope: INSPECTOR_ATTACHMENT_LABEL_SCOPE,
  key: 'conflict',
  draftKey: ticketDraftKey('ux-demo', 'ticket-attachments-demo', 'attachment_label', 'conflict'),
  ids: ['conflict-log'],
  metadata: { batch_id: 'conflict' },
  base: 'Repro',
  mine: 'Repro on Safari 17',
  theirs: 'Repro on WebKit',
  resolution: 'Repro on Safari 17',
});
export function renameAttachmentDemoBatch(batchId: string, label: string) {
  const nextBatchId = batchId || browserRandomId(),
    rename = (items: TicketAttachmentItem[]) =>
      items.map((item) =>
        (item.batch_id ?? '') === batchId
          ? { ...item, batch_id: nextBatchId, batch_label: label.trim() || undefined }
          : item,
      );
  attachmentDemoItems.value = rename(attachmentDemoItems.value);
  attachmentConflictDemoItems.value = rename(attachmentConflictDemoItems.value);
}
/**
 * The demo composes the production label editor (HS2-0QQHSZ) over its fixture: the same controlled
 * draft, 150 ms recovery copy, one write on blur, Enter, or page hide, and restore on reopen.
 */
export const attachmentDemoLabelEditor = createAttachmentLabelEditor({
  editing: attachmentDemoLabelEditing,
  draftKey: (batchKey) => ticketDraftKey('ux-demo', 'ticket-attachments-demo', 'attachment_label', batchKey),
  currentLabel: (edit) => attachmentDemoItems.value.find((item) => edit.ids?.includes(item.id))?.batch_label ?? '',
  describe: (batch) => ({ batch_id: batch.dataset.attachmentBatch || undefined }),
  save: (edit, label) => {
    renameAttachmentDemoBatch(edit.metadata?.batch_id ?? '', label);
    return Promise.resolve(true);
  },
  conflict: attachmentDemoLabelConflict,
});
const appendOnlyAttachmentDemoItems: TicketAttachmentItem[] = [
  { id: 'gh-trace', name: 'trace.log', url: 'data:text/plain,trace', batch_id: 'gh', batch_label: 'Repro' },
  // An append-only provider projects no annotations (HS2-HSA64D).
  { ...wideDemoImage, id: 'gh-shot', annotationCount: 0, batch_id: 'gh', batch_label: 'Repro' },
];
/** A delete-only provider's rows (Jira, HS2-51ADSG): read-only links whose menu offers only Remove-class actions. */
const deleteOnlyAttachmentDemoItems: TicketAttachmentItem[] = [
  { id: 'jira-log', name: 'server.log', url: 'data:text/plain,server', batch_id: 'jira', batch_label: 'Evidence' },
  { ...wideDemoImage, id: 'jira-shot', annotationCount: 0, batch_id: 'jira', batch_label: 'Evidence' },
];
/** Distinct items for the remote-device specimen, so its rows never collide with the editable example (HS2-NWWF1Z). */
const remoteAttachmentDemoItems: TicketAttachmentItem[] = [
  { id: 'remote-notes', name: 'notes.txt', url: 'data:text/plain,notes', batch_id: 'remote', batch_label: 'Evidence' },
  { ...wideDemoImage, id: 'remote-shot', batch_id: 'remote', batch_label: 'Evidence' },
];
export function TicketAttachmentsDemo() {
  const menu = attachmentDemoMenu.value;
  return (
    <>
      <CatalogExample
        label="Editable"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketAttachments
          attachments={attachmentDemoItems.value}
          editingLabelBatch={attachmentLabelEditingKey(
            attachmentDemoLabelEditing.value,
            INSPECTOR_ATTACHMENT_LABEL_SCOPE,
          )}
          editingLabelDraft={attachmentLabelEditingDraft(
            attachmentDemoLabelEditing.value,
            INSPECTOR_ATTACHMENT_LABEL_SCOPE,
          )}
        />
        {menu && menu.origin !== 'gallery' && (
          <AttachmentContextMenu x={menu.x} y={menu.y} kind={menu.kind} hostActionsAvailable={!menu.remote} />
        )}
      </CatalogExample>
      <CatalogExample
        label="Label Conflict"
        note="An unsaved label edit overlaps a newer label: the batch keeps both versions until one is chosen."
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
        rootAttributes={{ 'data-attachment-label-conflict-demo': '' }}
      >
        <TicketAttachments
          attachments={attachmentConflictDemoItems.value}
          labelConflict={attachmentLabelConflictFor(
            attachmentDemoLabelConflict.value,
            INSPECTOR_ATTACHMENT_LABEL_SCOPE,
            undefined,
          )}
        />
      </CatalogExample>
      <CatalogExample
        label="Remote Device"
        note="The attachment menu's host-only Open and Reveal actions render disabled with an explanation."
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
        rootAttributes={{ 'data-attachment-remote-demo': '' }}
      >
        <TicketAttachments attachments={remoteAttachmentDemoItems} />
      </CatalogExample>
      <CatalogExample
        label="Append-Only Provider (GitHub Assets Repository)"
        note="Files can be added; existing ones open by link and cannot be regrouped, relabelled, renamed, or deleted."
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketAttachments attachments={appendOnlyAttachmentDemoItems} editable={false} />
      </CatalogExample>
      <CatalogExample
        label="Delete-Only Provider (Jira)"
        note="Existing files open by link and cannot be regrouped, relabelled, or renamed; the row menu offers Download, Copy reference, and Remove."
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
        rootAttributes={{ 'data-attachment-delete-only-demo': '' }}
      >
        <TicketAttachments attachments={deleteOnlyAttachmentDemoItems} editable={false} removable />
      </CatalogExample>
      <CatalogExample
        label="Provider Without Attachments"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketAttachments attachments={appendOnlyAttachmentDemoItems} enabled={false} />
      </CatalogExample>
      <CatalogExample
        label="Linked Reader"
        viewport={{ width: 'compact', frame: 'solid', surface: 'default', overflow: 'hidden', shadow: true }}
      >
        <TicketAttachments
          attachments={appendOnlyAttachmentDemoItems}
          enabled={false}
          message="Attachments are view-only in linked ticket readers."
        />
      </CatalogExample>
    </>
  );
}

/** Install this file's demo interactions on the catalog root (HS2-HMVBZW). */
function wireTicketMetadataDemo(root: HTMLElement): () => void {
  const demoListeners = createScope();
  // The attachment menu closes through the dismissal helper production's shell uses (HS2-AFCWNG).
  demoListeners.add(
    wireContextMenuDismissal(root, [
      {
        surface: 'attachment',
        isOpen: () => Boolean(attachmentDemoMenu.value),
        stateToken: () => attachmentDemoMenu.value,
        close: closeAttachmentDemoMenu,
        ignore: '[data-action="open-attachment-menu"], [data-action="open-gallery-attachment-menu"]',
        hide: true,
      },
    ]),
  );
  // The production attachment gestures with fixture effects (HS2-1KM6MB).
  demoListeners.add(
    wireTicketAttachmentActions(root, {
      addFiles: (files, target) => {
        const added = Array.from(files).map((file, index) => ({
          id: `added-${Date.now()}-${index}`,
          name: file.name,
        }));
        if (selectedId.value === 'ticket-reader' || target.closest('[data-component="ticket-attachments"]'))
          readerAttachments.value = [...readerAttachments.value, ...added];
        recordCollectionEvent(
          `${added.length} attachment${added.length === 1 ? '' : 's'} added to ${target.closest<HTMLElement>('[data-ticket-slug]')?.dataset.ticketSlug ?? 'ticket'}`,
        );
      },
      labelEditor: attachmentDemoLabelEditor,
      regroup: (id, _source, destination) => {
        regroupAttachmentDemo(id, destination?.dataset.attachmentBatch);
      },
    }),
  );
  // The production gallery viewer controls with fixture effects (HS2-1KM6MB).
  const galleryControls: AttachmentGalleryControlBindings = {
    close: () => {
      setGalleryDemo(false);
    },
    shift: shiftGalleryDemo,
    zoom: zoomGalleryDemo,
    beginPinch: () => undefined,
    toggleMarkup: () => {
      galleryDemoMarkup.value = !galleryDemoMarkup.value;
      galleryDemoDrawMode.value = false;
    },
    toggleDraw: () => {
      galleryDemoDrawMode.value = !galleryDemoDrawMode.value;
    },
    // HS2-DRDH36: the local clip plays for real, as production's gallery does; its play, pause, and
    // timeupdate events below keep the demo's playing state and playhead in step.
    togglePlayback: () => {
      const video = galleryDemoVideo();
      if (!video) galleryDemoPlaying.value = !galleryDemoPlaying.value;
      else if (video.paused) void video.play();
      else video.pause();
    },
    playback: () => ({ playheadMs: galleryDemoPlayhead.value, durationMs: 6000 }),
    seek: (milliseconds, source) => {
      if (source === 'keyboard') {
        galleryDemoPlaying.value = false;
        galleryDemoVideo()?.pause();
      }
      galleryDemoPlayhead.value = milliseconds;
      seekGalleryDemoVideo(milliseconds);
    },
    seekAnnotation: (annotationId, milliseconds) => {
      galleryDemoPlayhead.value = Number.isFinite(milliseconds) ? milliseconds : 0;
      seekGalleryDemoVideo(galleryDemoPlayhead.value);
      if (galleryDemoMarkup.value && annotationId) galleryDemoSelectedAnnotation.value = annotationId;
    },
    setVolume: (volume, commit) => {
      if (commit) return;
      galleryDemoVolume.value = volume;
      galleryDemoMuted.value = false;
    },
    toggleVolume: () => {
      galleryDemoVolumeOpen.value = !galleryDemoVolumeOpen.value;
    },
    toggleMuted: () => {
      galleryDemoMuted.value = !galleryDemoMuted.value;
    },
    beginRange: () => true,
    dragRange: (_annotationId, endpoint, fraction) => {
      setGalleryDemoAnnotationEndpoint(endpoint, fraction * 6000);
    },
    finishRange: () => undefined,
    nudgeRange: (_annotationId, endpoint, deltaMs) => {
      const annotation = galleryDemoVideoAnnotations.value[0];
      if (!annotation) return;
      setGalleryDemoAnnotationEndpoint(
        endpoint,
        (endpoint === 'start' ? annotation.start_ms : annotation.end_ms) + deltaMs,
      );
    },
  };
  demoListeners.add(wireAttachmentGalleryControls(root, galleryControls));
  // HS2-DRDH36: the decoded clip starts at the demo's playhead and reports its own position.
  demoListeners.add(
    delegateCapture(root, 'loadedmetadata', '.attachment-gallery video', () => {
      seekGalleryDemoVideo(galleryDemoPlayhead.value);
    }),
  );
  demoListeners.add(
    delegateCapture(root, 'timeupdate', '.attachment-gallery video', (_event, target) => {
      const video = target as HTMLVideoElement;
      if (!video.paused) galleryDemoPlayhead.value = Math.round(video.currentTime * 1000);
    }),
  );
  demoListeners.add(
    delegateCapture(root, 'play', '.attachment-gallery video', () => {
      galleryDemoPlaying.value = true;
    }),
  );
  demoListeners.add(
    delegateCapture(root, 'pause', '.attachment-gallery video', (_event, target) => {
      galleryDemoPlayhead.value = Math.round((target as HTMLVideoElement).currentTime * 1000);
      galleryDemoPlaying.value = false;
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.openGalleryDemo.selector, () => {
      setGalleryDemo(true);
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.openGalleryConflictDemo.selector, () => {
      setGalleryDemo(true, 'failed', 'conflict');
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.openGalleryRefreshDemo.selector, () => {
      setGalleryDemo(true, 'refreshing', 'conflict');
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.openGalleryRefreshFailureDemo.selector, () => {
      setGalleryDemo(true, 'failed', 'refresh');
    }),
  );
  demoListeners.add(
    delegate(root, 'click', ATTACHMENTS_AND_GALLERY_ACTIONS.retryGallerySave.selector, () => {
      setGalleryDemo(true, 'failed', 'conflict');
    }),
  );
  demoListeners.add(
    delegate(root, 'click', ATTACHMENTS_AND_GALLERY_ACTIONS.discardGallerySave.selector, () => {
      setGalleryDemo(true);
    }),
  );
  demoListeners.add(
    wireGalleryVolumeSurface(
      root,
      galleryDemoVolumeOpen,
      () => GalleryVolumePanel({ volume: galleryDemoVolume.value, muted: galleryDemoMuted.value }),
      galleryControls,
    ),
  );
  demoListeners.add(
    delegateCapture(root, 'pointerdown', DEMO_MARKERS.galleryAnnotationSurface.selector, (event) => {
      if (!galleryDemoMarkup.value || (event.target as Element).closest('[data-annotation-id]')) return;
      galleryDemoSelectedAnnotation.value = undefined;
    }),
  );
  // Row, gallery, and reference menus open and position through production's wiring (HS2-1RQA1E).
  demoListeners.add(
    wireAttachmentContextMenuOpeners(root, {
      open: ({ x, y, kind, origin, target, trigger }) => {
        showAttachmentDemoMenu(x, y, Boolean(target.closest('[data-attachment-remote-demo]')), kind, origin, trigger);
      },
    }),
  );
  demoListeners.add(
    listen(window, 'pagehide', () => {
      void attachmentDemoLabelEditor.flush();
    }),
  );
  demoListeners.add(
    delegate(root, 'click', DEMO_ACTIONS.attachmentMenuAction.selector, (_event, target) => {
      recordCollectionEvent(`${target.textContent.trim() || 'Attachment action'} selected`);
      closeAttachmentDemoMenu();
    }),
  );
  return () => {
    demoListeners.dispose();
  };
}

/** The catalog entries this file renders (HS2-HMVBZW). */
export const demoModule: DemoModule = {
  entries: {
    'ticket-attachments': { catalogExamples: true, Demo: TicketAttachmentsDemo },
  },
  wire: wireTicketMetadataDemo,
};
